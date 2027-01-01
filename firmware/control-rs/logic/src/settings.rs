//! The door's settings, as Home Assistant changes them, and what a calibration found out about the door.

use alloc::{format, string::String, vec::Vec};
use core::fmt;

use libm::roundf;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;

use crate::detector::{CELLS, OCC_PEAK_MAX, VIEWS};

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
    /// The open position, counts from the closed door (negative). 0, or more than this door has = as far as it goes.
    pub open_counts: i32,
    /// What a calibration should find; 0 = no check.
    pub expected_travel: i32,
    /// Only kept for the ESP32 Add-on's sake.
    pub stall_allowance: i32,
    pub presence: f32,
    pub occupied: f32,
    /// Bit c = cell c of the doorway's sensor counts for nothing.
    pub muted: u16,
    /// What the cells cover ([`crate::detector::cell_of`]).
    pub view: u8,
    /// Finds its position by itself after a power cut. Off: it stays where it is until somebody, or a dog, asks.
    pub move_after_power_cut: bool,
    /// Without the accelerometer's word on where the arm is, only the button moves the door.
    pub need_arm_sensor: bool,
}

/// Every cell muted: not allowed, the door would be blind.
pub const ALL_CELLS: u32 = (1 << CELLS) - 1;

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_open: false, // off until somebody turns it on
            auto_close: true,
            obstruction: true,
            hold_s: 15,
            open_counts: -(16.0 * COUNTS_PER_INCH) as i32,
            expected_travel: 0,
            stall_allowance: 0,
            presence: 1.0,
            occupied: OCC_PEAK_MAX,
            muted: 0,
            view: 1, // the other half sees the door itself
            move_after_power_cut: true,
            need_arm_sensor: false,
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

/// How far to open: too narrow for a dog is refused.
fn distance(key: &str, v: &Value, least: f32) -> Result<f32, String> {
    let v = v.as_f64().ok_or_else(|| format!("{key} must be a number"))? as f32;
    if v >= least { Ok(v) } else { Err(format!("{key}: at least 15 % of the way")) }
}

fn flag(key: &str, v: &Value) -> Result<bool, String> {
    v.as_bool().ok_or_else(|| format!("{key} must be true or false"))
}

impl Settings {
    /// How far it opens, counts from the closed door (negative). closed: the door's full travel, 0 = not known yet.
    pub fn open_at(&self, closed: i32) -> i32 {
        match self.open_counts {
            0 => -closed,
            open if closed != 0 => open.max(-closed),
            open => open,
        }
    }

