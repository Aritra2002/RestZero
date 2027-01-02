// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-dd81aee8a7a9c043

//! Recentering: remove the drift offset and restore full deflection range.

use serde::{Deserialize, Serialize};

/// Hard cap on how far a center estimate may move from true zero.
/// Beyond this the potentiometer is worn out, not drifting.
pub const MAX_CENTER: f64 = 0.5;

/// Per-axis calibration: `corrected = (raw - center) * gain`.
///
/// `center` is in normalized space. `gain = 1 / (1 - |center|)` restores the
/// full `[-1, 1]` output range on the *short* side, so a drifted resting
/// position maps back to exactly `0.0` while full deflection still reaches
/// the extremes (the long side saturates slightly earlier — acceptable and
/// standard for stick recentering).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AxisCal {
    /// Estimated resting position of the axis, normalized.
    pub center: f64,
    /// Range-restore gain, derived from `center`.
    pub gain: f64,
}

impl Default for AxisCal {
    fn default() -> Self {
        Self::from_center(0.0)
    }
}

impl AxisCal {
    /// Build calibration from a center estimate (clamped to [`MAX_CENTER`]).
    pub fn from_center(center: f64) -> Self {
        let center = center.clamp(-MAX_CENTER, MAX_CENTER);
        let gain = 1.0 / (1.0 - center.abs()).max(f64::EPSILON);
        Self { center, gain }
    }

    /// Apply correction to a normalized raw value; result clamped to `[-1, 1]`.
    pub fn apply(&self, raw_n: f64) -> f64 {
        ((raw_n - self.center) * self.gain).clamp(-1.0, 1.0)
    }
}

/// Two-axis (stick) calibration.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct StickCal {
    pub x: AxisCal,
    pub y: AxisCal,
}

impl StickCal {
    pub fn from_centers(cx: f64, cy: f64) -> Self {
        Self {
            x: AxisCal::from_center(cx),
            y: AxisCal::from_center(cy),
        }
    }

    pub fn apply(&self, x: f64, y: f64) -> (f64, f64) {
        (self.x.apply(x), self.y.apply(y))
    }

    pub fn centers(&self) -> (f64, f64) {
        (self.x.center, self.y.center)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_passthrough() {
        let cal = AxisCal::from_center(0.0);
        assert_eq!(cal.gain, 1.0);
        for v in [-1.0, -0.5, 0.0, 0.25, 1.0] {
            assert_eq!(cal.apply(v), v);
        }
    }

    #[test]
    fn drifted_rest_maps_to_zero() {
        let cal = AxisCal::from_center(0.12);
        assert_eq!(cal.apply(0.12), 0.0);
        // small movements around the drifted center stay proportional
        let c = cal.apply(0.14);
        assert!(c > 0.0 && c < 0.05, "got {c}");
    }

    #[test]
    fn full_deflection_preserved() {
        // drifted center: positive side is the short side (0.9 headroom)
        let cal = AxisCal::from_center(0.1);
        assert!(
            (cal.apply(1.0) - 1.0).abs() < 1e-9,
            "short side must reach 1.0"
        );
        // negative side saturates at -1 (clipped), never beyond
        assert_eq!(cal.apply(-1.0), -1.0);
    }

    #[test]
    fn center_capped_at_max() {
        assert_eq!(AxisCal::from_center(0.9).center, MAX_CENTER);
        assert_eq!(AxisCal::from_center(-0.9).center, -MAX_CENTER);
    }

    #[test]
    fn stick_cal_centers_roundtrip() {
        let stick = StickCal::from_centers(0.05, -0.03);
        assert_eq!(stick.centers(), (0.05, -0.03));
        let (x, y) = stick.apply(0.05, -0.03);
        assert_eq!((x, y), (0.0, 0.0));
    }
}
