// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a65dc7a41c5a9660

//! Full-scale throw learning for sticks and triggers.
//!
//! Recentering removes drift, but a worn pad's physical stop often never
//! reports the nominal maximum (0.90 of range in one direction, a trigger
//! that maxes at 0.94, …). Without correction a full deflection would read
//! as e.g. 90 % output — "sliding the stick doesn't fully go right".
//!
//! The stick's travel is a *circle*, not four separate axes: a full 360°
//! rotation sweeps every direction through the gate's edge, and each
//! direction (X+, X−, Y+, Y−) learns its own largest genuine push. Axis
//! values are then normalized by their own direction's learned stop, which
//! maps any elliptical/offset gate onto the unit circle — cardinals *and*
//! diagonals reach full output.
//!
//! A worn axis can also have a **short throw** on one side (or both): the
//! physical stop never reports more than e.g. 0.5–0.7 of the nominal range
//! (typical for a damaged X gimbal while Y still reaches full). Those
//! pushes never reach [`FULL_MIN`], so the edge path alone would never
//! normalize them. Each direction therefore also keeps a repeated-limit
//! tracker: once the stick has hit the *same* high-water peak on
//! [`PEAK_VISITS`] separate pushes (leaving the peak band in between,
//! with each new peak confirmed on two agreeing frames), that peak is
//! trusted as the physical stop too — down to [`SHORT_FULL_MIN`]. A single
//! held partial deflection stays one visit and is never promoted, and a
//! later, harder push supersedes a smaller peak (values only grow).
//!
//! Learning rules:
//!
//! * values are fed **after** recentering — drift shifts the reachable
//!   region, and only post-recenter values are what gets scaled; learning
//!   from raw would leave a drifted pad short of full output
//! * a frame counts as "at the edge" when the corrected vector magnitude
//!   reaches [`FULL_MIN`] (so diagonal contact at 45° counts too), and an
//!   axis component is only recorded when it itself reaches [`COMP_MIN`]
//!   (so a cardinal push's ~0 wobble on the other axis never becomes a
//!   learned "full" value)
//! * two consecutive edge frames must agree before a value is trusted —
//!   a single glitch frame can never poison a direction
//! * short throws (components in `[SHORT_FULL_MIN, FULL_MIN)`) need the
//!   same peak observed on [`PEAK_VISITS`] distinct pushes; one long hold
//!   or a one-frame glitch can never define the stop
//! * directions grow independently and only ever grow; unlearned
//!   directions pass through untouched (gain 1.0)
//! * results are clamped to `[-1, 1]` / `[0, 1]` — never over-amplified

/// Smallest corrected vector magnitude that counts as being at the edge of
/// the stick's travel. A full 360° rotation crosses this in every
/// direction; rest drift (≤ 0.15) never reaches it.
pub const FULL_MIN: f64 = 0.75;
/// Smallest axis component recorded while at the edge. A cardinal push
/// carries one large component and one near-zero wobble — only the real
/// one may be recorded. Diagonal edge contact carries ≥ `FULL_MIN/√2 ≈
/// 0.53` per axis, safely above this floor.
pub const COMP_MIN: f64 = 0.5;
/// Lowest physical stop the repeated-push tracker will learn. A worn axis
/// that tops out at 35 % of nominal range can still be normalized to full;
/// below this it is noise/not a usable axis.
pub const SHORT_FULL_MIN: f64 = 0.35;
/// Consecutive agreeing edge frames required before a value is committed.
const CONFIRM: u8 = 2;
/// Two consecutive frames must agree within this to count as "same push".
const TOLERANCE: f64 = 0.02;
/// Short-throw repeated-limit tuning:
/// a push counts as "near the peak" within this band,
const PEAK_TOL: f64 = 0.04;
/// leaving this far below the peak ends that push and arms the next one,
const PEAK_LEAVE: f64 = 0.10;
/// distinct pushes to the same peak required before trusting it as the
/// physical stop (one held partial push is never enough),
const PEAK_VISITS: u8 = 3;
/// consecutive agreeing frames needed to adopt a new high-water peak
/// (a one-frame glitch can never poison the limit).
const PEAK_CONFIRM: u8 = 2;
/// Triggers: only a near-maximal pull may be recorded as the physical
/// stop (partial pulls are common, full pulls are not).
pub const TRIGGER_FULL_MIN: f64 = 0.9;
/// Two consecutive near-maximal pull frames required (same rationale as
/// [`CONFIRM`]).
const TRIG_CONFIRM: u8 = 2;
/// …within this agreement tolerance.
const TRIG_TOLERANCE: f64 = 0.02;

