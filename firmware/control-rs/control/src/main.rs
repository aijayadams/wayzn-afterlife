//! The Board swap's firmware in Rust. For now a trial: it gives up its place at the start, runs for [`TRIAL_S`]
//! seconds and restarts into the C++ firmware, whose console prints what it found (`rust log`).
//!
//! Three threads, so nothing the network does holds up the door: the door's loop and the motor (priority 3), the
//! sensors (1), and everything else (0): the web API, the report. The radio's own threads run above them, and the
//! motor's failsafe timer is an interrupt.

#![no_std]
#![no_main]

extern crate alloc;

mod door;
mod keep;
mod motor;
#[path = "../../pwm-check/src/report.rs"]
mod report;
mod sensors;
#[path = "../../net-check/src/settings.rs"]
mod settings;
mod shared;
mod web;

use alloc::{string::String, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::{
    control::Install,
    settings::{Learned, Settings},
};
use embassy_executor::Spawner;
use embassy_net::{DhcpConfig, Runner, StackResources};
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
    sta::{ScanMethod, StationConfig},
};
use esp_rtos::{embassy::Executor, thread::ThreadSpawner};
use shared::count;
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const TRIAL_S: u64 = 50;

const STACK: usize = 10 * 1024;

/// Runs a task in a thread, and an executor, of its own.
macro_rules! thread {
    ($name:literal, $priority:literal, $task:expr) => {
        ThreadSpawner::new(STACK).with_name($name).with_priority($priority).spawn(move || {
            static EXECUTOR: StaticCell<Executor> = StaticCell::new();
            EXECUTOR.init(Executor::new()).run(|spawner| spawner.spawn($task.unwrap()))
        })
    };
}

/// Feeds the watchdog as long as the door's loop goes round.
#[embassy_executor::task]
async fn alive() {
    let mut seen = 0;
    loop {
        let passes = count::PASSES.load(Relaxed);
        if passes != seen {
            seen = passes;
            report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
        }
        Timer::after_secs(1).await;
    }
}

#[embassy_executor::task]
async fn network(mut runner: Runner<'static, Interface>) {
    runner.run().await
}

#[embassy_executor::task]
async fn logger() {
    loop {
        let line = shared::next_log().await;
        say!("{line}");
    }
}

/// What the C++ firmware stored about the door, and its settings.
fn stored(s: &mut settings::Settings) -> (Install, Settings, Option<[f32; 3]>) {
    let (i, d) = (Install::default(), Settings::default());
    let mut get = |key| s.get::<i32>("door", key);
    let nonzero = |v: Option<i32>| v.filter(|v| *v != 0);
    let install = Install {
        travel: nonzero(get("travel")),
        closed: nonzero(get("closed")),
        press_ma: get("press_ma").unwrap_or(i.press_ma).clamp(300, 800),
        limit_ma: get("limit_ma").unwrap_or(i.limit_ma).clamp(300, 900),
        margin_ma: [get("margin_a").unwrap_or(i.margin_ma[0]), get("margin_b").unwrap_or(i.margin_ma[1])],
        on: s.get("door", "door_on").unwrap_or(false),
        learned: s.get::<Vec<u8>>("door", "learned").and_then(|b| Learned::from_bytes(&b)),
    };
    // Arduino stores a float as its four bytes.
    let mut float = |key, usual| {
        let bytes = s.get::<Vec<u8>>("door", key).and_then(|b| b.try_into().ok());
        bytes.map(f32::from_le_bytes).filter(|v| v.is_finite()).unwrap_or(usual)
    };
    let (presence, occupied) = (float("on2", d.presence), float("occ", d.occupied));
    let settings = Settings {
        auto_open: s.get("door", "auto").unwrap_or(d.auto_open),
        auto_close: s.get("door", "aclose").unwrap_or(d.auto_close),
        obstruction: s.get("door", "obst").unwrap_or(d.obstruction),
        hold_s: s.get("door", "hold").unwrap_or(d.hold_s),
        open_counts: s.get("door", "opento").unwrap_or(d.open_counts),
        expected_travel: s.get("door", "etravel").unwrap_or(d.expected_travel),
        stall_allowance: s.get("door", "stallal").unwrap_or(d.stall_allowance),
        presence: presence.clamp(0.5, 10.0),
        occupied: occupied.clamp(0.4, d.occupied),
    };
    let arm = s.get::<Vec<u8>>("door", "arm_ref").filter(|b| b.len() == 12).map(|b| {
        let mut v = b.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
        core::array::from_fn(|_| v.next().unwrap_or(0.0))
    });
    (install, settings, arm.filter(|a| *a != [0.0; 3]))
}

