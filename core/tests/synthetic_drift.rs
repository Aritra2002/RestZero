// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a1994462308e33b6

//! End-to-end synthetic drift traces through the full correction pipeline:
//! `raw -> AxisRange -> StickCal -> Deadzone -> AxisRange`.
//!
//! These simulate what the daemon will feed it in phase 2.

use restzero_core::{
    AutoConfig, AutoEvent, AutoSampler, Deadzone, Reject, RestConfig, StickCal, DEFAULT_RANGE,
};

const DT_MS: u64 = 10; // 100 Hz stick reporting

/// Deterministic "random" noise in [-1, 1], cheap and seedable.
fn noise(seed: u64) -> f64 {
    let x = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let r = (x >> 33) as f64 / (1u64 << 31) as f64;
    r - 1.0
}

#[test]
fn slow_drift_is_neutralized_over_time() {
    let mut sampler = AutoSampler::new(AutoConfig::default(), RestConfig::default());
    let mut cal = StickCal::default();
    let dz = Deadzone::new(0.08);

    // True hardware center ramps from 0 to 0.06 over 60 s (real drift),
    // plus ±0.5% packet noise. Stick is otherwise untouched.
    let end_ms = 60_000;
    let mut worst_corrected = 0.0f64;

    for t in (0..end_ms).step_by(DT_MS as usize) {
        let true_center = 0.06 * (t as f64 / end_ms as f64);
        let raw = (
            true_center + noise(t as u64) * 0.005,
            -true_center + noise(t as u64 + 999) * 0.005,
        );

        match sampler.push(t as u64, raw, false) {
            AutoEvent::Updated { new, .. } => cal = StickCal::from_centers(new.0, new.1),
            AutoEvent::Rejected {
                reason: Reject::Jump { .. },
            } => {}
            _ => {}
        }

        // once corrected, the resting position must sit inside the deadzone
        if t > 20_000 {
            let (cx, cy) = cal.apply(raw.0, raw.1);
            let (dx, dy) = dz.apply(cx, cy);
            let out = (dx * dx + dy * dy).sqrt();
            worst_corrected = worst_corrected.max(out);
        }
    }

    assert_eq!(
        worst_corrected, 0.0,
        "resting output must be exactly 0 inside deadzone; worst = {worst_corrected}"
    );
    // and the learned center should be in the right ballpark
    let (lx, ly) = cal.centers();
    assert!(lx > 0.04 && lx < 0.075, "learned center_x = {lx}");
    assert!(ly < -0.04 && ly > -0.075, "learned center_y = {ly}");
}

#[test]
fn full_deflection_survives_calibration() {
    let cal = StickCal::from_centers(0.06, -0.05);

    // full right on the drifted axis must still read as full right
    let (x, y) = cal.apply(1.0, -0.05);
    assert!((x - 1.0).abs() < 1e-9, "full deflection lost: {x}");
    assert_eq!(y, 0.0, "raw y at its drifted center must map to 0");

    // raw y=0 with center at -0.05 is genuinely off-center → must NOT be 0
    let (_, y_off) = cal.apply(1.0, 0.0);
    assert!(y_off > 0.04, "uncorrected offset leaked through: {y_off}");

    // raw-to-raw sanity: rest position → exactly center of output
    let (x, y) = cal.apply(0.06, -0.05);
    assert_eq!((x, y), (0.0, 0.0));
}

#[test]
fn axis_range_boundary_values_are_safe() {
    let range = DEFAULT_RANGE;
    for raw in [range.min, range.max, 0.0, -1.0, 1.0] {
        let n = range.to_norm(raw);
        assert!(n.is_finite());
        let cal = StickCal::from_centers(0.1, 0.1);
        let (cx, cy) = cal.apply(n, n);
        assert!(cx.is_finite() && cy.is_finite());
        let back = range.from_norm(cx);
        assert!(back >= range.min && back <= range.max);
    }
}

#[test]
fn noise_alone_never_triggers_update() {
    // ±1% noise around exact center, no drift: rest detector must eventually
    // fire (it's stable), and the committed center must stay ≈ 0.
    let mut sampler = AutoSampler::new(AutoConfig::default(), RestConfig::default());
    let mut last = (0.0f64, 0.0f64);
    for t in (0..40_000u64).step_by(DT_MS as usize) {
        let raw = (noise(t) * 0.01, noise(t + 7) * 0.01);
        if let AutoEvent::Updated { new, .. } = sampler.push(t, raw, false) {
            last = new;
        }
    }
    assert!(
        last.0.abs() < 0.01 && last.1.abs() < 0.01,
        "noise learned as drift: {last:?}"
    );
}