/// Per-direction full-scale throw learner for one stick.
///
/// `full` is `[X+, X−, Y+, Y−]` in normalized units; `0` = unlearned for
/// that direction (pure passthrough).
#[derive(Debug, Clone)]
pub struct ThrowLearner {
    full: [f64; 4],
    /// Candidate value awaiting a confirming second frame, per direction.
    cand: [f64; 4],
    /// Consecutive frames the candidate has been seen, per direction.
    streak: [u8; 4],
    /// Confirmed high-water component per direction (short-throw tracker).
    peak: [f64; 4],
    /// Unconfirmed new-peak candidate + its consecutive-frame streak.
    peak_cand: [f64; 4],
    peak_streak: [u8; 4],
    /// Distinct pushes that have reached the current peak.
    visits: [u8; 4],
    /// Left the peak band since the last visit → the next approach counts.
    armed: [bool; 4],
}

impl ThrowLearner {
    /// Restore from a profile. Garbage/non-learned values (`< [SHORT_FULL_MIN]`,
    /// `> 1.0`, non-finite) are treated as unlearned so a bad file can never
    /// amplify mid-travel input.
    pub fn from_profile(v: [f64; 4]) -> Self {
        let ok = |x: f64| {
            if x.is_finite() && (SHORT_FULL_MIN..=1.0).contains(&x) {
                x
            } else {
                0.0
            }
        };
        Self {
            full: [ok(v[0]), ok(v[1]), ok(v[2]), ok(v[3])],
            cand: [0.0; 4],
            streak: [0; 4],
            peak: [0.0; 4],
            peak_cand: [0.0; 4],
            peak_streak: [0; 4],
            visits: [0; 4],
            armed: [false; 4],
        }
    }

    /// Learned values for persistence (`[X+, X−, Y+, Y−]`).
    pub fn values(&self) -> [f64; 4] {
        self.full
    }

    /// Forget everything (profile reset / manual recalibrate).
    pub fn clear(&mut self) {
        self.full = [0.0; 4];
        self.cand = [0.0; 4];
        self.streak = [0; 4];
        self.peak = [0.0; 4];
        self.peak_cand = [0.0; 4];
        self.peak_streak = [0; 4];
        self.visits = [0; 4];
        self.armed = [false; 4];
    }

    /// Feed this frame's **recentered** stick position. Returns `true`
    /// when a direction's learned range grew (→ persist the profile).
    pub fn observe(&mut self, corrected: (f64, f64)) -> bool {
        let (x, y) = corrected;
        let mag = (x * x + y * y).sqrt();
        let at_edge = mag.is_finite() && mag >= FULL_MIN;
        let mut grew = false;
        for (axis, v) in [x, y].into_iter().enumerate() {
            for dir in 0..2 {
                let slot = axis * 2 + dir; // [X+, X−, Y+, Y−]
                let toward = if dir == 0 { v } else { -v };
                if at_edge && toward >= COMP_MIN {
                    // Confirm across two consecutive agreeing frames.
                    let next = if self.streak[slot] > 0
                        && (toward - self.cand[slot]).abs() <= TOLERANCE
                    {
                        self.streak[slot] + 1
                    } else {
                        1
                    };
                    self.cand[slot] = toward;
                    self.streak[slot] = next;
                    if next >= CONFIRM && toward > self.full[slot] {
                        self.full[slot] = toward;
                        grew = true;
                    }
                } else if self.streak[slot] > 0 {
                    self.streak[slot] = 0; // left the edge — start over
                }
                // Short-throw fallback: a worn axis whose stop never
                // reaches the edge is learned from repeated pushes to the
                // same confirmed high-water peak.
                if toward.is_finite() {
                    if let Some(stop) = self.observe_short(slot, toward) {
                        if stop > self.full[slot] {
                            self.full[slot] = stop;
                            grew = true;
                        }
                    }
                }
            }
        }
        grew
    }

