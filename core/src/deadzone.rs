// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-994bd12383d7d8f8

//! Radial (circular) deadzone with smooth rescaling.
//!
//! A per-axis ("square") deadzone distorts diagonals — the stick must travel
//! further along `x+y` than along `x` to break out. We instead gate on the
//! vector magnitude and rescale the remaining range so full deflection still
//! reaches `1.0` with no snap at the deadzone edge.

use serde::{Deserialize, Serialize};

/// Radial deadzone applied to a corrected stick position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Deadzone {
    /// Deadzone radius in normalized units, `0.0..0.9`.
    pub radius: f64,
}

impl Default for Deadzone {
    fn default() -> Self {
        Self { radius: 0.08 }
    }
}

impl Deadzone {
    pub fn new(radius: f64) -> Self {
        Self {
            radius: radius.clamp(0.0, 0.9),
        }
    }

    /// Apply the deadzone to `(x, y)` (expected in `[-1, 1]`).
    ///
    /// - inside radius → `(0, 0)`
    /// - outside → direction preserved, magnitude remapped from
    ///   `[radius, 1]` onto `[0, 1]` (continuous at the edge, `1.0` stays `1.0`)
    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        let r = (x * x + y * y).sqrt();
        if !r.is_finite() || r <= self.radius {
            return (0.0, 0.0);
        }
        let r_capped = r.min(1.0);
        let scaled = (r_capped - self.radius) / (1.0 - self.radius);
        let gain = scaled / r;
        (x * gain, y * gain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mag(v: (f64, f64)) -> f64 {
        (v.0 * v.0 + v.1 * v.1).sqrt()
    }

    #[test]
    fn inside_deadzone_is_zero() {
        let dz = Deadzone::new(0.08);
        assert_eq!(dz.apply(0.0, 0.0), (0.0, 0.0));
        assert_eq!(dz.apply(0.05, 0.05), (0.0, 0.0)); // mag ≈ 0.07 < 0.08
        assert_eq!(dz.apply(-0.07, 0.0), (0.0, 0.0));
    }

    #[test]
    fn full_deflection_stays_full() {
        let dz = Deadzone::new(0.08);
        assert!((mag(dz.apply(1.0, 0.0)) - 1.0).abs() < 1e-9);
        assert!((mag(dz.apply(0.0, -1.0)) - 1.0).abs() < 1e-9);
        // diagonal at full magnitude also stays full
        let iso = 1.0 / 2.0_f64.sqrt();
        assert!((mag(dz.apply(iso, iso)) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn edge_is_continuous() {
        let dz = Deadzone::new(0.08);
        // just inside → 0; just outside → tiny but non-zero; no jump
        let inside = mag(dz.apply(0.079, 0.0));
        let outside = mag(dz.apply(0.081, 0.0));
        assert_eq!(inside, 0.0);
        assert!((0.0..0.005).contains(&outside), "jump at edge: {outside}");
    }

    #[test]
    fn direction_preserved_on_diagonal() {
        let dz = Deadzone::new(0.1);
        let (x, y) = dz.apply(0.5, 0.5);
        // 45° in → 45° out
        assert!((x - y).abs() < 1e-12);
        assert!(x > 0.0 && y > 0.0);
    }

    #[test]
    fn monotonic_magnitude() {
        let dz = Deadzone::new(0.08);
        let mut prev = 0.0;
        for step in 8..=100 {
            let v = step as f64 / 100.0;
            let m = mag(dz.apply(v, 0.0));
            assert!(
                m >= prev - 1e-12,
                "magnitude decreased at {v}: {m} < {prev}"
            );
            prev = m;
        }
    }

    #[test]
    fn zero_deadzone_passthrough() {
        let dz = Deadzone::new(0.0);
        assert!((mag(dz.apply(0.3, 0.4)) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn non_finite_input_is_zeroed() {
        let dz = Deadzone::new(0.08);
        assert_eq!(dz.apply(f64::NAN, 0.5), (0.0, 0.0));
        assert_eq!(dz.apply(f64::INFINITY, 0.0), (0.0, 0.0));
    }
}
