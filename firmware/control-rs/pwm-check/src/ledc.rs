//! Checks esp-hal's LEDC driver on the ESP32-C5: every channel and timer, reading the pins back with the chip itself.
//!
//! The motor driver stays asleep, so its outputs are off whatever these pins do. Not for a board with an encoder: two of
//! the pins are its inputs. Loaded and read like `pwm-check`.

#![no_std]
#![no_main]

mod report;

use core::ops::RangeInclusive;

use esp_hal::{
    clock::CpuClock,
    delay::Delay,
    gpio::{Flex, Input, Level, Output, OutputConfig, interconnect::PeripheralOutput},
    ledc::{
        channel::Channel,
        timer::{Config, Timer},
    },
    main,
    pcnt::{channel::EdgeMode, unit::Unit},
    peripherals::{
        GPIO4, GPIO5, GPIO9, GPIO10, LEDC, LEDC_CH0, LEDC_CH1, LEDC_CH2, LEDC_CH3, LEDC_CH4, LEDC_CH5, LEDC_TIMER0,
        LEDC_TIMER1, LEDC_TIMER2, LEDC_TIMER3, PCR,
    },
    rtc_cntl::Rtc,
    time::{Duration, Instant, Rate},
};

esp_bootloader_esp_idf::esp_app_desc!();

const PINS: usize = 4;

fn config(hz: u32, bits: u8) -> Config {
    Config::default().with_frequency(Rate::from_hz(hz)).with_duty_resolution(bits)
}

/// SAFETY of the `steal`s here: each check drops its timers, channels and pins before the next one takes them.
fn timer(n: usize, config: Config) -> Timer<'static> {
    unsafe {
        match n {
            0 => Timer::new(LEDC_TIMER0::steal(), config),
            1 => Timer::new(LEDC_TIMER1::steal(), config),
            2 => Timer::new(LEDC_TIMER2::steal(), config),
            _ => Timer::new(LEDC_TIMER3::steal(), config),
        }
    }
    .unwrap()
}

fn channel(n: usize, timer: &Timer, pin: impl PeripheralOutput<'static>) -> Channel<'static> {
    unsafe {
        match n {
            0 => Channel::new(LEDC_CH0::steal(), timer, pin),
            1 => Channel::new(LEDC_CH1::steal(), timer, pin),
            2 => Channel::new(LEDC_CH2::steal(), timer, pin),
            3 => Channel::new(LEDC_CH3::steal(), timer, pin),
            4 => Channel::new(LEDC_CH4::steal(), timer, pin),
            _ => Channel::new(LEDC_CH5::steal(), timer, pin),
        }
    }
    .unwrap()
}

fn pin(n: usize) -> (Input<'static>, impl PeripheralOutput<'static>) {
    let mut pin = unsafe {
        match n {
            0 => Flex::new(GPIO10::steal()),
            1 => Flex::new(GPIO9::steal()),
            2 => Flex::new(GPIO4::steal()),
            _ => Flex::new(GPIO5::steal()),
        }
    };
    pin.set_low();
    pin.set_output_enable(true);
    // SAFETY: neither half changes the pin's configuration after this.
    unsafe { pin.split_into_drivers() }
}

/// The first entry of each channel's gamma RAM.
fn gamma() -> [u32; 6] {
    // SAFETY: reads the peripheral's own memory.
    core::array::from_fn(|ch| unsafe { LEDC::regs().as_ptr().cast::<u32>().add(0x100 + ch * 16).read_volatile() })
}

fn rising_edges(input: &Input, ms: u64) -> u32 {
    let (mut edges, mut was) = (0, input.is_high());
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        let now = input.is_high();
        edges += (now && !was) as u32;
        was = now;
    }
    edges
}

/// How much of the time the pin is high, in 1/1000.
fn high_permille(input: &Input, ms: u64) -> u32 {
    let (mut high, mut all) = (0u32, 0u32);
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        for i in 0..64 {
            high += input.is_high() as u32;
            // An uneven step, so the samples don't fall in time with the PWM.
            for _ in 0..((all + i) % 7) {
                core::hint::spin_loop();
            }
        }
        all += 64;
    }
    (high as u64 * 1000 / all as u64) as u32
}