    /// Repeated-limit tracker for one direction (`slot`). Returns a newly
    /// trusted short-throw stop once the same confirmed peak has been hit
    /// on [`PEAK_VISITS`] distinct pushes.
    fn observe_short(&mut self, slot: usize, toward: f64) -> Option<f64> {
        let peak = self.peak[slot];
        if toward >= SHORT_FULL_MIN && toward > peak + PEAK_TOL {
            // New high-water candidate: adopt only after two consecutive
            // agreeing frames (a one-frame glitch never sets the limit).
            let streak = if self.peak_streak[slot] > 0
                && (toward - self.peak_cand[slot]).abs() <= PEAK_TOL
            {
                self.peak_streak[slot] + 1
            } else {
                1
            };
            self.peak_cand[slot] = toward;
            self.peak_streak[slot] = streak;
            self.armed[slot] = false; // still inside the pushing motion
            if streak >= PEAK_CONFIRM {
                self.peak[slot] = toward;
                self.visits[slot] = 1;
                self.peak_streak[slot] = 0;
            }
            return None;
        }
        // Any frame not above the candidate band invalidates a pending
        // candidate, so confirmation is strictly consecutive.
        self.peak_streak[slot] = 0;

        if peak < SHORT_FULL_MIN {
            return None;
        }
        if toward >= peak - PEAK_TOL {
            // At the peak. Only a fresh approach (armed by leaving the
            // band) counts as another distinct push.
            if self.armed[slot] {
                self.armed[slot] = false;
                self.visits[slot] = self.visits[slot].saturating_add(1);
                if self.visits[slot] >= PEAK_VISITS {
                    return Some(peak);
                }
            }
        } else if toward < peak - PEAK_LEAVE {
            self.armed[slot] = true;
        }
        None
    }

    /// Normalize a *corrected* axis value by its direction's learned
    /// stop. Unlearned directions pass through; clamped to `[-1, 1]`.
    /// `axis`: 0 = X, 1 = Y.
    pub fn scale(&self, v: f64, axis: usize) -> f64 {
        let f = if v >= 0.0 {
            self.full[axis * 2]
        } else {
            self.full[axis * 2 + 1]
        };
        if f >= SHORT_FULL_MIN {
            (v / f).clamp(-1.0, 1.0)
        } else {
            v
        }
    }
}

/// Per-trigger full-pull throw learner. Fed the **rest-corrected**
/// deflection so learning and scaling operate in the same space (a full
/// pull then scales to exactly 1.0 whatever the rest baseline was).
#[derive(Debug, Clone)]
pub struct TriggerThrow {
    full: f64,
    cand: f64,
    streak: u8,
}

impl TriggerThrow {
    /// Restore from a profile; values below [`TRIGGER_FULL_MIN`] are
    /// treated as unlearned (they can only be partial pulls or garbage).
    pub fn new(full: f64) -> Self {
        Self {
            full: if full.is_finite() && full >= TRIGGER_FULL_MIN {
                full
            } else {
                0.0
            },
            cand: 0.0,
            streak: 0,
        }
    }

    pub fn values(&self) -> f64 {
        self.full
    }

    pub fn clear(&mut self) {
        *self = Self::new(0.0);
    }

