//! Whole-scene drift watch. (`drift.h`)
//!
//! A dog or a person warms a patch; drift warms the whole field. While the doorway reads occupied, three quarters of
//! the pixels warmer than they were when it last read clear can only be drift: the caller then relearns the background.

use crate::{Pixels, since};

const Q: f32 = 0.25; // C. Empty doorway: the quartile stays at ~0
const HOLD_MS: u32 = 60_000;
const A: f32 = 0.2; // per-pixel smoothing, as the detector

#[derive(Clone, Debug, Default)]
pub struct DriftWatch {
    /// The low quartile of the rise over the reference (0 while clear).
    pub q: f32,
    scene: Option<Scene>,
    held_from: Option<u32>,
}

#[derive(Clone, Debug)]
struct Scene {
    smooth: Pixels,
    reference: Pixels,
}

impl DriftWatch {
    /// One frame and whether the doorway reads occupied. True when the background should be relearned.
    pub fn update(&mut self, t: &Pixels, occupied: bool, now: u32) -> bool {
        let scene = match &mut self.scene {
            None => self.scene.insert(Scene { smooth: *t, reference: *t }),
            Some(s) => {
                for (s, t) in s.smooth.iter_mut().zip(t) {
                    *s += A * (t - *s);
                }
                s
            }
        };
        if !occupied {
            scene.reference = scene.smooth;
            self.q = 0.0;
            self.held_from = None;
            return false;
        }
        self.q = low_quartile(core::array::from_fn(|i| scene.smooth[i] - scene.reference[i]));
        if self.q < Q {
            self.held_from = None;
            return false;
        }
        since(now, *self.held_from.get_or_insert(now)) >= HOLD_MS
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The 16th smallest of 64 values.
fn low_quartile(mut v: Pixels) -> f32 {
    *v.select_nth_unstable_by(15, f32::total_cmp).1
}
