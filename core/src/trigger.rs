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
//! * small changes and drift clearing are tracked with a time-based EMA
//!   (so Linux idle polls and Windows' 200 Hz loop behave alike)
//! * the first released observation after an unlearned start snaps directly
//!   when it is near zero; a larger resting offset is adopted after it stays
//!   stable for [`REST_HOLD_MS`] (so a trigger that powers up already drifted
//!   is still auto-corrected)
//! * a rise of [`PULL_RISE`] away from a known rest is treated as a pull
//!   until release. A steady throttle can last indefinitely, so stability
//!   alone is insufficient. A previously measured offset can return on
//!   release of a firm pull. Very slow ramps can still look like drift.

/// First released observation at startup can be trusted up to this offset.
const LEARN_WINDOW: f64 = 0.08;
/// Larger than ordinary pot jitter (±3%) and small drift steps. Measure the
/// whole rise from rest, not the difference between individual packets.
const PULL_RISE: f64 = 0.045;
/// A pull must return close to rest before the tracker is rearmed.
const RELEASE_TOL: f64 = 0.005;
/// A slow 2%/s throttle ramp needs 2 s to traverse the gap between
/// RELEASE_TOL and PULL_RISE. Keep the baseline still during that time.
const RAMP_MS: u64 = 2_000;
/// A ramp can outlast that delay. While the incoming reading leads the
/// smoothed candidate by more than one 8-bit count, keep waiting.
const RAMP_LAG: f64 = 1.0 / 255.0;
/// A monitoring pause cannot be evidence of a continuously held input.
const MAX_GAP_MS: u64 = 1_000;
/// EMA time constant for tracking baseline movement (milliseconds).
const TAU_MS: f64 = 500.0;
/// How long a larger startup or returning offset must stay stable.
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
/// smoothed candidate must still be within [`REST_CAP`]. Values above this are
/// a genuine pull and immediately abandon the candidate.
const CANDIDATE_CAP: f64 = REST_CAP + 0.05;
/// How long a corrected trigger must remain pulled before it may block stick
/// auto-recalibration. Single-frame sensor spikes are ignored, while a real
/// held pull still blocks long before the 4 s stick-rest hold elapses.
const HELD_DEBOUNCE_MS: u64 = 120;

/// Advance the observation clock. After a gap or rewind, start a new history.
fn sample_interval(last_ms: &mut Option<u64>, now_ms: u64) -> Option<u64> {
    now_ms
        .checked_sub(last_ms.replace(now_ms)?)
        .filter(|&dt| dt <= MAX_GAP_MS)
}

/// Debounces the "trigger is held" signal used to gate stick sampling.
#[derive(Debug, Clone, Default)]
pub struct HeldGate {
    since: Option<u64>,
    last_ms: Option<u64>,
}