    /// Record a near-maximal pull; two consecutive agreeing frames are
    /// required (a single glitch frame can't poison the range). Returns
    /// `true` when the learned value grew (→ persist).
    pub fn observe(&mut self, corrected: f64) -> bool {
        if !corrected.is_finite() || corrected < TRIGGER_FULL_MIN {
            self.streak = 0;
            return false;
        }
        let next = if self.streak > 0 && (corrected - self.cand).abs() <= TRIG_TOLERANCE {
            self.streak + 1
        } else {
            1
        };
        self.cand = corrected;
        self.streak = next;
        if next >= TRIG_CONFIRM && corrected > self.full {
            self.full = corrected;
            return true;
        }
        false
    }
}

/// Normalize a corrected trigger deflection by its learned full pull.
/// Unlearned (`0` / below [`TRIGGER_FULL_MIN`]) passes through;
/// clamped to `[0, 1]`.
pub fn scale_trigger(corrected: f64, full: f64) -> f64 {
    if full >= TRIGGER_FULL_MIN {
        (corrected / full).clamp(0.0, 1.0)
    } else {
        corrected.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_learn_independently() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // cardinal +X, two agreeing frames → committed
        assert!(!t.observe((0.9, 0.0)));
        assert!(t.observe((0.9, 0.0)));
        assert!((t.values()[0] - 0.9).abs() < 1e-12);
        assert_eq!(t.values()[1], 0.0, "-X untouched");
        // −X (full throw) + +Y learn on their own
        assert!(!t.observe((-1.0, 0.85)));
        assert!(t.observe((-1.0, 0.85)));
        let v = t.values();
        assert!((v[1] - 1.0).abs() < 1e-12);
        assert!((v[2] - 0.85).abs() < 1e-12);
        // never shrinks
        assert!(!t.observe((0.5, 0.0)));
        assert!(!t.observe((0.5, 0.0)));
        assert!((t.values()[0] - 0.9).abs() < 1e-12);
    }

    #[test]
    fn movement_below_threshold_never_learns() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // 0.74 magnitude is ordinary travel, not the edge
        assert!(!t.observe((0.74, 0.0)));
        assert!(!t.observe((0.74, 0.0)));
        assert_eq!(t.values(), [0.0; 4]);
        // at the edge but the other axis is only wobble → +X records,
        // the wobble never does
        assert!(!t.observe((0.9, 0.05))); // first frame: candidate only
        assert!(t.observe((0.9, 0.05))); // second frame: +X commits
        let v = t.values();
        assert!((v[0] - 0.9).abs() < 1e-12, "+X recorded");
        assert_eq!(v[2], 0.0, "wobble on +Y must not be learned");
        assert_eq!(v[3], 0.0, "wobble on −Y must not be learned");
    }

    #[test]
    fn diagonal_edge_contact_counts() {
        // A circular gate reaches ~0.707 per axis at 45° — magnitude is
        // full, so both components must be learnable there.
        let iso = 1.0 / 2.0_f64.sqrt();
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        assert!(!t.observe((iso * 0.95, iso * 0.95)));
        assert!(t.observe((iso * 0.95, iso * 0.95)));
        let v = t.values();
        assert!(v[0] > 0.6 && v[2] > 0.6, "diagonal components learned: {v:?}");
    }

    #[test]
    fn single_glitch_frame_never_poisons_a_direction() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // one stray frame at 0.99, then back to rest
        assert!(!t.observe((0.99, 0.0)));
        assert!(!t.observe((0.0, 0.0)));
        assert!(!t.observe((0.99, 0.0)));
        assert!(!t.observe((0.0, 0.0)));
        assert_eq!(t.values(), [0.0; 4], "no confirmation → nothing learned");
        // a real push (two agreeing frames) still learns afterwards
        assert!(!t.observe((0.9, 0.0)));
        assert!(t.observe((0.9, 0.0)));
        assert!((t.values()[0] - 0.9).abs() < 1e-12);
    }

    #[test]
    fn scale_restores_full_throw_per_direction() {
        let t = ThrowLearner::from_profile([0.9, 1.0, 0.0, 0.0]);
        assert!((t.scale(0.9, 0) - 1.0).abs() < 1e-12);
        assert!((t.scale(-1.0, 0) + 1.0).abs() < 1e-12);
        // unlearned Y passes through untouched
        assert_eq!(t.scale(0.5, 1), 0.5);
        // never over-amplifies past the clamp
        assert_eq!(t.scale(1.0, 0), 1.0); // 1.0/0.9 → clamped
        assert_eq!(t.scale(-1.0, 0), -1.0);
        // garbage profile values are ignored, not amplified
        let bad = ThrowLearner::from_profile([0.2, f64::NAN, 0.9, 0.0]);
        assert_eq!(bad.scale(0.2, 0), 0.2, "below COMP_MIN → passthrough");
        assert!(bad.scale(0.9, 1).abs() <= 1.0);
    }

    #[test]
    fn profile_roundtrip() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        t.observe((0.9, -0.85));
        t.observe((0.9, -0.85));
        let v = t.values();
        let back = ThrowLearner::from_profile(v);
        assert_eq!(back.values(), v);
    }

    fn press(t: &mut ThrowLearner, x: f64, y: f64) -> bool {
        let a = t.observe((x, y));
        let b = t.observe((x, y));
        t.observe((0.0, 0.0));
        a || b
    }

    #[test]
    fn short_throw_learns_after_repeated_pushes() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // A worn +X stop at 0.62 (never reaches FULL_MIN 0.75).
        assert!(!press(&mut t, 0.62, 0.0)); // 1st push: peak only
        assert!(!press(&mut t, 0.62, 0.0)); // 2nd push
        assert_eq!(t.values()[0], 0.0, "not trusted before 3 distinct pushes");
        assert!(press(&mut t, 0.62, 0.0)); // 3rd push commits
        assert!((t.values()[0] - 0.62).abs() < 1e-12);
        assert!((t.scale(0.62, 0) - 1.0).abs() < 1e-12, "full push → 1.0");
        assert!((t.scale(0.31, 0) - 0.5).abs() < 1e-12, "half stays proportional");
        assert!((t.scale(-0.62, 0) + 0.62).abs() < 1e-12, "−X untouched");
        // Short −X stop at 0.55, learned independently.
        assert!(!press(&mut t, -0.55, 0.0));
        assert!(!press(&mut t, -0.55, 0.0));
        assert!(press(&mut t, -0.55, 0.0));
        assert!((t.values()[1] - 0.55).abs() < 1e-12);
        assert!((t.scale(-0.55, 0) + 1.0).abs() < 1e-12);
        // Short Y as well (both axes go through the same path).
        assert!(!press(&mut t, 0.0, 0.48));
        assert!(!press(&mut t, 0.0, 0.48));
        assert!(press(&mut t, 0.0, 0.48));
        assert!((t.values()[2] - 0.48).abs() < 1e-12);
        assert!((t.scale(0.48, 1) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn single_long_hold_is_not_a_short_throw() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // Holding a partial 0.5 for 200 frames is still one visit — never full.
        for _ in 0..200 {
            assert!(!t.observe((0.5, 0.0)));
        }
        assert_eq!(t.values(), [0.0; 4]);
        assert_eq!(t.scale(0.5, 0), 0.5);
    }

    #[test]
    fn short_throw_glitch_never_poisons_the_limit() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        // A one-frame stray at 0.72 must not become the high-water mark.
        assert!(!t.observe((0.72, 0.0)));
        assert!(!t.observe((0.0, 0.0)));
        // The real stop is 0.55; three genuine pushes learn it, not 0.72.
        assert!(!press(&mut t, 0.55, 0.0));
        assert!(!press(&mut t, 0.55, 0.0));
        assert!(press(&mut t, 0.55, 0.0));
        assert!((t.values()[0] - 0.55).abs() < 1e-12);
    }

    #[test]
    fn short_throw_respects_floor_and_grows_only() {
        // Below SHORT_FULL_MIN repeated pushes never define a stop.
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        for _ in 0..6 {
            assert!(!press(&mut t, 0.30, 0.0));
        }
        assert_eq!(t.values(), [0.0; 4]);

        // A later, harder push supersedes a smaller confirmed peak.
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        assert!(!press(&mut t, 0.50, 0.0));
        assert!(!press(&mut t, 0.50, 0.0));
        assert!(press(&mut t, 0.50, 0.0));
        assert!((t.values()[0] - 0.50).abs() < 1e-12);
        // …pushed to 0.90, the normal edge path raises the range
        assert!(!t.observe((0.90, 0.0)));
        assert!(t.observe((0.90, 0.0)));
        assert!((t.values()[0] - 0.90).abs() < 1e-12);
        // smaller pushes never shrink the learned range
        for _ in 0..4 {
            press(&mut t, 0.60, 0.0);
        }
        assert!((t.values()[0] - 0.90).abs() < 1e-12);
    }

    #[test]
    fn short_throw_survives_profile_roundtrip() {
        let mut t = ThrowLearner::from_profile([0.0; 4]);
        press(&mut t, 0.45, 0.0);
        press(&mut t, 0.45, 0.0);
        assert!(press(&mut t, 0.45, 0.0));
        assert!((t.values()[0] - 0.45).abs() < 1e-12);
        let back = ThrowLearner::from_profile(t.values());
        assert_eq!(back.values(), t.values());
        assert!((back.scale(0.45, 0) - 1.0).abs() < 1e-12);
        // out-of-range / non-finite profile values are ignored
        let bad = ThrowLearner::from_profile([0.2, 0.34, f64::NAN, 1.5]);
        assert_eq!(bad.values(), [0.0; 4]);
    }

    #[test]
    fn trigger_learning_respects_threshold_and_confirmation() {
        let mut t = TriggerThrow::new(0.0);
        assert!(!t.observe(0.89));
        assert!(!t.observe(0.89));
        assert_eq!(t.values(), 0.0);
        assert!(!t.observe(0.94)); // first frame: not yet confirmed
        assert_eq!(t.values(), 0.0);
        assert!(t.observe(0.94)); // second agreeing frame commits
        assert!((t.values() - 0.94).abs() < 1e-12);
        // partial pulls never move it
        assert!(!t.observe(0.5));
        assert!(!t.observe(0.5));
        assert!((t.values() - 0.94).abs() < 1e-12);
        // glitch frame mid-pull can't poison it either
        assert!(!t.observe(1.0));
        assert!(!t.observe(0.0));
        assert!((t.values() - 0.94).abs() < 1e-12);
    }

    #[test]
    fn trigger_scale_is_exact_after_learning() {
        // rest-corrected deflection space: a full pull scales to exactly 1
        let mut t = TriggerThrow::new(0.0);
        t.observe(0.94);
        t.observe(0.94);
        assert!((scale_trigger(0.94, t.values()) - 1.0).abs() < 1e-12);
        assert!((scale_trigger(0.47, t.values()) - 0.5).abs() < 1e-12);
        // unlearned trigger passes through (and never emits >1)
        assert_eq!(scale_trigger(0.7, 0.0), 0.7);
        assert_eq!(scale_trigger(1.4, 0.0), 1.0);
        // garbage profile full is ignored
        assert_eq!(scale_trigger(0.5, 0.4), 0.5);
    }

    #[test]
    fn clear_forgets_everything() {
        let mut t = ThrowLearner::from_profile([0.9, 0.9, 0.9, 0.9]);
        t.clear();
        assert_eq!(t.values(), [0.0; 4]);
        let mut g = TriggerThrow::new(0.95);
        g.clear();
        assert_eq!(g.values(), 0.0);
    }
}
