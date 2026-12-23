//! Checks what a Board swap board has besides the motor: supply and current readings, the sensors on the I2C bus, the
//! encoder and button inputs, and the light. The motor driver stays asleep (nSLEEP low) from start to end.
//!
//! Loaded and read like the PWM check (`main.rs`).

#![no_std]
#![no_main]

mod report;

use esp_hal::{
    Blocking,
    analog::adc::{Adc, AdcCalCurve, AdcConfig, Attenuation},
    delay::Delay,
    gpio::{Flex, Input, InputConfig, Level, Output, OutputConfig, Pull},
    i2c::master::{Config, I2c},
    main,
    pcnt::{channel::EdgeMode, unit::Unit},
    peripherals::ADC1,
    rmt::{PulseCode, Rmt, RmtConfig, RxConfig, RxProgress, TxConfig},
    rtc_cntl::Rtc,
    time::{Instant, Rate},
};

esp_bootloader_esp_idf::esp_app_desc!();

const ACCELEROMETER: u8 = 0x19;
const GRID_EYE: u8 = 0x69;

/// The light's bits, in ns: high for a 0, high for a 1, and the whole bit.
const ZERO: u16 = 300;
const ONE: u16 = 800;
const BIT: u16 = 1250;
/// One tick of the light's signal.
const TICK_NS: u16 = 50;

struct Checks {
    failed: u32,
}

impl Checks {
    fn check(&mut self, ok: bool, what: core::fmt::Arguments) {
        if ok {
            say!("ok    {what}");
        } else {
            say!("FAIL  {what}");
            self.failed += 1;
        }
    }
}

fn accelerometer(c: &mut Checks, i2c: &mut I2c<'_, Blocking>) {
    let delay = Delay::new();
    let mut who = [0];
    let r = i2c.write_read(ACCELEROMETER, &[0x0F], &mut who);
    c.check(r.is_ok() && who[0] == 0x33, format_args!("accelerometer: WHO_AM_I {:#04x}, {r:?}", who[0]));
    // 100 Hz, X, Y and Z on; then block data update, +-2 g, high resolution (1 mg per step).
    let set = i2c.write(ACCELEROMETER, &[0x20, 0x57]).and(i2c.write(ACCELEROMETER, &[0x23, 0x88]));
    delay.delay_millis(30);
    let (mut errors, mut least, mut most, mut last) = (set.is_err() as u32, f32::MAX, 0.0f32, [0; 3]);
    let start = Instant::now();
    for _ in 0..200 {
        let mut d = [0; 6];
        // Bit 7 of the register: go on to the next one.
        if i2c.write_read(ACCELEROMETER, &[0x28 | 0x80], &mut d).is_err() {
            errors += 1;
            continue;
        }
        last = [0, 2, 4].map(|i| (i16::from_le_bytes([d[i], d[i + 1]]) >> 4) as i32);
        let square = last.iter().map(|v| v * v).sum::<i32>() as f32;
        (least, most) = (least.min(square), most.max(square));
        delay.delay_millis(2);
    }
    let ms = start.elapsed().as_millis();
    let ok = errors == 0 && least > 900.0 * 900.0 && most < 1100.0 * 1100.0;
    c.check(ok, format_args!("accelerometer: 200 readings in {ms} ms, {errors} errors, x y z {last:?} mg"));
    say!("      square of the total: {least} to {most} mg^2 (gravity alone: 1000000)");
}

fn grid_eye(c: &mut Checks, i2c: &mut I2c<'_, Blocking>) {
    let (mut errors, mut least, mut most) = (0, i32::MAX, i32::MIN);
    for _ in 0..20 {
        let mut d = [0; 128];
        errors += i2c.write_read(GRID_EYE, &[0x80], &mut d).is_err() as u32;
        for v in d.as_chunks::<2>().0 {
            let quarters = ((i16::from_le_bytes(*v) << 4) >> 4) as i32;
            (least, most) = (least.min(quarters), most.max(quarters));
        }
        Delay::new().delay_millis(100);
    }
    let ok = errors == 0 && least > 0 && most < 50 * 4;
    c.check(ok, format_args!("Grid-EYE: 20 frames, {errors} errors, {least} to {most} quarter degrees C"));
}

