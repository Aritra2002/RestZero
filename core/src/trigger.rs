// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-f40997635408d8d4

//! Trigger rest-drift correction.
//!
//! Analog triggers rarely rest at exactly 0 — a worn pad might idle at
//! 25/1023 (~2.5%), which games see as a phantom partial press. [`TriggerCal`]
//! learns the released position and maps it to 0 while rescaling so a full
//! pull still reaches 1.0.
//!
//! The baseline is monitored continuously, just like the stick center:
//!
//! * samples at/near the current baseline are tracked with a time-based EMA
//!   (rate-independent, so Linux idle polls and Windows' 200 Hz loop behave
//!   the same) — both upward drift and drift *clearing* back toward zero are
//!   followed immediately
//! * the first released observation after an unlearned start snaps directly
//!   when it is near zero; a larger resting offset is adopted after it stays
//!   stable for [`REST_HOLD_MS`] (so a trigger that powers up already drifted
//!   is still auto-corrected)
//! * a sudden upward jump above the learn window is only adopted after it
//!   remains within [`REST_TOL`] for [`REST_HOLD_MS`] — a real pull changes
//!   too fast to qualify, and values above [`REST_CAP`] are never rest (a
//!   trigger "held from boot" can never become the baseline)

/// How far above the current baseline immediately counts as released drift.
const LEARN_WINDOW: f64 = 0.08;
/// EMA time constant for tracking baseline movement (milliseconds).
const TAU_MS: f64 = 500.0;
/// How long a larger candidate resting offset must stay stable before it is
/// adopted as drift rather than a finger resting on the trigger.
const REST_HOLD_MS: u64 = 3_000;
/// Allowed tolerance band around a larger candidate resting offset while it
/// is being confirmed. Worn trigger pots jitter by a few percent, so a tight
/// per-sample tolerance (or resetting on the first noisy sample) would keep
/// restarting the hold timer forever and leave the drifting trigger
/// uncorrected.
const REST_TOL: f64 = 0.08;
/// Smoothing time constant for the candidate resting offset (milliseconds).
const CAND_TAU_MS: f64 = 250.0;
/// Rest baseline is never trusted above this deflection.
const REST_CAP: f64 = 0.30;
/// Candidates may briefly jitter above [`REST_CAP`] while confirming; the
/// adopted baseline is still clamped to [`REST_CAP`]. Values above this are
/// a genuine pull and immediately abandon the candidate.
const CANDIDATE_CAP: f64 = REST_CAP + 0.05;
/// How long a corrected trigger must remain pulled before it may block stick
/// auto-recalibration. Single-frame sensor spikes are ignored, while a real
/// held pull still blocks long before the 4 s stick-rest hold elapses.
const HELD_DEBOUNCE_MS: u64 = 120;

/// Debounces the "trigger is held" signal used to gate stick sampling.
#[derive(Debug, Clone, Default)]
pub struct HeldGate {
    since: Option<u64>,
}

impl HeldGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed whether the corrected trigger is currently pulled; returns true
    /// only after it has stayed pulled for [`HELD_DEBOUNCE_MS`]. Releasing
    /// clears the gate immediately.
    pub fn update(&mut self, now_ms: u64, held: bool) -> bool {
        if !held {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= HELD_DEBOUNCE_MS
    }
}

/// Corrects a trigger's released position back to zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriggerCal {
    /// Rest baseline as deflection fraction `0..1` (0 = fully released).
    rest: f64,
    /// Whether `rest` has been measured (vs. still a profile/zero default).
    learned: bool,
    /// Timestamp of the previous observation (time-based smoothing).
    last_ms: Option<u64>,
    /// Candidate larger resting offset and when its stable hold began.
    cand: f64,
    cand_since: Option<u64>,
}

/// Glitch-guard tuning for [`TriggerGuard`].
///
/// A worn trigger potentiometer (or a flaky wireless link) does two
/// things: it jitters mid-pull ("fluctuating"), and it collapses to ~0
/// for a moment exactly when squeezed hard ("reads 0 when fully
/// pressed"). The guard bridges the second and smooths gentle downward
/// jitter — while never delaying an upward pull.
const MEDIAN_WINDOW: usize = 3;
/// A downward collapse this large in one sample is a suspect dropout
/// (a genuine release may be fast, but never instant *from a hold*).
const DROP: f64 = 0.30;
/// Only collapses starting from a meaningful pull are held — releasing
/// from rest or a light touch passes through with zero added latency.
const PULL_MIN: f64 = 0.60;
/// How long a suspect collapse is bridged before it is believed (the
/// pad must stay low this long to count as a real release).
const HOLD_MS: u64 = 100;

