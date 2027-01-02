// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-4b16a29b0f623758

//! Motion primitives for the Calibration Deck.
//!
//! Timing targets follow the approved motion spec: critically damped
//! telemetry springs (~100-120 ms), short state crossfades, asymmetric
//! press/release response, and a reduced-motion mode that strips movement
//! while keeping brief opacity/state feedback.

/// Read the reduced-motion override from the environment.
pub fn env_reduced_motion() -> bool {
    std::env::var("RESTZERO_REDUCED_MOTION")
        .map(|v| parse_on(&v))
        .unwrap_or(false)
}

fn parse_on(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

pub(crate) fn pref_path() -> Option<std::path::PathBuf> {
    if let Some(dir) = std::env::var_os("RESTZERO_CONFIG_DIR") {
        return Some(std::path::PathBuf::from(dir).join("ui.conf"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return Some(
            std::path::PathBuf::from(appdata)
                .join("RestZero")
                .join("ui.conf"),
        );
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return Some(
                std::path::PathBuf::from(xdg)
                    .join("restzero")
                    .join("ui.conf"),
            );
        }
    }
    std::env::var("HOME").ok().map(|home| {
        std::path::PathBuf::from(home)
            .join(".config")
            .join("restzero")
            .join("ui.conf")
    })
}

/// Migrate the simple preference from older versions on first use.
pub(crate) fn legacy_preference() -> Option<bool> {
    if let Some(path) = pref_path() {
        if let Ok(contents) = std::fs::read_to_string(path) {
            for line in contents.lines() {
                if let Some(value) = line.trim().strip_prefix("reduced_motion=") {
                    return Some(parse_on(value));
                }
            }
        }
    }
    None
}

/// Critically damped spring for a scalar telemetry channel. Exact step so
/// behavior is independent of frame rate.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub vel: f32,
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self { value, vel: 0.0 }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.vel = 0.0;
    }

    /// Advance towards `target` with angular frequency `omega` (rad/s).
    /// `omega = 48` settles to ~2 % in roughly 120 ms.
    pub fn step(&mut self, dt: f32, target: f32, omega: f32) {
        if dt <= 0.0 || !dt.is_finite() {
            return;
        }
        let dt = dt.min(0.05);
        let x = self.value - target;
        let e = (-omega * dt).exp();
        let temp = (self.vel + omega * x) * dt;
        self.vel = (self.vel - omega * temp) * e;
        self.value = target + (x + temp) * e;
        if (self.value - target).abs() < 1e-4 && self.vel.abs() < 1e-3 {
            self.value = target;
            self.vel = 0.0;
        }
    }

    pub fn set(&mut self, dt: f32, target: f32, omega: f32, reduced: bool) -> f32 {
        if reduced {
            self.snap(target);
        } else {
            self.step(dt, target, omega);
        }
        self.value
    }
}

/// Exponential approach tuned so it reaches ~95 % in `duration` seconds.
pub fn transition(current: f32, target: f32, dt: f32, duration: f32, reduced: bool) -> f32 {
    if reduced || duration <= 0.0 {
        return target;
    }
    if dt <= 0.0 {
        return current;
    }
    let tau = (duration / 3.0).max(1e-4);
    let a = 1.0 - (-dt.min(0.1) / tau).exp();
    let v = current + (target - current) * a;
    if (v - target).abs() < 0.0005 {
        target
    } else {
        v
    }
}

/// Clamped 0..1 progress with cubic ease-out.
pub fn ease_out_cubic(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    1.0 - (1.0 - p).powi(3)
}

/// Retarget the rescue drawer from its current position, even if the user
/// changes direction halfway through the transition.
#[derive(Default)]
pub struct Drawer {
    from: f32,
    target: f32,
    start: f64,
}

impl Drawer {
    pub fn value(&mut self, now: f64, open: bool, reduced: bool) -> f32 {
        let target = if open { 1.0 } else { 0.0 };
        let t = ease_out_cubic(((now - self.start) / 0.22) as f32);
        let current = self.from + (self.target - self.from) * t;
        if reduced || target != self.target {
            self.from = if reduced { target } else { current };
            self.target = target;
            self.start = now;
            self.from
        } else {
            current
        }
    }
}

/// 0..1 alpha for a fading event of `duration` seconds at `age` seconds.
/// Returns `None` once the event has finished.
pub fn fade(age: f32, duration: f32) -> Option<f32> {
    if age < 0.0 || age >= duration {
        None
    } else {
        Some(1.0 - age / duration)
    }
}

