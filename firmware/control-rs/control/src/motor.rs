//! The motor driver, the encoder and the two analog readings.
//!
//! The driver sleeps unless a move keeps asking for a duty: a hardware timer of its own puts it to sleep
//! [`FAILSAFE_MS`] after the last one, whatever the rest of the program does.

use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering::SeqCst},
};

use critical_section::Mutex;
use door_logic::board::Dir;
use esp_hal::{
    Blocking,
    analog::adc::{Adc, AdcCalCurve, AdcConfig, AdcPin, Attenuation},
    gpio::{Input, InputConfig, Level, Output, OutputConfig},
    handler,
    interrupt::Priority,
    ledc::{
        channel::Channel,
        timer::{self, Timer},
    },
    pcnt::{
        channel::{CtrlMode, EdgeMode},
        unit::Unit,
    },
    peripherals::{
        ADC1, GPIO, GPIO1, GPIO4, GPIO5, GPIO6, GPIO7, GPIO8, GPIO9, GPIO10, LEDC_CH0, LEDC_TIMER0, PCNT0_UNIT0,
    },
    time::{Duration, Rate},
    timer::{AnyTimer, OneShotTimer},
};
use static_cell::StaticCell;

pub const FAILSAFE_MS: u64 = 400;
const BITS: u8 = 10;

static FAILSAFE: Mutex<RefCell<Option<OneShotTimer<'static, Blocking>>>> = Mutex::new(RefCell::new(None));
static FIRED: AtomicBool = AtomicBool::new(false);

/// nSLEEP low, whoever has the pin.
pub fn driver_asleep() {
    // SAFETY: a write of 1 to this register sets that pin's output low, and changes nothing else.
    GPIO::regs().out_w1tc().write(|w| unsafe { w.bits(1 << 8) });
}

#[handler(priority = Priority::Priority3)]
fn failsafe() {
    driver_asleep();
    FIRED.store(true, SeqCst);
    timer(|t| t.clear_interrupt());
}

