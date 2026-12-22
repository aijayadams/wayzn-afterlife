//! Checks the PWM for the motor on a Board swap board, reading the pin back with the chip itself.
//!
//! 1. The PWM alone. The motor driver stays asleep (nSLEEP low), so its outputs are off whatever the PWM pin does.
//! 2. Only if all of that passed, and only with the `load` feature: the motor driver awake, into a resistor (1 kOhm) in
//!    place of the motor. It stops above [`MOST_MA`].
//!
//! Load it over the air; at the end the board restarts into the firmware it had (see `report`), whose console prints
//! the results: `rust log`.

#![no_std]
#![no_main]

mod report;

use esp_hal::{
    analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation},
    delay::Delay,
    gpio::{Flex, Input, InputConfig, Level, Output, OutputConfig},
    ledc::{
        channel::Channel,
        timer::{self, Timer},
    },
    main,
    pcnt::{channel::EdgeMode, unit::Unit},
    peripherals::{ADC1, GPIO1, GPIO6},
    rtc_cntl::Rtc,
    time::{Duration, Rate},
};

esp_bootloader_esp_idf::esp_app_desc!();

/// As the C++ firmware drives the motor.
const FREQUENCY: Rate = Rate::from_khz(20);
const BITS: u8 = 10;
/// Far more than a 1 kOhm resistor takes (12 mA at 12 V), far less than a motor.
const MOST_MA: i32 = 60;

/// The motor driver asleep, whoever has the pin.
fn driver_asleep() {
    // SAFETY: only turns the pin low; nothing uses it after a call from the panic handler.
    let _ = Output::new(unsafe { esp_hal::peripherals::GPIO8::steal() }, Level::Low, OutputConfig::default());
}

struct Bench<'d> {
    pin: Input<'d>,
    edges: Unit<'d>,
    delay: Delay,
    failed: u32,
}

impl Bench<'_> {
    fn check(&mut self, ok: bool, what: core::fmt::Arguments) {
        if ok {
            say!("ok    {what}");
        } else {
            say!("FAIL  {what}");
            self.failed += 1;
        }
    }

    /// Rising edges in 100 ms.
    fn count(&self) -> i16 {
        self.edges.clear();
        self.edges.resume();
        self.delay.delay_millis(100);
        self.edges.pause();
        self.edges.value()
    }

    /// How much of the time the pin is high, in 1/1000.
    fn high_permille(&self) -> u32 {
        const SAMPLES: u32 = 100_000;
        let mut high = 0;
        for i in 0..SAMPLES {
            high += self.pin.is_high() as u32;
            // An uneven step, so the samples don't fall in time with the PWM.
            for _ in 0..(i % 7) {
                core::hint::spin_loop();
            }
        }
        high * 1000 / SAMPLES
    }

    fn expect(&mut self, what: &str, duty: u32, max: u32) {
        // A new duty starts with the next period (50 us): the one before may still end with an edge.
        self.delay.delay_micros(100);
        let (edges, high) = (self.count(), self.high_permille());
        let want_high = duty * 1000 / max;
        let want_edges = if duty == 0 || duty == max { 0..=0 } else { 1990..=2010 };
        let ok = want_edges.contains(&edges) && high.abs_diff(want_high) <= 10;
        self.check(ok, format_args!("{what}: duty {duty}/{max}: {edges} edges in 100 ms, high {high}/1000"));
    }
}

type Calibrated<'d> = AdcCalCurve<ADC1<'d>>;

struct Meter<'d> {
    adc: Adc<'d, ADC1<'d>, esp_hal::Blocking>,
    supply: AdcPin<GPIO1<'d>, ADC1<'d>, Calibrated<'d>>,
    current: AdcPin<GPIO6<'d>, ADC1<'d>, Calibrated<'d>>,
}

impl Meter<'_> {
    /// The 12 V supply, through a divider by 11.
    fn supply_mv(&mut self) -> u32 {
        (0..64).map(|_| nb::block!(self.adc.read_oneshot(&mut self.supply)).unwrap() as u32 * 11).sum::<u32>() / 64
    }

    /// The motor driver's current output, 3 mV per mA.
    fn current_mv(&mut self) -> i32 {
        nb::block!(self.adc.read_oneshot(&mut self.current)).unwrap() as i32
    }
}

/// Drives the resistor both ways at a few duties.
fn load(
    b: &mut Bench,
    motor: &Channel,
    meter: &mut Meter,
    nsleep: &mut Output,
    direction: &mut Output,
    nfault: &Input,
) {
    let supply = meter.supply_mv();
    let zero_uv = (0..1024).map(|_| meter.current_mv()).sum::<i32>() * 1000 / 1024;
    b.check(supply > 9000, format_args!("supply {supply} mV, current reading at rest {zero_uv} uV"));
    if supply <= 9000 {
        return;
    }
    for level in [Level::Low, Level::High] {
        direction.set_level(level);
        motor.set_duty(0).unwrap();
        nsleep.set_high();
        b.delay.delay_millis(2);
        for duty in [0, 256, 512, 768, 1024] {
            motor.set_duty(duty).unwrap();
            b.delay.delay_millis(5);
            let (mut sum, mut most, mut over) = (0, 0, 0);
            const SAMPLES: i32 = 4000;
            for i in 0..SAMPLES {
                let mv = meter.current_mv();
                sum += mv;
                most = most.max(mv);
                over = if mv > MOST_MA * 3 { over + 1 } else { 0 };
                if over >= 4 || nfault.is_low() {
                    nsleep.set_low();
                    motor.set_duty(0).unwrap();
                    let why = if over >= 4 { "too much current" } else { "driver fault" };
                    b.check(false, format_args!("{level:?} duty {duty}: stopped, {why}, {mv} mV after {i} readings"));
                    return;
                }
            }
            let ua = (sum * 10 / (SAMPLES / 100) - zero_uv) / 3;
            let want = supply as i32 * duty as i32 / 1024;
            let ok = (ua - want).abs() < 2500;
            b.check(ok, format_args!("{level:?} duty {duty}/1024: {ua} uA, expected {want} uA, highest {most} mV"));
        }
        motor.set_duty(0).unwrap();
        nsleep.set_low();
        b.delay.delay_millis(20);
    }
}

