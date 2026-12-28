// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-11a0f7af5575d0d8

//! Platform-agnostic correction pipeline: XInput-shaped raw state in,
//! corrected XInput-shaped state out. Shares the calibration core with the
//! Linux daemon; unit-tested on any OS.

use std::io;
use std::path::PathBuf;

use restzero_core::status::{Status, StickStatus, TriggerStatus};
use restzero_core::{
    profile as profile_store, throw, AutoConfig, AutoEvent, AutoSampler, AxisRange, Deadzone,
    HeldGate, Profile, RestConfig, StickCal, StickProfile, TriggerCal, TriggerGuard,
};

/// Corrected trigger deflection above this counts as "held" and blocks
/// *stick* auto-recalibration — the exact equivalent of the Linux pump's
/// 25% threshold on a 0..1023 range. Trigger rest learning has its own
/// range/stability rules in [`TriggerCal`], so drift above this level is
/// still learned and cleared instead of being mistaken for a held pull.
const TRIGGER_HELD_DEFL: f64 = 0.25;

/// XInput `wButtons` bits for the D-pad used by the optional right-stick
/// rescue (a dead stick sensor can't be calibrated back).
const DPAD_UP: u16 = 0x0001;
const DPAD_DOWN: u16 = 0x0002;
const DPAD_LEFT: u16 = 0x0004;
const DPAD_RIGHT: u16 = 0x0008;

/// One XInput-shaped controller state (matches `XINPUT_GAMEPAD` fields).
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct RawPad {
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
    pub lt: u8,
    pub rt: u8,
    pub buttons: u16,
}

pub type CorrectedPad = RawPad;

struct Stick {
    cal: StickCal,
    dz: Deadzone,
    sampler: AutoSampler,
    /// Last raw normalized position, `[-1, 1]`.
    raw: (f64, f64),
    /// Learned full-scale throw per direction `[X+, X−, Y+, Y−]`
    /// (see [`throw`]); `0` = unlearned → passthrough.
    throw: throw::ThrowLearner,
}

pub struct Pipeline {
    left: Stick,
    right: Stick,
    /// Rest-drift correction per trigger (learned, persisted).
    trig_cal: [TriggerCal; 2],
    /// Learned full-pull throw per trigger (rest-corrected space);
    /// `0` = unlearned → passthrough.
    trig_throw: [throw::TriggerThrow; 2],
    /// Glitch filter per trigger: bridges transient dropouts and smooths
    /// jitter from a worn trigger pot / flaky link.
    trig_guard: [TriggerGuard; 2],
    /// Debounce for "trigger held" gating so a one-frame sensor spike does
    /// not reset the stick rest hold.
    trig_held: [HeldGate; 2],
    /// True raw trigger deflections `[0, 1]` as the pad reported them —
    /// the status API shows these for diagnosis.
    trig_raw: [f64; 2],
    /// Filtered trigger deflections `[0, 1]` the correction chain uses.
    trig_defl: [f64; 2],
    profile: Profile,
    config_dir: PathBuf,
    frames: u64,
    /// Last observed `wButtons` bitmask (for the status API).
    buttons: u16,
    /// Optional fallback for dead stick axes: D-pad left/right drives a
    /// stick's X at full deflection and D-pad up/down drives its Y. Every
    /// axis is independent and persisted per profile.
    rescue_lx: bool,
    rescue_ly: bool,
    rescue_rx: bool,
    rescue_ry: bool,
    /// Thumb axes are `i16` on XInput: `-32768..32767`.
    range: AxisRange,
}

impl Stick {
    /// The full output chain for a recentered position: undo a short
    /// physical throw *per direction* (a full push reads as a full push
    /// whichever way it goes — cardinals and diagonals alike), then the
    /// radial deadzone.
    fn out_from(&self, c: (f64, f64)) -> (f64, f64) {
        let gx = self.throw.scale(c.0, 0);
        let gy = self.throw.scale(c.1, 1);
        self.dz.apply(gx, gy)
    }

    /// Corrected normalized output — exactly what games receive, in `[-1, 1]`.
    fn out_norm(&self) -> (f64, f64) {
        self.out_from(self.cal.apply(self.raw.0, self.raw.1))
    }
}

impl Pipeline {
    pub fn new(config_dir: PathBuf, slot_key: String) -> io::Result<Self> {
        let profile = profile_store::load(&config_dir, &slot_key)?
            .unwrap_or_else(|| Profile::new(slot_key));
        let range = AxisRange::new(-32768.0, 32767.0);
        let mk = |sp: &StickProfile| Stick {
            cal: StickCal::from_centers(sp.center.0, sp.center.1),
            dz: Deadzone::new(sp.deadzone),
            sampler: {
                let mut s = AutoSampler::new(AutoConfig::default(), RestConfig::default());
                s.set_center(sp.center);
                s
            },
            raw: (0.0, 0.0),
            throw: throw::ThrowLearner::from_profile(sp.full_scale),
        };
        let rescue_lx = profile.rescue_lx;
        let rescue_ly = profile.rescue_ly;
        let rescue_rx = profile.rescue_rx;
        let rescue_ry = profile.rescue_ry;
        let p = Self {
            left: mk(&profile.left),
            right: mk(&profile.right),
            trig_cal: [
                TriggerCal::new(profile.triggers.0),
                TriggerCal::new(profile.triggers.1),
            ],
            trig_throw: [
                throw::TriggerThrow::new(profile.trigger_full.0),
                throw::TriggerThrow::new(profile.trigger_full.1),
            ],
            trig_guard: [TriggerGuard::new(), TriggerGuard::new()],
            trig_held: [HeldGate::new(), HeldGate::new()],
            trig_raw: [0.0, 0.0],
            trig_defl: [0.0, 0.0],
            profile,
            config_dir,
            frames: 0,
            buttons: 0,
            rescue_lx,
            rescue_ly,
            rescue_rx,
            rescue_ry,
            range,
        };
        // NOTE: trigger rests are NOT seeded — `TriggerCal` starts unlearned
        // and snaps to the first genuine released observation, which is
        // exact. (A held-from-boot trigger is rejected by its learn window.)
        Ok(p)
    }

    fn correct_stick(s: &mut Stick, range: &AxisRange) -> (i16, i16, bool) {
        // `s.raw` was updated from this frame before the samplers ran, so
        // rest detection, commit calibration, and output all use the same
        // fresh frame (no one-frame lag from the previous packet).
        // Learn from the RE-CENTERED position: drift shifts the reachable
        // region, and only post-recenter values are what gets scaled —
        // learning from raw would leave a drifted pad short of full
        // output. A full 360° rotation sweeps every direction through
        // the gate edge, so each stop learns independently.
        let c = s.cal.apply(s.raw.0, s.raw.1);
        let grew = s.throw.observe(c);
        let (dx, dy) = s.out_from(c);
        // Round half UP, not half away from zero: on an i16 range the exact
        // center normalizes back to -0.5, and `f64::round()` would turn rest
        // into -1 instead of 0.
        let clamp = |v: f64| (v + 0.5).floor().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        (clamp(range.from_norm(dx)), clamp(range.from_norm(dy)), grew)
    }

    /// One D-pad axis as a rescued stick axis: negative only → −1,
    /// positive only → +1, neither/both → none.
    fn dpad_axis(buttons: u16, neg: u16, pos: u16) -> Option<f64> {
        match (buttons & neg != 0, buttons & pos != 0) {
            (true, false) => Some(-1.0),
            (false, true) => Some(1.0),
            _ => None,
        }
    }

    /// Horizontal override from the D-pad when X rescue is enabled:
    /// left only → −1, right only → +1, neither/both → none.
    fn dpad_x_rescue(enabled: bool, buttons: u16) -> Option<f64> {
        if !enabled {
            return None;
        }
        Self::dpad_axis(buttons, DPAD_LEFT, DPAD_RIGHT)
    }