fn ended(channel: &Channel, start: Instant, most_ms: u64) -> Option<u32> {
    while channel.is_duty_fade_running() {
        if start.elapsed() > Duration::from_millis(most_ms) {
            return None;
        }
    }
    Some(start.elapsed().as_micros() as u32)
}

fn within(value: u32, want: u32, off: u32) -> bool {
    value.abs_diff(want) <= off
}

struct Check {
    failed: u32,
    delay: Delay,
}

impl Check {
    fn check(&mut self, ok: bool, what: core::fmt::Arguments) {
        say!("{}  {what}", if ok { "ok  " } else { "FAIL" });
        self.failed += !ok as u32;
    }

    /// The cases of esp-hal's hil-test/src/bin/misc_drivers.rs, `mod ledc`, that apply to this chip.
    fn upstream(&mut self, ch: usize, tm: usize) {
        let mut ok = [true; 4];
        {
            let (input, out) = pin(0);
            let timer = timer(tm, Config::default());
            let channel = channel(ch, &timer, out);
            channel.set_duty_percent(50).unwrap();
            ok[0] = (19..=21).contains(&rising_edges(&input, 20));
        }
        {
            let (input, out) = pin(0);
            let timer = timer(tm, config(20_000, 4));
            let channel = channel(ch, &timer, out);
            let max = channel.max_duty();
            for (start, duration) in [(0, Duration::from_millis(100)), (max, Duration::from_micros(10))] {
                channel.set_duty(max).unwrap();
                self.delay.delay_micros(200);
                ok[1] &= input.is_high();
                channel.start_duty_fade(start, 0, duration).unwrap();
                self.delay.delay_micros(200);
                ok[1] &= input.is_low() && !channel.is_duty_fade_running();
            }
        }
        {
            let (input, out) = pin(0);
            let timer = timer(tm, config(2_000, 13));
            let channel = channel(ch, &timer, out);
            let max = channel.max_duty();
            for (start, end) in [(0, max), (max, 0)] {
                channel.start_duty_fade(start, end, Duration::from_millis(50)).unwrap();
                ok[2] &= ended(&channel, Instant::now(), 100).is_some();
                ok[2] &= rising_edges(&input, 5) == 0 && input.is_high() == (end == max);
            }
            channel.start_duty_fade(0, max, Duration::from_millis(50)).unwrap();
            self.delay.delay_millis(10);
            channel.set_duty(0).unwrap();
            channel.start_duty_fade(0, max, Duration::from_millis(50)).unwrap();
            ok[3] &= ended(&channel, Instant::now(), 100).is_some();
            ok[3] &= rising_edges(&input, 5) == 0 && input.is_high();
        }
        self.check(ok == [true; 4], format_args!("HIL cases, channel {ch} timer {tm}: {ok:?}"));
    }

    /// A channel on each timer: 25 %, a fade up, a fade down. Its fade goes into its own gamma RAM and no other.
    fn every_timer(&mut self, ch: usize, edges: &Unit) {
        let mut bad = 0;
        let (mut most_edges, mut most_high) = (0, 0);
        for tm in 0..4 {
            let (input, out) = pin(0);
            edges.channel0.set_edge_signal(input.peripheral_input());
            let timer = timer(tm, config(20_000, 10));
            let channel = channel(ch, &timer, out);
            channel.set_duty(256).unwrap();
            self.delay.delay_micros(100);
            edges.clear();
            edges.resume();
            self.delay.delay_millis(50);
            edges.pause();
            let off = (edges.value() as u32).abs_diff(1000);
            let high = high_permille(&input, 20).abs_diff(250);
            (most_edges, most_high) = (most_edges.max(off), most_high.max(high));
            bad += (off > 1 || high > 10) as u32;
            let before = gamma();
            for (from, to) in [(100, 1024), (1024, 0)] {
                channel.start_duty_fade(from, to, Duration::from_millis(10)).unwrap();
                bad += ended(&channel, Instant::now(), 50).is_none() as u32;
                self.delay.delay_micros(100);
                bad += (rising_edges(&input, 2) != 0 || input.is_high() != (to == 1024)) as u32;
            }
            let after = gamma();
            bad += (0..6).any(|i| (before[i] != after[i]) != (i == ch)) as u32;
        }
        self.check(
            bad == 0,
            format_args!("channel {ch}, 4 timers: {bad} wrong; off by at most {most_edges} of 1000 edges, {most_high}/1000 of duty"),
        );
    }

