//! The status light: the door's own signals first, then the network's. What the colours mean:
//! firmware/control-rs/README.md, "The light".

use core::sync::atomic::Ordering::Relaxed;

use door_logic::board::Light;
use embassy_time::{Instant, Timer};
use esp_hal::{
    gpio::Level,
    peripherals::{GPIO25, RMT, RMT_CH0},
    rmt::{PulseCode, Rmt, RmtConfig, TxConfig},
    time::Rate,
};

use crate::shared::{net, shared};

/// ns: high for a 0, high for a 1, and the whole bit. The WS2812B-2020 reads a longer 0 as a 1.
const ZERO: u16 = 300;
const ONE: u16 = 800;
const BIT: u16 = 1250;
const TICK_NS: u16 = 50;

type Rgb = [u8; 3];

/// ms: how long it has been running, for the blinking.
fn colour(ms: u64) -> Rgb {
    let blink = |colour: Rgb, every: u64| if (ms / every).is_multiple_of(2) { colour } else { [0; 3] };
    let door = shared(|s| s.light);
    match door {
        Light::Waiting => return blink([48, 24, 0], 400),
        Light::Fault => return blink([48, 0, 0], 400),
        Light::Stowed => return [16; 3],
        Light::Moving => return [48, 24, 0],
        Light::PressButton => return blink([24; 3], 400),
        Light::HeldToClaim => return [0, 10, 10],
        Light::HeldToReset => return [16, 0, 0],
        Light::None | Light::AutoOff | Light::DogNotLetOut => {}
    }
    if net::UPDATING.load(Relaxed) {
        [16, 0, 16]
    } else if net::UP.load(Relaxed) {
        match door {
            _ if !net::CLAIMED.load(Relaxed) => blink([12, 8, 0], 500),
            // Blinking blue alone is the Wi-Fi's.
            Light::DogNotLetOut if (ms / 400).is_multiple_of(2) => [16; 3],
            Light::DogNotLetOut => [0, 0, 24],
            Light::AutoOff => [0, 0, 8],
            _ => [0, 6, 0],
        }
    } else if !net::SETUP.load(Relaxed) && Instant::now().as_secs() as u32 - net::SINCE_S.load(Relaxed) > 60 {
        [16, 0, 0]
    } else {
        blink([0, 0, 16], 250)
    }
}

#[embassy_executor::task]
pub async fn light(rmt: RMT<'static>, channel: RMT_CH0<'static>, pin: GPIO25<'static>) {
    let Ok(rmt) = Rmt::new(rmt, RmtConfig::default()) else { return };
    let config = TxConfig::default().with_tick_rate(Rate::from_khz(1_000_000 / TICK_NS as u32));
    let Ok(tx) = rmt.tx_channel(channel, config) else { return };
    let mut tx = tx.with_pin(pin);
    let (mut was, mut sent) = (None, 0);
    loop {
        let ms = Instant::now().as_millis();
        let rgb = colour(ms);
        // Again every second, so a bad frame can't stick.
        if was != Some(rgb) || ms - sent >= 1000 {
            (was, sent) = (Some(rgb), ms);
            let grb = u32::from_be_bytes([0, rgb[1], rgb[0], rgb[2]]);
            let bits: [PulseCode; 24] = core::array::from_fn(|i| {
                let high = if grb >> (23 - i) & 1 == 1 { ONE } else { ZERO };
                PulseCode::new(Level::High, high / TICK_NS, Level::Low, (BIT - high) / TICK_NS)
            });
            let _ = tx.transmit(&bits);
        }
        Timer::after_millis(50).await;
    }
}
