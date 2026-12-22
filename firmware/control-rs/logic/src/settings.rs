//! The door's settings, as Home Assistant changes them, and what a calibration found out about the door.

use alloc::{format, string::String, vec::Vec};
use core::fmt;

use libm::roundf;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;

use crate::detector::OCC_PEAK_MAX;

pub const COUNTS_PER_INCH: f32 = 767.0;
/// The fully open travel to check settings against before the closed door has been found.
const USUAL_TRAVEL: i32 = 13424;
/// Slots along the travel for the learned current.
pub const SLOTS: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub auto_open: bool,
    pub auto_close: bool,
    /// Heat in the doorway stops a close.
    pub obstruction: bool,
    pub hold_s: u32,
    /// The open position, counts from the closed door (negative). 0 = as far as it goes.
    pub open_counts: i32,
    /// What a calibration should find; 0 = no check.
    pub expected_travel: i32,
    /// Only kept for the ESP32 Add-on's sake.
    pub stall_allowance: i32,
    pub presence: f32,
    pub occupied: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_open: false, // off until somebody turns it on
            auto_close: true,
            obstruction: true,
            hold_s: 15,
            open_counts: 0,
            expected_travel: 0,
            stall_allowance: 0,
            presence: 1.0,
            occupied: OCC_PEAK_MAX,
        }
    }
}

/// A JSON object's entries, in their order.
struct Entries(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for Entries {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Entries;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Entries, A::Error> {
                let mut all = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    all.push(entry);
                }
                Ok(Entries(all))
            }
        }
        d.deserialize_map(V)
    }
}

fn number(key: &str, v: &Value, lo: f32, hi: f32) -> Result<f32, String> {
    let v = v.as_f64().ok_or_else(|| format!("{key} must be a number"))? as f32;
    if (lo..=hi).contains(&v) { Ok(v) } else { Err(format!("{key} out of range {lo:.2}..{hi:.2}")) }
}

fn flag(key: &str, v: &Value) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| format!("{key} must be true or false"))
}

impl Settings {
    /// The settings changed as the body says, or why not: nothing is changed then. closed: the door's full travel.
    pub fn changed(&self, body: &str, closed: Option<i32>) -> Result<Self, String> {
        let Entries(entries) = serde_json::from_str(body).map_err(|_| "body must be a JSON object")?;
        let full = closed.unwrap_or(USUAL_TRAVEL) as f32;
        let inch = COUNTS_PER_INCH;
        let mut new = self.clone();
        let mut open = self.open_counts as f32;
        for (key, v) in &entries {
            let k = key.as_str();
            let num = |lo, hi| number(k, v, lo, hi);
            let mut travel = None;
            match k {
                "auto_open" => new.auto_open = flag(k, v)?,
                "auto_close" => new.auto_close = flag(k, v)?,
                "obstruction_detection" => new.obstruction = flag(k, v)?,
                "hold_s" => new.hold_s = roundf(num(3.0, 600.0)?) as u32,
                "open_percent" => open = num(15.0, 100.0)? * -full / 100.0,
                "open_inches" => open = num(0.15 * full / inch, full / inch + 0.05)? * -inch,
                "open_counts" => open = num(-full, -0.15 * full)?,
                "expected_travel" => travel = Some(num(0.0, 40000.0)?),
                "expected_travel_inches" => travel = Some(num(0.0, 40000.0 / inch)? * inch),
                "stall_allowance" => new.stall_allowance = roundf(num(0.0, 200.0)?) as i32,
                "stall_allowance_inches" => new.stall_allowance = roundf(num(0.0, 200.0 / inch)? * inch) as i32,
                "presence_threshold" => new.presence = num(0.5, 10.0)?,
                "occupied_threshold" => new.occupied = num(0.4, OCC_PEAK_MAX)?,
                "noise_c" => _ = num(0.2, 2.0)?, // old clients send it
                _ => return Err(format!("unknown setting {k}")),
            }
            if let Some(t) = travel {
                if t != 0.0 && t < 2000.0 {
                    return Err(format!("{k}: 0 (no check) or at least 2000 counts"));
                }
                new.expected_travel = roundf(t) as i32;
            }
        }
        new.open_counts = if open <= -full + 40.0 { 0 } else { roundf(open) as i32 };
        Ok(new)
    }
}

/// The current each stretch of the travel usually takes, mA: `[at 400, at 800 counts/s][opening, closing][slot]`.
/// 0 = not seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Learned(pub [[[u16; SLOTS]; 2]; 2]);

impl Learned {
    const MAGIC: u32 = 0x4C52_4E31;
    pub const SIZE: usize = 4 + 2 * 2 * 2 * SLOTS;

    /// As the C++ firmware stores it.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() != Self::SIZE || b[..4] != Self::MAGIC.to_le_bytes() {
            return None;
        }
        let mut v = b[4..].as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b));
        let mut all = [[[0; SLOTS]; 2]; 2];
        all.iter_mut().flatten().flatten().for_each(|slot| *slot = v.next().unwrap_or(0));
        Some(Self(all))
    }

    pub fn to_bytes(&self) -> [u8; Self::SIZE] {
        let mut b = [0; Self::SIZE];
        b[..4].copy_from_slice(&Self::MAGIC.to_le_bytes());
        for (b, v) in b[4..].as_chunks_mut::<2>().0.iter_mut().zip(self.0.iter().flatten().flatten()) {
            *b = v.to_le_bytes();
        }
        b
    }

    /// At `x` counts of `travel` from open. `None` = nothing learned there.
    pub fn normal_ma(&self, closing: bool, x: i32, travel: i32, speed: f32) -> Option<f32> {
        let f = (x as f32 * SLOTS as f32 / travel as f32 - 0.5).clamp(0.0, SLOTS as f32 - 1.0);
        let i = f as usize;
        let j = (i + 1).min(SLOTS - 1);
        let mut v = [0.0; 2];
        for (v, speeds) in v.iter_mut().zip(&self.0) {
            let (a, b) = (speeds[closing as usize][i], speeds[closing as usize][j]);
            let (a, b) = (if a == 0 { b } else { a } as f32, if b == 0 { a } else { b } as f32);
            if a == 0.0 {
                return None;
            }
            *v = a + (b - a) * (f - i as f32);
        }
        Some(v[0] + (v[1] - v[0]) * ((speed - 400.0) / 400.0).clamp(0.0, 2.0))
    }
}