#[main]
fn main() -> ! {
    // First of all: the motor driver asleep, and its inputs low.
    let p = esp_hal::init(esp_hal::Config::default());
    let _nsleep = Output::new(p.GPIO8, Level::Low, OutputConfig::default());
    let _direction = Output::new(p.GPIO9, Level::Low, OutputConfig::default());
    let _enable = Output::new(p.GPIO10, Level::Low, OutputConfig::default());
    // Whatever hangs, the board restarts. Every line of the report feeds the watchdog.
    let mut rtc = Rtc::new(p.RTC_TIMER);
    rtc.rwdt.enable();
    report::watchdog_ticks(10 * report::SLOW_CLOCK_HZ);
    esp_log::init_uart!(p);
    report::begin(p.FLASH);
    say!("board check {}, motor driver asleep", option_env!("CHECK_ID").unwrap_or("dev"));
    let mut c = Checks { failed: 0 };
    let delay = Delay::new();

    // The supply (through a divider by 11), and the motor current's zero (3 mV per mA).
    let mut config = AdcConfig::new();
    let mut supply = config.enable_pin_with_cal::<_, AdcCalCurve<ADC1>>(p.GPIO1, Attenuation::_11dB).unwrap();
    let mut current = config.enable_pin_with_cal::<_, AdcCalCurve<ADC1>>(p.GPIO6, Attenuation::_11dB).unwrap();
    let mut adc = Adc::new(p.ADC1, config).unwrap();
    let (mut sum, mut least, mut most) = (0, u32::MAX, 0);
    for _ in 0..1024 {
        let mv = nb::block!(adc.read_oneshot(&mut supply)).unwrap() as u32 * 11;
        (sum, least, most) = (sum + mv, least.min(mv), most.max(mv));
    }
    let mv = sum / 1024;
    c.check((9000..15000).contains(&mv), format_args!("supply {mv} mV ({least} to {most})"));
    let (mut sum, mut most) = (0, 0);
    for _ in 0..1024 {
        let mv = nb::block!(adc.read_oneshot(&mut current)).unwrap() as u32;
        (sum, most) = (sum + mv, most.max(mv));
    }
    c.check(sum / 1024 < 30, format_args!("motor current at rest {} mV, at most {most} mV", sum / 1024));
    let nfault = Input::new(p.GPIO7, InputConfig::default());
    c.check(nfault.is_high(), format_args!("motor driver reports no fault, asleep"));

    // Inputs: the button is low while pressed; the encoder stands still.
    let button = Input::new(p.GPIO26, InputConfig::default().with_pull(Pull::Up));
    let a = Input::new(p.GPIO4, InputConfig::default().with_pull(Pull::Up));
    let b = Input::new(p.GPIO5, InputConfig::default().with_pull(Pull::Up));
    let encoder = Unit::new(p.PCNT0_UNIT0);
    encoder.channel0.set_ctrl_signal(b.peripheral_input());
    encoder.channel0.set_edge_signal(a.peripheral_input());
    encoder.channel0.set_input_mode(EdgeMode::Increment, EdgeMode::Increment);
    encoder.clear();
    encoder.resume();
    delay.delay_millis(500);
    c.check(button.is_high(), format_args!("button not pressed"));
    let moved = encoder.value();
    c.check(moved == 0, format_args!("encoder: {moved} edges in 500 ms, A {:?} B {:?}", a.level(), b.level()));

    // The I2C bus, as the C++ firmware runs it.
    let config = Config::default().with_frequency(Rate::from_khz(100));
    let mut i2c = I2c::new(p.I2C0, config).unwrap().with_sda(p.GPIO27).with_scl(p.GPIO24);
    let (mut found, mut others) = ([false; 2], 0);
    for address in 0x08..0x78u8 {
        if i2c.write(address, &[0]).is_ok() {
            say!("      I2C: something at {address:#04x}");
            match address {
                ACCELEROMETER => found[0] = true,
                GRID_EYE => found[1] = true,
                _ => others += 1,
            }
        }
    }
    c.check(found[0] && others == 0, format_args!("I2C: accelerometer {}, {others} unknown", found[0]));
    if found[0] {
        accelerometer(&mut c, &mut i2c);
    }
    if found[1] {
        grid_eye(&mut c, &mut i2c);
    } else {
        say!("      no Grid-EYE connected");
    }

    // The light: red, green, blue, off. The chip records its own signal and compares it.
    let mut pin = Flex::new(p.GPIO25);
    pin.set_low();
    pin.set_output_enable(true);
    // SAFETY: neither half changes the pin's configuration after this.
    let (input, output) = unsafe { pin.split_into_drivers() };
    let rmt = Rmt::new(p.RMT, RmtConfig::default()).unwrap();
    let rate = Rate::from_khz(1_000_000 / TICK_NS as u32);
    let mut tx = rmt.tx_channel(p.RMT_CH0, TxConfig::default().with_tick_rate(rate)).unwrap().with_pin(output);
    let config = RxConfig::default().with_tick_rate(rate).with_idle_ns(20_000);
    let mut rx = rmt.rx_channel(p.RMT_CH2, config).unwrap().with_pin(input);
    say!("      light: {} ticks per second asked, {} sent, {} recorded", rate, tx.tick_rate(), rx.tick_rate());
    for (name, rgb) in [("red", [16, 0, 0]), ("green", [0, 16, 0]), ("blue", [0, 0, 16]), ("off", [0u8; 3])] {
        let grb = u32::from_be_bytes([0, rgb[1], rgb[0], rgb[2]]);
        let bits: [PulseCode; 24] = core::array::from_fn(|i| {
            let high = if grb >> (23 - i) & 1 == 1 { ONE } else { ZERO };
            PulseCode::new(Level::High, high / TICK_NS, Level::Low, (BIT - high) / TICK_NS)
        });
        let mut seen = [PulseCode::default(); 48];
        let mut n = 0;
        let mut reception = rx.start_receive();
        let sent = tx.transmit(&bits);
        let start = Instant::now();
        let ended = loop {
            match reception.poll(&mut seen[n..]) {
                Ok(RxProgress::Done(k)) => {
                    n += k;
                    break true;
                }
                Ok(RxProgress::Receiving(k)) => n += k,
                Err(_) => break false,
            }
            if start.elapsed().as_millis() > 10 {
                break false;
            }
        };
        drop(reception);
        let got = seen.iter().take(24).fold(0, |v, code| v << 1 | (code.length1() > (ZERO + ONE) / 2 / TICK_NS) as u32);
        let off = bits.iter().zip(&seen).map(|(a, b)| a.length1().abs_diff(b.length1())).max().unwrap_or(0);
        let ok = sent.is_ok() && ended && n >= 24 && got == grb && off <= 1;
        c.check(ok, format_args!("light {name}: sent {grb:06x}, seen {got:06x}, {n} codes, pulses off by {off} ticks"));
        delay.delay_millis(500);
    }

    match c.failed {
        0 => say!("PASSED"),
        n => say!("{n} FAILED"),
    }
    report::restart()
}