    fn frequency(&mut self, hz: u32, bits: u8, edges: &Unit) {
        let (input, out) = pin(0);
        edges.channel0.set_edge_signal(input.peripheral_input());
        let timer = timer(0, config(hz, bits));
        let channel = channel(0, &timer, out);
        let max = channel.max_duty();
        channel.set_duty(max / 2).unwrap();
        self.delay.delay_micros(2_000_000 / hz + 10);
        // In mHz: from the time between edges when they are far apart, else from their number.
        let measured = if hz < 10_000 {
            let edge = || {
                while input.is_high() {}
                while input.is_low() {}
                Instant::now()
            };
            let start = edge();
            let n = (hz / 10).max(4);
            let end = (0..n).map(|_| edge()).last().unwrap();
            n as u64 * 1_000_000_000 / (end - start).as_micros()
        } else {
            let us = (20_000_000_000 / hz as u64).min(100_000);
            edges.clear();
            let start = Instant::now();
            edges.resume();
            while start.elapsed().as_micros() < us {}
            edges.pause();
            let us = start.elapsed().as_micros();
            edges.value() as u64 * 1_000_000_000 / us
        };
        let off_ppm = measured.abs_diff(hz as u64 * 1000) * 1_000_000 / (hz as u64 * 1000);
        let high = high_permille(&input, (4000 / hz as u64).max(20));
        let ok = off_ppm < 5_000 && within(high, 500, 15);
        self.check(ok, format_args!("{hz} Hz, {bits} bits: {measured} mHz, high {high}/1000"));
    }

    /// Every duty at a low resolution, where one count is a large part of the period.
    fn low_resolution(&mut self, hz: u32, bits: u8, edges: &Unit) {
        let (input, out) = pin(0);
        edges.channel0.set_edge_signal(input.peripheral_input());
        let timer = timer(0, config(hz, bits));
        let channel = channel(0, &timer, out);
        let max = channel.max_duty();
        let mut seen = [(0, 0); 9];
        let mut ok = true;
        for duty in 0..=max {
            channel.set_duty(duty).unwrap();
            self.delay.delay_micros(2_000_000 / hz + 10);
            edges.clear();
            let start = Instant::now();
            edges.resume();
            while start.elapsed().as_micros() < 2000 {}
            edges.pause();
            let khz = edges.value() as u64 * 1000 / start.elapsed().as_micros();
            let high = high_permille(&input, 4);
            seen[duty as usize] = (high, khz);
            let want = if duty == 0 || duty == max { 0 } else { hz / 1000 };
            ok &= within(high, duty * 1000 / max, 20) && within(khz as u32, want, hz / 50_000 + 1);
        }
        self.check(ok, format_args!("{hz} Hz, {bits} bits, every duty (high/1000, kHz): {:?}", &seen[..=max as usize]));
    }

    /// The duty set at 1 MHz, then only the timer made faster: is it the change of duty that fails up there?
    fn faster_later(&mut self, hz: u32, bits: u8, edges: &Unit) {
        let (input, out) = pin(0);
        edges.channel0.set_edge_signal(input.peripheral_input());
        let mut timer = timer(0, config(1_000_000, bits));
        let channel = channel(0, &timer, out);
        let mut measure = || {
            edges.clear();
            let start = Instant::now();
            edges.resume();
            while start.elapsed().as_micros() < 2000 {}
            edges.pause();
            let khz = edges.value() as u64 * 1000 / start.elapsed().as_micros();
            (high_permille(&input, 4), khz)
        };
        let half = channel.max_duty() / 2;
        channel.set_duty(half).unwrap();
        Delay::new().delay_micros(20);
        let slow = measure();
        timer.apply_config(&config(hz, bits)).unwrap();
        Delay::new().delay_micros(20);
        let fast = measure();
        channel.set_duty(0).unwrap();
        Delay::new().delay_micros(20);
        let (zero, busy) = (measure(), channel.is_duty_fade_running());
        timer.apply_config(&config(1_000_000, bits)).unwrap();
        Delay::new().delay_micros(20);
        let back = measure();
        say!(
            "      {hz} Hz, {bits} bits: half at 1 MHz {slow:?}, faster {fast:?}, then duty 0 {zero:?} busy {busy}, back at 1 MHz {back:?}"
        );
    }