#[main]
fn main() -> ! {
    // First of all: the motor driver asleep.
    let p = esp_hal::init(esp_hal::Config::default());
    let mut nsleep = Output::new(p.GPIO8, Level::Low, OutputConfig::default());
    let mut direction = Output::new(p.GPIO9, Level::Low, OutputConfig::default());
    // Whatever hangs, the board restarts. Every line of the report feeds the watchdog.
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    report::begin(p.FLASH);
    say!("PWM check {}, motor driver asleep", option_env!("CHECK_ID").unwrap_or("dev"));

    // 100 ms by the main crystal, as esp-hal's RTC time sees it: tells how far off its slow clock measure is.
    let before = rtc.time_since_power_up();
    Delay::new().delay_millis(100);
    let after = rtc.time_since_power_up();
    let period = esp_hal::peripherals::LP_AON::regs().store1().read().bits();
    say!("100 ms is {} us in RTC time, period {period}/2^19 us", (after - before).as_micros());
    if cfg!(feature = "hang") {
        say!("hanging, to check that the watchdog brings the board back");
        loop {
            core::hint::spin_loop();
        }
    }
    let mut pin = Flex::new(p.GPIO10);
    pin.set_low();
    pin.set_output_enable(true);
    // SAFETY: neither half changes the pin's configuration after this.
    let (pin, out) = unsafe { pin.split_into_drivers() };
    let edges = Unit::new(p.PCNT0_UNIT1);
    edges.channel0.set_edge_signal(pin.peripheral_input());
    edges.channel0.set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
    let mut b = Bench { pin, edges, delay: Delay::new(), failed: 0 };

    let config = timer::Config::default().with_frequency(FREQUENCY).with_duty_resolution(BITS);
    let timer = Timer::new(p.LEDC_TIMER0, config).unwrap();
    let motor = Channel::new(p.LEDC_CH0, &timer, out).unwrap();
    let max = motor.max_duty();
    b.check(max == 1 << BITS, format_args!("largest duty {max}"));
    b.expect("just set up", 0, max);

    for duty in [1, 10, 100, 256, 512, 768, 1000, 1023, 1024, 0] {
        motor.set_duty(duty).unwrap();
        b.expect("steady", duty, max);
    }

    say!("      last change ended: {}", !motor.is_duty_fade_running());
    // The motor control changes the duty about every millisecond.
    for i in 0..2000u32 {
        motor.set_duty(i * 7919 % 1025).unwrap();
        b.delay.delay_micros(100);
    }
    motor.set_duty(300).unwrap();
    b.expect("after 2000 quick changes", 300, max);

    // Stopping must take effect at once: within two periods (100 us), and stay.
    let mut late = 0;
    for _ in 0..200 {
        motor.set_duty(900).unwrap();
        b.delay.delay_micros(330);
        motor.set_duty(0).unwrap();
        b.delay.delay_micros(100);
        late += (0..200).any(|_| b.pin.is_high()) as u32;
    }
    b.check(late == 0, format_args!("off within 100 us: late {late} of 200 times"));

    say!("      last change ended: {}, starting a fade", !motor.is_duty_fade_running());
    motor.start_duty_fade(0, max, Duration::from_millis(200)).unwrap();
    b.delay.delay_millis(100);
    let half = b.high_permille();
    b.delay.delay_millis(200);
    b.check(!motor.is_duty_fade_running(), format_args!("a 200 ms fade has ended"));
    say!("      about halfway through it: high {half}/1000");
    b.expect("after the fade", max, max);
    motor.set_duty(0).unwrap();
    b.expect("off", 0, max);

    if b.failed == 0 && cfg!(feature = "load") {
        let mut config = AdcConfig::new();
        let supply = config.enable_pin_with_cal(p.GPIO1, Attenuation::_11dB).unwrap();
        let current = config.enable_pin_with_cal(p.GPIO6, Attenuation::_11dB).unwrap();
        let mut meter = Meter { adc: Adc::new(p.ADC1, config).unwrap(), supply, current };
        let nfault = Input::new(p.GPIO7, InputConfig::default());
        load(&mut b, &motor, &mut meter, &mut nsleep, &mut direction, &nfault);
    }
    nsleep.set_low();

    match b.failed {
        0 => say!("PASSED"),
        n => say!("{n} FAILED"),
    }
    report::restart()
}