    /// Vertical override from the D-pad when Y rescue is enabled:
    /// down only → −1, up only → +1, neither/both → none.
    fn dpad_y_rescue(enabled: bool, buttons: u16) -> Option<f64> {
        if !enabled {
            return None;
        }
        Self::dpad_axis(buttons, DPAD_DOWN, DPAD_UP)
    }

    fn fix_trigger(cal: &TriggerCal, full: f64, defl: f64) -> u8 {
        (throw::scale_trigger(cal.apply(defl), full) * 255.0).round().clamp(0.0, 255.0) as u8
    }

    /// Run one frame: learn, correct, count. Sampler commits persist the
    /// profile (errors logged, never fatal).
    pub fn push(&mut self, raw: RawPad, now_ms: u64) -> CorrectedPad {
        // Triggers: keep the true raw for the dashboard (diagnosis), but
        // learn/correct from the glitch-filtered deflection — a worn
        // trigger's momentary collapses and jitter never reach games or
        // the rest/throw learners. Rest learning runs continuously on its
        // own pull/stability rules: a trigger drifting above the old held
        // threshold must still be adopted, and a clearing drift must follow
        // it back toward zero. A near-maximal pull also records this pad's
        // physical stop.
        self.trig_raw = [raw.lt as f64 / 255.0, raw.rt as f64 / 255.0];
        self.trig_defl = [
            self.trig_guard[0].filter(self.trig_raw[0], now_ms),
            self.trig_guard[1].filter(self.trig_raw[1], now_ms),
        ];
        let mut trig_new_full = false;
        for i in 0..2 {
            self.trig_cal[i].observe(now_ms, self.trig_defl[i]);
            let corrected = self.trig_cal[i].apply(self.trig_defl[i]);
            trig_new_full |= self.trig_throw[i].observe(corrected);
        }
        let lt_out =
            Self::fix_trigger(&self.trig_cal[0], self.trig_throw[0].values(), self.trig_defl[0]);
        let rt_out =
            Self::fix_trigger(&self.trig_cal[1], self.trig_throw[1].values(), self.trig_defl[1]);
        // A real button press or a trigger pulled after rest correction
        // blocks stick sampling; a drift-corrected trigger reading near
        // zero does not, so unrelated stick drift still auto-recenters.
        // Trigger-held is debounced so a one-frame sensor spike does not
        // reset the stick rest hold.
        let mut trig_held = false;
        for i in 0..2 {
            let pulled = self.trig_cal[i].apply(self.trig_defl[i]) > TRIGGER_HELD_DEFL;
            if self.trig_held[i].update(now_ms, pulled) {
                trig_held = true;
            }
        }
        let held = raw.buttons != 0 || trig_held;

        // Publish this frame's raw stick positions before the samplers run.
        self.left.raw = (
            self.range.to_norm(raw.thumb_lx as f64),
            self.range.to_norm(raw.thumb_ly as f64),
        );
        self.right.raw = (
            self.range.to_norm(raw.thumb_rx as f64),
            self.range.to_norm(raw.thumb_ry as f64),
        );

        // Stick samplers (rest detection + guardrails live in core).
        let mut persist = false;
        match self.left.sampler.push(now_ms, self.left.raw, held) {
            AutoEvent::Updated { new, .. } => {
                self.left.cal = StickCal::from_centers(new.0, new.1);
                persist = true;
            }
            _ => {}
        }
        match self.right.sampler.push(now_ms, self.right.raw, held) {
            AutoEvent::Updated { new, .. } => {
                self.right.cal = StickCal::from_centers(new.0, new.1);
                persist = true;
            }
            _ => {}
        }
        // Persist when a trigger baseline has moved noticeably too.
        let t = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
        if (t.0 - self.profile.triggers.0).abs() > 0.002
            || (t.1 - self.profile.triggers.1).abs() > 0.002
        {
            persist = true;
        }
        let (lx, ly, lgrew) = Self::correct_stick(&mut self.left, &self.range);
        let (rx, ry, rgrew) = Self::correct_stick(&mut self.right, &self.range);
        // Optional dead-sensor rescue: D-pad left/right and/or up/down
        // become full stick X/Y output for whichever axes are enabled.
        // Applied only to the output — never to the raw/learning path
        // (the sensor itself is dead).
        let rescue_to_i16 = |dir: Option<f64>, fallback: i16| match dir {
            Some(d) if d > 0.0 => i16::MAX,
            Some(_) => i16::MIN,
            None => fallback,
        };
        let lx = rescue_to_i16(Self::dpad_x_rescue(self.rescue_lx, raw.buttons), lx);
        let ly = rescue_to_i16(Self::dpad_y_rescue(self.rescue_ly, raw.buttons), ly);
        let rx = rescue_to_i16(Self::dpad_x_rescue(self.rescue_rx, raw.buttons), rx);
        let ry = rescue_to_i16(Self::dpad_y_rescue(self.rescue_ry, raw.buttons), ry);
        // A newly learned full-scale range (stick or trigger) must persist too.
        persist = persist || lgrew || rgrew || trig_new_full;
        if persist {
            if let Err(e) = self.save() {
                eprintln!("RestZero: profile save failed: {e}");
            }
        }
        self.buttons = raw.buttons;
        self.frames += 1;

        CorrectedPad {
            thumb_lx: lx,
            thumb_ly: ly,
            thumb_rx: rx,
            thumb_ry: ry,
            lt: lt_out,
            rt: rt_out,
            buttons: raw.buttons,
        }
    }

    /// Manual "Recalibrate now": commit the current rest as center AND
    /// restart full-scale learning (every stick direction and both
    /// triggers) — one button, then push both sticks through a full
    /// rotation and pull both triggers fully to relearn the range.
    pub fn force_recenter(&mut self) {
        let (l, r) = (self.left.raw, self.right.raw);
        self.left.cal = StickCal::from_centers(l.0, l.1);
        self.left.sampler.set_center(l);
        self.right.cal = StickCal::from_centers(r.0, r.1);
        self.right.sampler.set_center(r);
        self.left.throw.clear();
        self.right.throw.clear();
        self.trig_throw = [throw::TriggerThrow::new(0.0), throw::TriggerThrow::new(0.0)];
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        eprintln!(
            "RestZero: manual recalibrate → L({:+.4},{:+.4}) R({:+.4},{:+.4})",
            l.0, l.1, r.0, r.1
        );
        eprintln!(
            "RestZero: full-scale relearning — rotate both sticks once to every edge, \
             then pull both triggers fully"
        );
    }

    /// "Reset profile": factory defaults, applied live and persisted.
    pub fn reset_profile(&mut self) {
        self.profile.left = StickProfile::default();
        self.profile.right = StickProfile::default();
        self.profile.triggers = (0.0, 0.0);
        self.rescue_lx = false;
        self.rescue_ly = false;
        self.rescue_rx = false;
        self.rescue_ry = false;
        for s in [&mut self.left, &mut self.right] {
            s.cal = StickCal::from_centers(0.0, 0.0);
            s.sampler.set_center((0.0, 0.0));
            s.dz = Deadzone::new(StickProfile::default().deadzone);
            s.throw.clear();
        }
        self.trig_cal = [TriggerCal::new(0.0), TriggerCal::new(0.0)];
        self.trig_throw = [throw::TriggerThrow::new(0.0), throw::TriggerThrow::new(0.0)];
        self.trig_held = [HeldGate::new(), HeldGate::new()];
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        eprintln!("RestZero: profile reset to defaults");
    }