fn timer<T>(f: impl FnOnce(&mut OneShotTimer<'static, Blocking>) -> T) -> Option<T> {
    critical_section::with(|cs| FAILSAFE.borrow_ref_mut(cs).as_mut().map(f))
}

fn arm() -> bool {
    timer(|t| {
        t.stop();
        t.clear_interrupt();
        t.schedule(Duration::from_millis(FAILSAFE_MS)).is_ok()
    }) == Some(true)
}

type Calibrated = AdcCalCurve<ADC1<'static>>;

pub struct Parts {
    pub supply: GPIO1<'static>,
    pub encoder_a: GPIO4<'static>,
    pub encoder_b: GPIO5<'static>,
    pub current: GPIO6<'static>,
    pub nfault: GPIO7<'static>,
    pub nsleep: GPIO8<'static>,
    pub direction: GPIO9<'static>,
    pub enable: GPIO10<'static>,
    pub adc: ADC1<'static>,
    pub ledc_timer: LEDC_TIMER0<'static>,
    pub ledc_channel: LEDC_CH0<'static>,
    pub counter: PCNT0_UNIT0<'static>,
    pub failsafe: AnyTimer<'static>,
}

pub struct Motor {
    nsleep: Output<'static>,
    direction: Output<'static>,
    nfault: Input<'static>,
    pwm: Channel<'static>,
    adc: Adc<'static, ADC1<'static>, Blocking>,
    supply: AdcPin<GPIO1<'static>, ADC1<'static>, Calibrated>,
    current: AdcPin<GPIO6<'static>, ADC1<'static>, Calibrated>,
    encoder: Unit<'static>,
    /// Its two signals, held as long as it counts.
    _signals: [Input<'static>; 2],
}

/// Every edge of both signals counts. Up while the door opens, as in the C++ firmware. The door's whole travel is
/// under 16000 counts, so 16 bits hold any place it can get to.
fn encoder(unit: PCNT0_UNIT0<'static>, a: &Input<'static>, b: &Input<'static>) -> Unit<'static> {
    let unit = Unit::new(unit);
    let (c0, c1) = (&unit.channel0, &unit.channel1);
    c0.set_edge_signal(a.peripheral_input());
    c0.set_ctrl_signal(b.peripheral_input());
    c0.set_input_mode(EdgeMode::Increment, EdgeMode::Decrement);
    c0.set_ctrl_mode(CtrlMode::Reverse, CtrlMode::Keep);
    c1.set_edge_signal(b.peripheral_input());
    c1.set_ctrl_signal(a.peripheral_input());
    c1.set_input_mode(EdgeMode::Decrement, EdgeMode::Increment);
    c1.set_ctrl_mode(CtrlMode::Reverse, CtrlMode::Keep);
    let _ = unit.set_filter(Some(80)); // about 1 us; 80 is allowed
    unit.clear();
    unit.resume();
    unit
}

impl Motor {
    pub fn new(p: Parts) -> Option<Self> {
        let nsleep = Output::new(p.nsleep, Level::Low, OutputConfig::default());
        let direction = Output::new(p.direction, Level::Low, OutputConfig::default());
        let enable = Output::new(p.enable, Level::Low, OutputConfig::default());

        let mut failsafe_timer = OneShotTimer::new(p.failsafe);
        failsafe_timer.set_interrupt_handler(failsafe);
        failsafe_timer.listen();
        critical_section::with(|cs| FAILSAFE.replace(cs, Some(failsafe_timer)));

        static TIMER: StaticCell<Timer<'static>> = StaticCell::new();
        let config = timer::Config::default().with_frequency(Rate::from_khz(20)).with_duty_resolution(BITS);
        let ledc_timer = TIMER.init(Timer::new(p.ledc_timer, config).ok()?);
        let pwm = Channel::new(p.ledc_channel, ledc_timer, enable).ok()?;

        let mut config = AdcConfig::new();
        let supply = config.enable_pin_with_cal(p.supply, Attenuation::_11dB).ok()?;
        let current = config.enable_pin_with_cal(p.current, Attenuation::_11dB).ok()?;
        let adc = Adc::new(p.adc, config).ok()?;

        // 10k pull-ups on the board.
        let a = Input::new(p.encoder_a, InputConfig::default());
        let b = Input::new(p.encoder_b, InputConfig::default());
        let encoder = encoder(p.counter, &a, &b);
        let nfault = Input::new(p.nfault, InputConfig::default());
        Some(Self { nsleep, direction, nfault, pwm, adc, supply, current, encoder, _signals: [a, b] })
    }

    pub fn encoder(&self) -> i32 {
        self.encoder.value() as i32
    }

    /// The 12 V supply, through a divider by 11.
    pub fn supply_mv(&mut self) -> u32 {
        nb::block!(self.adc.read_oneshot(&mut self.supply)).map_or(0, |mv| mv as u32 * 11)
    }

    pub fn current_mv(&mut self, readings: u32) -> i32 {
        // A reading that fails counts as the most there is.
        let mut one = || nb::block!(self.adc.read_oneshot(&mut self.current)).unwrap_or(3300) as u32;
        ((0..readings).map(|_| one()).sum::<u32>() / readings) as i32
    }

    pub fn fault(&self) -> bool {
        self.nfault.is_low()
    }

    pub fn wake(&mut self, dir: Dir) -> bool {
        if !cfg!(feature = "motor") {
            return false;
        }
        self.sleep();
        self.direction.set_level(if dir == Dir::Close { Level::High } else { Level::Low });
        FIRED.store(false, SeqCst);
        if self.pwm.set_duty(0).is_err() || !arm() {
            return false;
        }
        self.nsleep.set_high();
        true
    }

    /// %. False = the failsafe has put the driver to sleep, or it can't be driven.
    pub fn duty(&mut self, percent: f32) -> bool {
        let max = self.pwm.max_duty();
        let duty = (percent.clamp(0.0, 100.0) / 100.0 * max as f32) as u32;
        if !FIRED.load(SeqCst) && self.pwm.set_duty(duty).is_ok() && arm() {
            return true;
        }
        self.sleep();
        false
    }

    pub fn sleep(&mut self) {
        self.nsleep.set_low();
        let _ = self.pwm.set_duty(0);
        self.direction.set_low();
        timer(|t| t.stop());
    }

    /// Whether the failsafe timer fires in time without a `duty`. The driver stays asleep.
    pub fn failsafe_works(&mut self) -> bool {
        self.sleep();
        FIRED.store(false, SeqCst);
        let armed = arm();
        let delay = esp_hal::delay::Delay::new();
        delay.delay_millis(FAILSAFE_MS as u32 - 20);
        let early = FIRED.load(SeqCst);
        delay.delay_millis(40);
        armed && !early && FIRED.load(SeqCst)
    }
}
