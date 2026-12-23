//! Checks what the door needs to be on the network, with the motor driver asleep: the settings the C++ firmware stored,
//! a Wi-Fi scan, joining the stored network, an address, answering requests, and receiving an update (into spare flash,
//! never started).
//!
//! Loaded and read like the PWM check (`../pwm-check`). It answers HTTP on port 80 and
//! waits for an update for [`SERVE_S`] seconds. The report
//! never holds the network's name or password.

#![no_std]
#![no_main]

extern crate alloc;

#[path = "../../pwm-check/src/report.rs"]
mod report;
mod settings;
mod update;

use alloc::string::String;

use embassy_executor::Spawner;
use embassy_futures::join::join3;
use embassy_net::{Runner, Stack, StackResources, tcp::TcpSocket};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    clock::CpuClock,
    gpio::{Level, Output, OutputConfig},
    ram,
    rng::Rng,
    rtc_cntl::Rtc,
    timer::timg::TimerGroup,
};
use esp_radio::wifi::{
    AuthenticationMethodConfig, Config, ControllerConfig, Interface, PowerSaveMode, WifiController,
    scan::ScanConfig,
    sta::{ScanMethod, StationConfig},
};
use settings::Settings;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const SERVE_S: u64 = 30;

/// Feeds the watchdog while the executor runs. The whole check has a time limit of its own.
#[embassy_executor::task]
async fn alive() {
    loop {
        report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
        Timer::after_secs(1).await;
    }
}

#[embassy_executor::task]
async fn network(mut runner: Runner<'static, Interface>) {
    runner.run().await
}

fn free() -> usize {
    esp_alloc::HEAP.free()
}

async fn answer(socket: &mut TcpSocket<'_>, body: &[u8]) -> Result<(), embassy_net::tcp::Error> {
    // One small request: read up to its empty line.
    let (mut request, mut n) = ([0; 1024], 0);
    while !request[..n].windows(4).any(|w| w == b"\r\n\r\n") {
        match socket.read(&mut request[n..]).await? {
            0 => return Ok(()),
            k => n += k,
        }
    }
    let head = alloc::format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    for mut part in [head.as_bytes(), body] {
        while !part.is_empty() {
            part = &part[socket.write(part).await?..];
        }
    }
    socket.flush().await
}

/// Answers one request after the other until `end`: how many went well, and how many didn't.
async fn serve(stack: Stack<'static>, end: Instant) -> (u32, u32) {
    let (mut rx, mut tx) = ([0; 1536], [0; 4 * 1460]);
    let body = [b'.'; 16 * 1024];
    let (mut good, mut bad) = (0, 0);
    while Instant::now() < end {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_timeout(Some(Duration::from_secs(3)));
        match with_timeout(end - Instant::now().min(end), socket.accept(80)).await {
            Err(_) => break,
            Ok(Err(_)) => bad += 1,
            Ok(Ok(())) => {
                match answer(&mut socket, &body).await {
                    Ok(()) => good += 1,
                    Err(_) => bad += 1,
                }
                socket.close();
                let _ = with_timeout(Duration::from_millis(200), socket.flush()).await;
            }
        }
    }
    (good, bad)
}