    /// Persist centers/deadzones/trigger rests to the profile file.
    pub fn save(&mut self) -> io::Result<()> {
        self.profile.left = StickProfile {
            center: self.left.sampler.center(),
            deadzone: self.left.dz.radius,
            full_scale: self.left.throw.values(),
        };
        self.profile.right = StickProfile {
            center: self.right.sampler.center(),
            deadzone: self.right.dz.radius,
            full_scale: self.right.throw.values(),
        };
        self.profile.triggers = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
        self.profile.trigger_full = (self.trig_throw[0].values(), self.trig_throw[1].values());
        self.profile.rescue_lx = self.rescue_lx;
        self.profile.rescue_ly = self.rescue_ly;
        self.profile.rescue_rx = self.rescue_rx;
        self.profile.rescue_ry = self.rescue_ry;
        profile_store::save(&self.config_dir, &self.profile)
    }

    pub fn rescue_lx(&self) -> bool {
        self.rescue_lx
    }
    pub fn rescue_ly(&self) -> bool {
        self.rescue_ly
    }
    /// Whether the D-pad right-stick-X rescue is active for this pad.
    pub fn rescue_rx(&self) -> bool {
        self.rescue_rx
    }
    /// Whether the D-pad right-stick-Y rescue is active for this pad.
    pub fn rescue_ry(&self) -> bool {
        self.rescue_ry
    }

    fn log_rescue_change(&self, label: &str, on: bool) {
        eprintln!(
            "RestZero: {label} D-pad rescue {}",
            if on { "ON" } else { "OFF" }
        );
    }

    pub fn set_rescue_lx(&mut self, on: bool) {
        self.rescue_lx = on;
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        self.log_rescue_change("left-stick X", on);
    }

    pub fn set_rescue_ly(&mut self, on: bool) {
        self.rescue_ly = on;
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        self.log_rescue_change("left-stick Y", on);
    }

    /// Toggle/apply the D-pad → right-stick-X rescue (persisted).
    pub fn set_rescue_rx(&mut self, on: bool) {
        self.rescue_rx = on;
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        self.log_rescue_change("right-stick X", on);
    }

    /// Toggle/apply the D-pad → right-stick-Y rescue (persisted).
    pub fn set_rescue_ry(&mut self, on: bool) {
        self.rescue_ry = on;
        if let Err(e) = self.save() {
            eprintln!("RestZero: profile save failed: {e}");
        }
        self.log_rescue_change("right-stick Y", on);
    }

    pub fn slot_key(&self) -> &str {
        &self.profile.key
    }

