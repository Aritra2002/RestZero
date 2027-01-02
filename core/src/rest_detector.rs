// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-77a6ef861df42283

//! Rest detection: is the stick *actually* being left alone?
//!
//! This is the safety guard that prevents the auto-calibrator from "learning"
//! a thumb as the new center. A stick counts as at rest only when **all** of
//! these hold continuously for [`RestConfig::hold_ms`]:
//!
//! 1. **Proximity** — every axis is within `proximity` of nominal zero, the
//!    whole correctable drift range (a stick held hard off-center sits far
//!    outside → rejected, even if stable; a stale learned center never
//!    blocks a new drift direction or drift clearing back to zero)
//! 2. **Stability** — per-axis stddev over the recent window is below
//!    `noise_floor` (rejects a moving/wobbling stick)
//! 3. **No buttons** — no buttons/triggers held (rejects "bracing" grips)
//!
//! Condition 1 alone cannot distinguish a *gently held* stick from drift —
//! that ambiguity is handled upstream by the auto-sampler's jump guard.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::calibrator::MAX_CENTER;

fn median3(a: f64, b: f64, c: f64) -> f64 {
    a.max(b.min(c)).min(b.max(c))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RestConfig {
    /// Max |raw| per axis (normalized) that can still be drift rather than a
    /// deliberate push. Covers the whole drift range the calibrator can undo
    /// ([`MAX_CENTER`] plus headroom for noise) — real stick drift is often
    /// 0.2–0.4, not a few percent, and it can point any direction
    /// (vertical-only, diagonal, or change/clear over time).
    pub proximity: f64,
    /// How long all conditions must hold before reporting rest.
    pub hold_ms: u64,
    /// Window over which variance is computed.
    pub stability_window_ms: u64,
    /// Max acceptable stddev (normalized) inside the window. Worn drifting
    /// pots jitter a couple of percent; a genuinely moving stick varies far
    /// more than this over the window, so noisy rest still qualifies.
    pub noise_floor: f64,
}

impl Default for RestConfig {
    fn default() -> Self {
        Self {
            proximity: MAX_CENTER + 0.05,
            hold_ms: 4_000,
            stability_window_ms: 1_500,
            noise_floor: 0.03,
        }
    }
}

#[derive(Debug, Default)]
pub struct RestDetector {
    cfg: RestConfig,
    /// (timestamp_ms, raw_x, raw_y) samples inside the stability window.
    samples: VecDeque<(u64, f64, f64)>,
    /// Previous two raw samples for the one-sample glitch filter.
    hist: [(f64, f64); 2],
    /// When all conditions first became true (hold timer start).
    stable_since: Option<u64>,
    /// Movement of the stick itself, independent of the trigger/button gate.
    moving: bool,
}

impl RestDetector {
    pub fn new(cfg: RestConfig) -> Self {
        Self {
            cfg,
            ..Default::default()
        }
    }

    pub(crate) fn reset(&mut self) {
        self.samples.clear();
        self.stable_since = None;
        self.moving = false;
    }

    pub(crate) fn moving(&self) -> bool {
        self.moving
    }

    pub(crate) fn last_ms(&self) -> Option<u64> {
        self.samples.back().map(|s| s.0)
    }

    /// A gap or an invalid reading discards all earlier evidence of rest.
    pub(crate) fn has_prior_sample(&self) -> bool {
        self.samples.len() >= 2
    }

    /// Feed one sample; returns `true` once rest has been observed for
    /// [`RestConfig::hold_ms`]. `buttons` is true if any button/trigger is
    /// genuinely held (corrected trigger deflection, not drift).
    ///
    /// Proximity is measured from nominal zero rather than the previously
    /// learned center: if drift changes direction or disappears and the pad
    /// returns to zero, the old center must not hide the new resting point.
    pub fn update(&mut self, now_ms: u64, raw: (f64, f64), buttons: bool) -> bool {
        // Validate before the median filter: it can hide a NaN from the
        // detector while the sampler would still collect the raw value.
        if !(-1.0..=1.0).contains(&raw.0) || !(-1.0..=1.0).contains(&raw.1) {
            self.reset();
            return false;
        }
        let window = self.cfg.stability_window_ms;
        if let Some(prev) = self.last_ms() {
            if now_ms < prev || now_ms - prev > window {
                self.reset();
            } else if now_ms == prev {
                // A repeated poll contributes no new evidence. A button
                // event in the same millisecond must still break the hold.
                if buttons {
                    self.stable_since = None;
                }
                return self
                    .stable_since
                    .is_some_and(|t| now_ms - t >= self.cfg.hold_ms);
            }
        }
        // One-sample glitch filter: replace an isolated spike with the
        // median of three consecutive raw samples. Sustained movement
        // passes through one sample later; a lone worn-pot/wireless spike
        // never resets the rest hold (which used to starve auto-calibration
        // whenever spikes recurred faster than the 4 s hold).
        let filtered = if self.samples.is_empty() {
            self.hist = [raw, raw];
            raw
        } else {
            let prev2 = self.hist[0];
            let prev1 = self.hist[1];
            self.hist = [prev1, raw];
            (
                median3(prev2.0, prev1.0, raw.0),
                median3(prev2.1, prev1.1, raw.1),
            )
        };
        self.samples.push_back((now_ms, filtered.0, filtered.1));
        while let Some(&(t, _, _)) = self.samples.front() {
            if now_ms.saturating_sub(t) > window {
                self.samples.pop_front();
            } else {
                break;
            }
        }

        let near = filtered.0.abs() <= self.cfg.proximity && filtered.1.abs() <= self.cfg.proximity;
        let stable = self.stddev_within_floor();
        self.moving = !near || (self.has_prior_sample() && !stable);
        let ok = near && stable && !buttons;

        if !ok {
            self.stable_since = None;
            return false;
        }
        let since = *self.stable_since.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= self.cfg.hold_ms
    }

    /// True while the hold timer is running (conditions currently satisfied).
    pub fn holding(&self) -> bool {
        self.stable_since.is_some()
    }

    fn stddev_within_floor(&self) -> bool {
        if !self.has_prior_sample() {
            return false; // not enough data to judge stability yet
        }
        let nf = self.samples.len() as f64;
        let (mx, my) = {
            let (sx, sy) = self
                .samples
                .iter()
                .fold((0.0, 0.0), |acc, &(_, x, y)| (acc.0 + x, acc.1 + y));
            (sx / nf, sy / nf)
        };
        let (vx, vy) = self.samples.iter().fold((0.0, 0.0), |acc, &(_, x, y)| {
            (acc.0 + (x - mx).powi(2), acc.1 + (y - my).powi(2))
        });
        let sd_x = (vx / nf).sqrt();
        let sd_y = (vy / nf).sqrt();
        sd_x.max(sd_y) <= self.cfg.noise_floor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_MS: u64 = 10; // 100 Hz sampling

    /// Drive the detector with a scripted stream; returns whether it ever
    /// reported rest by `end_ms`.
    fn run(
        cfg: RestConfig,
        end_ms: u64,
        mut sample: impl FnMut(u64) -> ((f64, f64), bool),
    ) -> bool {
        let mut d = RestDetector::new(cfg);
        let mut at_rest = false;
        for t in (0..end_ms).step_by(DT_MS as usize) {
            let (raw, buttons) = sample(t);
            if d.update(t, raw, buttons) {
                at_rest = true;
            }
        }
        at_rest
    }

    #[test]
    fn quiet_centered_stick_becomes_rest() {
        let cfg = RestConfig::default();
        // tiny deterministic jitter well below noise floor
        let f = |t: u64| {
            let j = (t % 40) as f64 / 4000.0 - 0.005;
            ((j, j), false)
        };
        assert!(run(cfg, 8_000, f), "should detect rest");
    }

    #[test]
    fn duplicate_timestamps_cannot_supply_stability_evidence() {
        let mut d = RestDetector::default();
        for _ in 0..100 {
            assert!(!d.update(0, (0.02, 0.0), false));
        }
        assert!(!d.holding(), "only one instant has been observed");
        for t in (10..=5_000).step_by(10) {
            d.update(t, (0.02, 0.0), false);
        }
        assert!(d.update(5_000, (0.02, 0.0), false));
        assert!(
            !d.update(5_000, (0.02, 0.0), true),
            "buttons still interrupt"
        );
    }

    #[test]
    fn invalid_input_breaks_a_hold_even_when_the_median_would_hide_it() {
        for bad in [f64::NAN, f64::INFINITY, -1.2] {
            let mut d = RestDetector::default();
            for t in (0..5_000).step_by(10) {
                d.update(t, (0.02, 0.0), false);
            }
            assert!(!d.update(5_000, (0.02, bad), false));
            assert!(!d.holding());
            assert!(!d.update(5_010, (0.02, 0.0), false));
        }
    }

    #[test]
    fn clock_restart_requires_a_fresh_hold_on_the_new_timeline() {
        let mut d = RestDetector::default();
        for t in (10_000..15_000).step_by(10) {
            d.update(t, (0.02, 0.0), false);
        }
        for t in (0..=4_000).step_by(10) {
            assert!(!d.update(t, (0.02, 0.0), false));
        }
        assert!(d.update(4_010, (0.02, 0.0), false));
    }

    #[test]
    fn not_rest_before_hold_time() {
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let j = (t % 40) as f64 / 4000.0 - 0.005;
            ((j, j), false)
        };
        // just short of the configured hold must NOT count as rest yet
        assert!(!run(cfg, cfg.hold_ms - 500, f), "hold time not honored");
    }

    #[test]
    fn moving_stick_is_not_rest() {
        let cfg = RestConfig::default();
        // slow sweep across the whole range
        let f = |t: u64| ((t as f64 / 4_000.0 - 1.0, 0.0), false);
        assert!(!run(cfg, 8_000, f), "moving stick counted as rest");
    }

    #[test]
    fn held_off_center_stick_is_not_rest() {
        let cfg = RestConfig::default();
        // rock-steady but pushed hard (0.70 away from center — beyond the
        // calibrator's center range; a steady thumb at 0.30 cannot be told
        // apart from large drift and is handled by the jump-persistence guard)
        let f = |_t: u64| ((0.70_f64, 0.70), false);
        assert!(
            !run(cfg, 8_000, f),
            "clearly held stick must not count as rest"
        );
    }

    #[test]
    fn large_steady_drift_counts_as_rest() {
        // 0.32 vertical-only drift (well beyond the old 0.25 gate) must be
        // eligible for auto-recentering, in any direction including diagonal.
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let j = (t % 40) as f64 / 8000.0 - 0.0025;
            ((j, 0.32 + j), false)
        };
        assert!(
            run(cfg, 8_000, f),
            "large steady vertical drift must reach rest"
        );
    }

    #[test]
    fn moderatively_noisy_rest_counts_as_rest() {
        // ±3 % jitter (stddev ≈ 2.1 %) — a worn pot, not a moving stick.
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let n = ((((t / 100) % 5) as i32) - 2) as f64 / 2.0 * 0.03;
            ((0.0, 0.30 + n), false)
        };
        assert!(
            run(cfg, 8_000, f),
            "jittery drifting rest must still be recognized"
        );
    }

    #[test]
    fn button_press_breaks_rest() {
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let j = (t % 40) as f64 / 4000.0 - 0.005;
            let pressed = t >= 3_000; // button held from 3 s onward
            ((j, j), pressed)
        };
        // button held continuously from 3 s → never reaches 5 s of clean rest
        assert!(!run(cfg, 8_000, f), "button held should block rest");
    }

    #[test]
    fn noisy_stick_is_not_rest() {
        let cfg = RestConfig::default();
        // ±4% square-wave noise → stddev ≈ 4% > noise floor 1.5%
        let f = |t: u64| {
            let v = if (t / 100).is_multiple_of(2) {
                0.04
            } else {
                -0.04
            };
            ((v, v), false)
        };
        assert!(!run(cfg, 8_000, f), "noisy stick counted as rest");
    }

    #[test]
    fn rest_interrupted_then_restarts_hold() {
        let cfg = RestConfig::default();
        let mut d = RestDetector::new(cfg);
        // 4 s of rest conditions (just short of hold) → never at rest
        for t in (0..4_000u64).step_by(DT_MS as usize) {
            assert!(!d.update(t, (0.0, 0.0), false));
        }
        // motion resets the hold timer
        for t in (4_000..4_200u64).step_by(DT_MS as usize) {
            assert!(!d.update(t, (0.5, 0.0), false));
        }
        // back to still: hold must restart — no rest until a full fresh hold
        // has passed (motion also has to age out of the stability window),
        // but rest must arrive within hold + window of the motion ending.
        let mut first_rest = None;
        for t in (4_200..15_000u64).step_by(DT_MS as usize) {
            if d.update(t, (0.0, 0.0), false) && first_rest.is_none() {
                first_rest = Some(t);
            }
        }
        let first = first_rest.expect("should detect rest after a fresh full hold");
        let hold = cfg.hold_ms;
        assert!(
            first >= 4_200 + hold,
            "hold did not restart: rest fired at {first}"
        );
        // + one sample for the one-sample glitch filter.
        assert!(
            first <= 4_200 + hold + 1_500 + DT_MS,
            "rest never arrived: {first}"
        );
    }

    #[test]
    fn recurring_single_sample_spikes_do_not_starve_rest() {
        // One isolated spike per second (as a worn pot or flaky wireless
        // link can produce) used to keep resetting the 4 s hold forever.
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let j = (t % 40) as f64 / 8000.0 - 0.0025;
            if t.is_multiple_of(1_000) && t > 0 {
                ((0.9, 0.9), false) // one 10 ms spike
            } else {
                ((0.30 + j, -0.24 - j), false)
            }
        };
        let mut d = RestDetector::new(cfg);
        let mut rests = 0;
        let mut was = false;
        for t in (0..12_000u64).step_by(DT_MS as usize) {
            let (raw, buttons) = f(t);
            let r = d.update(t, raw, buttons);
            if r && !was {
                rests += 1;
            }
            was = r;
        }
        assert!(
            rests >= 1,
            "periodic spikes must not prevent rest detection"
        );
    }

    #[test]
    fn any_direction_and_cleared_drift_counts_as_rest() {
        let cfg = RestConfig::default();
        let f = |t: u64| {
            let j = (t % 40) as f64 / 8000.0 - 0.0025;
            // diagonal drift, then it disappears and the stick returns to 0
            if t < 6_000 {
                ((0.24 + j, -0.31 - j), false)
            } else {
                ((j, -j), false)
            }
        };
        // rest is re-achieved after the transition in either state
        let mut d = RestDetector::new(cfg);
        let mut rests = 0;
        let mut in_rest = false;
        for t in (0..13_000u64).step_by(DT_MS as usize) {
            let (raw, buttons) = f(t);
            let r = d.update(t, raw, buttons);
            if r && !in_rest {
                rests += 1;
            }
            in_rest = r;
        }
        assert!(
            rests >= 2,
            "expected rest for drift and after it cleared, got {rests}"
        );
    }
}
