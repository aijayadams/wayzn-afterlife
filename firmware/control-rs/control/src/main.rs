//! The Board swap's firmware in Rust.
//!
//! Built with `TRIAL_S` set, it is a trial: it gives up its place at the start, runs for so many seconds and restarts
//! into the firmware before it, whose console prints what it found (`rust log`). Built without, it stays: it confirms
//! itself once the door's loop runs and it has been on the network for [`CONFIRM_S`]; if that doesn't happen within
//! [`GIVE_UP_S`], it restarts, and the board is back at the firmware before it.
//!
//! Four threads, so nothing the network does holds up the door: the door's loop and the motor (priority 31, the
//! highest), listening to the Thread chip (30), the sensors (1), and everything else (0): the web API, the report. The
//! Wi-Fi's own threads run between the last two and the first two: joining a network keeps one of them busy for 0.7 s. The motor's failsafe timer is an interrupt.

#![no_std]
#![no_main]

extern crate alloc;

mod claim;
mod clock;
mod console;
mod door;
mod h2;
mod keep;
mod light;
mod mdns;
mod memory;
mod motor;
#[path = "../../pwm-check/src/report.rs"]
mod report;
mod sensors;
#[path = "../../net-check/src/settings.rs"]
#[allow(dead_code, reason = "only its copy in RAM is used here")]
mod settings;
mod setup;
mod shared;
mod storage;
mod syslog;
mod talks;
mod update;
mod web;

use alloc::{format, string::String, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::{
    control::Install,
    detector::VIEWS,
    settings::{ALL_CELLS, Learned, Settings},
    setup::ADDRESS,
};
use embassy_executor::Spawner;
use embassy_net::{ConfigV4, ConfigV6, DhcpConfig, Ipv4Cidr, Runner, Stack, StackResources, StaticConfigV4};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_hal::{
    clock::CpuClock, gpio::Level, gpio::Output, gpio::OutputConfig, ram, rng::Rng, rtc_cntl::Rtc,
    timer::timg::TimerGroup,
};
use esp_radio::wifi::{ControllerConfig, Interface, PowerSaveMode, WifiController};
use esp_rtos::{embassy::Executor, thread::ThreadSpawner};
use shared::{count, net};
use static_cell::StaticCell;

esp_bootloader_esp_idf::esp_app_desc!();

const TRIAL_S: Option<&str> = option_env!("TRIAL_S");
/// A trial ends this long after its time, even if everything below the door's thread is stuck.
const TRIAL_GRACE_S: u64 = 20;
const CONFIRM_S: u32 = 20;
const GIVE_UP_S: u32 = 300;
const STACK: usize = 10 * 1024;

/// The usual limits, 32 buffers of 1.7 KB each way, are more than there is memory: an update with a few web requests used
/// it all up.
fn buffers() -> ControllerConfig {
    ControllerConfig::default()
        .with_rx_queue_size(16)
        .with_dynamic_rx_buf_num(16)
        .with_tx_queue_size(16)
        .with_dynamic_tx_buf_num(16)
}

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
    report::started();
    let mut seen = 0;
    loop {
        let passes = count::PASSES.load(Relaxed);
        if passes != seen || shared::telling_first() {
            seen = passes;
            report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
        }
        Timer::after_secs(1).await;
    }
}

#[embassy_executor::task(pool_size = 2)]
async fn network_task(mut runner: Runner<'static, Interface>) {
    runner.run().await
}

#[embassy_executor::task]
async fn logger() {
    loop {
        let line = shared::next_log().await;
        if TRIAL_S.is_some() {
            say!("{line}");
        }
        syslog::send(&line);
        shared::to_console(line);
    }
}