async fn trial(
    spawner: Spawner,
    wifi: esp_hal::peripherals::WIFI<'static>,
    mut stored: settings::Settings,
) -> Result<u32, &'static str> {
    let mut failed = 0;
    let mut check = |ok: bool, what: core::fmt::Arguments| {
        say!("{}  {what}", if ok { "ok  " } else { "FAIL" });
        failed += !ok as u32;
    };
    let ssid: String = stored.get("setup", "ssid").ok_or("no network stored")?;
    let password: String = stored.get("setup", "psk").unwrap_or_default();
    let hash: web::KeyHash = stored.get::<Vec<u8>>("setup", "tsha").and_then(|b| b.try_into().ok());
    drop(stored);
    let auth = if password.is_empty() {
        AuthenticationMethodConfig::Open
    } else {
        AuthenticationMethodConfig::Wpa2Personal(password.as_str().try_into().map_err(|_| "password too long")?)
    };
    let station = StationConfig::default()
        .with_ssid(ssid.as_str().try_into().map_err(|_| "name too long")?)
        .with_authentication(auth)
        .with_scan_method(ScanMethod::AllChannels);
    let config = ControllerConfig::default().with_initial_config(Config::Station(station));
    let interface = Interface::station();
    let mut controller = WifiController::new(wifi, config).map_err(|_| "Wi-Fi doesn't start")?;
    controller.set_power_saving(PowerSaveMode::None).map_err(|_| "power saving can't be turned off")?;

    static RESOURCES: StaticCell<StackResources<12>> = StaticCell::new();
    let rng = Rng::new();
    let seed = (rng.random() as u64) << 32 | rng.random() as u64;
    let mut dhcp = DhcpConfig::default();
    // A first question that got lost is asked again after 1 s, not 10.
    dhcp.retry_config.discover_timeout = dhcp.retry_config.initial_request_timeout / 5;
    let config = embassy_net::Config::dhcpv4(dhcp);
    let (stack, runner) = embassy_net::new(interface, config, RESOURCES.init(StackResources::new()), seed);
    spawner.spawn(network(runner).map_err(|_| "no room for the network task")?);
    for asker in 0..shared::ASKERS {
        spawner.spawn(web::web(stack, asker, hash).map_err(|_| "no room for a web task")?);
    }
    let joined = with_timeout(Duration::from_secs(20), async {
        while controller.connect_async().await.is_err() {
            Timer::after_secs(1).await;
        }
        stack.wait_config_up().await;
    });
    check(joined.await.is_ok(), format_args!("on the network, {:?} dBm", controller.rssi()));
    let start = Instant::now();
    let (frames, accelerations) = (count::FRAMES.load(Relaxed), count::ACCELERATIONS.load(Relaxed));
    count::PASSES.store(0, Relaxed);
    count::LONGEST_PASS.store(0, Relaxed);
    Timer::at(Instant::from_secs(TRIAL_S)).await;

    let ms = start.elapsed().as_millis() as u32;
    let passes = count::PASSES.load(Relaxed);
    let longest = count::LONGEST_PASS.load(Relaxed);
    check(
        passes * 1000 / ms > 300 && longest < 10_000,
        format_args!("the door's loop: {} a second, longest {longest} us", passes * 1000 / ms),
    );
    let got = count::ACCELERATIONS.load(Relaxed) - accelerations;
    check(got.abs_diff(ms / 100) <= 5, format_args!("accelerometer: {got} readings in {ms} ms"));
    say!("      Grid-EYE: {} frames", count::FRAMES.load(Relaxed) - frames);
    let (good, broken) = (count::REQUESTS.load(Relaxed), count::BROKEN.load(Relaxed));
    check(
        broken == 0,
        format_args!("web: {good} requests answered, {broken} broken; {} bytes free", esp_alloc::HEAP.free()),
    );
    let _ = with_timeout(Duration::from_secs(2), controller.disconnect_async()).await;
    Ok(failed)
}

#[esp_hal::main]
async fn main(spawner: Spawner) -> ! {
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // First of all: the motor driver asleep.
    // SAFETY: the pin is only made a low output here; the motor's own code takes it over.
    let nsleep = Output::new(unsafe { p.GPIO8.clone_unchecked() }, Level::Low, OutputConfig::default());
    core::mem::forget(nsleep);
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE);
    esp_alloc::heap_allocator!(size: 96 * 1024);
    report::begin(p.FLASH);
    say!("control {}, the motor {}", web::VERSION, if cfg!(feature = "motor") { "can run" } else { "can't run" });
    let timers = TimerGroup::new(p.TIMG0);
    esp_rtos::start(timers.timer0);

    let Some(mut settings) = report::with_flash(settings::Settings::read) else {
        say!("FAILED: the settings can't be read");
        report::restart()
    };
    let (install, door_settings, arm) = stored(&mut settings);
    say!(
        "      on {}, travel {:?}, closed {:?}, learned {}, arm's place set {}",
        install.on,
        install.travel,
        install.closed,
        install.learned.is_some(),
        arm.is_some()
    );

    let parts = motor::Parts {
        supply: p.GPIO1,
        encoder_a: p.GPIO4,
        encoder_b: p.GPIO5,
        current: p.GPIO6,
        nfault: p.GPIO7,
        nsleep: p.GPIO8,
        direction: p.GPIO9,
        enable: p.GPIO10,
        adc: p.ADC1,
        ledc_timer: p.LEDC_TIMER0,
        ledc_channel: p.LEDC_CH0,
        counter: p.PCNT0_UNIT0,
        failsafe: TimerGroup::new(p.TIMG1).timer0.into(),
    };
    spawner.spawn(logger().unwrap());
    let button = p.GPIO26;
    thread!("door", 3, door::door(parts, button, install, door_settings));
    let (i2c, sda, scl) = (p.I2C0, p.GPIO27, p.GPIO24);
    thread!("sensors", 1, sensors::sensors(i2c, sda, scl, arm));
    spawner.spawn(alive().unwrap());

    match trial(spawner, p.WIFI, settings).await {
        Ok(0) => say!("PASSED"),
        Ok(n) => say!("{n} FAILED"),
        Err(why) => say!("FAILED: {why}"),
    }
    report::restart()
}
