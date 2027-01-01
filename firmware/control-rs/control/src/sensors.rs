//! The doorway's thermal sensor and the accelerometer, ten times a second, whatever else goes on.

use core::sync::atomic::Ordering::Relaxed;

use door_logic::{
    Pixels,
    detector::{Panel, pixel_c},
    doorway::Doorway,
    record::{Now, Recorder},
    since,
    tilt::ArmTilt,
};
use embassy_time::{Duration, Ticker, with_timeout};
use esp_hal::{
    Async,
    i2c::master::{Config, I2c},
    peripherals::{GPIO24, GPIO27, I2C0},
    time::Rate,
};

use crate::{
    keep,
    shared::{Seen, count, log, now_ms, shared},
    syslog,
};

const ACCELEROMETER: u8 = 0x19;
const GRID_EYE: u8 = 0x69;

struct Bus(I2c<'static, Async>);

impl Bus {
    async fn read(&mut self, address: u8, register: u8, to: &mut [u8]) -> Option<()> {
        let register = [register];
        let read = self.0.write_read_async(address, &register, to);
        with_timeout(Duration::from_millis(60), read).await.ok()?.ok()
    }

    async fn write(&mut self, address: u8, register: u8, value: u8) -> Option<()> {
        let bytes = [register, value];
        let write = self.0.write_async(address, &bytes);
        with_timeout(Duration::from_millis(20), write).await.ok()?.ok()
    }

    async fn frame(&mut self) -> Option<Pixels> {
        let mut d = [0; 128];
        if crate::PRETEND {
            // As long an answer as the sensor's, from the chip that is there.
            self.read(ACCELEROMETER, 0x28 | 0x80, &mut d).await?;
            return Some(pretend(now_ms()));
        }
        self.read(GRID_EYE, 0x80, &mut d).await?;
        Some(core::array::from_fn(|i| pixel_c(d[2 * i], d[2 * i + 1])))
    }

    /// 100 Hz, X, Y and Z; then whole readings only, +-2 g, 1 mg per step.
    async fn set_up_accelerometer(&mut self) -> Option<()> {
        self.write(ACCELEROMETER, 0x20, 0x57).await?;
        self.write(ACCELEROMETER, 0x23, 0x88).await
    }

    async fn acceleration(&mut self) -> Option<[f32; 3]> {
        let mut d = [0; 6];
        // Bit 7 of the register: go on to the next one.
        self.read(ACCELEROMETER, 0x28 | 0x80, &mut d).await?;
        Some([0, 2, 4].map(|i| (i16::from_le_bytes([d[i], d[i + 1]]) >> 4) as f32))
    }
}

/// An empty doorway with a little noise, and somebody in it every 20 s.
fn pretend(now: u32) -> Pixels {
    let dog = now % 20_000 > 15_000;
    core::array::from_fn(|i| {
        let noise = (now / 100).wrapping_mul(2_654_435_761).wrapping_add(i as u32 * 7919) >> 7 & 3;
        let warm = if dog && (1..5).contains(&(i / 8)) && i % 8 < 4 { 5.0 } else { 0.0 };
        17.0 + noise as f32 * 0.25 + warm
    })
}

/// reference: how the board hangs in normal use, if that is set. starts: how often it has started.
#[embassy_executor::task]
pub async fn sensors(
    i2c: I2C0<'static>,
    sda: GPIO27<'static>,
    scl: GPIO24<'static>,
    reference: Option<[f32; 3]>,
    starts: u32,
) {
    crate::shared::tell_first().await;
    let config = Config::default().with_frequency(Rate::from_khz(100));
    let Ok(i2c) = I2c::new(i2c, config) else { return };
    let mut bus = Bus(i2c.with_sda(sda).with_scl(scl).into_async());
    let mut doorway = Doorway::default();
    if let Some((background, noise)) = keep::load_background() {
        doorway.restore(&background, &noise);
    }
    let mut tilt = ArmTilt { reference, ..ArmTilt::default() };
    let mut recorder = None;
    let mut set_up = false;
    let mut kept_at = now_ms();
    let mut tick = Ticker::every(Duration::from_millis(100));
    loop {
        tick.next().await;
        let (panel, relearn, presence, occupied, muted, view) =
            shared(|s| (s.panel, core::mem::take(&mut s.relearn), s.presence, s.occupied, s.muted, s.view));
        let p = &mut doorway.det.p;
        (p.on_score, p.off_score) = (presence, presence / 2.0);
        (p.occ_peak, p.occ_peak_off) = (occupied, occupied * 0.75);
        (p.muted, p.view) = (muted, view);
        if relearn {
            doorway.relearn();
        }
        let frame = bus.frame().await;
        if let Some(frame) = &frame {
            count::FRAMES.fetch_add(1, Relaxed);
            let where_ = match panel {
                Some(now) if now.p.is_some() => Panel::Known { closed: now.closed, open_frac: now.open_frac },
                _ => Panel::Unknown,
            };
            let still = panel.is_none_or(|now| now.moving.is_none());
            doorway.frame(frame, now_ms(), where_, still);
        }

        if let Some(reference) = shared(|s| s.new_arm.take()) {
            tilt = ArmTilt { reference, g: tilt.g, heard: tilt.heard, ..ArmTilt::default() };
        }
        set_up = set_up || bus.set_up_accelerometer().await.is_some();
        let acceleration = if set_up { bus.acceleration().await } else { None };
        // Not answering: the arm stays as last seen.
        set_up = acceleration.is_some();
        if let Some(a) = acceleration.filter(|a| *a != [0.0; 3]) {
            count::ACCELERATIONS.fetch_add(1, Relaxed);
            tilt.update(a, now_ms());
        }

        let now = now_ms();
        let state = doorway.state(now);
        let seen = Seen {
            state,
            present: doorway.last.present && doorway.watching(now),
            first_close: doorway.first_close(now),
            cells: doorway.cells(now),
            at_ms: now,
            arm_up: (set_up && tilt.reference.is_some()).then_some(tilt.up),
            arm_sure: tilt.sure(now),
            arm_off: (set_up && tilt.g.is_some()).then_some(tilt.up),
        };
        shared(|s| {
            s.seen = Some(seen);
            s.frame = frame;
            s.arm = tilt.clone();
            s.accelerometer_ok = set_up;
        });
        if recorder.is_none() && syslog::on() {
            recorder = Some(Recorder::new(starts));
        }
        if let Some(recorder) = &mut recorder {
            let now = Now { ms: now, panel: shared(|s| s.panel), state, present: seen.present };
            if let Some(frame) = &frame {
                recorder.frame(frame, &now);
            }
            recorder.poll(&now, syslog::frame, log);
        }
        if doorway.clear(now) && since(now, kept_at) > 5000 {
            kept_at = now;
            keep::save_background(&doorway.det.background(), &doorway.det.noise());
        }
    }
}