/// What is stored about the door, its settings, and how the arm hangs in normal use.
fn stored() -> (Install, Settings, Option<[f32; 3]>) {
    let (i, d) = (Install::default(), Settings::default());
    let int = |key| storage::get::<i32>("door", key);
    let flag = |key, usual| storage::get::<bool>("door", key).unwrap_or(usual);
    let bytes = |key| storage::get::<Vec<u8>>("door", key);
    // Arduino stores a float as its four bytes.
    let float = |key, usual| {
        let value = bytes(key).and_then(|b| b.try_into().ok()).map(f32::from_le_bytes);
        value.filter(|v| v.is_finite()).unwrap_or(usual)
    };
    let install = Install {
        travel: int("travel").filter(|v| *v != 0),
        closed: int("closed").filter(|v| *v != 0),
        margin_ma: [int("margin_a").unwrap_or(i.margin_ma[0]), int("margin_b").unwrap_or(i.margin_ma[1])],
        on: flag("door_on", false),
        learned: bytes("learned").and_then(|b| Learned::from_bytes(&b)),
    };
    // Settings saved before there was a choice: the whole view, as it was.
    let view = if storage::get::<bool>("door", "auto").is_some() { 0 } else { d.view };
    let settings = Settings {
        auto_open: flag("auto", d.auto_open),
        auto_close: flag("aclose", d.auto_close),
        obstruction: flag("obst", d.obstruction),
        hold_s: storage::get("door", "hold").unwrap_or(d.hold_s),
        open_counts: int("opento").unwrap_or(d.open_counts),
        expected_travel: int("etravel").unwrap_or(d.expected_travel),
        stall_allowance: int("stallal").unwrap_or(d.stall_allowance),
        presence: float("on2", d.presence).clamp(0.5, 10.0),
        occupied: float("occ", d.occupied).clamp(0.4, d.occupied),
        muted: storage::get::<u32>("door", "muted").filter(|m| *m < ALL_CELLS).unwrap_or(0) as u16,
        move_after_power_cut: flag("cutmove", d.move_after_power_cut),
        need_arm_sensor: flag("needarm", d.need_arm_sensor),
        view: storage::get::<u32>("door", "cellview").filter(|v| *v < VIEWS.into()).map_or(view, |v| v as u8),
    };
    let arm = bytes("arm_ref").filter(|b| b.len() == 12).map(|b| {
        let mut v = b.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
        core::array::from_fn(|_| v.next().unwrap_or(0.0))
    });
    (install, settings, arm.filter(|a| *a != [0.0; 3]))
}

/// A trial on a bare board can pretend to be a door that is set up, with a doorway to look at.
pub const PRETEND: bool = TRIAL_S.is_some() && option_env!("PRETEND").is_some();

/// A trial can ask for its IPv4 address only once the IPv6 routers have been heard.
const LATE_IPV4: bool = TRIAL_S.is_some() && option_env!("LATE_IPV4").is_some();

fn pretend() -> (Install, Settings, Option<[f32; 3]>) {
    let install = Install {
        on: true,
        travel: Some(13_600),
        closed: Some(13_424),
        learned: Some(Learned([[[350; 32]; 2]; 2])),
        ..Install::default()
    };
    (install, Settings { auto_open: true, ..Settings::default() }, Some([0.0, 0.0, 1000.0]))
}

fn seconds() -> u32 {
    Instant::now().as_secs() as u32
}

/// Starts everything that needs the network.
fn start_network(spawner: Spawner, wifi: esp_hal::peripherals::WIFI<'static>) -> Result<Stack<'static>, &'static str> {
    // A trial can pretend to be a new door.
    let network: Option<String> = storage::get("setup", "ssid").filter(|_| option_env!("NEW_DOOR").is_none());
    let network = network.filter(|name| !name.is_empty());
    // Or that its password was mistyped.
    let password = option_env!("WRONG_PASSWORD").map(String::from).or_else(|| storage::get("setup", "psk"));
    let network = network.map(|name| (name, password.unwrap_or_default()));
    let (home, own) = (Interface::station(), Interface::access_point());
    let mac = home.mac_address();
    let mut controller = WifiController::new(wifi, buffers()).map_err(|_| "Wi-Fi doesn't start")?;
    controller.set_power_saving(PowerSaveMode::None).map_err(|_| "power saving can't be turned off")?;

    let rng = Rng::new();
    let seed = || (rng.random() as u64) << 32 | rng.random() as u64;
    let mut dhcp = DhcpConfig::default();
    // A first question that got lost is asked again after 1 s, not 10.
    dhcp.retry_config.discover_timeout = dhcp.retry_config.initial_request_timeout / 5;
    static HOME: StaticCell<StackResources<18>> = StaticCell::new();
    let mut config = embassy_net::Config::dhcpv4(dhcp);
    // From the router's prefix and the MAC, so it stays the same as long as the prefix does.
    config.ipv6 = ConfigV6::Slaac;
    if LATE_IPV4 {
        config.ipv4 = ConfigV4::None;
    }
    let (stack, runner) = embassy_net::new(home, config, HOME.init(StackResources::new()), seed());
    spawner.spawn(network_task(runner).map_err(|_| "no room for the network task")?);
    let mut radio = setup::Radio::new(controller, stack, network, mac);
    radio.configure();
    spawner.spawn(setup::radio(radio).map_err(|_| "no room for the Wi-Fi task")?);

    static OWN: StaticCell<StackResources<6>> = StaticCell::new();
    let config = embassy_net::Config::ipv4_static(StaticConfigV4 {
        address: Ipv4Cidr::new(ADDRESS.into(), 24),
        gateway: None,
        dns_servers: Default::default(),
    });
    let (own, runner) = embassy_net::new(own, config, OWN.init(StackResources::new()), seed());
    spawner.spawn(network_task(runner).map_err(|_| "no room for the setup network's task")?);
    spawner.spawn(setup::addresses(own).map_err(|_| "no room for DHCP")?);
    spawner.spawn(setup::names(own).map_err(|_| "no room for DNS")?);

    for asker in 0..shared::WEB_ASKERS {
        let on = if asker < shared::HOME_ASKERS { stack } else { own };
        spawner.spawn(web::web(on, asker).map_err(|_| "no room for a web task")?);
    }
    for n in 0..shared::CONSOLES {
        spawner.spawn(console::console(stack, n).map_err(|_| "no room for the console")?);
    }
    spawner.spawn(update::page_updates().map_err(|_| "no room for updates from a page")?);
    spawner.spawn(mdns::mdns(stack).map_err(|_| "no room for mDNS")?);
    spawner.spawn(clock::clock(stack).map_err(|_| "no room for the clock")?);
    spawner.spawn(syslog::syslog(stack).map_err(|_| "no room for the log")?);
    Ok(stack)
}