/// Asymmetric hover/press animation shared by every custom control:
/// hover ~120 ms, press attack ~90 ms, release ~160 ms.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Interaction {
    pub hover: f32,
    pub press: f32,
}

impl Interaction {
    pub fn update(&mut self, dt: f32, hovered: bool, pressed: bool, reduced: bool) {
        if reduced {
            self.hover = if hovered { 1.0 } else { 0.0 };
            self.press = if pressed { 1.0 } else { 0.0 };
            return;
        }
        self.hover = transition(self.hover, if hovered { 1.0 } else { 0.0 }, dt, 0.12, false);
        let target = if pressed { 1.0 } else { 0.0 };
        let duration = if pressed { 0.09 } else { 0.16 };
        self.press = transition(self.press, target, dt, duration, false);
    }

    pub fn scale(&self, reduced: bool) -> f32 {
        if reduced {
            1.0
        } else {
            1.0 - 0.02 * self.press
        }
    }
}

/// Slow breathing envelope for waiting/offline indicator dots (0.25..1.0).
pub fn breathe(time: f32, reduced: bool) -> f32 {
    if reduced {
        0.75
    } else {
        0.625 + 0.375 * (time * 2.1).sin()
    }
}

/// Smooth press/release for controller schematic lamps: attack ~80 ms,
/// release ~160 ms.
pub fn lamp_amount(current: f32, dt: f32, target: f32, reduced: bool) -> f32 {
    if reduced {
        return target;
    }
    let dur = if target > current { 0.08 } else { 0.16 };
    transition(current, target, dt, dur, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_retargets_without_a_jump_and_completes_in_both_directions() {
        let mut drawer = Drawer::default();
        assert_eq!(drawer.value(0., true, false), 0.);
        assert!((drawer.value(0.11, true, false) - 0.875).abs() < 0.001);
        assert!((drawer.value(0.11, false, false) - 0.875).abs() < 0.001);
        assert_eq!(drawer.value(0.34, false, false), 0.);
        assert_eq!(drawer.value(0.35, true, true), 1.);
        assert_eq!(drawer.value(0.4, false, true), 0.);
        assert_eq!(drawer.value(1., true, false), 0.);
        assert_eq!(drawer.value(1.22, true, false), 1.);
        assert_eq!(drawer.value(2., false, false), 1.);
        assert_eq!(drawer.value(2.22, false, false), 0.);
    }

    #[test]
    fn critically_damped_spring_settles_without_overshoot() {
        let mut s = Spring::default();
        let mut peak = 0.0f32;
        for _ in 0..120 {
            s.step(1.0 / 60.0, 1.0, 48.0);
            peak = peak.max(s.value);
        }
        assert!(peak <= 1.01, "overshot to {peak}");
        assert!((s.value - 1.0).abs() < 0.005, "value = {}", s.value);
        assert!(s.vel.abs() < 0.02, "vel = {}", s.vel);
    }

    #[test]
    fn reduced_motion_snaps_immediately() {
        let mut s = Spring::default();
        assert_eq!(s.set(1.0 / 60.0, 0.7, 48.0, true), 0.7);
        assert_eq!(transition(0.0, 1.0, 1.0 / 60.0, 0.3, true), 1.0);
        let mut i = Interaction::default();
        i.update(0.016, true, true, true);
        assert_eq!(i.hover, 1.0);
        assert_eq!(i.press, 1.0);
    }

    #[test]
    fn press_is_quicker_than_release() {
        // After the same short window, the press has covered more of the
        // distance to its target than the release.
        let mut i = Interaction::default();
        let mut j = Interaction {
            press: 1.0,
            ..Default::default()
        };
        for _ in 0..2 {
            i.update(1.0 / 60.0, true, true, false);
            j.update(1.0 / 60.0, true, false, false);
        }
        let attack = i.press;
        let release = 1.0 - j.press;
        assert!(
            attack > release + 0.1,
            "attack {attack} vs release {release}"
        );

        // Capture press after ~90 ms: should be nearly complete.
        let mut k = Interaction::default();
        for _ in 0..6 {
            k.update(1.0 / 60.0, true, true, false);
        }
        assert!(k.press > 0.8, "press attack too slow: {}", k.press);
    }
}