/// Filters a trigger's raw deflection against single-frame dropouts and
/// downward jitter, without ever inventing input:
///
/// * **upward moves pass immediately** — a pull registers on its very
///   first frame (a filter that delays pulls feels broken, and no
///   amount of smoothing can tell a fast pull from an up-glitch)
/// * gentle downward moves are median-smoothed (kills one-frame dips)
/// * an abrupt collapse from a firm pull (`≥ `[`PULL_MIN`], drop
///   `≥ `[`DROP`]) is bridged for at most [`HOLD_MS`] — a real release
///   just lands that late, a transient dropout never reaches games
#[derive(Debug, Clone)]
pub struct TriggerGuard {
    /// Last raw samples, newest first.
    hist: [f64; MEDIAN_WINDOW],
    /// Samples seen so far (`hist` is only meaningful once filled).
    filled: bool,
    /// Currently emitted (filtered) deflection.
    out: f64,
    /// A suspect collapse is being bridged.
    holding: bool,
    /// `now_ms` when the hold started.
    hold_from: u64,
}

impl Default for TriggerGuard {
    fn default() -> Self {
        Self {
            hist: [0.0; MEDIAN_WINDOW],
            filled: false,
            out: 0.0,
            holding: false,
            hold_from: 0,
        }
    }
}

impl TriggerGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw deflection sample with a monotonic millisecond clock;
    /// returns the filtered deflection the correction chain should use.
    /// (The status API still shows the *true* raw value for diagnosis.)
    pub fn filter(&mut self, raw: f64, now_ms: u64) -> f64 {
        if !self.filled {
            // First sample seeds the window: no history to judge against.
            self.hist = [raw; MEDIAN_WINDOW];
            self.filled = true;
            self.out = raw;
            return raw;
        }
        self.hist = [raw, self.hist[0], self.hist[1]];
        let med = median3(self.hist);

        if self.holding {
            if med >= self.out - DROP || now_ms.saturating_sub(self.hold_from) >= HOLD_MS {
                // Recovered (a transient glitch) or stayed low long
                // enough to be a real release — believe the raw reading.
                self.holding = false;
                self.out = raw;
            }
            // else: keep bridging the pre-dropout value
        } else if raw >= self.out {
            // Fast attack: pulls and recoveries register on their very
            // first frame — the median can't tell a quick pull from
            // noise, and a delayed trigger feels broken.
            self.out = raw;
        } else if self.out >= PULL_MIN && raw < self.out - DROP {
            // Abrupt collapse from a firm pull: suspect dropout — bridge
            // the old value until it recovers or the hold expires.
            self.holding = true;
            self.hold_from = now_ms;
        } else {
            // Gentle downward move: the median smooths pot jitter.
            self.out = med;
        }
        self.out
    }

    /// Currently filtered deflection (for diagnostics/tests).
    pub fn current(&self) -> f64 {
        self.out
    }
}

fn median3(mut v: [f64; 3]) -> f64 {
    if v[0] > v[1] {
        v.swap(0, 1);
    }
    if v[1] > v[2] {
        v.swap(1, 2);
    }
    if v[0] > v[1] {
        v.swap(0, 1);
    }
    v[1]
}

impl TriggerCal {
    /// Start from a persisted baseline (`0.0` means unknown/unlearned).
    pub fn new(rest: f64) -> Self {
        let rest = rest.clamp(0.0, REST_CAP);
        Self {
            rest,
            learned: rest > 0.0,
            last_ms: None,
            cand: 0.0,
            cand_since: None,
        }
    }

