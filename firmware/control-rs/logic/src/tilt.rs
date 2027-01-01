//! Is the arm swung up, off the panel?

use libm::{acosf, sqrtf};

use crate::since;

const UP_DEG: f32 = 35.0;
const DOWN_DEG: f32 = 20.0; // between the two: no change
const UP_MS: u32 = 1000;
const DOWN_MS: u32 = 2000;
/// Without a believable reading for this long, nobody knows where the arm is.
const OLD_MS: u32 = 3000;

/// The angle between the board now and how it hangs in normal use. Only the angle counts, so it doesn't matter which
/// way the arm swings.
#[derive(Clone, Debug, Default)]
pub struct ArmTilt {
    /// How the board hangs in normal use, mg. `None` = not set: then with its long side level, whichever side is up.
    pub reference: Option<[f32; 3]>,
    /// The smoothed reading, mg.
    pub g: Option<[f32; 3]>,
    pub angle: f32,
    pub up: bool,
    /// Internal: since when it might be changing.
    pub since: u32,
    /// The last believable reading.
    pub heard: Option<u32>,
}

impl ArmTilt {
    /// Whether `up` can be relied on now. Call it often: the clock wraps.
    pub fn sure(&mut self, now: u32) -> bool {
        self.heard = self.heard.filter(|at| since(now, *at) < OLD_MS);
        self.reference.is_some() && self.heard.is_some()
    }

    /// One reading (mg), about every 100 ms.
    pub fn update(&mut self, a: [f32; 3], now: u32) {
        let g = match self.g {
            None => a,
            Some(g) => core::array::from_fn(|i| g[i] + 0.3 * (a[i] - g[i])),
        };
        self.g = Some(g);
        let n = norm(g);
        // Being shaken: say nothing new.
        if !(700.0..=1300.0).contains(&n) {
            self.since = now;
            return;
        }
        self.heard = Some(now);
        let r = self.reference.unwrap_or([if g[0] < 0.0 { -1000.0 } else { 1000.0 }, 0.0, 0.0]);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The board turned by so many degrees, weighing `mg`.
    fn turned(deg: f32, mg: f32) -> [f32; 3] {
        let a = deg.to_radians();
        [mg * libm::sinf(a), 0.0, mg * libm::cosf(a)]
    }

    struct Arm(ArmTilt, u32);

    impl Arm {
        fn new() -> Self {
            Self(ArmTilt { reference: Some(turned(0.0, 1000.0)), ..Default::default() }, u32::MAX - 5000)
        }
        /// How long until it changes its mind, ms.
        fn hold(&mut self, a: [f32; 3], s: u32) -> Option<u32> {
            let (start, up) = (self.1, self.0.up);
            for _ in 0..s * 10 {
                self.1 = self.1.wrapping_add(100);
                self.0.update(a, self.1);
                if self.0.up != up {
                    return Some(since(self.1, start));
                }
            }
            None
        }
    }

    #[test]
    fn up_and_down_again() {
        for side in [1.0, -1.0] {
            let mut arm = Arm::new();
            assert_eq!(arm.hold(turned(0.0, 1000.0), 10), None);
            assert_eq!(arm.hold(turned(side * 33.0, 1000.0), 60), None, "not far enough");
            assert!((1000..2000).contains(&arm.hold(turned(side * 80.0, 1000.0), 10).unwrap()));
            assert!((arm.0.angle - 80.0).abs() < 35.0);
            assert_eq!(arm.hold(turned(side * 22.0, 1000.0), 60), None, "between the two: still up");
            assert!((2000..3500).contains(&arm.hold(turned(side * 5.0, 1000.0), 10).unwrap()));
            assert_eq!(arm.hold(turned(side * 22.0, 1000.0), 60), None, "and still down");
        }
    }

    #[test]
    fn a_short_swing_or_a_shake_is_nothing() {
        let mut arm = Arm::new();
        arm.hold(turned(0.0, 1000.0), 5);
        for _ in 0..20 {
            assert_eq!(arm.hold(turned(60.0, 1000.0), 1), None);
            assert_eq!(arm.hold(turned(0.0, 1000.0), 2), None);
        }
        assert_eq!(arm.hold(turned(80.0, 1500.0), 30), None, "that isn't gravity");
        assert_eq!(arm.hold(turned(80.0, 500.0), 30), None);
        assert_eq!(arm.hold([0.0; 3], 30), None);
    }

    #[test]
    fn a_sensor_gone_quiet_or_mad_is_not_believed() {
        let mut arm = Arm::new();
        assert!(!arm.0.sure(arm.1), "nothing heard yet");
        arm.hold(turned(0.0, 1000.0), 1);
        assert!(arm.0.sure(arm.1.wrapping_add(2900)));
        assert!(!arm.0.sure(arm.1.wrapping_add(3000)));
        assert!(!arm.0.sure(arm.1), "and not again until it says something");
        arm.hold(turned(0.0, 1000.0), 1);
        assert!(arm.0.sure(arm.1));
        arm.hold([0.0; 3], 5);
        assert!(!arm.0.sure(arm.1), "that isn't gravity");
        arm.hold(turned(0.0, 1000.0), 3);
        assert!(arm.0.sure(arm.1));
        arm.0.reference = None;
        assert!(!arm.0.sure(arm.1), "it was never told how the arm hangs");
    }

    #[test]
    fn a_new_board_can_tell_too() {
        // Fitted either way round. Up is what one was seen to say.
        for side in [1.0, -1.0] {
            let mut new = Arm(ArmTilt::default(), 0);
            assert_eq!(new.hold([side * 1013.0, -12.0, -51.0], 10), None);
            assert!(new.hold([2.0, side * 1029.0, -5.0], 10).is_some_and(|_| new.0.up));
            assert!(new.hold([side * 1013.0, -12.0, -51.0], 10).is_some_and(|_| !new.0.up));
        }
    }
}