/// When the door's loop has to end the trial itself.
pub fn trial_ends() -> Option<Instant> {
    TRIAL_S.and_then(|s| s.parse::<u64>().ok()).map(|s| Instant::from_secs(s + TRIAL_GRACE_S))
}

fn up_for_s() -> u32 {
    if net::UP.load(Relaxed) { seconds() - net::SINCE_S.load(Relaxed) } else { 0 }
}

/// Looks at everything for a while: how many checks failed.
async fn trial(stack: Option<Stack<'static>>, until_s: u64) -> u32 {
    let mut failed = 0;
    let mut check = |ok: bool, what: core::fmt::Arguments| {
        say!("{}  {what}", if ok { "ok  " } else { "FAIL" });
        failed += !ok as u32;
    };
    if let (true, Some(stack)) = (LATE_IPV4, stack) {
        while stack.config_v6().is_none() && seconds() < 15 {
            Timer::after_millis(100).await;
        }
        Timer::after_secs(5).await;
        say!("      IPv6 {}, now IPv4", stack.config_v6().is_some());
        stack.set_config_v4(ConfigV4::Dhcp(DhcpConfig::default()));
    }
    let _ = with_timeout(Duration::from_secs(25), async {
        while !net::UP.load(Relaxed) {
            Timer::after_millis(100).await;
        }
    })
    .await;
    check(net::UP.load(Relaxed), format_args!("on the network"));
    let v6 = with_timeout(Duration::from_secs(15), async {
        while stack.and_then(|s| s.config_v6()).is_none() || clock::now().is_none() {
            Timer::after_millis(100).await;
        }
    });
    let _ = v6.await;
    check(stack.and_then(|s| s.config_v6()).is_some(), format_args!("an IPv6 address"));
    check(clock::now().is_some(), format_args!("the time"));
    let start = Instant::now();
    let (frames, accelerations) = (count::FRAMES.load(Relaxed), count::ACCELERATIONS.load(Relaxed));
    count::PASSES.store(0, Relaxed);
    count::LONGEST_PASS.store(0, Relaxed);
    count::LONGEST_WITHOUT_FLASH.store(0, Relaxed);
    Timer::at(Instant::from_secs(until_s)).await;

    let ms = start.elapsed().as_millis() as u32;
    let (passes, longest) = (count::PASSES.load(Relaxed) * 1000 / ms, count::LONGEST_PASS.load(Relaxed));
    let plain = count::LONGEST_WITHOUT_FLASH.load(Relaxed);
    check(
        passes > 300 && plain < 10_000,
        format_args!("the door's loop: {passes} a second, longest {plain} us, {longest} us while flash is used"),
    );
    for (at, ms) in count::SLOW.iter().map(|s| (s.0.load(Relaxed), s.1.load(Relaxed))).filter(|s| s.0 > 0) {
        say!("      a pass of {ms} ms, until {at} ms");
    }
    let got = count::ACCELERATIONS.load(Relaxed) - accelerations;
    check(got.abs_diff(ms / 100) <= 8, format_args!("accelerometer: {got} readings in {ms} ms"));
    say!("      Grid-EYE: {} frames", count::FRAMES.load(Relaxed) - frames);
    let (good, broken) = (count::REQUESTS.load(Relaxed), count::BROKEN.load(Relaxed));
    let free = memory::free();
    check(broken == 0, format_args!("web: {good} requests answered, {broken} broken; {free} bytes free"));
    failed
}