    /// Feed one raw deflection (`0..1`, 0 = fully released, 1 = full pull)
    /// at `now_ms`. Call every monitoring tick, whether or not the trigger
    /// value changed — continuous observation is what lets it track drift
    /// appearing, growing, shrinking, or clearing back to zero.
    pub fn observe(&mut self, now_ms: u64, deflection: f64) {
        if !deflection.is_finite() {
            return;
        }
        let d = deflection.clamp(0.0, 1.0);
        let dt = self.last_ms.map(|prev| now_ms.saturating_sub(prev));
        self.last_ms = Some(now_ms);

        // Values clearly above the rest cap are a genuine pull, never rest.
        // A small margin above the cap keeps sensor noise from aborting a
        // candidate that sits close to the cap; the learned value itself is
        // still clamped to REST_CAP.
        if d > CANDIDATE_CAP {
            self.cand_since = None;
            return;
        }

        let within_band = if self.learned {
            d <= self.rest + LEARN_WINDOW
        } else {
            d <= LEARN_WINDOW
        };

        if within_band {
            self.cand_since = None;
            if !self.learned {
                // First released look: trust it directly.
                self.rest = d.clamp(0.0, REST_CAP);
                self.learned = true;
            } else if let Some(dt) = dt.filter(|dt| *dt > 0) {
                // Rate-independent EMA: tracks both drift growth within the
                // band and drift clearing/decay back toward zero.
                let alpha = 1.0 - (-(dt as f64) / TAU_MS).exp();
                self.rest =
                    (self.rest + alpha * (d - self.rest)).clamp(0.0, REST_CAP);
            }
            return;
        }

        // Higher than the current baseline by more than the learn window.
        // Could be a finger pulling the trigger, or a trigger that powers up
        // / suddenly drifts high. Adopt only after it stays stable for the
        // hold period; real pulls move on and never qualify.
        match self.cand_since {
            Some(since) if (d - self.cand).abs() <= REST_TOL => {
                let alpha = dt
                    .filter(|dt| *dt > 0)
                    .map(|dt| 1.0 - (-(dt as f64) / CAND_TAU_MS).exp())
                    .unwrap_or(1.0);
                self.cand += alpha * (d - self.cand);
                if now_ms.saturating_sub(since) >= REST_HOLD_MS {
                    self.rest = self.cand.clamp(0.0, REST_CAP);
                    self.learned = true;
                    self.cand_since = None;
                }
            }
            _ => {
                self.cand = d;
                self.cand_since = Some(now_ms);
            }
        }
    }

    /// Corrected deflection: baseline maps to 0, full pull still maps to 1.
    pub fn apply(&self, deflection: f64) -> f64 {
        if self.rest <= 0.0 {
            return deflection.clamp(0.0, 1.0);
        }
        ((deflection - self.rest) / (1.0 - self.rest)).clamp(0.0, 1.0)
    }

    /// Current rest baseline (deflection fraction).
    pub fn rest(&self) -> f64 {
        self.rest
    }

