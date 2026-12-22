//! Checks the PWM for the motor on a Board swap board, reading the pin back with the chip itself.
//!
//! The motor driver stays asleep the whole time (nSLEEP low), so its outputs are off whatever the PWM pin does.
//! The results go to the serial port (J1), again every 5 s.

#![no_std]
#![no_main]

use esp_backtrace as _;
use esp_hal::{
    delay::Delay,
    gpio::{Flex, Input, Level, Output, OutputConfig},
    ledc::{
        channel::Channel,
        timer::{self, Timer},
    },
    main,
    pcnt::{channel::EdgeMode, unit::Unit},
    time::{Duration, Rate},
};
use log::{error, info};

esp_bootloader_esp_idf::esp_app_desc!();

/// As the C++ firmware drives the motor.
const FREQUENCY: Rate = Rate::from_khz(20);
const BITS: u8 = 10;

struct Bench<'d> {
    pin: Input<'d>,
    edges: Unit<'d>,
    delay: Delay,
    failed: u32,
}

impl Bench<'_> {
    fn check(&mut self, ok: bool, what: core::fmt::Arguments) {
        if ok {
            info!("ok    {what}");
        } else {
            error!("FAIL  {what}");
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
        let (edges, high) = (self.count(), self.high_permille());
        let want_high = duty * 1000 / max;
        let want_edges = if duty == 0 || duty == max { 0..=0 } else { 1990..=2010 };
        let ok = want_edges.contains(&edges) && high.abs_diff(want_high) <= 10;
        self.check(ok, format_args!("{what}: duty {duty}/{max}: {edges} edges in 100 ms, high {high}/1000"));
    }
}

#[main]
fn main() -> ! {
    // First of all: the motor driver asleep.
    let p = esp_hal::init(esp_hal::Config::default());
    let _nsleep = Output::new(p.GPIO8, Level::Low, OutputConfig::default());
    let _direction = Output::new(p.GPIO9, Level::Low, OutputConfig::default());
    esp_log::init_uart!(p);
    info!("PWM check, motor driver asleep");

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

    motor.start_duty_fade(0, max, Duration::from_millis(200)).unwrap();
    b.delay.delay_millis(100);
    let half = b.high_permille();
    b.delay.delay_millis(200);
    b.check(!motor.is_duty_fade_running(), format_args!("a 200 ms fade has ended"));
    info!("      about halfway through it: high {half}/1000");
    b.expect("after the fade", max, max);
    motor.set_duty(0).unwrap();
    b.expect("off", 0, max);

    loop {
        match b.failed {
            0 => info!("PWM CHECK PASSED"),
            n => error!("PWM CHECK: {n} FAILED"),
        }
        b.delay.delay_millis(5000);
    }
}