    /// Times and shape of fades: percent of the way against percent high.
    fn fade(&mut self, up: bool, ms: u64) {
        let (input, out) = pin(0);
        let timer = timer(0, config(20_000, 10));
        let channel = channel(0, &timer, out);
        let (from, to) = if up { (0, 1024) } else { (1024, 0) };
        // As the driver rounds it: whole periods per step.
        let change: u64 = if up { 1024 } else { 1023 };
        let steps = change.min(ms * 20).min(1023);
        let want = (steps * (ms * 20 / steps) * 50) as u32;
        let start = Instant::now();
        channel.start_duty_fade(from, to, Duration::from_millis(ms)).unwrap();
        let shape = [25, 50, 75].map(|percent| {
            while (start.elapsed().as_micros() as u32) < want * percent / 100 - 2000 {}
            let high = high_permille(&input, 4) / 10;
            if up { high } else { 100 - high }
        });
        let took = ended(&channel, start, ms * 2).unwrap_or(0);
        let ok = within(took, want, 200) && shape.iter().zip([25, 50, 75]).all(|(a, b)| within(*a, b, 2));
        let way = if up { "up" } else { "down" };
        self.check(ok, format_args!("fade {way}, {ms} ms: {took} us, computed {want} us; at 25/50/75 %: {shape:?} %"));
    }

    /// Four channels at once, each with its own timer and frequency: two fades, one steady, one changed all the time.
    fn together(&mut self, ch: [usize; PINS]) {
        let settings = [(20_000, 10), (5_000, 13), (1_000, 10), (40_000, 8)];
        let pins: [_; PINS] = core::array::from_fn(pin);
        let timers: [_; PINS] = core::array::from_fn(|i| timer(i, config(settings[i].0, settings[i].1)));
        let mut pins = pins.map(|(input, out)| (input, Some(out)));
        let channels: [_; PINS] = core::array::from_fn(|i| channel(ch[i], &timers[i], pins[i].1.take().unwrap()));
        channels[2].set_duty_percent(25).unwrap();
        channels[1].set_duty(8192).unwrap();
        self.delay.delay_millis(3);
        let start = Instant::now();
        channels[0].start_duty_fade(0, 1024, Duration::from_millis(310)).unwrap();
        channels[1].start_duty_fade(8192, 0, Duration::from_millis(210)).unwrap();
        let (mut steady, mut changes, mut took) = ((1000, 0), 0u32, [0u32; 2]);
        while start.elapsed() < Duration::from_millis(350) {
            for _ in 0..50 {
                channels[3].set_duty(changes * 79 % 257).unwrap();
                changes += 1;
                self.delay.delay_micros(30);
            }
            let high = high_permille(&pins[2].0, 10);
            steady = (steady.0.min(high), steady.1.max(high));
            for (took, channel) in took.iter_mut().zip(&channels) {
                if *took == 0 && !channel.is_duty_fade_running() {
                    *took = start.elapsed().as_millis() as u32;
                }
            }
        }
        channels[3].set_duty(192).unwrap();
        self.delay.delay_micros(100);
        let last = high_permille(&pins[3].0, 10);
        let ends = pins[0].0.is_high() && rising_edges(&pins[0].0, 2) == 0 && rising_edges(&pins[1].0, 2) == 0;
        let ok = ends && pins[1].0.is_low() && steady.0 >= 240 && steady.1 <= 260 && within(last, 750, 10);
        // 1023 steps of 6 periods of 50 us; 1023 steps of 1 period of 200 us. Looked at every 12 ms or so.
        let ok = ok && (306..=325).contains(&took[0]) && (204..=223).contains(&took[1]);
        self.check(
            ok,
            format_args!("channels {ch:?} at once: fades ended after {took:?} ms, steady 250: {steady:?}, {changes} changes, then 750: {last}"),
        );
    }