    pub fn learned(&self) -> bool {
        self.learned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT_MS: u64 = 10;

    /// Feed a constant deflection for `ms`, starting at `start_ms`; returns
    /// the next free timestamp.
    fn feed(cal: &mut TriggerCal, start_ms: u64, ms: u64, defl: f64) -> u64 {
        let mut t = start_ms;
        while t < start_ms + ms {
            cal.observe(t, defl);
            t += DT_MS;
        }
        t
    }

    #[test]
    fn zero_baseline_is_identity() {
        let cal = TriggerCal::new(0.0);
        assert!(!cal.learned());
        assert_eq!(cal.apply(0.0), 0.0);
        assert_eq!(cal.apply(0.5), 0.5);
        assert_eq!(cal.apply(1.0), 1.0);
    }

    #[test]
    fn learns_rest_and_zeroes_it() {
        let mut cal = TriggerCal::new(0.0);
        // released position sits at 25/1023 ≈ 0.0244
        for i in 0..10u64 {
            cal.observe(i * DT_MS, 25.0 / 1023.0);
        }
        assert!(cal.learned());
        assert!((cal.rest() - 25.0 / 1023.0).abs() < 1e-6);
        // at rest the output is exactly zero
        assert_eq!(cal.apply(25.0 / 1023.0), 0.0);
        // below-baseline noise never goes negative
        assert_eq!(cal.apply(0.0), 0.0);
    }

    #[test]
    fn full_pull_still_reaches_one() {
        let mut cal = TriggerCal::new(0.0);
        for i in 0..10u64 {
            cal.observe(i * DT_MS, 0.05);
        }
        assert!((cal.apply(1.0) - 1.0).abs() < 1e-9);
        // and the correction is monotonic
        let a = cal.apply(0.3);
        let b = cal.apply(0.6);
        assert!(a < b);
    }

    #[test]
    fn pulls_do_not_move_the_baseline() {
        let mut cal = TriggerCal::new(0.0);
        cal.observe(0, 0.02);
        let before = cal.rest();
        // hard pulls are ignored
        cal.observe(10, 1.0);
        cal.observe(20, 0.9);
        assert_eq!(cal.rest(), before);
        // even a mild pull above the learn window is ignored briefly (a
        // finger resting there is not learned until the long hold elapses)
        cal.observe(30, 0.02 + LEARN_WINDOW + 0.01);
        assert_eq!(cal.rest(), before);
    }

    #[test]
    fn held_from_boot_never_becomes_rest() {
        let mut cal = TriggerCal::new(0.0);
        // device comes up with the trigger already squeezed
        cal.observe(0, 0.7);
        assert!(!cal.learned());
        assert_eq!(cal.rest(), 0.0);
        // once released, it learns the true rest
        cal.observe(10, 0.03);
        assert!(cal.learned());
        assert!((cal.rest() - 0.03).abs() < 1e-9);
    }

    #[test]
    fn persisted_baseline_starts_learned() {
        let cal = TriggerCal::new(0.04);
        assert!(cal.learned());
        assert!((cal.apply(0.04)).abs() < 1e-9);
    }

    #[test]
    fn ema_tracks_slow_drift() {
        let mut cal = TriggerCal::new(0.0);
        let mut t = feed(&mut cal, 0, 100, 0.02);
        let early = cal.rest();
        // rest position slowly wanders upward (within learn window, so
        // continuous tracking follows it)
        t = feed(&mut cal, t, 3_000, 0.06);
        assert!(cal.rest() > early, "baseline should follow the drift");
        assert!((cal.rest() - 0.06).abs() < 0.01, "and converge near it: {}", cal.rest());
        let _ = t;
    }

    #[test]
    fn sudden_large_drift_is_learned_after_stable_hold() {
        // Trigger powers up / drifts straight to 0.20 (well above the old
        // 0.08 learn window). It must not be misread as a pull forever:
        // stable for the hold period → adopted as the new rest baseline.
        let mut cal = TriggerCal::new(0.0);
        let mut t = 0;
        while t < 1_000 {
            cal.observe(t, 0.20);
            t += DT_MS;
        }
        assert_eq!(cal.rest(), 0.0, "not learned before the hold elapses");
        t = feed(&mut cal, t, 3_000, 0.20);
        assert!(cal.learned());
        assert!((cal.rest() - 0.20).abs() < 0.01, "got {}", cal.rest());
        assert!(cal.apply(0.20).abs() < 1e-9, "drift maps to zero");
        let _ = t;
    }

    #[test]
    fn drift_clearing_returns_baseline_toward_zero() {
        // A previously drifted trigger returns to true zero: the baseline
        // must follow it down automatically (not stay stuck at old drift).
        let mut cal = TriggerCal::new(0.22);
        let t = feed(&mut cal, 0, 3_000, 0.0);
        assert!(cal.rest() < 0.01, "baseline stuck at {}", cal.rest());
        assert!(cal.apply(0.0).abs() < 1e-6);
        let _ = t;
    }

    #[test]
    fn moving_pull_never_becomes_rest() {
        // A real pull sweeps 0 → 1 and holds full; baseline must not move.
        let mut cal = TriggerCal::new(0.0);
        let mut t = 0;
        let mut v = 0.0;
        while v <= 1.0 {
            cal.observe(t, v);
            t += DT_MS;
            v += 0.02;
        }
        t = feed(&mut cal, t, 4_000, 1.0);
        assert!(
            cal.rest() < 0.01,
            "pull must not become baseline: {}",
            cal.rest()
        );
        assert!(cal.apply(1.0) > 0.99);
        let _ = t;
    }

    #[test]
    fn noisy_drift_near_rest_cap_is_still_learned() {
        // Real hardware rests near 27.5 % with a few percent of jitter,
        // occasionally crossing REST_CAP. The candidate hold must smooth
        // through the noise instead of restarting forever (which blocked
        // stick auto-recalibration via the held-trigger gate).
        let mut cal = TriggerCal::new(0.0);
        let noise: [f64; 10] = [-0.03, 0.02, -0.02, 0.03, 0.0, -0.025, 0.025, 0.01, -0.01, 0.03];
        let mut learned_at = None;
        for t in (0..8_000u64).step_by(DT_MS as usize) {
            let d = (0.275 + noise[(t / DT_MS) as usize % noise.len()]).clamp(0.0, 1.0);
            cal.observe(t, d);
            if cal.learned() && learned_at.is_none() {
                learned_at = Some(t);
            }
        }
        assert!(learned_at.is_some_and(|t| t <= REST_HOLD_MS + 500));
        assert!((cal.rest() - 0.275).abs() < 0.02, "rest = {}", cal.rest());
        assert!(cal.apply(0.275) < 0.05, "rest output = {}", cal.apply(0.275));
    }

    #[test]
    fn held_gate_ignores_single_frame_spikes() {
        let mut g = HeldGate::new();
        assert!(!g.update(0, true));
        assert!(!g.update(10, false), "spike of one sample releases");
        assert!(!g.update(20, true));
        assert!(!g.update(100, true));
        assert!(g.update(140, true), "sustained hold blocks after debounce");
        assert!(!g.update(145, false), "release clears immediately");
    }

    #[test]
    fn rest_capped() {
        // a persisted garbage baseline is clamped at load
        let cal = TriggerCal::new(0.9);
        assert_eq!(cal.rest(), REST_CAP);
        // and observations above the cap are never learned
        let mut cal = TriggerCal::new(0.0);
        cal.observe(0, REST_CAP + 0.01);
        assert!(!cal.learned());
        assert_eq!(cal.rest(), 0.0);
        // a baseline may creep up toward the cap but never past it
        let mut cal = TriggerCal::new(0.2);
        let _ = feed(&mut cal, 0, 10_000, 0.29);
        assert!(cal.rest() <= REST_CAP);
    }
}

#[cfg(test)]
mod guard_tests {
    use super::*;

