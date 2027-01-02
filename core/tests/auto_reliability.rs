// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-76e6a46109315ce8

use restzero_core::{AutoConfig, AutoEvent, AutoSampler, RestConfig, TriggerCal};

fn jitter(t: u64) -> f64 {
    let pattern = [
        -0.03, 0.02, -0.02, 0.03, 0.0, -0.025, 0.025, 0.01, -0.01, 0.03,
    ];
    pattern[(t / 10) as usize % pattern.len()]
}

#[test]
fn noisy_trigger_drift_near_rest_cap_is_learned() {
    let mut cal = TriggerCal::new(0.0);
    let mut learned_at = None;
    for t in (0..12_000u64).step_by(10) {
        let defl = (0.275 + jitter(t)).clamp(0.0, 1.0);
        cal.observe(t, defl);
        if cal.learned() && learned_at.is_none() {
            learned_at = Some((t, cal.rest()));
        }
    }
    let (t, rest) = learned_at.expect("noisy trigger drift must be learned");
    assert!(t < 5_000, "learned at {t} ms");
    assert!((rest - 0.275).abs() < 0.02, "rest = {rest}");
    assert!(cal.apply(0.275) < 0.05, "output = {}", cal.apply(0.275));
}

#[test]
fn noisy_trigger_drift_does_not_starve_stick_recalibration() {
    let mut cal = TriggerCal::new(0.0);
    let mut sampler = AutoSampler::new(AutoConfig::default(), RestConfig::default());
    let mut updated = None;
    for t in (0..20_000u64).step_by(10) {
        let trig = (0.275 + jitter(t)).clamp(0.0, 1.0);
        cal.observe(t, trig);
        // This mirrors the backend's stick gating.
        let held = cal.apply(trig) > 0.25;
        let stick = (0.30 + jitter(t) * 0.25, -0.22 - jitter(t) * 0.25);
        if let AutoEvent::Updated { new, .. } = sampler.push(t, stick, held) {
            updated = Some((t, new));
        }
    }
    let (t, new) = updated.expect("stick drift must auto-recenter despite trigger drift");
    assert!(t < 20_000, "updated at {t}");
    assert!(
        (new.0 - 0.30).abs() < 0.02 && (new.1 + 0.22).abs() < 0.02,
        "center {new:?}"
    );
}