impl HeldGate {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed whether the corrected trigger is currently pulled; returns true
    /// only after it has stayed pulled for [`HELD_DEBOUNCE_MS`]. Releasing
    /// clears the gate immediately.
    pub fn update(&mut self, now_ms: u64, held: bool) -> bool {
        if sample_interval(&mut self.last_ms, now_ms).is_none() || !held {
            self.since = None;
        }
        if !held {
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
    /// Highest measured rest this session, retained if drift clears.
    high_rest: f64,
    /// Distinguish a measured zero from the unknown startup default.
    learned: bool,
    /// Timestamp of the previous observation (time-based smoothing).
    last_ms: Option<u64>,
    motion: Motion,
    /// Start time and smoothed value of a possible new resting offset.
    candidate: Option<(u64, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Motion {
    Tracking,
    Held,
    /// Falling from above the rest range; a stable release can reveal drift.
    Returning,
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
    /// Time of the latest valid sample, if the window has been seeded.
    last_ms: Option<u64>,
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
            last_ms: None,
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
        if !(0.0..=1.0).contains(&raw) {
            return self.out;
        }
        match sample_interval(&mut self.last_ms, now_ms) {
            None => {
                self.hist = [raw; MEDIAN_WINDOW];
                self.holding = false;
                self.out = raw;
                return raw;
            }
            Some(0) => {
                // Use the latest report for this instant only once. A pull
                // can still register immediately within the same tick.
                self.hist[0] = raw;
                if raw >= self.out {
                    self.holding = false;
                    self.out = raw;
                }
                return self.out;
            }
            Some(_) => self.hist = [raw, self.hist[0], self.hist[1]],
        }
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
        let rest = if rest.is_finite() {
            rest.clamp(0.0, REST_CAP)
        } else {
            0.0
        };
        Self {
            rest,
            high_rest: rest,
            learned: rest > 0.0,
            last_ms: None,
            motion: Motion::Tracking,
            candidate: None,
        }
    }

    /// A verified calibration can distinguish true zero from a new profile.
    pub(crate) fn measured(rest: f64) -> Self {
        Self {
            learned: true,
            ..Self::new(rest)
        }
    }

    /// A different preset changes the correction, but the physical trigger
    /// can still be held. Do not carry over a partially sampled baseline.
    pub(crate) fn inherit_pull(&mut self, previous: Self, raw: f64) {
        if previous.learned && self.rest == previous.rest {
            self.learned = true;
        }
        if raw > self.rest + RELEASE_TOL
            && (previous.motion == Motion::Held
                || (previous.learned && raw - previous.rest >= PULL_RISE))
        {
            self.learned = true;
            self.motion = Motion::Held;
        }
    }

    /// Discard timing evidence without losing a known rest or a held pull.
    pub(crate) fn interrupt(&mut self) {
        self.candidate = None;
        self.last_ms = None;
    }

    /// Feed one raw deflection (`0..1`, 0 = fully released, 1 = full pull)
    /// at `now_ms`. Call every monitoring tick, whether or not the trigger
    /// value changed — continuous observation is what lets it track drift
    /// appearing, growing, shrinking, or clearing back to zero.
    pub fn observe(&mut self, now_ms: u64, deflection: f64) {
        self.observe_with_activity(now_ms, deflection, false);
    }

    /// `active` means *other* controls are in use. Avoid learning even a
    /// light throttle during play. A reading of zero is always a release.
    pub fn observe_with_activity(&mut self, now_ms: u64, deflection: f64, active: bool) {
        if !(0.0..=1.0).contains(&deflection) {
            self.interrupt();
            return;
        }
        let d = deflection;
        let dt = sample_interval(&mut self.last_ms, now_ms);
        if dt.is_none() {
            self.candidate = None;
        } else if dt == Some(0) && !active {
            return;
        }

        // After drift clears, a firm pull may release back to that offset.
        // Without this history, easing off to a light throttle is still a pull.
        self.high_rest = self.high_rest.max(self.rest);
        if d > CANDIDATE_CAP {
            self.motion = if self.high_rest - self.rest >= PULL_RISE {
                Motion::Returning
            } else {
                Motion::Held
            };
            self.candidate = None;
            return;
        }

        let delta = d - self.rest;
        if !self.learned || delta <= RELEASE_TOL {
            if self.motion == Motion::Returning {
                self.candidate = None;
            }
            self.motion = Motion::Tracking;
        } else if active || (self.motion == Motion::Tracking && delta >= PULL_RISE) {
            self.motion = Motion::Held;
        }
        if (active && d > 0.0)
            || self.motion == Motion::Held
            || (self.motion == Motion::Returning && (d - self.high_rest).abs() > PULL_RISE)
        {
            self.candidate = None;
            return;
        }

        if self.learned && self.motion == Motion::Tracking {
            if let Some(dt) = dt.filter(|dt| *dt > 0) {
                self.track_rest(now_ms, dt, d);
            }
            return;
        }
        if !self.learned && d <= LEARN_WINDOW {
            self.rest = d;
            self.learned = true;
            self.candidate = None;
            return;
        }

        // Only startup and release from a firm pull can reach here. Both
        // require an uninterrupted, stable hold before adopting a high rest.
        match (self.candidate, dt) {
            (Some((since, cand)), Some(dt)) if (d - cand).abs() <= REST_TOL => {
                let alpha = 1.0 - (-(dt as f64) / CAND_TAU_MS).exp();
                let avg = cand + alpha * (d - cand);
                if now_ms - since >= REST_HOLD_MS && avg <= REST_CAP {
                    self.rest = avg;
                    self.learned = true;
                    self.motion = Motion::Tracking;
                    self.candidate = None;
                } else {
                    self.candidate = Some((since, avg));
                }
            }
            _ => self.candidate = Some((now_ms, d)),
        }
    }

    fn track_rest(&mut self, now_ms: u64, dt: u64, d: f64) {
        let alpha = 1.0 - (-(dt as f64) / TAU_MS).exp();
        let delta = d - self.rest;
        if delta <= -PULL_RISE || (self.candidate.is_none() && delta.abs() <= RELEASE_TOL) {
            // Drift clearing and tiny changes can be followed immediately.
            self.rest = (self.rest + alpha * delta).clamp(0.0, REST_CAP);
            self.candidate = None;
            return;
        }

        // Smooth through jitter, including dips back to the old baseline.
        // Keep the applied rest fixed until a ramp has had time to reveal
        // itself. A pull cancels this candidate before it affects output.
        let (since, avg) = self.candidate.get_or_insert((now_ms, self.rest));
        let rising = d - *avg > RAMP_LAG;
        *avg += alpha * (d - *avg);
        if now_ms - *since >= RAMP_MS && !rising {
            self.rest = (*avg).clamp(0.0, REST_CAP);
            self.candidate = None;
        }
    }

    /// Corrected deflection: baseline maps to 0, full pull still maps to 1.
    pub fn apply(&self, deflection: f64) -> f64 {
        if !deflection.is_finite() {
            return 0.0;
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
    const JITTER: [f64; 10] = [
        -0.03, 0.02, -0.02, 0.03, 0.0, -0.025, 0.025, 0.01, -0.01, 0.03,
    ];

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
        // Easing off to a mild pull still hasn't reached rest.
        cal.observe(30, 0.02 + LEARN_WINDOW + 0.01);
        assert_eq!(cal.rest(), before);
    }

    #[test]
    fn steady_light_pulls_from_known_rest_keep_their_output_until_release() {
        for (rest, pull) in [(0.0, 0.05), (0.02, 0.08), (0.02, 0.18), (0.0, 0.275)] {
            let mut cal = TriggerCal::new(0.0);
            let t = feed(&mut cal, 0, 1_000, rest);
            let t = feed(&mut cal, t, 20_000, pull);
            assert_eq!(cal.rest(), rest, "held at {pull}");
            assert!(cal.apply(pull) >= pull - rest);
            // Easing off to a lighter pull is not yet a release.
            let t = feed(&mut cal, t, 5_000, rest + 0.03);
            assert_eq!(cal.rest(), rest);
            let t = feed(&mut cal, t, 500, rest);
            feed(&mut cal, t, 4_000, rest + 0.02);
            assert!((cal.rest() - rest - 0.02).abs() < 0.005);
        }
    }

    #[test]
    fn ramped_throttle_is_preserved_at_different_poll_rates() {
        for dt in [5, 16, 100] {
            for ramp_ms in [1_000, 5_000, 8_000] {
                let mut cal = TriggerCal::new(0.0);
                for t in (0..15_000).step_by(dt) {
                    let pull = 0.10 * ((t as f64 - 1_000.0) / ramp_ms as f64).clamp(0.0, 1.0);
                    // Slow ramps on an 8-bit trigger look like a staircase.
                    let d = if ramp_ms == 8_000 {
                        (pull * 255.0).round() / 255.0
                    } else {
                        pull
                    };
                    cal.observe(t, d);
                }
                assert!(
                    cal.apply(0.10) > 0.09,
                    "{ramp_ms} ms ramp at {dt} ms: {cal:?}"
                );
            }
        }
    }

    #[test]
    fn activity_protects_even_a_small_throttle_through_quiet_frames() {
        let mut cal = TriggerCal::new(0.02);
        for t in (0..10_000).step_by(10) {
            cal.observe_with_activity(t, 0.05, t < 5_000);
        }
        assert_eq!(cal.rest(), 0.02);
        assert!(cal.apply(0.05) > 0.03);
        // Release and a quiet spell re-enable ordinary drift tracking.
        let t = feed(&mut cal, 10_000, 1_000, 0.02);
        feed(&mut cal, t, 4_000, 0.05);
        assert!(cal.apply(0.05) < 0.005);
    }

    #[test]
    fn activity_cancels_a_pending_startup_offset_and_delays_first_learning() {
        let mut cal = TriggerCal::new(0.0);
        let t = feed(&mut cal, 0, 2_000, 0.20);
        for now in (t..7_000).step_by(10) {
            cal.observe_with_activity(now, 0.20, true);
        }
        assert!(!cal.learned());
        let t = feed(&mut cal, 7_000, 2_000, 0.20);
        assert!(!cal.learned());
        feed(&mut cal, t, 2_000, 0.20);
        assert_eq!(cal.rest(), 0.20);

        let mut cal = TriggerCal::new(0.0);
        cal.observe_with_activity(0, 0.05, true);
        assert_eq!(cal.apply(0.05), 0.05);
    }

    #[test]
    fn gradual_trigger_drift_and_a_returning_offset_after_release_are_learned() {
        let mut cal = TriggerCal::new(0.0);
        for t in (0..=60_000).step_by(100) {
            cal.observe(t, 0.20 * t as f64 / 60_000.0);
        }
        assert!((cal.rest() - 0.20).abs() < 0.01);
        let t = feed(&mut cal, 60_100, 4_000, 0.0);
        assert!(cal.rest() < 0.01);
        cal.observe(t, 1.0);
        feed(&mut cal, t + 100, 5_000, 0.20);
        assert!(cal.apply(0.20) < 0.01);
    }

    #[test]
    fn growing_drift_stays_correctable_with_sensor_noise() {
        // A wobbling pot keeps dipping back to the previous baseline.
        // Those dips must not restart drift tracking on every cycle.
        for dt in [5, 16, 100] {
            let mut cal = TriggerCal::new(0.0);
            let mut guard = TriggerGuard::new();
            for (i, t) in (0..=60_000).step_by(dt).enumerate() {
                let rest = 0.20 * t as f64 / 60_000.0;
                let raw = (rest + JITTER[i % JITTER.len()]).max(0.0);
                cal.observe(t, guard.filter(raw, t));
            }
            assert!((cal.rest() - 0.20).abs() < 0.02, "{dt}ms: {cal:?}");
        }
    }

    #[test]
    fn easing_off_a_firm_pull_to_a_new_throttle_is_not_a_release() {
        let mut cal = TriggerCal::new(0.0);
        let t = feed(&mut cal, 0, 1_000, 0.02);
        let t = feed(&mut cal, t, 2_000, 0.90);
        let t = feed(&mut cal, t, 10_000, 0.18);
        assert_eq!(cal.rest(), 0.02);
        assert!(cal.apply(0.18) > 0.16);
        feed(&mut cal, t, 4_000, 0.0);
        assert!(cal.rest() < 0.005);
    }

    #[test]
    fn repeated_timestamp_does_not_replace_a_smoothed_candidate() {
        let mut cal = TriggerCal::new(0.0);
        let t = feed(&mut cal, 0, 3_000, 0.20);
        cal.observe(t - DT_MS, 0.27);
        cal.observe(t, 0.20);
        assert_eq!(cal.rest(), 0.20);
    }

    #[test]
    fn a_gap_in_monitoring_is_not_a_stable_trigger_hold() {
        let mut cal = TriggerCal::new(0.0);
        cal.observe(0, 0.20);
        cal.observe(20_000, 0.20);
        assert!(!cal.learned());
        feed(&mut cal, 20_010, 4_000, 0.20);
        assert_eq!(cal.rest(), 0.20);
    }

    #[test]
    fn invalid_measurements_cannot_establish_or_clear_rest() {
        let mut cal = TriggerCal::new(f64::NAN);
        assert_eq!(cal.rest(), 0.0);
        assert_eq!(cal.apply(f64::NAN), 0.0);
        let t = feed(&mut cal, 0, 2_500, 0.2);
        cal.observe(t, f64::NAN);
        let t = feed(&mut cal, t + DT_MS, 1_000, 0.2);
        assert!(!cal.learned());
        let t = feed(&mut cal, t, 3_000, 0.2);
        feed(&mut cal, t, 4_000, -0.5);
        assert_eq!(cal.rest(), 0.2);
    }

    #[test]
    fn stable_pull_just_above_the_rest_cap_is_not_jitter() {
        let mut cal = TriggerCal::new(0.0);
        feed(&mut cal, 0, 10_000, 0.32);
        assert!(!cal.learned());
        assert_eq!(cal.apply(0.32), 0.32);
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
        // A small, stable step below the pull threshold is still drift.
        t = feed(&mut cal, t, 3_000, 0.06);
        assert!(cal.rest() > early, "baseline should follow the drift");
        assert!(
            (cal.rest() - 0.06).abs() < 0.01,
            "and converge near it: {}",
            cal.rest()
        );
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
        let mut learned_at = None;
        for t in (0..8_000u64).step_by(DT_MS as usize) {
            let d = (0.275 + JITTER[(t / DT_MS) as usize % JITTER.len()]).clamp(0.0, 1.0);
            cal.observe(t, d);
            if cal.learned() && learned_at.is_none() {
                learned_at = Some(t);
            }
        }
        assert!(learned_at.is_some_and(|t| t <= REST_HOLD_MS + 500));
        assert!((cal.rest() - 0.275).abs() < 0.02, "rest = {}", cal.rest());
        assert!(
            cal.apply(0.275) < 0.05,
            "rest output = {}",
            cal.apply(0.275)
        );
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
    fn held_gate_needs_a_fresh_hold_after_a_clock_change_or_gap() {
        for restart in [0, 15_000] {
            let mut g = HeldGate::new();
            assert!(!g.update(10_000, true));
            assert!(g.update(10_120, true));
            assert!(!g.update(restart, true));
            assert!(g.update(restart + 120, true));
        }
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
    fn clock_changes_and_gaps_discard_stale_trigger_history() {
        let mut g = TriggerGuard::new();
        g.filter(1.0, 10_000);
        assert_eq!(g.filter(0.0, 10_010), 1.0);
        assert_eq!(g.filter(0.0, 0), 0.0, "a rewind ends the old dropout hold");
        assert_eq!(g.filter(1.0, 5), 1.0);
        assert_eq!(
            g.filter(0.0, 5_000),
            0.0,
            "no contact to bridge across a gap"
        );
    }

    #[test]
    fn repeated_polls_cannot_turn_a_single_down_spike_into_a_release() {
        let mut g = TriggerGuard::new();
        g.filter(0.5, 0);
        for _ in 0..5 {
            assert_eq!(g.filter(0.4, 5), 0.5);
        }
        assert_eq!(g.filter(0.9, 5), 0.9, "upward pulls always pass through");
    }

    #[test]
    fn invalid_trigger_samples_do_not_enter_filter_history() {
        let mut g = TriggerGuard::new();
        assert_eq!(g.filter(f64::NAN, 0), 0.0);
        assert_eq!(g.filter(0.2, 5), 0.2);
        assert_eq!(g.filter(f64::INFINITY, 10), 0.2);
        assert_eq!(g.filter(1.2, 15), 0.2);
        assert_eq!(g.filter(0.0, 20), 0.2);
        assert_eq!(g.filter(0.0, 25), 0.0);
    }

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
        assert_eq!(
            g.filter(0.0, 120),
            0.0,
            "hold expires ~100 ms after detection"
        );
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
        assert_eq!(
            g.filter(0.0, 10),
            0.0,
            "tracked immediately, no 100 ms hold"
        );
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
