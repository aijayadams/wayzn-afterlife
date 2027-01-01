//! The answer to `GET /api/status` (docs/API.md).

use alloc::{format, string::String};
use core::fmt::Write;

use crate::{
    board::Dir,
    detector::Cells,
    door::Fault,
    settings::{COUNTS_PER_INCH, Settings},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// `open`, `closed`, `opening`, `closing` or `unknown`.
    pub state: &'static str,
    pub detail: &'static str,
    /// Counts from the closed door, negative towards open; `None` = position unknown.
    pub p: Option<i32>,
    pub fault: Option<Fault>,
    pub presence: bool,
    pub occupied: bool,
    pub cells: Cells,
    /// Since each was last true. `None` = never.
    pub presence_age_ms: Option<u32>,
    pub occupied_age_ms: Option<u32>,
    pub hold: bool,
    pub close_pending: bool,
    pub grideye_ok: bool,
    /// False from the arm going up until the button is pressed with it down again.
    pub engaged: bool,
    /// The arm's normal place is set, so it can tell.
    pub can_stow: bool,
    /// mA.
    pub current: i32,
    pub last_move: Option<LastMove>,
    /// The closed door, counts from open.
    pub closed_at: Option<i32>,
    pub learned: bool,
    /// Everything about the door has been measured, and it is on. Until then it doesn't move by itself, or for anybody.
    pub set_up: bool,
    /// The first half of that is done: how far the arm goes.
    pub arm_measured: bool,
    /// Which half goes on now: `arm` or `door`.
    pub setting_up: Option<&'static str>,
    /// Swung up, as far as anybody can tell.
    pub arm_off: Option<bool>,
    /// Why the last try ended without a result.
    pub setup_failed: Option<&'static str>,
    /// Why it doesn't move by itself now, in words for the owner, if a setting is what keeps it.
    pub staying_put: Option<&'static str>,
    pub settings: Settings,
    pub at_ms: u32,
    // The rest is for Matter only.
    /// `open`, `closed` or `partial`, if the position is known.
    pub place: &'static str,
    pub dir: Option<Dir>,
    pub calibrating: bool,
    pub arm_up: bool,
    /// The door is set up and its electronics are fine.
    pub usable: bool,
    /// The doorway's sensor can tell whether it is clear.
    pub sensor_ready: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LastMove {
    /// The highest smoothed current, mA. `None` = too short to tell.
    pub peak: Option<i32>,
    /// How close it came to "something in the way", %, and the current and the limit then, mA.
    pub effort: Option<(i32, i32, i32)>,
}

/// The firmware and board around it.
#[derive(Clone, Copy, Debug)]
pub struct About<'a> {
    pub version: &'a str,
    pub built: &'a str,
    pub uptime_s: u32,
}

/// Without a word from the door's loop for this long, nobody knows where the door is.
const OLD_MS: u32 = 15_000;

fn tenth(v: f32) -> f32 {
    libm::roundf(v * 10.0) / 10.0
}