    /// The settings changed as the body says, or why not: nothing is changed then. closed: the door's full travel.
    pub fn changed(&self, body: &str, closed: Option<i32>) -> Result<Self, String> {
        let Entries(entries) = serde_json::from_str(body).map_err(|_| "body must be a JSON object")?;
        let full = closed.unwrap_or(USUAL_TRAVEL) as f32;
        let inch = COUNTS_PER_INCH;
        let mut new = self.clone();
        let mut open = self.open_counts as f32;
        let mut mutes = false;
        for (key, v) in &entries {
            let k = key.as_str();
            let num = |lo, hi| number(k, v, lo, hi);
            let mut travel = None;
            match k {
                "auto_open" => new.auto_open = flag(k, v)?,
                "auto_close" => new.auto_close = flag(k, v)?,
                "obstruction_detection" => new.obstruction = flag(k, v)?,
                "move_after_power_cut" => new.move_after_power_cut = flag(k, v)?,
                "need_arm_sensor" => new.need_arm_sensor = flag(k, v)?,
                "hold_s" => new.hold_s = roundf(num(3.0, 600.0)?) as u32,
                // More than the door has is all the way.
                "open_percent" => open = distance(k, v, 15.0)?.min(100.0) * -full / 100.0,
                "open_inches" => open = distance(k, v, 0.15 * full / inch)?.min(full / inch) * -inch,
                "open_counts" => {
                    open = {
                        let v = v.as_f64().map_or(Value::Null, |v| Value::from(-v));
                        -distance(k, &v, 0.15 * full)?.min(full)
                    }
                }
                "expected_travel" => travel = Some(num(0.0, 40000.0)?),
                "expected_travel_inches" => travel = Some(num(0.0, 40000.0 / inch)? * inch),
                "stall_allowance" => new.stall_allowance = roundf(num(0.0, 200.0)?) as i32,
                "stall_allowance_inches" => new.stall_allowance = roundf(num(0.0, 200.0 / inch)? * inch) as i32,
                "presence_threshold" => new.presence = num(0.5, 10.0)?,
                "occupied_threshold" => new.occupied = num(0.4, OCC_PEAK_MAX)?,
                "muted_cells" => {
                    let cells = num(0.0, ALL_CELLS as f32)?;
                    if cells != libm::floorf(cells) {
                        return Err("muted_cells must be a whole number".into());
                    }
                    if cells as u32 == ALL_CELLS {
                        return Err("muted_cells: at least one cell has to stay on".into());
                    }
                    new.muted = cells as u16;
                    mutes = true;
                }
                "cell_view" => {
                    let view = num(0.0, f32::from(VIEWS - 1))?;
                    if view != libm::floorf(view) {
                        return Err("cell_view must be a whole number".into());
                    }
                    new.view = view as u8;
                }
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
        if new.view != self.view && !mutes {
            new.muted = 0; // the cells are other places now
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

    /// As it is stored.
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

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    const CLOSED: i32 = 13_424;

    fn set(body: &str) -> Result<Settings, String> {
        Settings::default().changed(body, Some(CLOSED))
    }

    /// Every number's limits (docs/API.md): the last value that is taken at either end, and the first that isn't.
    #[test]
    fn limits() {
        let inch = COUNTS_PER_INCH as f64;
        for (key, lo, hi) in [
            ("hold_s", 3.0, 600.0),
            ("expected_travel", 0.0, 40_000.0),
            ("expected_travel_inches", 0.0, 40_000.0 / inch),
            ("stall_allowance", 0.0, 200.0),
            ("stall_allowance_inches", 0.0, 200.0 / inch),
            ("presence_threshold", 0.5, 10.0),
            ("occupied_threshold", 0.4, OCC_PEAK_MAX as f64),
            ("noise_c", 0.2, 2.0),
        ] {
            let step = (hi - lo) / 1000.0;
            let ok = |v: f64| set(&format!("{{\"{key}\":{v}}}")).is_ok();
            assert!(ok(lo + step / 10.0) || lo == 0.0, "{key} just above {lo}");
            assert!(lo != 0.0 || ok(0.0), "{key} 0");
            assert!(ok(hi - step / 10.0), "{key} just below {hi}");
            assert!(!ok(lo - step), "{key} below {lo}");
            assert!(!ok(hi + step), "{key} above {hi}");
        }
        for body in ["{\"expected_travel\":1999}", "{\"expected_travel_inches\":2}"] {
            assert!(set(body).is_err(), "{body}: far too short to be a door");
        }
    }

    #[test]
    fn what_they_become() {
        let s = set("{\"open_percent\":50,\"hold_s\":19.6,\"expected_travel_inches\":17.5,\"presence_threshold\":1.5,\
                     \"occupied_threshold\":0.5,\"auto_open\":true,\"auto_close\":false,\"obstruction_detection\":false,\
                     \"stall_allowance_inches\":0.1}")
        .unwrap();
        assert_eq!((s.open_counts, s.hold_s, s.expected_travel, s.stall_allowance), (-6712, 20, 13_423, 77));
        assert_eq!((s.presence, s.occupied), (1.5, 0.5));
        assert_eq!((s.auto_open, s.auto_close, s.obstruction), (true, false, false));
        assert_eq!(set("{\"open_inches\":10}").unwrap().open_counts, -7670);
        // All the way is all the way, also when a calibration finds another end later.
        for all in ["{\"open_percent\":100}", "{\"open_counts\":-13424}", "{\"open_inches\":17.5}"] {
            assert_eq!(set(all).unwrap().open_counts, 0, "{all}");
        }
        assert_eq!(set("{}"), Ok(Settings::default()));
        let s = set("{\"move_after_power_cut\":false,\"need_arm_sensor\":true}").unwrap();
        assert_eq!((s.move_after_power_cut, s.need_arm_sensor), (false, true));
        assert!(set("{\"need_arm_sensor\":1}").is_err());
    }

    #[test]
    fn how_far_it_opens() {
        // More than the door has is all the way; too narrow for a dog is refused.
        for all in ["\"open_inches\":28583", "\"open_inches\":1e300", "\"open_percent\":101", "\"open_counts\":-40000"]
        {
            assert_eq!(set(&format!("{{{all}}}")).unwrap().open_counts, 0, "{all}");
        }
        for ok in ["\"open_inches\":2.7", "\"open_percent\":15", "\"open_counts\":-2014"] {
            assert!((-2075..=-2013).contains(&set(&format!("{{{ok}}}")).unwrap().open_counts), "{ok}");
        }
        for bad in [
            "\"open_inches\":2.6",
            "\"open_percent\":14.9",
            "\"open_counts\":-2000",
            "\"open_counts\":5000",
            "\"open_inches\":-8",
            "\"open_inches\":\"8\"",
            "\"open_counts\":null",
        ] {
            assert!(set(&format!("{{{bad}}}")).is_err(), "{bad}");
        }
        // A new door: 16 inches, or all the way where there is less.
        let new = Settings::default();
        assert_eq!((new.open_at(0), new.open_at(CLOSED), new.open_at(10_000)), (-12_272, -12_272, -10_000));
        assert_eq!(new.changed("{\"hold_s\":20}", Some(10_000)).unwrap().open_counts, 0);
        assert_eq!(Settings { open_counts: 0, ..new }.open_at(CLOSED), -CLOSED);
    }

    #[test]
    fn muted_cells() {
        for (body, muted) in [("0", 0), ("1", 1), ("768", 768), ("65534", 65534), ("32767.0", 32767)] {
            assert_eq!(set(&format!("{{\"muted_cells\":{body}}}")).unwrap().muted, muted);
        }
        for bad in ["65535", "65536", "-1", "1.5", "\"1\"", "[1]", "true", "null"] {
            assert!(set(&format!("{{\"muted_cells\":{bad}}}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn cell_view() {
        let had = Settings { muted: 5, view: 1, ..Settings::default() };
        let set = |body: &str| had.changed(body, Some(CLOSED)).map(|s| (s.view, s.muted));
        assert_eq!(set("{\"cell_view\":1}"), Ok((1, 5)));
        assert_eq!(set("{\"cell_view\":2}"), Ok((2, 0)), "the cells are other places");
        assert_eq!(set("{\"cell_view\":0,\"muted_cells\":9}"), Ok((0, 9)));
        assert_eq!(set("{\"muted_cells\":9,\"cell_view\":0}"), Ok((0, 9)));
        for bad in ["3", "-1", "0.5", "\"1\"", "null"] {
            assert!(set(&format!("{{\"cell_view\":{bad}}}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn all_or_nothing() {
        for bad in [
            "{\"hold_s\":30,\"nonsense\":1}",
            "{\"hold_s\":30,\"auto_open\":1}",
            "{\"hold_s\":\"30\"}",
            "{\"hold_s\":null}",
            "{\"hold_s\":1e999}",
            "{\"hold_s\":30",
            "[]",
            "7",
            "",
        ] {
            assert!(set(bad).is_err(), "{bad}");
        }
    }

    fn ramp() -> Learned {
        // 400 counts/s: 100, 110 ... opening, 1000 more closing; 800: twice that.
        Learned(core::array::from_fn(|fast| {
            core::array::from_fn(|closing| {
                core::array::from_fn(|i| ((100 + 10 * i + 1000 * closing) * (1 + fast)) as u16)
            })
        }))
    }

    #[test]
    fn learned_as_bytes() {
        let bytes = ramp().to_bytes();
        assert_eq!(bytes.len(), 260, "what doors have stored");
        assert_eq!(Learned::from_bytes(&bytes), Some(ramp()));
        assert_eq!((&bytes[..4], &bytes[4..8]), (&b"1NRL"[..], &[100, 0, 110, 0][..]));
        assert_eq!(Learned::from_bytes(&bytes[..259]), None);
        assert_eq!(Learned::from_bytes(&[&bytes[..], &[0]].concat()), None);
        assert_eq!(Learned::from_bytes(&vec![0; 260]), None);
    }

    #[test]
    fn learned_between_the_slots() {
        const TRAVEL: i32 = 3200; // 100 counts a slot, its middle at 50
        let l = ramp();
        let at = |x, speed| l.normal_ma(false, x, TRAVEL, speed).unwrap();
        for (x, ma) in [(50, 100.0), (100, 105.0), (150, 110.0), (175, 112.5), (2050, 300.0)] {
            assert!((at(x, 400.0) - ma).abs() < 0.01, "at {x}: {}", at(x, 400.0));
        }
        assert_eq!((at(-500, 400.0), at(9999, 400.0)), (100.0, 410.0), "past the ends: as at the ends");
        assert_eq!((at(50, 800.0), at(50, 600.0)), (200.0, 150.0));
        assert_eq!((at(50, 0.0), at(50, 1200.0), at(50, 5000.0)), (100.0, 300.0, 300.0));
        assert_eq!(l.normal_ma(true, 50, TRAVEL, 400.0), Some(1100.0));
    }

    #[test]
    fn learned_with_gaps() {
        let mut l = ramp();
        l.0[0][0][1] = 0;
        l.0[1][0][1] = 0;
        assert_eq!(l.normal_ma(false, 100, 3200, 400.0), Some(100.0), "from the slot next to it");
        assert_eq!(l.normal_ma(false, 200, 3200, 400.0), Some(120.0));
        l.0[1][0][2] = 0;
        assert_eq!(l.normal_ma(false, 200, 3200, 400.0), None, "nothing known at one of the speeds");
    }
}
