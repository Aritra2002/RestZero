// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-c23276754d4e7751

//! RestZero core: platform-independent stick-drift calibration.
//!
//! All values flowing through this crate are **normalized** to `[-1.0, 1.0]`
//! where `0.0` is the theoretical stick center. Conversion from raw device
//! units (e.g. `-32768..=32767`) happens at the I/O boundary via [`AxisRange`].
//!
//! Pipeline:
//! ```text
//! raw -> AxisRange::to_norm -> StickCal::apply (recenter + gain)
//!     -> Deadzone::apply (radial deadzone) -> AxisRange::from_norm -> device
//! ```
//!
//! [`AutoSampler`] watches raw normalized samples and decides *when* it is
//! safe to re-estimate the center (rest detection + guardrails).

pub mod autosample;
pub mod calibrator;
pub mod controller;
pub mod deadzone;
pub mod profile;
pub mod provenance;
pub mod rest_detector;
pub mod status;
pub mod throw;
pub mod trigger;

pub use autosample::{AutoConfig, AutoSampler, Event as AutoEvent, Reject};
pub use calibrator::{AxisCal, StickCal};
pub use deadzone::Deadzone;
pub use profile::{device_key, Profile, StickProfile};
pub use rest_detector::{RestConfig, RestDetector};
pub use throw::{COMP_MIN, FULL_MIN, TRIGGER_FULL_MIN};
pub use trigger::{HeldGate, TriggerCal, TriggerGuard};

/// Conversion between raw axis units and normalized `[-1, 1]` space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxisRange {
    pub min: f64,
    pub max: f64,
}

impl AxisRange {
    pub const fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    pub fn mid(&self) -> f64 {
        (self.min + self.max) / 2.0
    }

    pub fn half(&self) -> f64 {
        (self.max - self.min) / 2.0
    }

    /// Raw device value -> normalized `[-1, 1]`.
    pub fn to_norm(&self, raw: f64) -> f64 {
        if self.half() <= 0.0 || !raw.is_finite() {
            return 0.0;
        }
        ((raw - self.mid()) / self.half()).clamp(-1.0, 1.0)
    }

    /// Normalized `[-1, 1]` -> raw device value (clamped to the range).
    pub fn from_norm(&self, n: f64) -> f64 {
        (self.mid() + n * self.half()).clamp(self.min, self.max)
    }

    /// Raw device value -> deflection `[0, 1]` (0 = min, 1 = max).
    ///
    /// This is the natural space for one-way axes like triggers, where
    /// "released" is one end of the range rather than the middle.
    pub fn to_deflection(&self, raw: f64) -> f64 {
        let span = self.max - self.min;
        if span <= 0.0 {
            return 0.0;
        }
        if raw.is_finite() {
            ((raw - self.min) / span).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

/// Typical HID gamepad stick range.
pub const DEFAULT_RANGE: AxisRange = AxisRange {
    min: -32768.0,
    max: 32767.0,
};

/// Median of a vector. Even-length vectors use the upper-middle element.
pub(crate) fn median(mut vals: Vec<f64>) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(f64::total_cmp);
    vals[vals.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_range_roundtrip() {
        let r = DEFAULT_RANGE;
        for raw in [-32768.0, -1000.0, 0.0, 1234.5, 32767.0] {
            let n = r.to_norm(raw);
            let back = r.from_norm(n);
            assert!((back - raw).abs() < 1.0, "roundtrip failed for {raw}");
        }
    }

    #[test]
    fn axis_range_normalization() {
        let r = DEFAULT_RANGE;
        assert!((r.to_norm(-32768.0) - (-1.0)).abs() < 1e-3);
        assert!(r.to_norm(32767.0).abs() - 1.0 < 1e-3);
        // midpoint maps near zero
        assert!(r.to_norm(r.mid()).abs() < 1e-9);
    }

    #[test]
    fn deflection_conversion() {
        // typical trigger range 0..1023
        let r = AxisRange::new(0.0, 1023.0);
        assert_eq!(r.to_deflection(0.0), 0.0);
        assert_eq!(r.to_deflection(1023.0), 1.0);
        assert!((r.to_deflection(511.5) - 0.5).abs() < 1e-9);
        // clamped outside the range
        assert_eq!(r.to_deflection(-50.0), 0.0);
        assert_eq!(r.to_deflection(2000.0), 1.0);
        // degenerate range doesn't panic or divide by zero
        assert_eq!(AxisRange::new(5.0, 5.0).to_deflection(5.0), 0.0);
    }

    #[test]
    fn median_basics() {
        assert_eq!(median(vec![]), 0.0);
        assert_eq!(median(vec![3.0]), 3.0);
        assert_eq!(median(vec![1.0, 2.0, 3.0]), 2.0);
        assert_eq!(median(vec![5.0, 1.0, 3.0]), 3.0);
        // glitch rejected: two good samples + one huge outlier
        assert_eq!(median(vec![0.1, 0.1, 99.0]), 0.1);
    }
}