impl Status {
    /// Compact JSON, with the fields of docs/API.md.
    pub fn json(&self, about: About, now_ms: u32) -> String {
        let age = crate::since(now_ms, self.at_ms);
        let state = if age > OLD_MS { "unknown" } else { self.state };
        let position = if self.p.is_some() { "known" } else { "unknown" };
        let fault = self.fault.map_or("null".into(), |f| format!("\"{}\"", f.text()));
        let ms = |v: Option<u32>| v.map_or(-1, |v| v.min(i32::MAX as u32) as i32);
        let last = self.last_move.unwrap_or_default();
        let peak = last.peak.unwrap_or(-1);
        let (effort, at, limit) = last.effort.unwrap_or((-1, 0, 0));
        let amps = |ma: i32| ma as f32 / 1000.0;
        let closed = self.closed_at.unwrap_or(0);
        let s = &self.settings;
        let open = s.open_at(closed);
        let inches = |counts: i32| libm::roundf(counts as f32 * 100.0 / COUNTS_PER_INCH) / 100.0;
        let open_percent = if closed == 0 { 0.0 } else { tenth(-open as f32 * 100.0 / closed as f32) };
        let mut o = String::with_capacity(2000);
        // Writing to a String can't fail.
        let _ = write!(
            o,
            "{{\"device\":\"control-board\",\"build\":\"board-swap-c5\",\"version\":\"{}\",\"firmware\":\"{}\",\"features\":[{}],\"engaged\":{},\
             \"state\":\"{state}\",\"detail\":\"{}\",\"position\":\"{position}\",\"p\":{},\"fault\":{fault},",
            about.version,
            about.built,
            if self.can_stow { "\"stow\"" } else { "" },
            self.engaged,
            self.detail,
            self.p.unwrap_or(0),
        );
        let _ = write!(
            o,
            "\"presence\":{},\"occupied\":{},\"presence_age_ms\":{},\"occupied_age_ms\":{},\"auto\":{},\"hold\":{},\
             \"close_pending\":{},\"grideye_ok\":{},\"status_age_ms\":{age},\"uptime_s\":{},",
            self.presence,
            self.occupied,
            ms(self.presence_age_ms),
            ms(self.occupied_age_ms),
            s.auto_open,
            self.hold,
            self.close_pending,
            self.grideye_ok,
            about.uptime_s,
        );
        let _ = write!(
            o,
            "\"motor_current\":{},\"last_move_peak_current\":{peak},\"travel_counts\":{closed},\"travel_inches\":{:.2},\
             \"last_move_effort\":{effort},\"effort_current\":{at},\"effort_limit\":{limit},\"profile_stored\":{},\
             \"closed_end_drift\":0,\"closed_end_drift_inches\":0.000,\"closed_end_limit\":false,\
             \"motor_current_a\":{:.3},\"last_move_current_a\":{:.3},\"last_move_current_limit_a\":{:.3},",
            self.current,
            if closed == 0 { -1.0 } else { inches(closed) },
            self.learned,
            amps(self.current),
            if peak < 0 { -1.0 } else { amps(peak) },
            if limit > 0 { amps(limit) } else { -1.0 },
        );
        let text = |v: Option<&str>| v.map_or("null".into(), |v| format!("\"{v}\""));
        let _ = write!(
            o,
            "\"set_up\":{},\"arm_measured\":{},\"setting_up\":{},\"setup_failed\":{},\"staying_put\":{},\"arm\":{},",
            self.set_up,
            self.arm_measured,
            text(self.setting_up),
            text(self.setup_failed),
            text(self.staying_put),
            text(self.arm_off.map(|up| if up { "up" } else { "down" })),
        );
        let mut list = |name: &str, items: &mut dyn Iterator<Item = String>| {
            let _ = write!(o, "\"{name}\":[");
            for (i, item) in items.enumerate() {
                let _ = write!(o, "{}{item}", if i > 0 { "," } else { "" });
            }
            o.push_str("],");
        };
        list("cell_heat", &mut self.cells.heat.iter().flatten().map(|h| format!("{h:.2}")));
        list("cell_dogs", &mut self.cells.dogs.iter().map(|n| format!("{n}")));
        let _ = write!(
            o,
            "\"settings\":{{\"auto_open\":{},\"auto_close\":{},\"obstruction_detection\":{},\"hold_s\":{},\
             \"open_percent\":{open_percent:.1},\"open_inches\":{:.1},\"open_counts\":{open},\"expected_travel\":{},\
             \"expected_travel_inches\":{:.2},\"stall_allowance\":{},\"stall_allowance_inches\":{:.3},\
             \"presence_threshold\":{:.2},\"occupied_threshold\":{:.2},\"muted_cells\":{},\"cell_view\":{},\
             \"move_after_power_cut\":{},\"need_arm_sensor\":{}}}}}",
            s.auto_open,
            s.auto_close,
            s.obstruction,
            s.hold_s,
            tenth(-open as f32 / COUNTS_PER_INCH),
            s.expected_travel,
            inches(s.expected_travel),
            s.stall_allowance,
            s.stall_allowance as f32 / COUNTS_PER_INCH,
            s.presence,
            s.occupied,
            s.muted,
            s.view,
            s.move_after_power_cut,
            s.need_arm_sensor,
        );
        o
    }
}