    /// Snapshot for the status API (same contract as the Linux daemon).
    pub fn status(&self, device: &str, uptime_sec: u64) -> Status {
        let rescue_lx = Self::dpad_x_rescue(self.rescue_lx, self.buttons);
        let rescue_ly = Self::dpad_y_rescue(self.rescue_ly, self.buttons);
        let rescue_rx = Self::dpad_x_rescue(self.rescue_rx, self.buttons);
        let rescue_ry = Self::dpad_y_rescue(self.rescue_ry, self.buttons);
        let st = |s: &Stick, override_x: Option<f64>, override_y: Option<f64>| -> StickStatus {
            let (mut dx, mut dy) = s.out_norm();
            if let Some(d) = override_x {
                dx = d;
            }
            if let Some(d) = override_y {
                dy = d;
            }
            let c = s.sampler.center();
            StickStatus {
                raw: [s.raw.0, s.raw.1],
                out: [dx, dy],
                center: [c.0, c.1],
                deadzone: s.dz.radius,
            }
        };
        Status {
            connected: true,
            device: device.to_string(),
            virtual_node: "ViGEmBus virtual Xbox 360 pad".to_string(),
            left: st(&self.left, rescue_lx, rescue_ly),
            right: st(&self.right, rescue_rx, rescue_ry),
            triggers: TriggerStatus {
                // True raw (pre-filter) so a failing trigger is visible
                // on the dashboard; `out` shows the corrected value.
                raw: self.trig_raw,
                out: [
                    throw::scale_trigger(
                        self.trig_cal[0].apply(self.trig_defl[0]),
                        self.trig_throw[0].values(),
                    ),
                    throw::scale_trigger(
                        self.trig_cal[1].apply(self.trig_defl[1]),
                        self.trig_throw[1].values(),
                    ),
                ],
                rest: [self.trig_cal[0].rest(), self.trig_cal[1].rest()],
            },
            buttons: Some(self.buttons as u32),
            rescue_lx: Some(self.rescue_lx),
            rescue_ly: Some(self.rescue_ly),
            rescue_rx: Some(self.rescue_rx),
            rescue_ry: Some(self.rescue_ry),
            console: None,
            frames: self.frames,
            uptime_sec,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "restzero-pipetest-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Rest position that carries drift on the right stick.
    fn drifted() -> RawPad {
        RawPad {
            thumb_rx: 4260, // ≈ +0.13 normalized — the real drift seen on hardware
            thumb_ry: -1000,
            ..Default::default()
        }
    }

    #[test]
    fn profile_center_zeroes_drift() {
        // A previous session learned the center and saved it; a fresh load
        // must apply it so the same physical drift reads as exact rest.
        let dir = tmpdir("center");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        p.right.cal = StickCal::from_centers(0.13, -0.03);
        p.right.sampler.set_center((0.13, -0.03));
        p.save().unwrap();

        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(drifted(), 0);
        assert_eq!(out.thumb_rx, 0, "known drift must be fully corrected");
        assert_eq!(out.thumb_ry, 0);
    }

    #[test]
    fn force_recenter_zeroes_current_rest() {
        let dir = tmpdir("recenter");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = drifted();
        let before = p.push(raw, 0);
        assert_ne!(before.thumb_rx, 0, "drift must be visible before recalibrating");
        p.force_recenter();
        let after = p.push(raw, 10);
        assert_eq!(after.thumb_rx, 0);
        assert_eq!(after.thumb_ry, 0);
    }

    #[test]
    fn deadzone_swallows_small_deflection() {
        let dir = tmpdir("deadzone");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // ~0.03 normalized — inside the 0.08 radius
        let out = p.push(
            RawPad {
                thumb_lx: 983,
                thumb_ly: 0,
                ..Default::default()
            },
            0,
        );
        assert_eq!((out.thumb_lx, out.thumb_ly), (0, 0), "inside deadzone → 0");
        // ~0.5 normalized — well outside
        let out = p.push(
            RawPad {
                thumb_lx: 16384,
                thumb_ly: 0,
                ..Default::default()
            },
            10,
        );
        assert!(out.thumb_lx > 14000, "outside deadzone → passes, got {}", out.thumb_lx);
        assert!(out.thumb_lx < 16400, "and is not over-amplified, got {}", out.thumb_lx);
    }

    #[test]
    fn trigger_rest_learned_and_zeroed_pull_full() {
        let dir = tmpdir("triggers");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // rest sits at 6/255 (≈2.4% phantom press, same as the real RT)
        for i in 0..40 {
            let out = p.push(
                RawPad {
                    lt: 6,
                    rt: 6,
                    ..Default::default()
                },
                i * 5,
            );
            if i < 5 {
                // learning: EMA has not converged yet, but must stay small
                assert!(out.lt <= 6, "never amplify the phantom press");
            }
        }
        let out = p.push(RawPad { lt: 6, rt: 6, ..Default::default() }, 999);
        assert_eq!(out.lt, 0, "rest must read exactly 0 after learning");
        assert_eq!(out.rt, 0);
        // a full pull still reaches 100% on its very first frame
        // (upward moves bypass the glitch guard's smoothing)
        let out = p.push(RawPad { lt: 255, rt: 255, ..Default::default() }, 1004);
        assert_eq!(out.lt, 255);
        assert_eq!(out.rt, 255);
        // A fast release from a firm pull is indistinguishable from a
        // dropout for ~100 ms (the hold), then the low reading is
        // believed — and it must land back on the learned baseline.
        let _ = p.push(RawPad { lt: 6, rt: 6, ..Default::default() }, 1009);
        let _ = p.push(RawPad { lt: 6, rt: 6, ..Default::default() }, 1059);
        let out = p.push(RawPad { lt: 6, rt: 6, ..Default::default() }, 1120);
        assert_eq!(out.lt, 0, "baseline must survive pulls");
        assert_eq!(out.rt, 0);
    }

    #[test]
    fn buttons_pass_through_untouched() {
        let dir = tmpdir("buttons");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                buttons: 0x1231, // A|START|LB|DPAD_UP-ish mix
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.buttons, 0x1231);
        let out = p.push(RawPad::default(), 5);
        assert_eq!(out.buttons, 0);
    }

    #[test]
    fn reset_restores_defaults_and_persists() {
        let dir = tmpdir("reset");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(drifted(), 0); // current rest carries the drift
        p.force_recenter(); // writes a non-default center
        let out = p.push(drifted(), 5);
        assert_eq!(out.thumb_rx, 0, "precondition: drift corrected");
        p.reset_profile();
        // defaults applied live: raw drift is visible again (center 0)
        let out = p.push(drifted(), 10);
        assert_ne!(out.thumb_rx, 0, "reset must undo the correction");
        // and persisted: a fresh load sees the defaults
        let re = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        assert_eq!(re.profile.left.center, (0.0, 0.0));
        assert_eq!(re.profile.right.center, (0.0, 0.0));
        assert_eq!(re.profile.triggers, (0.0, 0.0));
        assert!((re.profile.left.deadzone - 0.08).abs() < 1e-12);
    }

    #[test]
    fn status_snapshot_shape() {
        let dir = tmpdir("status");
        let mut p = Pipeline::new(dir, "xinput:slot1".into()).unwrap();
        assert_eq!(p.slot_key(), "xinput:slot1");
        p.push(RawPad { lt: 6, ..Default::default() }, 0);
        let s = p.status("Xbox controller (XInput slot 1)", 42);
        assert!(s.connected);
        assert!(s.device.contains("slot 1"));
        assert!(s.virtual_node.contains("ViGEm"));
        assert_eq!(s.uptime_sec, 42);
        assert_eq!(s.frames, 1);
        assert_eq!(s.buttons, Some(0), "no buttons pressed yet");
        // must serialize into the exact contract the UI parses
        let json = serde_json::to_string(&s).unwrap();
        for key in [
            "connected",
            "device",
            "left",
            "right",
            "triggers",
            "buttons",
            "frames",
        ] {
            assert!(json.contains(&format!("\"{key}\"")), "missing {key}: {json}");
        }
        let back: Status = serde_json::from_str(&json).unwrap();
        assert!(back.connected);
    }

    #[test]
    fn short_throw_still_reaches_full_output() {
        // This pad's physical stop reports ~0.90 of the i16 range — the
        // exact hardware behaviour behind "sliding right doesn't fully go
        // right". Two agreeing edge frames learn the throw; from then on
        // a full push must read as full.
        let dir = tmpdir("throw");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let full = (0.90 * 32767.0) as i16;
        let _ = p.push(RawPad { thumb_rx: full, ..Default::default() }, 0);
        let out = p.push(RawPad { thumb_rx: full, ..Default::default() }, 5);
        assert_eq!(out.thumb_rx, i16::MAX, "second edge frame commits the range");
        // and the learned range persists across restarts
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(RawPad { thumb_rx: full, ..Default::default() }, 5);
        assert_eq!(out.thumb_rx, i16::MAX, "learned full_scale must survive reload");
        // a half push stays proportional: 0.45/0.90 = 0.50, then the
        // deadzone rescales it to (0.50-0.08)/0.92 ≈ 0.4565
        let out = p.push(
            RawPad {
                thumb_rx: (0.45 * 32767.0) as i16,
                ..Default::default()
            },
            10,
        );
        let expect = (((0.45f64 / 0.90) - 0.08) / (1.0 - 0.08) * 32767.5).round() as i16;
        assert!(
            (out.thumb_rx - expect).abs() <= 2,
            "half push stays proportional, got {} want {expect}",
            out.thumb_rx
        );
    }

    #[test]
    fn learning_uses_recentered_values_so_drift_reaches_full() {
        // The pad rests at (0.13, −0.03) — drift. Its physical +X stop
        // reads only 0.95 raw, which after recentering is 0.9425 (gain
        // 1.149). Learning the RAW value (the old behaviour) would scale
        // 0.9425 by 0.95 and fall ~1 % short of full — permanently, no
        // matter how hard you push. Learning the recentered value must
        // read exactly full. (Y sits at its learned center so the vector
        // is pure +X — a nonzero Y component would legally trip the
        // radial unit-magnitude cap on X.)
        let dir = tmpdir("driftrange");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        p.right.cal = StickCal::from_centers(0.13, -0.03);
        p.right.sampler.set_center((0.13, -0.03));
        let stop = (0.95 * 32767.0) as i16;
        let y_at_center = (-0.03 * 32767.0) as i16;
        let frame = RawPad {
            thumb_rx: stop,
            thumb_ry: y_at_center,
            ..Default::default()
        };
        let _ = p.push(frame, 0);
        let out = p.push(frame, 5);
        assert_eq!(
            out.thumb_rx, i16::MAX,
            "a drifted pad's full push must still read full"
        );
    }

    #[test]
    fn every_direction_learns_independently() {
        // Asymmetric throw: right stops at 0.90, left reaches the full
        // -32768, up stops at 0.85. Each direction must reach full output
        // on its own — learning one direction never distorts another.
        let dir = tmpdir("dirs");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let r = (0.90 * 32767.0) as i16;
        let u = (0.85 * 32767.0) as i16;
        // two agreeing frames per direction (confirmation), one direction
        // at a time (a diagonal caps each component at 1/√2 by design —
        // that's the radial deadzone, not a bug)
        let _ = p.push(RawPad { thumb_rx: r, ..Default::default() }, 0);
        let out = p.push(RawPad { thumb_rx: r, ..Default::default() }, 5);
        assert_eq!(out.thumb_rx, i16::MAX, "+X must reach full");
        let _ = p.push(RawPad { thumb_ry: u, ..Default::default() }, 10);
        let out = p.push(RawPad { thumb_ry: u, ..Default::default() }, 15);
        assert_eq!(out.thumb_ry, i16::MAX, "+Y must reach full");
        let _ = p.push(RawPad { thumb_rx: i16::MIN, ..Default::default() }, 20);
        let out = p.push(RawPad { thumb_rx: i16::MIN, ..Default::default() }, 25);
        assert_eq!(out.thumb_rx, i16::MIN, "-X (full throw) stays full");
        // reload: all learned directions survive (scaling comes from the
        // profile, so a single frame already reads full)
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(RawPad { thumb_rx: r, ..Default::default() }, 30);
        assert_eq!(out.thumb_rx, i16::MAX, "+X survives reload");
        let out = p.push(RawPad { thumb_ry: u, ..Default::default() }, 35);
        assert_eq!(out.thumb_ry, i16::MAX, "+Y survives reload");
        let out = p.push(RawPad { thumb_rx: i16::MIN, ..Default::default() }, 40);
        assert_eq!(out.thumb_rx, i16::MIN, "-X survives reload");
        // -Y was never pushed fully → unlearned → passthrough, not amplified
        let out = p.push(
            RawPad {
                thumb_ry: -(0.40 * 32767.0) as i16,
                ..Default::default()
            },
            45,
        );
        // deadzone rescale of an untouched 0.40: (0.40-0.08)/0.92 ≈ 0.348
        let mag = (((0.40f64 - 0.08) / (1.0 - 0.08)) * 32767.5).round() as i16;
        assert!(
            (out.thumb_ry + mag).abs() < 50,
            "unlearned -Y must stay proportional, got {} want -{mag}",
            out.thumb_ry
        );
    }

    #[test]
    fn full_rotation_reaches_every_direction_and_the_corner() {
        // The stick travels a circle, not four lines: sweep the gate like
        // one full 360° rotation (cardinals AND diagonals — a circular
        // gate tops out at ~0.707 per axis at 45°) and verify every
        // direction then reads full.
        let dir = tmpdir("rot");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let v = |n: f64| (n * 32767.0) as i16;
        let sweep = [
            (v(0.92), 0i16),     // +X edge
            (v(0.65), v(0.65)),  // 45° — diagonal edge
            (0i16, v(0.88)),     // +Y edge
            (v(-0.65), v(0.65)), // 135°
            (v(-0.95), 0i16),    // −X edge
            (v(-0.65), v(-0.65)), // 225°
            (0i16, v(-0.90)),    // −Y edge
            (v(0.65), v(-0.65)), // 315°
        ];
        let mut t = 0;
        for (x, y) in sweep {
            for _ in 0..2 {
                p.push(
                    RawPad {
                        thumb_rx: x,
                        thumb_ry: y,
                        ..Default::default()
                    },
                    t,
                );
                t += 5;
            }
        }
        // every cardinal direction now reads full on its own
        let cases = [
            (v(0.92), 0i16, true, i16::MAX, "+X"),
            (0i16, v(0.88), false, i16::MAX, "+Y"),
            (v(-0.95), 0i16, true, i16::MIN, "−X"),
            (0i16, v(-0.90), false, i16::MIN, "−Y"),
        ];
        for (x, y, is_x, want, what) in cases {
            let out = p.push(
                RawPad {
                    thumb_rx: x,
                    thumb_ry: y,
                    ..Default::default()
                },
                t,
            );
            t += 5;
            let got = if is_x { out.thumb_rx } else { out.thumb_ry };
            assert_eq!(got, want, "{what} after a full rotation");
        }
        // the corner: both axes at the diagonal edge must come out as a
        // FULL-MAGNITUDE vector (like real hardware's 45° reading of
        // ~0.707 per axis — magnitude 1.0, direction preserved)
        let out = p.push(
            RawPad {
                thumb_rx: v(0.65),
                thumb_ry: v(0.65),
                ..Default::default()
            },
            t,
        );
        let mag = ((out.thumb_rx as f64).powi(2) + (out.thumb_ry as f64).powi(2)).sqrt();
        assert!(
            mag > 0.98 * 32767.5,
            "corner must read full magnitude, got {mag}"
        );
        // direction stays within a few percent (per-axis normalization of a
        // slightly elliptical gate skews 45° a little — by design)
        let skew = (out.thumb_rx - out.thumb_ry).abs() as f64 / 32767.5;
        assert!(skew < 0.05, "corner direction skewed by {skew:.3}");
    }

    #[test]
    fn one_glitch_frame_never_rescales_a_direction() {
        // A single stray full-deflection frame (BT glitch) must not be
        // trusted as the pad's physical stop — otherwise that direction
        // would be capped at the glitch value forever.
        let dir = tmpdir("glitch");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let _ = p.push(RawPad { thumb_rx: i16::MAX, ..Default::default() }, 0); // glitch
        let _ = p.push(
            RawPad {
                thumb_rx: (0.90 * 32767.0) as i16,
                ..Default::default()
            },
            5,
        );
        let out = p.push(
            RawPad {
                thumb_rx: (0.90 * 32767.0) as i16,
                ..Default::default()
            },
            10,
        );
        assert_eq!(
            out.thumb_rx, i16::MAX,
            "the real 0.90 push must reach full — the glitch must not have \
             poisoned the range (poisoned → {})",
            out.thumb_rx
        );
    }

    #[test]
    fn trigger_short_throw_reaches_full_pull() {
        // This trigger's stop reports only 90 % (230/255). Two agreeing
        // frames commit the range (a single glitch frame must not define
        // it), then the output must hit 100 % — and partial pulls stay
        // honest.
        let dir = tmpdir("trigfull");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(RawPad { lt: 230, ..Default::default() }, 0);
        let out = p.push(RawPad { lt: 230, ..Default::default() }, 5);
        assert_eq!(out.lt, 255, "confirming frame commits the range");
        // persists across restart
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(RawPad { lt: 230, ..Default::default() }, 5);
        assert_eq!(out.lt, 255, "learned trigger full must survive reload");
        // Partial pulls stay proportional: 114/230 of the learned throw.
        // A direct full→half step is exactly what the dropout guard can't
        // distinguish from a glitch, so it bridges briefly first — after
        // the hold expires the true position is believed and scaled.
        let _ = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            10,
        );
        let _ = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            60,
        );
        let out = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            120,
        );
        let expected = (114.0f64 / 230.0 * 255.0).round() as u8; // ≈ 126
        assert!(
            (out.lt as i32 - expected as i32).abs() <= 1,
            "partial pull stays proportional, got {} want {expected}",
            out.lt
        );
        // a pull below the trust threshold never becomes "full"
        let mut p = Pipeline::new(tmpdir("trigpart"), "xinput:slot0".into()).unwrap();
        let out = p.push(RawPad { lt: 200, ..Default::default() }, 0); // 0.78 < 0.9
        assert_eq!(out.lt, 200, "partial pull must not rescale anything");
    }

    #[test]
    fn ordinary_pushes_never_rescale_the_range() {
        // Values below FULL_MIN are movement, not full throws: a session
        // that never pushes fully must keep gain 1.0 (no distortion).
        let dir = tmpdir("norescale");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(RawPad { thumb_rx: 20000, ..Default::default() }, 0); // ≈0.61
        // 0.61 with deadzone 0.08 → (0.61-0.08)/0.92 ≈ 0.576
        assert!(
            out.thumb_rx > 17000 && out.thumb_rx < 20500,
            "unlearned range must pass through, got {}",
            out.thumb_rx
        );
    }

    #[test]
    fn buttons_surface_in_status() {
        let dir = tmpdir("btnstatus");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        p.push(RawPad { buttons: 0x1000, ..Default::default() }, 0);
        assert_eq!(p.status("pad", 0).buttons, Some(0x1000));
        p.push(RawPad::default(), 5);
        assert_eq!(p.status("pad", 0).buttons, Some(0));
    }

    #[test]
    fn reset_clears_learned_full_scale() {
        let dir = tmpdir("resetfull");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(
            RawPad {
                thumb_rx: 29490,
                lt: 230,
                ..Default::default()
            },
            0,
        ); // learns ~0.9 throw + trigger full
        p.reset_profile();
        let re = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        assert_eq!(re.profile.right.full_scale, [0.0; 4]);
        assert_eq!(re.profile.trigger_full, (0.0, 0.0));
    }

    #[test]
    fn trigger_pull_blocks_sampler_but_still_corrects() {
        // A held trigger must not be mistaken for stick rest — exercised by
        // core's AutoSampler via the `held` flag; here we only assert the
        // pipeline forwards `held` semantics without corrupting output.
        let dir = tmpdir("held");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                rt: 200, // > 25% → held
                thumb_lx: 20000,
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.rt, 200, "held trigger passes through");
        assert!(out.thumb_lx > 18000, "stick still corrected but moving");
    }

    /// Feed a fixed raw state for `ms` at 200 Hz, returning the last output.
    fn drive(p: &mut Pipeline, raw: RawPad, ms: u64) -> CorrectedPad {
        let mut out = CorrectedPad::default();
        for t in (0..ms).step_by(5) {
            out = p.push(raw, t);
        }
        out
    }

    #[test]
    fn large_vertical_drift_is_fixed_automatically() {
        // Vertical-only (~0.32 up) drift, well past the old 0.25 rest gate
        // and 0.15 auto-center cap: no button press, no manual recalibrate —
        // simply leaving the pad alone must learn and zero it.
        let dir = tmpdir("bigydrift");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 0,
            thumb_ry: 10486, // ≈ +0.32 normalized
            ..Default::default()
        };
        let first = p.push(raw, 0);
        assert!(
            first.thumb_ry > 6000,
            "drift visible before learning, got {}",
            first.thumb_ry
        );
        // 5 s rest hold + 3 s window (jump reject) + 3 s window (commit)
        let out = drive(&mut p, raw, 14_000);
        assert_eq!(out.thumb_ry, 0, "large +Y drift must be auto-zeroed");
        assert_eq!(out.thumb_rx, 0);
        let st = p.status("pad", 0);
        assert!(
            (st.right.center[1] - 0.32).abs() < 0.01,
            "center should learn ≈0.32, got {:?}",
            st.right.center
        );
        // persists so a restart is immediately fixed
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(raw, 0);
        assert_eq!(out.thumb_ry, 0, "auto-learned vertical center must persist");
    }

    #[test]
    fn large_drift_is_fixed_on_both_sticks_and_all_directions() {
        // Horizontal, vertical-only (up and down), diagonal — any direction
        // on either stick, past the old 0.25 gate and 0.15 cap.
        let cases = [
            (10000i16, 0i16, 0i16, 10000i16, "right-up"),
            (0, 0, -11000, 0, "right-left"),
            (0, -10500, 0, 0, "left-down"),
            (0, 0, 9000, -9000, "right-diagonal"),
        ];
        for (lx, ly, rx, ry, name) in cases {
            let dir = tmpdir(name);
            let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
            let raw = RawPad {
                thumb_lx: lx,
                thumb_ly: ly,
                thumb_rx: rx,
                thumb_ry: ry,
                ..Default::default()
            };
            let out = drive(&mut p, raw, 14_000);
            assert_eq!(
                (out.thumb_lx, out.thumb_ly),
                (0, 0),
                "{name}: left stick drift not fixed"
            );
            assert_eq!(
                (out.thumb_rx, out.thumb_ry),
                (0, 0),
                "{name}: right stick drift not fixed"
            );
        }
    }

    #[test]
    fn manual_recalibrate_is_not_undone_by_auto_sampler() {
        // A 0.32 drift: force_recenter must stay authoritative even after
        // the auto-sampler's rest hold + windows elapse (the sampler used to
        // clamp its own center to 0.15 and overwrite the manual one after ~8 s).
        let dir = tmpdir("manualsticky");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 0,
            thumb_ry: 10486,
            ..Default::default()
        };
        let _ = p.push(raw, 0);
        p.force_recenter();
        for t in (5..25_000u64).step_by(5) {
            let out = p.push(raw, t);
            assert_eq!(
                (out.thumb_rx, out.thumb_ry),
                (0, 0),
                "manual recenter was undone at {t} ms"
            );
        }
        let st = p.status("pad", 0);
        assert!(
            (st.right.center[1] - 0.32).abs() < 0.01,
            "center drifted back to {:?}",
            st.right.center
        );
    }

    #[test]
    fn short_x_throw_is_normalized_to_full_after_repeated_pushes() {
        // A worn right X axis that tops out at ~62 % of nominal range:
        // pushing fully right/left used to read only ~59 % (the old throw
        // learner ignored anything below 0.75). Repeated full pushes must
        // learn the short stop and bring full deflection back to 100 % on
        // both sides — while up/down keep working untouched.
        let dir = tmpdir("shortx");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let right = (0.62_f64 * 32767.5).round() as i16; // ≈ +0.62
        let left = -(0.58_f64 * 32767.5).round() as i16; // ≈ −0.58
        let mut t = 0u64;
        let press = |p: &mut Pipeline, x: i16, t: &mut u64| {
            for _ in 0..2 {
                let _ = p.push(
                    RawPad {
                        thumb_rx: x,
                        ..Default::default()
                    },
                    *t,
                );
                *t += 5;
            }
            let _ = p.push(RawPad::default(), *t);
            *t += 200;
        };
        // Before learning, the full right push reads visibly short.
        let before = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        assert!(
            before.thumb_rx > 16000 && before.thumb_rx < 22000,
            "short X should read ~59 % before learning, got {}",
            before.thumb_rx
        );
        let _ = p.push(RawPad::default(), t);
        t += 200; // release

        // Two more full-right pushes (the first push above was attempt #1
        // but its peak was not confirmed before the release).
        press(&mut p, right, &mut t);
        press(&mut p, right, &mut t);
        let _ = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        let at_right = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        assert_eq!(at_right.thumb_rx, i16::MAX, "short +X must read 100 %");

        // Same for full-left (independent direction).
        for _ in 0..3 {
            press(&mut p, left, &mut t);
        }
        let at_left = p.push(
            RawPad {
                thumb_rx: left,
                ..Default::default()
            },
            t,
        );
        assert_eq!(at_left.thumb_rx, i16::MIN, "short −X must read 100 %");

        // Learned short range persists across restarts.
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.thumb_rx, i16::MAX, "+X short range must survive reload");

        // Y axis was never affected and still reaches full naturally.
        let out = p.push(
            RawPad {
                thumb_ry: i16::MAX,
                ..Default::default()
            },
            5,
        );
        assert_eq!(out.thumb_ry, i16::MAX, "Y stays full");
    }

    #[test]
    fn dpad_rescue_drives_right_x_when_sensor_is_dead() {
        // Right stick X reports nothing (raw 0 even while pushing), but
        // the right stick Y and D-pad work. Rescue lets D-pad left/right
        // produce full right-stick horizontal output.
        let dir = tmpdir("rescue");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let right = RawPad {
            buttons: 0x0008, // D-pad right
            ..Default::default()
        };
        let left = RawPad {
            buttons: 0x0004, // D-pad left
            ..Default::default()
        };
        let up = RawPad {
            buttons: 0x0001, // D-pad up
            ..Default::default()
        };
        let dead_x = RawPad {
            thumb_rx: 0,
            thumb_ry: i16::MAX / 2,
            ..Default::default()
        };
        // Off by default: D-pad leaves the dead X at 0.
        assert_eq!(p.push(right, 0).thumb_rx, 0);
        let st = p.status("pad", 0);
        assert_eq!(st.rescue_lx, Some(false));
        assert_eq!(st.rescue_ly, Some(false));
        assert_eq!(st.rescue_rx, Some(false));
        assert_eq!(st.rescue_ry, Some(false));

        p.set_rescue_rx(true);
        let out = p.push(right, 10);
        assert_eq!(out.thumb_rx, i16::MAX, "D-pad right → full +X");
        assert_eq!(out.buttons, 0x0008, "D-pad button still passes through");
        assert_eq!(p.status("pad", 10).right.out, [1.0, 0.0]);
        assert_eq!(p.status("pad", 10).rescue_rx, Some(true));
        assert_eq!(p.push(right, 12).thumb_lx, 0, "left stick not affected");

        assert_eq!(p.push(left, 20).thumb_rx, i16::MIN, "D-pad left → full −X");
        // Both D-pad directions: no horizontal override.
        let both = RawPad {
            buttons: 0x0004 | 0x0008,
            ..Default::default()
        };
        assert_eq!(p.push(both, 30).thumb_rx, 0);
        // X rescue alone must not map D-pad up/down onto Y.
        assert_eq!(p.push(up, 35).thumb_ry, 0);
        // Release: back to the (dead) stick X, Y unaffected.
        let out = p.push(dead_x, 40);
        assert_eq!(out.thumb_rx, 0);
        assert!(
            (out.thumb_ry - 14958).abs() <= 1,
            "Y unaffected by rescue, got {}",
            out.thumb_ry
        );

        // Rescue state survives a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        assert_eq!(p.status("pad", 0).rescue_rx, Some(true));
        assert_eq!(p.push(right, 0).thumb_rx, i16::MAX);

        // Reset profile turns rescue off and persists that.
        p.reset_profile();
        assert_eq!(p.push(right, 5).thumb_rx, 0);
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        assert_eq!(p.status("pad", 0).rescue_rx, Some(false));
    }

    #[test]
    fn dpad_y_rescue_combines_with_x_rescue_simultaneously() {
        let dir = tmpdir("rescue-y");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let up = RawPad {
            buttons: 0x0001,
            ..Default::default()
        };
        let down = RawPad {
            buttons: 0x0002,
            ..Default::default()
        };
        // Off by default: D-pad up/down leaves dead Y at 0.
        assert_eq!(p.push(up, 0).thumb_ry, 0);
        assert_eq!(p.status("pad", 0).rescue_ry, Some(false));

        p.set_rescue_ry(true);
        let out = p.push(up, 10);
        assert_eq!(out.thumb_ry, i16::MAX, "D-pad up → full +Y");
        assert_eq!(out.thumb_rx, 0);
        assert_eq!(p.status("pad", 10).right.out, [0.0, 1.0]);
        assert_eq!(p.status("pad", 10).rescue_ry, Some(true));
        assert_eq!(p.status("pad", 10).rescue_rx, Some(false));

        assert_eq!(p.push(down, 20).thumb_ry, i16::MIN, "D-pad down → full −Y");
        // Opposites on the same axis cancel.
        assert_eq!(
            p.push(RawPad { buttons: 0x0001 | 0x0002, ..Default::default() }, 25).thumb_ry,
            0
        );

        // Enable X too: both rescues work at the same time.
        p.set_rescue_rx(true);
        let diag_pos = RawPad {
            buttons: 0x0008 | 0x0001, // right + up
            ..Default::default()
        };
        let out = p.push(diag_pos, 30);
        assert_eq!(out.thumb_rx, i16::MAX, "right → +X while Y rescue is on");
        assert_eq!(out.thumb_ry, i16::MAX, "up → +Y while X rescue is on");
        assert_eq!(out.thumb_lx, 0);
        assert_eq!(p.status("pad", 30).right.out, [1.0, 1.0]);
        assert_eq!(p.status("pad", 30).rescue_rx, Some(true));
        assert_eq!(p.status("pad", 30).rescue_ry, Some(true));

        let diag_neg = RawPad {
            buttons: 0x0004 | 0x0002, // left + down
            ..Default::default()
        };
        let out = p.push(diag_neg, 40);
        assert_eq!(out.thumb_rx, i16::MIN);
        assert_eq!(out.thumb_ry, i16::MIN);
        assert_eq!(p.status("pad", 40).right.out, [-1.0, -1.0]);

        // Conflict cancels only the conflicted axis; the other still works.
        let conflict = RawPad {
            buttons: 0x0004 | 0x0008 | 0x0001, // left+right cancel, up live
            ..Default::default()
        };
        let out = p.push(conflict, 50);
        assert_eq!(out.thumb_rx, 0, "left+right cancel on X only");
        assert_eq!(out.thumb_ry, i16::MAX, "up still drives Y");
        let raw = p.status("pad", 50).right.raw;
        assert!(raw[0].abs() < 1e-4 && raw[1].abs() < 1e-4, "raw stays sensor-only: {raw:?}");

        // Both rescue states survive a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!((st.rescue_rx, st.rescue_ry), (Some(true), Some(true)));
        let out = p.push(diag_pos, 0);
        assert_eq!((out.thumb_rx, out.thumb_ry), (i16::MAX, i16::MAX));

        // Reset turns both off and persists that.
        p.reset_profile();
        let out = p.push(diag_pos, 5);
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!((st.rescue_rx, st.rescue_ry), (Some(false), Some(false)));
    }

    #[test]
    fn dpad_left_rescue_drives_left_stick_and_all_four_axes_combine() {
        let dir = tmpdir("rescue-left");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let diag_pos = RawPad {
            buttons: 0x0008 | 0x0001, // right + up
            ..Default::default()
        };
        let diag_neg = RawPad {
            buttons: 0x0004 | 0x0002, // left + down
            ..Default::default()
        };
        // Off by default: no rescue affects either stick.
        let out = p.push(diag_pos, 0);
        assert_eq!((out.thumb_lx, out.thumb_ly), (0, 0));
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));

        // L-X rescue alone: D-pad right drives only left-stick X.
        p.set_rescue_lx(true);
        let out = p.push(diag_pos, 10);
        assert_eq!(out.thumb_lx, i16::MAX, "D-pad right → full +L-X");
        assert_eq!(out.thumb_ly, 0, "L-Y rescue still off");
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0), "right stick untouched");
        let st = p.status("pad", 10);
        assert_eq!(st.left.out, [1.0, 0.0]);
        assert_eq!(st.right.out, [0.0, 0.0]);
        assert_eq!(st.rescue_lx, Some(true));
        assert_eq!(st.rescue_ly, Some(false));
        assert_eq!(st.rescue_rx, Some(false));
        assert_eq!(st.rescue_ry, Some(false));

        // L-Y rescue too: up/down drives left-stick Y, X rescue stays live.
        p.set_rescue_ly(true);
        let out = p.push(diag_pos, 20);
        assert_eq!((out.thumb_lx, out.thumb_ly), (i16::MAX, i16::MAX));
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));
        let st = p.status("pad", 20);
        assert_eq!(st.left.out, [1.0, 1.0]);
        assert_eq!(st.right.out, [0.0, 0.0]);

        // A working left-stick X still passes through when its rescue is
        // off, while L-Y rescue keeps using the D-pad.
        p.set_rescue_lx(false);
        let working = RawPad {
            thumb_lx: i16::MAX,
            buttons: 0x0001,
            ..Default::default()
        };
        let out = p.push(working, 30);
        assert_eq!(out.thumb_lx, i16::MAX, "working L-X passes through");
        assert_eq!(out.thumb_ly, i16::MAX, "D-pad up drives rescued L-Y");

        // Enable all four axes: one diagonal drives both sticks in full.
        p.set_rescue_lx(true);
        p.set_rescue_rx(true);
        p.set_rescue_ry(true);
        let out = p.push(diag_neg, 40);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (i16::MIN, i16::MIN, i16::MIN, i16::MIN)
        );
        let st = p.status("pad", 40);
        assert_eq!(st.left.out, [-1.0, -1.0]);
        assert_eq!(st.right.out, [-1.0, -1.0]);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(true), Some(true), Some(true), Some(true))
        );

        // All four states survive a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(true), Some(true), Some(true), Some(true))
        );
        let out = p.push(diag_pos, 0);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (i16::MAX, i16::MAX, i16::MAX, i16::MAX)
        );

        // Reset turns all four off and persists that.
        p.reset_profile();
        let out = p.push(diag_pos, 5);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (0, 0, 0, 0)
        );
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(false), Some(false), Some(false), Some(false))
        );
    }

    /// Feed a fixed raw state starting at `start_ms` for `ms` at 200 Hz.
    fn drive_from(
        p: &mut Pipeline,
        raw: RawPad,
        start_ms: u64,
        ms: u64,
    ) -> CorrectedPad {
        let mut out = CorrectedPad::default();
        for t in (start_ms..start_ms + ms).step_by(5) {
            out = p.push(raw, t);
        }
        out
    }

    #[test]
    fn large_trigger_drift_is_auto_corrected_and_clears() {
        let dir = tmpdir("trigdrift");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        // 70/255 ≈ 27.5% — above the old global "held" gate (25%), which
        // used to prevent trigger rest learning entirely on Windows.
        let drifted = RawPad {
            lt: 70,
            ..Default::default()
        };
        let first = p.push(drifted, 0);
        assert!(
            first.lt > 50,
            "drift must be visible before learning, got {}",
            first.lt
        );
        // Same raw every 5 ms: after the stable rest hold the drift commits
        // and the corrected output changes to zero even though raw is fixed.
        let out = drive_from(&mut p, drifted, 5, 5_000);
        assert_eq!(out.lt, 0, "large trigger drift must be auto-corrected");
        let st = p.status("pad", 0);
        assert!(
            (st.triggers.rest[0] - 70.0 / 255.0).abs() < 0.01,
            "learned trigger rest = {:?}",
            st.triggers.rest
        );

        // Drift clears back to true zero: the baseline must follow it down.
        let out = drive_from(&mut p, RawPad::default(), 5_100, 4_000);
        assert_eq!(out.lt, 0);
        let st = p.status("pad", 0);
        assert!(
            st.triggers.rest[0] < 0.01,
            "clearing drift must recenter trigger rest, got {:?}",
            st.triggers.rest
        );

        // Full pull still reaches full and never becomes the rest baseline.
        let out = p.push(
            RawPad {
                lt: 255,
                ..Default::default()
            },
            9_500,
        );
        assert_eq!(out.lt, 255, "full pull passes through at 100%");

        // Drift can reappear later and must be learned again continuously.
        let out = drive_from(&mut p, drifted, 9_600, 5_000);
        assert_eq!(out.lt, 0, "reappearing trigger drift must be learned again");
    }

    #[test]
    fn trigger_pull_above_rest_cap_is_never_learned_as_rest() {
        let dir = tmpdir("trigpull");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // 128/255 ≈ 50% is a held trigger, not drift: above REST_CAP it
        // must pass through and leave the baseline at zero.
        let pulled = RawPad {
            lt: 128,
            ..Default::default()
        };
        let out = drive_from(&mut p, pulled, 0, 5_000);
        assert!(
            (out.lt as i32 - 128).abs() <= 1,
            "held pull must pass through, got {}",
            out.lt
        );
        let st = p.status("pad", 0);
        assert!(
            st.triggers.rest[0] < 0.01,
            "held pull must not become rest: {:?}",
            st.triggers.rest
        );
    }

    #[test]
    fn corrected_output_changes_while_raw_is_unchanged() {
        // Regression for the live stale-output bug: the backend must push a
        // corrected frame after auto-calibration commits even though the raw
        // XInput state (and therefore the raw-change check) stayed identical.
        let dir = tmpdir("staleout");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 4260, // ≈ +0.13 drift
            thumb_ry: -1000,
            ..Default::default()
        };
        let before = p.push(raw, 0);
        assert_ne!(before.thumb_rx, 0);
        let after = drive_from(&mut p, raw, 5, 16_000);
        assert_eq!(after.thumb_rx, 0, "drift correction must appear in push output");
        assert_eq!(after.thumb_ry, 0);
        // And after a direction change / clearing, push still reports it.
        let cleared = drive_from(&mut p, RawPad::default(), 16_100, 14_000);
        assert_eq!(cleared.thumb_rx, 0);
        assert_eq!(cleared.thumb_ry, 0);
        let st = p.status("pad", 0);
        assert!(
            st.right.center[0].abs() < 0.01 && st.right.center[1].abs() < 0.01,
            "cleared drift must recenter, got {:?}",
            st.right.center
        );
    }

    #[test]
    fn sampler_sees_current_frame_not_previous_packet() {
        let dir = tmpdir("freshsampler");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // Single drifting frame: status raw must reflect it immediately
        // (the sampler used to be fed the previous packet's zeros).
        let raw = RawPad {
            thumb_lx: 9830, // ≈ +0.30
            ..Default::default()
        };
        let _ = p.push(raw, 0);
        let st = p.status("pad", 0);
        assert!(
            (st.left.raw[0] - 0.30).abs() < 0.01,
            "raw = {:?}",
            st.left.raw
        );
        // And a stream of drifting frames auto-recenters from the first one.
        for t in (5..16_000u64).step_by(5) {
            let _ = p.push(raw, t);
        }
        let st = p.status("pad", 16);
        assert!((st.left.center[0] - 0.30).abs() < 0.02, "center = {:?}", st.left.center);
    }

    #[test]
    fn noisy_trigger_drift_does_not_block_stick_auto_recalibration() {
        // Real RT drift sits near 27.5 % with sensor jitter. The trigger
        // baseline must still be learned despite the noise, otherwise the
        // debounced held gate stays permanently asserted and stick drift
        // never auto-recenters.
        let dir = tmpdir("noisytrigstick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let noise = [-8i16, 5, -5, 8, 0, -6, 6, 3, -3, 8];
        let mut out = CorrectedPad::default();
        for (i, t) in (0..20_000u64).step_by(5).enumerate() {
            let lt = (70 + noise[i % noise.len()]) as u8;
            let raw = RawPad {
                thumb_lx: 9840, // ≈ +0.30
                thumb_ly: -7200, // ≈ -0.22
                lt,
                ..Default::default()
            };
            out = p.push(raw, t);
        }
        assert!(
            out.lt <= 12,
            "noisy trigger drift must be corrected, got {}",
            out.lt
        );
        assert_eq!(
            (out.thumb_lx, out.thumb_ly),
            (0, 0),
            "stick drift must be auto-corrected despite noisy trigger drift"
        );
        let st = p.status("pad", 0);
        assert!(
            (st.left.center[0] - 0.30).abs() < 0.02
                && (st.left.center[1] + 0.22).abs() < 0.02,
            "left center = {:?}",
            st.left.center
        );
    }

    #[test]
    fn single_frame_trigger_spikes_do_not_starve_stick_recall() {
        let dir = tmpdir("spikestick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let mut out = CorrectedPad::default();
        for (i, t) in (0..18_000u64).step_by(5).enumerate() {
            // One 5 ms trigger spike every second while the stick drifts.
            let spike = (i % 200) == 37;
            let raw = RawPad {
                thumb_rx: 4260,
                thumb_ry: -1000,
                lt: if spike { 200 } else { 0 },
                ..Default::default()
            };
            out = p.push(raw, t);
        }
        assert_eq!(
            (out.thumb_rx, out.thumb_ry),
            (0, 0),
            "isolated trigger spikes must not reset the rest hold forever"
        );
    }

    #[test]
    fn trigger_drift_does_not_block_stick_auto_recalibration() {
        // A trigger reading 27.5% (formerly "held") must not prevent the
        // stick sampler from fixing an unrelated diagonal stick drift.
        let dir = tmpdir("trigstick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            lt: 70,
            thumb_lx: 4260,
            thumb_ly: -3600,
            ..Default::default()
        };
        let out = drive_from(&mut p, raw, 0, 16_000);
        assert_eq!(out.lt, 0, "trigger drift corrected");
        assert_eq!(
            (out.thumb_lx, out.thumb_ly),
            (0, 0),
            "stick drift corrected despite trigger drift"
        );
        let st = p.status("pad", 0);
        assert!(
            (st.left.center[0] - 4260.0 / 32767.5).abs() < 0.01
                && (st.left.center[1] + 3600.0 / 32768.0).abs() < 0.01,
            "learned diagonal center = {:?}",
            st.left.center
        );
    }
}