    /// What the gamma RAM's power does: a duty change with it off, then on again.
    fn without_gamma_power(&mut self) {
        let (input, out) = pin(0);
        let timer = timer(0, config(20_000, 10));
        let channel = channel(0, &timer, out);
        let power = |on: bool| {
            PCR::regs().ledc_pd_ctrl().modify(|_, w| w.ledc_mem_force_pu().bit(on).ledc_mem_force_pd().bit(!on));
            Delay::new().delay_micros(100);
        };
        let mut seen = [(0, false); 2];
        for (seen, on) in seen.iter_mut().zip([false, true]) {
            power(on);
            channel.set_duty(0).unwrap();
            self.delay.delay_millis(1);
            let start = Instant::now();
            // Not `start_duty_fade` after a change that never ends: it would wait for ever.
            if !channel.is_duty_fade_running() {
                channel.start_duty_fade(0, 1024, Duration::from_millis(60)).unwrap();
            }
            let ended = ended(&channel, start, 100).is_some();
            self.delay.delay_millis(1);
            *seen = (high_permille(&input, 10), ended);
        }
        say!("      fade to full with the gamma RAM off, then on (high/1000, ended): {seen:?}");
        self.check(seen[1] == (1000, true), format_args!("works again with its power back"));
    }
}

#[main]
fn main() -> ! {
    // First of all: the motor driver asleep.
    let clock = if cfg!(feature = "fast") { CpuClock::max() } else { CpuClock::default() };
    let p = esp_hal::init(esp_hal::Config::default().with_cpu_clock(clock));
    let _asleep = Output::new(p.GPIO8, Level::Low, OutputConfig::default());
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    report::begin(p.FLASH);
    let power = PCR::regs().ledc_pd_ctrl().read();
    say!(
        "LEDC check {}, CPU at {clock:?}; gamma RAM after the reset: forced on {}, forced off {}",
        option_env!("CHECK_ID").unwrap_or("dev"),
        power.ledc_mem_force_pu().bit(),
        power.ledc_mem_force_pd().bit()
    );
    let edges = Unit::new(p.PCNT0_UNIT1);
    edges.channel0.set_input_mode(EdgeMode::Hold, EdgeMode::Increment);
    let mut c = Check { failed: 0, delay: Delay::new() };
    let channels: RangeInclusive<usize> = 0..=5;
    for ch in channels.clone() {
        c.upstream(ch, ch % 4);
    }
    for ch in channels {
        c.every_timer(ch, &edges);
    }
    for (hz, bits) in [
        (45, 20),
        (50, 14),
        (100, 14),
        (1_000, 10),
        (1_000, 15),
        (5_000, 13),
        (20_000, 11),
        (100_000, 8),
        (1_000_000, 5),
    ] {
        c.frequency(hz, bits, &edges);
    }
    for (hz, bits) in
        [(25_000, 1), (20_000, 2), (20_000, 3), (1_000_000, 1), (1_000_000, 2), (1_000_000, 3), (3_000_000, 2)]
    {
        c.low_resolution(hz, bits, &edges);
    }
    // Notes, not checks: from 7 MHz the output no longer follows the duty.
    for (hz, bits) in [(6_000_000, 2), (7_000_000, 2), (8_000_000, 2), (12_000_000, 2), (12_000_000, 1)] {
        c.faster_later(hz, bits, &edges);
    }
    for (up, ms) in [(true, 60), (false, 60), (true, 200), (false, 200), (true, 1000), (false, 1000)] {
        c.fade(up, ms);
    }
    for channels in [[0, 1, 2, 3], [2, 3, 4, 5], [5, 4, 1, 0]] {
        c.together(channels);
    }
    c.without_gamma_power();
    match c.failed {
        0 => say!("PASSED"),
        n => say!("{n} FAILED"),
    }
    report::restart()
}
