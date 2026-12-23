//! Is the arm swung up, off the panel? (`tilt.h`)

use libm::{acosf, sqrtf};

use crate::since;

const UP_DEG: f32 = 35.0;
const DOWN_DEG: f32 = 20.0; // between the two: no change
const UP_MS: u32 = 1000;
const DOWN_MS: u32 = 2000;

/// The angle between the board now and how it hangs in normal use. Only the angle counts, so it doesn't matter which
/// way the arm swings.
#[derive(Clone, Debug, Default)]
pub struct ArmTilt {
    /// How the board hangs in normal use, mg. `None` = not set, and the arm always counts as down.
    pub reference: Option<[f32; 3]>,
    /// The smoothed reading, mg.
    pub g: Option<[f32; 3]>,
    pub angle: f32,
    pub up: bool,
    /// Internal: since when it might be changing.
    pub since: u32,
}

impl ArmTilt {
    /// One reading (mg), about every 100 ms.
    pub fn update(&mut self, a: [f32; 3], now: u32) {
        let g = match self.g {
            None => a,
            Some(g) => core::array::from_fn(|i| g[i] + 0.3 * (a[i] - g[i])),
        };
        self.g = Some(g);
        let n = norm(g);
        // Being shaken: say nothing new.
        let Some(r) = self.reference.filter(|_| (700.0..=1300.0).contains(&n)) else {
            self.since = now;
            return;
        };
        let c = (g[0] * r[0] + g[1] * r[1] + g[2] * r[2]) / (n * norm(r));
        self.angle = acosf(c.clamp(-1.0, 1.0)) * 57.29578;
        let (stays, hold) = if self.up { (self.angle >= DOWN_DEG, DOWN_MS) } else { (self.angle <= UP_DEG, UP_MS) };
        if stays {
            self.since = now;
        } else if since(now, self.since) >= hold {
            self.up = !self.up;
            self.since = now;
        }
    }
}

fn norm(v: [f32; 3]) -> f32 {
    sqrtf(v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
}