/// Confirms this program once it works, then lets updates in. Without that, back to the one before it.
async fn settle(spawner: Spawner, stack: Stack<'static>) {
    while !update::confirmed() {
        Timer::after_secs(1).await;
        let still = shared::shared(|s| s.panel.is_some_and(|p| p.moving.is_none()));
        if up_for_s() >= CONFIRM_S && count::PASSES.load(Relaxed) > 1000 && still {
            let ok = update::confirm();
            shared::log(format!("this firmware works: {}", if ok { "confirmed" } else { "but can't be confirmed" }));
        } else if seconds() > GIVE_UP_S && still {
            report::restart();
        }
    }
    if let Ok(task) = update::updates(stack) {
        spawner.spawn(task);
    }
}

fn fail(why: &str) -> ! {
    say!("FAILED: {why}");
    report::restart()
}

#[esp_hal::main]
async fn main(spawner: Spawner) -> ! {
    // First of all: the motor driver asleep. Its pin goes to the motor's own code later, and stays low until then.
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    // SAFETY: nothing else has the pin yet, and this one is only used here.
    let _nsleep = Output::new(unsafe { p.GPIO8.clone_unchecked() }, Level::Low, OutputConfig::default());
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    esp_alloc::heap_allocator!(#[ram(reclaimed)] size: esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE);
    // What is left of the memory is this thread's stack: `status` on the console says how much of it was never used.
    esp_alloc::heap_allocator!(size: 144 * 1024);
    memory::paint_stack();
    let psram = memory::start_psram(p.PSRAM);
    match TRIAL_S {
        Some(_) => report::begin(p.FLASH),
        None => report::open(p.FLASH),
    }
    say!("control {}, the motor {}", web::VERSION, if cfg!(feature = "motor") { "can run" } else { "can't run" });
    say!("      PSRAM: {psram} bytes");
    esp_rtos::start(TimerGroup::new(p.TIMG0).timer0);

    if TRIAL_S.is_some() && !storage::rehearse() {
        fail("changing the store in RAM");
    }
    if !storage::open() {
        fail("the settings can't be read");
    }
    report::note_crashes(keep::note_crash);
    syslog::start();
    let starts = storage::count_start();
    if let Some(what) = keep::last_crash() {
        shared::log(format!("CRASHED {what}"));
        shared::shared(|s| s.crash = what);
        shared::CRASHED_NEW.store(!update::confirmed(), Relaxed);
    }
    claim::load();
    let (install, door_settings, arm) = if PRETEND { pretend() } else { stored() };
    let (travel, closed, learned) = (install.travel, install.closed, install.learned.is_some());
    say!("      on {}, travel {travel:?}, closed {closed:?}, learned {learned}, arm {}", install.on, arm.is_some());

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
    thread!("door", 31, door::door(parts, button, install, door_settings));
    let (i2c, sda, scl) = (p.I2C0, p.GPIO27, p.GPIO24);
    thread!("sensors", 1, sensors::sensors(i2c, sda, scl, arm, starts));
    spawner.spawn(alive().unwrap());
    spawner.spawn(light::light(p.RMT, p.RMT_CH0, p.GPIO25).unwrap());

    let network = start_network(spawner, p.WIFI);
    if let Some((from, to)) = h2::line(p.UART1, p.GPIO13, p.GPIO14) {
        thread!("Thread radio", 30, h2::listen(from));
        spawner.spawn(h2::h2(to, p.GPIO3, p.GPIO2, network.ok()).unwrap());
    }
    if let Err(why) = network {
        say!("FAILED: {why}");
    }
    if let Some(until) = TRIAL_S.and_then(|s| s.parse().ok()) {
        match trial(network.ok(), until).await {
            0 => say!("PASSED"),
            n => say!("{n} FAILED"),
        }
        report::restart()
    }
    if let Ok(stack) = network {
        settle(spawner, stack).await;
    }
    loop {
        Timer::after_secs(3600).await;
    }
}
