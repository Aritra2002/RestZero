// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-fed3a2b664d10621

//! Auto-recalibration state machine.
//!
//! ```text
//! TRACKING ──(rest held)──▶ SAMPLING ──(window elapsed)──▶ commit
//!    ▲                        │
//!    └──(motion / button)─────┘
//! ```
//!
//! The sampler runs continuously for the lifetime of the controller: whenever
//! the stick settles at a new resting point — drift appearing, changing
//! direction, clearing back to true zero, or a diagonal offset — the rest
//! detector and sampling window re-measure it automatically.
//!
//! Commit guardrails (in order):
//!
//! 1. **min samples** — a nearly-empty window is not a measurement
//! 2. **cumulative cap** — center never moves beyond ±[`AutoConfig::cumulative_max`]
//!    (the calibrator's full [`crate::calibrator::MAX_CENTER`] range, so real
//!    drift of any size/direction the calibrator can undo is auto-fixed, and
//!    manual recalibration is never clamped back / overwritten by the sampler)
//! 3. **jump guard** — a single update may move at most
//!    [`AutoConfig::jump_max`]; larger proposals are *rejected as a bump* on
//!    the first occurrence, but **accepted if the next window proposes
//!    essentially the same value again** (persisted = real drift, not a bump).
//!    This is what makes drift changes and drift clearing converge instead of
//!    sticking at an old center.
//! 4. **min interval** — at most one update per
//!    [`AutoConfig::min_interval_ms`]
//! 5. **no-op suppression** — an unchanged resting median does not emit a
//!    redundant update (so repeated rest windows never churn the profile).

use crate::calibrator::MAX_CENTER;
use crate::rest_detector::{RestConfig, RestDetector};
use serde::{Deserialize, Serialize};

/// Difference below which a proposed center is considered unchanged.
const CENTER_EPSILON: f64 = 0.002;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AutoConfig {
    /// Sampling window length once rest is confirmed.
    pub window_ms: u64,
    /// Minimum time between committed updates.
    pub min_interval_ms: u64,
    /// Max center movement per accepted update (normalized).
    pub jump_max: f64,
    /// Absolute cap on |center| (normalized) — the calibrator's own hard
    /// limit [`MAX_CENTER`], so automatic recentering can undo any drift the
    /// calibrator can (both axes, any direction) and manual recalibrate is
    /// never clamped back down by a later auto-commit.
    pub cumulative_max: f64,
    /// Minimum samples in a window before it can be committed.
    pub min_samples: usize,
}