/// How many checks failed; `Err` where nothing after it can work.
async fn checks(spawner: Spawner, wifi: esp_hal::peripherals::WIFI<'static>) -> Result<u32, &'static str> {
    let mut failed = 0;
    let mut check = |ok: bool, what: core::fmt::Arguments| {
        say!("{}  {what}", if ok { "ok  " } else { "FAIL" });
        failed += !ok as u32;
    };

    let mut settings = report::with_flash(Settings::read).ok_or("the settings can't be read")?;
    let boots: Option<u32> = settings.get("door", "boots");
    check(boots.is_some(), format_args!("settings: {} values; started {boots:?} times", settings.count()));
    let door = ["travel", "closed", "press_ma", "limit_ma"].map(|k| settings.get::<i32>("door", k));
    say!("      travel, closed, press_ma, limit_ma: {door:?}");
    let ssid: String = settings.get("setup", "ssid").ok_or("no network stored")?;
    let password: String = settings.get("setup", "psk").unwrap_or_default();
    check(!ssid.is_empty(), format_args!("a network is stored: name {} long, password {}", ssid.len(), password.len()));

    let auth = if password.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(password.as_str().try_into().map_err(|_| "password too long")?)
    };
    let station = StationConfig::default()
        .with_ssid(ssid.as_str().try_into().map_err(|_| "name too long")?)
        .with_authentication(auth)
        // The strongest access point, not the first one found.
        .with_scan_method(ScanMethod::AllChannels);
    let config = ControllerConfig::default().with_initial_config(Config::Station(station));
    let interface = Interface::station();
    let mut controller = WifiController::new(wifi, config).map_err(|_| "Wi-Fi doesn't start")?;
    controller.set_power_saving(PowerSaveMode::None).map_err(|_| "power saving can't be turned off")?;
    say!("      Wi-Fi started, {} bytes free", free());

    let start = Instant::now();
    let found = controller.scan_async(&ScanConfig::default().with_max(40)).await.map_err(|_| "the scan failed")?;
    let (mut high, mut ours) = (0, None::<(i8, u8)>);
    for ap in &found {
        high += (ap.channel > 14) as u32;
        if ap.ssid.as_str() == ssid && ours.is_none_or(|(rssi, _)| ap.signal_strength > rssi) {
            ours = Some((ap.signal_strength, ap.channel));
        }
    }
    let ms = start.elapsed().as_millis();
    let n = found.len();
    drop(found);
    check(ours.is_some(), format_args!("scan: {n} networks in {ms} ms, {high} on 5 GHz; ours (dBm, channel) {ours:?}"));

    static RESOURCES: StaticCell<StackResources<8>> = StaticCell::new();
    let rng = Rng::new();
    let seed = (rng.random() as u64) << 32 | rng.random() as u64;
    let config = embassy_net::Config::dhcpv4(Default::default());
    let (stack, runner) = embassy_net::new(interface, config, RESOURCES.init(StackResources::new()), seed);
    spawner.spawn(network(runner).map_err(|_| "no room for the network task")?);

    let mut joined = false;
    for attempt in 1..=3 {
        let start = Instant::now();
        let r = with_timeout(Duration::from_secs(15), controller.connect_async()).await;
        let ms = start.elapsed().as_millis();
        joined = matches!(r, Ok(Ok(_)));
        match r {
            Ok(Ok(_)) => say!("      joined at attempt {attempt}, in {ms} ms, {:?} dBm", controller.rssi()),
            Ok(Err(e)) => say!("      attempt {attempt}: {e:?} after {ms} ms"),
            Err(_) => say!("      attempt {attempt}: nothing in {ms} ms"),
        }
        if joined {
            break;
        }
        Timer::after_secs(1).await;
    }
    check(joined, format_args!("on the network"));
    if !joined {
        return Err("no network");
    }
    let start = Instant::now();
    let up = with_timeout(Duration::from_secs(15), stack.wait_config_up()).await.is_ok();
    let address = stack.config_v4().map(|c| c.address);
    check(up, format_args!("address {address:?} after {} ms, {} bytes free", start.elapsed().as_millis(), free()));

    // Two at a time, so one can wait for the next request while the other finishes.
    let end = Instant::now() + Duration::from_secs(SERVE_S);
    let password: Option<String> = settings.get("setup", "tmd5");
    let update = async {
        let password = password.ok_or("not claimed: no password for updates")?;
        with_timeout(end - Instant::now(), update::receive(stack, &password)).await.unwrap_or(Err("none came"))
    };
    let (one, two, update) = join3(serve(stack, end), serve(stack, end), update).await;
    let (good, bad) = (one.0 + two.0, one.1 + two.1);
    match update {
        Ok(size) => check(true, format_args!("update received: {size} bytes, and they read back the same")),
        Err(why) => check(false, format_args!("update: {why}")),
    }
    check(good > 0 && bad == 0, format_args!("answered {good} requests, {bad} went wrong, {} bytes free", free()));
    check(controller.is_connected(), format_args!("still on the network, {:?} dBm", controller.rssi()));
    let _ = with_timeout(Duration::from_secs(2), controller.disconnect_async()).await;
    Ok(failed)
}

#[esp_hal::main]
async fn main(spawner: Spawner) -> ! {
    // First of all: the motor driver asleep, and its inputs low.
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let _nsleep = Output::new(p.GPIO8, Level::Low, OutputConfig::default());
    let _direction = Output::new(p.GPIO9, Level::Low, OutputConfig::default());
    let _enable = Output::new(p.GPIO10, Level::Low, OutputConfig::default());
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE);
    esp_alloc::heap_allocator!(size: 96 * 1024);
    report::begin(p.FLASH);
    say!("network check {}, motor driver asleep", option_env!("CHECK_ID").unwrap_or("dev"));
    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);
    spawner.spawn(alive().unwrap());

    match with_timeout(Duration::from_secs(90), checks(spawner, p.WIFI)).await {
        Ok(Ok(0)) => say!("PASSED"),
        Ok(Ok(n)) => say!("{n} FAILED"),
        Ok(Err(why)) => say!("FAILED: {why}"),
        Err(_) => say!("FAILED: not done after 90 s"),
    }
    report::restart()
}