    #[test]
    fn first_sample_passes_through() {
        let mut g = TriggerGuard::new();
        assert_eq!(g.filter(0.9, 0), 0.9);
    }

    #[test]
    fn down_spikes_smoothed_pulls_attack_collapse_holds() {
        let mut g = TriggerGuard::new();
        g.filter(0.5, 0);
        // a one-frame dip mid-hold is rejected by the median
        assert_eq!(g.filter(0.4, 5), 0.5, "down-spike killed by median");
        assert_eq!(g.filter(0.5, 10), 0.5);
        // upward moves are never delayed: a real pull must register on
        // its first frame (the median can't tell a fast pull from noise)
        assert_eq!(g.filter(0.9, 20), 0.9, "pull attacks immediately");
        assert_eq!(g.filter(0.9, 25), 0.9);
        // …and a firm pull collapsing abruptly is bridged (dropout guard)
        assert_eq!(g.filter(0.1, 30), 0.9, "collapse from firm pull held");
    }

    #[test]
    fn dropout_from_full_pull_is_bridged_then_released() {
        let mut g = TriggerGuard::new();
        g.filter(1.0, 0);
        // pad collapses to 0 while squeezed (the reported bug) — the
        // hold engages on the very first collapse frame
        assert_eq!(g.filter(0.0, 10), 1.0, "hold starts immediately");
        assert_eq!(g.filter(0.0, 50), 1.0, "still bridging at 40 ms");
        assert_eq!(g.filter(0.0, 100), 1.0, "still bridging at 90 ms");
        // stays low past the hold: believed as a real release
        assert_eq!(g.filter(0.0, 120), 0.0, "hold expires ~100 ms after detection");
    }

    #[test]
    fn transient_dropout_recovers_invisibly() {
        let mut g = TriggerGuard::new();
        g.filter(1.0, 0);
        g.filter(0.0, 10); // collapse begins
        g.filter(0.0, 20); // still low → holding
        g.filter(1.0, 30); // contact returns
        assert_eq!(g.current(), 1.0, "output never left full");
        g.filter(1.0, 40);
        assert_eq!(g.current(), 1.0);
        assert!(!g.holding, "hold cleared after recovery");
    }

    #[test]
    fn fast_release_is_only_held_briefly() {
        let mut g = TriggerGuard::new();
        g.filter(1.0, 0);
        g.filter(1.0, 5);
        // finger off: a genuine instant release
        g.filter(0.0, 10);
        g.filter(0.0, 30);
        assert_eq!(g.current(), 1.0, "still within the hold window");
        g.filter(0.0, 130);
        assert_eq!(g.current(), 0.0, "accepted ~120 ms after release");
    }

    #[test]
    fn light_pull_release_never_holds() {
        let mut g = TriggerGuard::new();
        g.filter(0.4, 0);
        // below PULL_MIN → no hold ever engages; the median just needs
        // one sample to flush the old value out of its window
        assert_eq!(g.filter(0.0, 5), 0.4, "one sample of median lag");
        assert_eq!(g.filter(0.0, 10), 0.0, "tracked immediately, no 100 ms hold");
    }

    #[test]
    fn gradual_release_never_holds() {
        let mut g = TriggerGuard::new();
        g.filter(1.0, 0);
        // a normal, human-speed release in ~0.14 steps: each step lands
        // one median-window sample late (the smoothing cost) but the
        // hold never engages — the value keeps tracking down
        assert_eq!(g.filter(0.86, 10), 1.0, "median lag, not a hold");
        assert_eq!(g.filter(0.72, 20), 0.86);
        assert_eq!(g.filter(0.58, 30), 0.72);
        assert_eq!(g.filter(0.44, 40), 0.58);
        assert_eq!(g.filter(0.3, 50), 0.44);
        assert_eq!(g.filter(0.16, 60), 0.3);
        assert_eq!(g.filter(0.05, 70), 0.16);
        assert_eq!(g.filter(0.0, 80), 0.05);
        assert_eq!(g.filter(0.0, 90), 0.0, "window flushed — fully released");
    }
}