impl Default for AutoConfig {
    fn default() -> Self {
        Self {
            window_ms: 2_000,
            min_interval_ms: 3_000,
            jump_max: 0.05,
            cumulative_max: MAX_CENTER,
            min_samples: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Tracking,
    Sampling { started_ms: u64 },
}

/// Outcome of feeding one sample to the auto-sampler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Normal operation, nothing notable.
    Idle,
    /// At rest, but too soon since the last update.
    Cooldown { ms_left: u64 },
    /// Rest confirmed; sampling window opened.
    RestDetected,
    /// Sampling window in progress.
    Sampling,
    /// Sampling aborted (motion or button during the window).
    Interrupted,
    /// A new center was committed.
    Updated { old: (f64, f64), new: (f64, f64) },
    /// Proposal refused by a guardrail.
    Rejected { reason: Reject },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reject {
    /// Window held fewer than `min_samples` samples.
    TooFewSamples(usize),
    /// Proposal moved more than `jump_max`; a matching proposal in the next
    /// window will be accepted as genuine drift.
    Jump { proposed: (f64, f64), max_step: f64 },
}

#[derive(Debug)]
pub struct AutoSampler {
    cfg: AutoConfig,
    rest: RestDetector,
    phase: Phase,
    /// Raw normalized samples collected inside the current window.
    buf: Vec<(f64, f64)>,
    /// Current applied center estimate (normalized).
    center: (f64, f64),
    /// Timestamp of last committed update.
    last_update_ms: Option<u64>,
    /// Previous jump-rejected proposal and when it was first proposed, for
    /// persistence detection. A rejected proposal survives motion/button
    /// interruptions so a noisy controller that is briefly handled between
    /// windows can still confirm a large drift; it expires after
    /// [`PENDING_TTL_MS`] so a long-forgotten bump cannot be mistaken for a
    /// later drift.
    pending: Option<(f64, f64, u64)>,
}

/// How long a jump-rejected proposal remains eligible for persistence
/// confirmation (milliseconds).
const PENDING_TTL_MS: u64 = 30_000;

impl AutoSampler {
    pub fn new(mut cfg: AutoConfig, rest_cfg: RestConfig) -> Self {
        // Invalid floating-point bounds would bypass the jump check or
        // panic in clamp. Keep the sampler within the calibrator's range.
        if !(0.0..=MAX_CENTER).contains(&cfg.cumulative_max) {
            cfg.cumulative_max = MAX_CENTER;
        }
        if !cfg.jump_max.is_finite() || cfg.jump_max < 0.0 {
            cfg.jump_max = AutoConfig::default().jump_max;
        }
        Self {
            cfg,
            rest: RestDetector::new(rest_cfg),
            phase: Phase::Tracking,
            buf: Vec::new(),
            center: (0.0, 0.0),
            last_update_ms: None,
            pending: None,
        }
    }

    pub fn center(&self) -> (f64, f64) {
        self.center
    }

    pub(crate) fn moving(&self) -> bool {
        self.rest.moving()
    }

    /// Force a center (e.g. loading a saved profile). Clears transient state.
    pub fn set_center(&mut self, center: (f64, f64)) {
        let c = self.cfg.cumulative_max;
        let clean = |v: f64| if v.is_finite() { v.clamp(-c, c) } else { 0.0 };
        self.center = (clean(center.0), clean(center.1));
        self.rest.reset();
        self.last_update_ms = None;
        self.pending = None;
        self.buf.clear();
        self.phase = Phase::Tracking;
    }

    /// Feed one raw normalized sample. `buttons` = any button/trigger held
    /// (corrected trigger deflection, so trigger drift is not "held").
    pub fn push(&mut self, now_ms: u64, raw: (f64, f64), buttons: bool) -> Event {
        let prev = self.rest.last_ms();
        if prev.or(self.last_update_ms).is_some_and(|t| now_ms < t) {
            self.last_update_ms = None;
        }
        if !self.rest.update(now_ms, raw, buttons) {
            // A recent proposal survives brief motion/buttons. It cannot
            // confirm an observation on a new timeline or after data loss.
            if !self.rest.has_prior_sample()
                || self
                    .pending
                    .is_some_and(|(_, _, at)| now_ms.saturating_sub(at) > PENDING_TTL_MS)
            {
                self.pending = None;
            }
            if self.phase == Phase::Tracking {
                return Event::Idle;
            }
            self.phase = Phase::Tracking;
            self.buf.clear();
            return Event::Interrupted;
        }
        // Multiple events within one millisecond cannot fill a window or
        // overweight a single instant in the median.
        if prev == Some(now_ms) {
            return match self.phase {
                Phase::Tracking => Event::Idle,
                Phase::Sampling { .. } => Event::Sampling,
            };
        }
        match self.phase {
            Phase::Tracking => {
                if let Some(t) = self.last_update_ms {
                    let elapsed = now_ms.saturating_sub(t);
                    if elapsed < self.cfg.min_interval_ms {
                        return Event::Cooldown {
                            ms_left: self.cfg.min_interval_ms - elapsed,
                        };
                    }
                }
                self.phase = Phase::Sampling { started_ms: now_ms };
                self.buf.clear();
                self.buf.push(raw);
                Event::RestDetected
            }
            Phase::Sampling { started_ms } => {
                self.buf.push(raw);
                if now_ms.saturating_sub(started_ms) < self.cfg.window_ms {
                    return Event::Sampling;
                }
                self.commit(now_ms)
            }
        }
    }

    fn commit(&mut self, now_ms: u64) -> Event {
        self.phase = Phase::Tracking;
        let n = self.buf.len();
        if n < self.cfg.min_samples {
            self.buf.clear();
            return Event::Rejected {
                reason: Reject::TooFewSamples(n),
            };
        }

        let mut xs = Vec::with_capacity(n);
        let mut ys: Vec<f64> = Vec::with_capacity(n);
        for &(x, y) in &self.buf {
            xs.push(x);
            ys.push(y);
        }
        self.buf.clear();

        let c = self.cfg.cumulative_max;
        let proposed = (
            crate::median(xs).clamp(-c, c),
            crate::median(ys).clamp(-c, c),
        );
        let (cx, cy) = self.center;
        let jumped = (proposed.0 - cx).abs() > self.cfg.jump_max
            || (proposed.1 - cy).abs() > self.cfg.jump_max;

        if jumped {
            // Persistence: if the previous rejection (within the TTL)
            // proposed ≈ the same value, this is real (slow) drift, not a
            // momentary bump. Motion/button interruptions do not erase it.
            let persisted = self.pending.is_some_and(|(px, py, at)| {
                now_ms.saturating_sub(at) <= PENDING_TTL_MS
                    && (px - proposed.0).abs() <= self.cfg.jump_max
                    && (py - proposed.1).abs() <= self.cfg.jump_max
            });
            if !persisted {
                self.pending = Some((proposed.0, proposed.1, now_ms));
                return Event::Rejected {
                    reason: Reject::Jump {
                        proposed,
                        max_step: self.cfg.jump_max,
                    },
                };
            }
        } else if (proposed.0 - cx).abs() <= CENTER_EPSILON
            && (proposed.1 - cy).abs() <= CENTER_EPSILON
        {
            // Resting at the already-learned center: no state change and no
            // profile write storm.
            self.pending = None;
            return Event::Idle;
        }

        self.pending = None;
        self.last_update_ms = Some(now_ms);
        let old = self.center;
        self.center = proposed;
        Event::Updated { old, new: proposed }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rest_detector::RestConfig;

    const DT: u64 = 10; // 100 Hz

    fn sampler() -> AutoSampler {
        AutoSampler::new(AutoConfig::default(), RestConfig::default())
    }

    /// Feed a constant (noisy) stream for `ms`, returning all events.
    fn feed(s: &mut AutoSampler, start: u64, ms: u64, value: f64, buttons: bool) -> Vec<Event> {
        let mut out = Vec::new();
        for t in (start..start + ms).step_by(DT as usize) {
            let jitter = ((t % 37) as f64) / 3_700.0 - 0.005; // ±0.5%
            out.push(s.push(t, (value + jitter, value - jitter), buttons));
        }
        out
    }

    fn feed_xy(s: &mut AutoSampler, start: u64, ms: u64, x: f64, y: f64) -> Vec<Event> {
        let mut out = Vec::new();
        for t in (start..start + ms).step_by(DT as usize) {
            let jitter = ((t % 37) as f64) / 3_700.0 - 0.005;
            out.push(s.push(t, (x + jitter, y - jitter), false));
        }
        out
    }

    fn last_update(events: &[Event]) -> Option<(f64, f64)> {
        events.iter().rev().find_map(|e| match e {
            Event::Updated { new, .. } => Some(*new),
            _ => None,
        })
    }

    #[test]
    fn steady_small_drift_is_corrected() {
        let mut s = sampler();
        // 0.03 drift: rest hold + window → first update ≈ 6 s
        let ev = feed(&mut s, 0, 12_000, 0.03, false);
        let new = last_update(&ev).expect("expected an update");
        assert!((new.0 - 0.03).abs() < 0.01, "center_x = {}", new.0);
        assert!((new.1 - 0.03).abs() < 0.01, "center_y = {}", new.1);
        assert!(s.center().0.abs() > 0.02);
    }

    #[test]
    fn no_update_while_being_used() {
        let mut s = sampler();
        // moving stick the whole time → never rests
        let mut evs = Vec::new();
        for t in (0..20_000u64).step_by(DT as usize) {
            let v = ((t % 1_000) as f64) / 1_000.0 - 0.5;
            evs.push(s.push(t, (v, -v), false));
        }
        assert!(
            !evs.iter().any(|e| matches!(e, Event::Updated { .. })),
            "must not recalibrate a moving stick"
        );
        assert_eq!(s.center(), (0.0, 0.0));
    }

    #[test]
    fn buttons_block_update() {
        let mut s = sampler();
        let ev = feed(&mut s, 0, 20_000, 0.03, true);
        assert!(!ev.iter().any(|e| matches!(e, Event::Updated { .. })));
    }

    #[test]
    fn min_interval_enforced() {
        let cfg = AutoConfig {
            window_ms: 1_000,
            min_interval_ms: 6_000,
            ..Default::default()
        };
        let rest = RestConfig {
            hold_ms: 1_000,
            stability_window_ms: 200,
            ..Default::default()
        };
        let mut s = AutoSampler::new(cfg, rest);
        // First update lands ~2 s in.
        let ev1 = feed_xy(&mut s, 0, 3_000, 0.02, 0.02);
        assert!(last_update(&ev1).is_some(), "first update expected");
        // Change to 0.12: rest re-acquires quickly, but cooldown blocks the
        // commit until 6 s after the first update.
        let ev2 = feed_xy(&mut s, 3_000, 5_500, 0.12, 0.12);
        assert!(
            !ev2.iter().any(|e| matches!(e, Event::Updated { .. })),
            "second update before min_interval: {ev2:?}"
        );
        assert!(
            ev2.iter().any(|e| matches!(e, Event::Cooldown { .. })),
            "expected cooldown events: {ev2:?}"
        );
        let ev3 = feed_xy(&mut s, 8_500, 3_000, 0.12, 0.12);
        let new = last_update(&ev3).expect("update expected after interval");
        assert!((new.0 - 0.12).abs() < 0.01, "got {new:?}");
    }

    #[test]
    fn huge_jump_rejected_then_persisted_drift_accepted() {
        let mut s = sampler();
        // Exactly one sampling window at 0.06 (> jump_max 0.05): rest hold
        // 4 s + window 2 s → rejection at ~6 s; stop before the next window.
        let ev1 = feed(&mut s, 0, 7_000, 0.06, false);
        assert!(
            ev1.iter().any(|e| matches!(
                e,
                Event::Rejected {
                    reason: Reject::Jump { .. }
                }
            )),
            "expected jump rejection, got: {ev1:?}"
        );
        assert_eq!(s.center(), (0.0, 0.0), "center must not move on rejection");

        // Same position again (persisted) → accepted as real drift.
        let ev2 = feed(&mut s, 7_000, 8_000, 0.06, false);
        let new = last_update(&ev2).expect("persisted drift must be accepted");
        assert!((new.0 - 0.06).abs() < 0.01, "got {new:?}");
    }

    #[test]
    fn one_off_bump_never_commits() {
        let mut s = sampler();
        // Bump to 0.30 long enough for one sampling window (rest 4 s +
        // window 2 s = ~6 s) then back to true rest at 0. The pending bump
        // is abandoned when rest restarts instead of being confirmed.
        let mut ev = feed(&mut s, 0, 6_500, 0.30, false);
        ev.extend(feed(&mut s, 6_500, 16_000, 0.0, false));
        assert!(
            ev.iter().any(|e| matches!(
                e,
                Event::Rejected {
                    reason: Reject::Jump { .. }
                }
            )),
            "the bump should have been jump-rejected first: {ev:?}"
        );
        assert!(
            !ev.iter()
                .any(|e| matches!(e, Event::Updated { new, .. } if new.0.abs() > 0.05)),
            "bump must not be learned as center: {ev:?}"
        );
        assert!(s.center().0.abs() <= 0.01, "center = {}", s.center().0);
    }

    #[test]
    fn cumulative_cap_clamps_extreme_drift() {
        let mut s = sampler();
        // Position 0.54: still inside rest proximity (0.55) so sampling fires;
        // beyond cumulative_max (= calibrator's MAX_CENTER 0.5) so the
        // proposal must clamp to 0.5. Residual 0.04 stays inside the 0.08
        // deadzone → games see no drift at all.
        let mut ev = feed(&mut s, 0, 14_000, 0.54, false);
        ev.extend(feed(&mut s, 14_000, 6_000, 0.54, false));
        let new = last_update(&ev).expect("clamped update expected");
        assert!(
            (new.0 - 0.5).abs() < 1e-9,
            "must clamp to cap, got {}",
            new.0
        );
        assert!(new.0 <= 0.5 + 1e-12);
    }

    #[test]
    fn large_drift_is_learned_automatically_in_any_direction() {
        // Real worn-stick drift is routinely 0.2–0.4, not just a few
        // percent — and it is not always left/right, it can be vertical
        // only, negative, or diagonal. Every direction must auto-recenter.
        for (dx, dy) in [
            (0.30, 0.0),
            (0.0, 0.32),
            (0.0, -0.30),
            (-0.24, 0.32),
            (0.26, -0.26),
            (0.45, 0.0),
        ] {
            let mut s = sampler();
            let mut new = None;
            for t in (0..20_000u64).step_by(DT as usize) {
                let jitter = (((t % 37) as f64) / 3_700.0 - 0.005) * 0.5;
                if let Event::Updated { new: n, .. } = s.push(t, (dx + jitter, dy - jitter), false)
                {
                    new = Some(n);
                }
            }
            let new = new.unwrap_or_else(|| panic!("drift ({dx}, {dy}) was never learned"));
            assert!(
                (new.0 - dx).abs() < 0.01 && (new.1 - dy).abs() < 0.01,
                "drift ({dx}, {dy}) learned as {new:?}"
            );
        }
    }

    #[test]
    fn drift_change_to_opposite_direction_is_learned() {
        // Once one direction's drift was learned, new drift far on the
        // opposite side of the plane must still be recognized and learned
        // (the old rest detector compared raw against the stale center and
        // rejected anything more than 0.55 away from it).
        let mut s = sampler();
        let ev = feed_xy(&mut s, 0, 16_000, 0.45, -0.25);
        let first = last_update(&ev).expect("initial drift learned");
        assert!((first.0 - 0.45).abs() < 0.01 && (first.1 + 0.25).abs() < 0.01);

        let ev2 = feed_xy(&mut s, 16_000, 20_000, -0.45, 0.25);
        let second = last_update(&ev2).expect("opposite drift learned");
        assert!(
            (second.0 + 0.45).abs() < 0.01 && (second.1 - 0.25).abs() < 0.01,
            "opposite drift learned as {second:?}"
        );
    }

    #[test]
    fn drift_clearing_recenters_back_to_zero() {
        // After large diagonal drift has been learned, the stick going back
        // to true zero must automatically recalibrate the center back.
        let mut s = sampler();
        let ev = feed_xy(&mut s, 0, 16_000, 0.28, -0.34);
        let drifted = last_update(&ev).expect("drift learned");
        assert!((drifted.0 - 0.28).abs() < 0.01 && (drifted.1 + 0.34).abs() < 0.01);

        let ev2 = feed_xy(&mut s, 16_000, 20_000, 0.0, 0.0);
        let cleared = last_update(&ev2).expect("cleared drift must recenter");
        assert!(
            cleared.0.abs() < 0.01 && cleared.1.abs() < 0.01,
            "cleared drift recentered as {cleared:?}"
        );
    }

    #[test]
    fn unchanged_rest_does_not_spam_updates() {
        let mut s = sampler();
        let _ = feed_xy(&mut s, 0, 12_000, 0.08, -0.12);
        let ev = feed_xy(&mut s, 12_000, 16_000, 0.08, -0.12);
        assert!(
            !ev.iter().any(|e| matches!(e, Event::Updated { .. })),
            "unchanged rest should not emit redundant updates: {ev:?}"
        );
    }

    #[test]
    fn noisy_large_drift_is_still_rest() {
        // A worn pot that drifts also jitters (~2 % stddev), which used to
        // trip the 1.5 % stability floor and prevent auto-fix forever.
        let mut s = sampler();
        let mut new = None;
        let noise = |t: u64| {
            ((((t / 30) % 5) as f64) - 2.0) / 2.0 * 0.03 // −0.03..+0.03, 5 steps
        };
        for t in (0..20_000u64).step_by(DT as usize) {
            if let Event::Updated { new: n, .. } = s.push(t, (0.0, 0.30 + noise(t)), false) {
                new = Some(n);
            }
        }
        let new = new.expect("noisy drift must still be recognized as rest");
        assert!(
            (new.1 - 0.30).abs() < 0.025,
            "noisy drift center y = {} (want ≈ 0.30)",
            new.1
        );
        assert!(new.0.abs() < 0.01, "x must stay centered, got {}", new.0);
    }

    #[test]
    fn set_center_loads_profile_and_clears_transient() {
        let mut s = sampler();
        s.set_center((0.1, -0.05));
        assert_eq!(s.center(), (0.1, -0.05));
        // full-drift centers survive untouched (used to be clamped to 0.15)
        s.set_center((0.32, -0.28));
        assert_eq!(s.center(), (0.32, -0.28));
        // …and anything beyond the calibrator's hard cap still clamps
        s.set_center((0.9, -0.9));
        assert_eq!(s.center(), (MAX_CENTER, -MAX_CENTER));
    }

    #[test]
    fn forcing_the_center_discards_the_rest_hold_and_old_cooldown() {
        let mut s = AutoSampler::new(
            AutoConfig {
                min_interval_ms: 60_000,
                ..Default::default()
            },
            RestConfig::default(),
        );
        let ev = feed_xy(&mut s, 0, 7_000, 0.03, 0.0);
        assert!(last_update(&ev).is_some());
        s.set_center((0.01, 0.0));
        let ev = feed_xy(&mut s, 7_000, 3_000, 0.03, 0.0);
        assert!(ev.iter().all(|event| *event == Event::Idle));
        let ev = feed_xy(&mut s, 10_000, 4_000, 0.03, 0.0);
        assert!(last_update(&ev).is_some());
    }

    #[test]
    fn a_repeated_timestamp_cannot_fill_the_sampling_window() {
        let mut s = AutoSampler::new(
            AutoConfig {
                window_ms: 100,
                ..Default::default()
            },
            RestConfig {
                hold_ms: 0,
                ..Default::default()
            },
        );
        let sample = (0.03, 0.0);
        assert_eq!(s.push(0, sample, false), Event::Idle);
        assert_eq!(s.push(10, sample, false), Event::RestDetected);
        for _ in 0..500 {
            s.push(10, sample, false);
        }
        assert_eq!(
            s.push(110, sample, false),
            Event::Rejected {
                reason: Reject::TooFewSamples(2)
            }
        );
        assert_eq!(s.center(), (0.0, 0.0));
    }

    #[test]
    fn invalid_sample_interrupts_an_open_window() {
        let mut s = sampler();
        feed_xy(&mut s, 0, 5_000, 0.02, 0.0);
        assert_eq!(s.push(5_000, (f64::NAN, 0.0), false), Event::Interrupted);
        assert_eq!(s.push(5_010, (0.02, 0.0), false), Event::Idle);
        assert_eq!(s.center(), (0.0, 0.0));
    }

    #[test]
    fn stale_proposals_cannot_confirm_drift_after_clock_changes_or_data_loss() {
        let mut s = sampler();
        // A rewind, a 3 s gap, then a bad measurement before the next window.
        for start in [10_000, 0, 10_000, 17_010] {
            if start == 17_010 {
                s.push(17_000, (f64::NAN, 0.0), false);
            }
            let events = feed_xy(&mut s, start, 7_000, 0.30, 0.0);
            assert!(
                events.iter().any(|e| matches!(
                    e,
                    Event::Rejected {
                        reason: Reject::Jump { .. }
                    }
                )),
                "stale confirmation at {start}ms"
            );
            assert_eq!(s.center(), (0.0, 0.0));
        }
        let events = feed_xy(&mut s, 24_010, 3_000, 0.30, 0.0);
        assert!(last_update(&events).is_some());
    }

    #[test]
    fn invalid_center_and_limits_cannot_poison_the_sampler() {
        let mut s = AutoSampler::new(
            AutoConfig {
                cumulative_max: f64::NAN,
                jump_max: f64::NAN,
                ..Default::default()
            },
            RestConfig::default(),
        );
        s.set_center((f64::NAN, f64::INFINITY));
        assert_eq!(s.center(), (0.0, 0.0));
        let ev = feed_xy(&mut s, 0, 7_000, 0.20, -0.10);
        assert!(ev.iter().any(|e| matches!(
            e,
            Event::Rejected {
                reason: Reject::Jump { .. }
            }
        )));
        assert_eq!(s.center(), (0.0, 0.0));
    }

    #[test]
    fn interrupted_large_drift_still_confirms_persistence() {
        // A noisy hand briefly nudges the stick between windows. The first
        // window jump-rejects the large drift; the interruption must not
        // erase persistence, so the next clean window adopts it.
        let mut s = sampler();
        let ev1 = feed(&mut s, 0, 7_000, 0.30, false);
        assert!(ev1.iter().any(|e| matches!(
            e,
            Event::Rejected {
                reason: Reject::Jump { .. }
            }
        )));
        // brief motion/button interruption
        for t in (7_000..7_500u64).step_by(DT as usize) {
            s.push(t, (0.9, -0.9), true);
        }
        let ev2 = feed(&mut s, 7_500, 10_000, 0.30, false);
        let new = last_update(&ev2).expect("drift must confirm after interruption");
        assert!((new.0 - 0.30).abs() < 0.01, "got {new:?}");
    }

    #[test]
    fn interruption_during_window_discards_samples() {
        let mut s = sampler();
        // rest long enough to open a window at ~4 s, then keep it open
        let ev = feed(&mut s, 0, 5_000, 0.03, false);
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::RestDetected | Event::Sampling)),
            "window should have opened"
        );
        // …then a hard motion mid-window interrupts it
        let mut interrupted = false;
        for t in (5_000..6_000u64).step_by(DT as usize) {
            if matches!(s.push(t, (0.9, -0.9), false), Event::Interrupted) {
                interrupted = true;
            }
        }
        assert!(interrupted, "expected interruption");
        // full fresh rest afterwards → a clean update arrives
        let ev2 = feed(&mut s, 6_000, 20_000, 0.03, false);
        let new = last_update(&ev2).expect("update after recovery");
        assert!((new.0 - 0.03).abs() < 0.01);
    }
}
