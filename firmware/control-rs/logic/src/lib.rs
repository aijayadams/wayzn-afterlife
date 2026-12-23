//! The door's logic without any hardware, ported from `firmware/control/src`. The C++ stays the reference:
//! the `against-cpp` crate runs both on the same inputs and compares every output.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod board;
pub mod button;
pub mod clock;
pub mod control;
pub mod detector;
pub mod door;
pub mod doorway;
pub mod drift;
pub mod http;
pub mod keep;
pub mod key;
pub mod matter;
pub mod mdns;
pub mod motion;
pub mod record;
pub mod settings;
pub mod setup;
pub mod status;
pub mod tilt;

/// One Grid-EYE frame, or one value per pixel: 8 x 8, row by row, in degrees C.
pub type Pixels = [f32; 64];

/// Milliseconds or microseconds from `earlier` to `now`, on a counter that wraps.
pub const fn since(now: u32, earlier: u32) -> u32 {
    now.wrapping_sub(earlier)
}
