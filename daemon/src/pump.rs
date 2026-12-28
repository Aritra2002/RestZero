// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-141c15dabffb0bbd

//! The pump: grab physical pad → read frames → correct sticks → emit to the
//! uinput virtual pad. Feeds the [`AutoSampler`] and persists profiles.
//!
//! Frame protocol: physical events are buffered until `SYN_REPORT`. Stick
//! axes are *not* forwarded raw — instead, once the full frame's raw state
//! is known, both axes of each moved stick are emitted corrected (the radial
//! deadzone couples X/Y, so a change in either re-emits both). Everything
//! else (buttons, triggers, hat) passes through untouched.

use std::collections::HashSet;
use std::io;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use restzero_core::{
    device_key, profile as profile_store, throw, AutoConfig, AutoEvent, AutoSampler, AxisRange,
    Deadzone, HeldGate, Profile, RestConfig, StickCal, StickProfile, TriggerCal, TriggerGuard,
};
use evdev::{
    AbsoluteAxisType, Device, EventType, InputEvent, InputEventKind, Key, Synchronization,
};

use crate::virtual_pad::VirtualPad;

const POLL_MS: i32 = 100;
/// Corrected trigger deflection above which we count "button held" —
/// blocks *stick* auto-recalibration so a trigger pull is never mistaken
/// for stick rest. Trigger rest learning has its own drift-range and
/// stability rules in [`TriggerCal`], so a drift-corrected trigger reading
/// near zero never blocks sampling.
const TRIGGER_HELD_DEFL: f64 = 0.25;

/// True when a trigger's corrected deflection counts as a genuine held
/// pull (blocks *stick* sampling). Evaluated after rest-drift correction so
/// trigger drift never masquerades as a held trigger.
fn trigger_held(cal: &TriggerCal, guard: &TriggerGuard) -> bool {
    cal.apply(guard.current()) > TRIGGER_HELD_DEFL
}

/// True when any corrected stick or trigger output differs from what was
/// last emitted to the virtual pad. Auto-calibration can change the
/// corrected state while raw input stays still, so comparing against the
/// last sent outputs decides whether a fresh corrected frame is needed.
fn outputs_changed(
    emitted_sticks: [Option<(i32, i32)>; 2],
    emitted_trigs: [Option<i32>; 2],
    sticks: [(i32, i32); 2],
    trigs: [i32; 2],
) -> bool {
    emitted_sticks[0] != Some(sticks[0])
        || emitted_sticks[1] != Some(sticks[1])
        || emitted_trigs[0] != Some(trigs[0])
        || emitted_trigs[1] != Some(trigs[1])
}

/// One stick's full correction pipeline state.
struct Stick {
    x_code: AbsoluteAxisType,
    y_code: AbsoluteAxisType,
    range_x: AxisRange,
    range_y: AxisRange,
    /// Last raw normalized position (pre-correction), `[-1, 1]`.
    raw: (f64, f64),
    cal: StickCal,
    dz: Deadzone,
    sampler: AutoSampler,
    /// Learned full-scale throw per direction `[X+, X−, Y+, Y−]` (see
    /// [`throw`]); `0` = unlearned → passthrough.
    throw: throw::ThrowLearner,
    /// A stick axis changed since the last emitted frame.
    dirty: bool,
}

impl Stick {
    fn new(x_code: AbsoluteAxisType, y_code: AbsoluteAxisType, dev: &Device, deadzone: f64) -> io::Result<Self> {
        let abs = dev.get_abs_state()?;
        let gi = |c: AbsoluteAxisType| abs[c.0 as usize];
        Ok(Self {
            x_code,
            y_code,
            range_x: AxisRange::new(gi(x_code).minimum as f64, gi(x_code).maximum as f64),
            range_y: AxisRange::new(gi(y_code).minimum as f64, gi(y_code).maximum as f64),
            raw: (0.0, 0.0),
            cal: StickCal::default(),
            dz: Deadzone::new(deadzone),
            sampler: AutoSampler::new(AutoConfig::default(), RestConfig::default()),
            throw: throw::ThrowLearner::from_profile([0.0; 4]),
            dirty: false,
        })
    }

    /// Corrected normalized output, from current raw state.
    fn out_norm(&self) -> (f64, f64) {
        let (cx, cy) = self.cal.apply(self.raw.0, self.raw.1);
        let gx = self.throw.scale(cx, 0);
        let gy = self.throw.scale(cy, 1);
        self.dz.apply(gx, gy)
    }

    /// Corrected position in raw device units, with optional D-pad rescue
    /// overrides applied to the output only.
    fn correct_units(&self, override_x: Option<f64>, override_y: Option<f64>) -> (i32, i32) {
        let (dx, dy) = self.out_norm();
        let dx = override_x.unwrap_or(dx);
        let dy = override_y.unwrap_or(dy);
        (
            self.range_x.from_norm(dx).round() as i32,
            self.range_y.from_norm(dy).round() as i32,
        )
    }

    fn set_axis(&mut self, code: AbsoluteAxisType, value: i32) {
        let n = if code == self.x_code {
            self.range_x.to_norm(value as f64)
        } else {
            self.range_y.to_norm(value as f64)
        };
        if code == self.x_code {
            self.raw.0 = n;
        } else {
            self.raw.1 = n;
        }
        // Full-scale learning happens once per frame in
        // `events_for_frame`, when both axes are current.
        self.dirty = true;
    }

    /// Feed the sampler with the current raw state; on a committed center
    /// update, apply it to the calibrator and return the new center.
    fn tick_sampler(&mut self, now_ms: u64, buttons: bool) -> Option<(f64, f64)> {
        match self.sampler.push(now_ms, self.raw, buttons) {
            AutoEvent::Updated { new, .. } => {
                self.cal = StickCal::from_centers(new.0, new.1);
                Some(new)
            }
            _ => None,
        }
    }

    fn events_for_frame(
        &mut self,
        override_x: Option<f64>,
        override_y: Option<f64>,
    ) -> [InputEvent; 2] {
        // (Full-scale throw learning happens once per pump tick in
        // `Pump::feed_samplers`, so it also sees a held-still stick while
        // idle polls repeat the same position — see `feed_samplers`.)
        let (vx, vy) = self.correct_units(override_x, override_y);
        self.dirty = false;
        [
            InputEvent::new_now(EventType::ABSOLUTE, self.x_code.0, vx),
            InputEvent::new_now(EventType::ABSOLUTE, self.y_code.0, vy),
        ]
    }
}

/// Live state for logging and the phase-4 dashboard.
pub struct PumpStats {
    pub device_name: String,
    pub virtual_node: String,
    pub left_raw: (f64, f64),
    pub right_raw: (f64, f64),
    pub left_out: (f64, f64),
    pub right_out: (f64, f64),
    pub left_center: (f64, f64),
    pub right_center: (f64, f64),
    pub frames: u64,
}

pub struct Pump {
    left: Stick,
    right: Stick,
    /// Trigger axes: rest-drift corrected, then forwarded; also counted as
    /// "held" for stick rest detection while actually pulled.
    trig_codes: [AbsoluteAxisType; 2],
    trig_ranges: [AxisRange; 2],
    /// Rest-drift correction per trigger (learned, persisted).
    trig_cal: [TriggerCal; 2],
    /// Learned full-pull throw per trigger (rest-corrected space; see
    /// [`throw`]); `0` = unlearned → passthrough.
    trig_throw: [throw::TriggerThrow; 2],
    /// Glitch filter per trigger: bridges transient dropouts and smooths
    /// jitter from a worn trigger pot / flaky link.
    trig_guard: [TriggerGuard; 2],
    /// Debounce for "trigger held" gating so a one-frame sensor spike does
    /// not reset the stick rest hold.
    trig_held: [HeldGate; 2],
    /// Latest raw trigger values in device units (for seeding/Stats).
    trig_units: [i32; 2],
    pressed: HashSet<Key>,
    /// Latest D-pad hat values (-1/0/+1); pads may report the D-pad as
    /// ABS_HAT0X/Y, as BTN_DPAD_* keys, or both.
    hat_x: i8,
    hat_y: i8,
    /// D-pad or rescue state changed; re-emit corrected stick axes on the
    /// next frame even if the physical stick didn't move.
    rescue_dirty: bool,
    /// Last corrected values actually sent to the virtual pad, per stick
    /// and per trigger. Auto-calibration can change the corrected output
    /// while raw input stays unchanged; comparing against this tells the
    /// pump when a fresh corrected frame must be emitted.
    emitted_sticks: [Option<(i32, i32)>; 2],
    emitted_trigs: [Option<i32>; 2],
    profile: Profile,
    config_dir: PathBuf,
    start: Instant,
    frame_buf: Vec<InputEvent>,
    pub stats: PumpStats,
    /// Shared state with the status server (None = no server attached).
    shared: Option<Arc<crate::status::Shared>>,
}

impl Pump {
    /// Build pump state for a freshly-opened (not yet grabbed) device.
    pub fn new(
        dev: &Device,
        name: &str,
        vid: u16,
        pid: u16,
        uniq: &str,
        config_dir: PathBuf,
        deadzone_override: f64,
    ) -> io::Result<Self> {
        let key = device_key(vid, pid, uniq);
        let profile = profile_store::load(&config_dir, &key)?.unwrap_or_else(|| Profile::new(key));

        let mut left = Stick::new(
            AbsoluteAxisType::ABS_X,
            AbsoluteAxisType::ABS_Y,
            dev,
            profile.left.deadzone,
        )?;
        let mut right = Stick::new(
            AbsoluteAxisType::ABS_RX,
            AbsoluteAxisType::ABS_RY,
            dev,
            profile.right.deadzone,
        )?;
        if deadzone_override > 0.0 {
            left.dz = Deadzone::new(deadzone_override);
            right.dz = Deadzone::new(deadzone_override);
        }
        left.cal = StickCal::from_centers(profile.left.center.0, profile.left.center.1);
        right.cal = StickCal::from_centers(profile.right.center.0, profile.right.center.1);
        left.sampler.set_center(profile.left.center);
        right.sampler.set_center(profile.right.center);
        left.throw = throw::ThrowLearner::from_profile(profile.left.full_scale);
        right.throw = throw::ThrowLearner::from_profile(profile.right.full_scale);
        let initial_centers = (profile.left.center, profile.right.center);

        // Seed current raw positions from the kernel's cached abs state so
        // the first emitted frame is already corrected.
        let abs = dev.get_abs_state()?;
        left.set_axis(AbsoluteAxisType::ABS_X, abs[AbsoluteAxisType::ABS_X.0 as usize].value);
        left.set_axis(AbsoluteAxisType::ABS_Y, abs[AbsoluteAxisType::ABS_Y.0 as usize].value);
        right.set_axis(AbsoluteAxisType::ABS_RX, abs[AbsoluteAxisType::ABS_RX.0 as usize].value);
        right.set_axis(AbsoluteAxisType::ABS_RY, abs[AbsoluteAxisType::ABS_RY.0 as usize].value);
        left.dirty = false;
        right.dirty = false;

        let trig_codes = [AbsoluteAxisType::ABS_Z, AbsoluteAxisType::ABS_RZ];
        let trig_ranges = [
            AxisRange::new(
                abs[trig_codes[0].0 as usize].minimum as f64,
                abs[trig_codes[0].0 as usize].maximum as f64,
            ),
            AxisRange::new(
                abs[trig_codes[1].0 as usize].minimum as f64,
                abs[trig_codes[1].0 as usize].maximum as f64,
            ),
        ];
        let trig_defl = [
            trig_ranges[0].to_deflection(abs[trig_codes[0].0 as usize].value as f64),
            trig_ranges[1].to_deflection(abs[trig_codes[1].0 as usize].value as f64),
        ];
        // Restore learned rest baselines (or start learning from the
        // current released position right away).
        let mut trig_cal = [
            TriggerCal::new(profile.triggers.0),
            TriggerCal::new(profile.triggers.1),
        ];
        for i in 0..2 {
            trig_cal[i].observe(0, trig_defl[i]);
        }
        let trig_throw = [
            throw::TriggerThrow::new(profile.trigger_full.0),
            throw::TriggerThrow::new(profile.trigger_full.1),
        ];
        // Seed the glitch guards from the kernel's cached state so the
        // first filtered sample equals the true current position.
        let mut trig_guard = [TriggerGuard::new(), TriggerGuard::new()];
        for i in 0..2 {
            trig_guard[i].filter(trig_defl[i], 0);
        }
        let trig_units = [
            abs[trig_codes[0].0 as usize].value,
            abs[trig_codes[1].0 as usize].value,
        ];
        // Seed the D-pad (hat or keys) and held-key state from the kernel so
        // a rescue active at startup is applied immediately.
        let hat_x = abs[AbsoluteAxisType::ABS_HAT0X.0 as usize].value.signum() as i8;
        let hat_y = abs[AbsoluteAxisType::ABS_HAT0Y.0 as usize].value.signum() as i8;
        let pressed: HashSet<Key> = dev
            .get_key_state()
            .map(|state| state.iter().collect())
            .unwrap_or_default();

        Ok(Self {
            left,
            right,
            trig_codes,
            trig_ranges,
            trig_cal,
            trig_throw,
            trig_guard,
            trig_held: [HeldGate::new(), HeldGate::new()],
            trig_units,
            pressed,
            hat_x,
            hat_y,
            rescue_dirty: false,
            emitted_sticks: [None, None],
            emitted_trigs: [None, None],
            profile,
            config_dir,
            start: Instant::now(),
            frame_buf: Vec::with_capacity(32),
            stats: PumpStats {
                device_name: name.to_string(),
                virtual_node: String::new(),
                left_raw: (0.0, 0.0),
                right_raw: (0.0, 0.0),
                left_out: (0.0, 0.0),
                right_out: (0.0, 0.0),
                left_center: initial_centers.0,
                right_center: initial_centers.1,
                frames: 0,
            },
            shared: None,
        })
    }

    /// Connect this pump to the status server's shared state.
    pub fn attach_shared(&mut self, shared: Arc<crate::status::Shared>) {
        self.shared = Some(shared);
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn buttons_held(&mut self, now_ms: u64) -> bool {
        let mut trig = false;
        for i in 0..2 {
            let pulled = trigger_held(&self.trig_cal[i], &self.trig_guard[i]);
            if self.trig_held[i].update(now_ms, pulled) {
                trig = true;
            }
        }
        !self.pressed.is_empty() || trig
    }

    /// One D-pad axis from hat and key state: negative only → −1,
    /// positive only → +1, neither/both → none (same as XInput rescue).
    fn dpad_dir(hat: i8, neg: bool, pos: bool) -> Option<f64> {
        if hat < 0 {
            Some(-1.0)
        } else if hat > 0 {
            Some(1.0)
        } else {
            match (neg, pos) {
                (true, false) => Some(-1.0),
                (false, true) => Some(1.0),
                _ => None,
            }
        }
    }

    fn dpad_x_dir(&self) -> Option<f64> {
        Self::dpad_dir(
            self.hat_x,
            self.pressed.contains(&Key::BTN_DPAD_LEFT),
            self.pressed.contains(&Key::BTN_DPAD_RIGHT),
        )
    }

    fn dpad_y_dir(&self) -> Option<f64> {
        Self::dpad_dir(
            self.hat_y,
            self.pressed.contains(&Key::BTN_DPAD_DOWN),
            self.pressed.contains(&Key::BTN_DPAD_UP),
        )
    }

    /// D-pad overrides for output axes whose rescue is enabled. `None`
    /// leaves the stick's own corrected output alone (rescue off, D-pad
    /// neutral, or conflicting D-pad directions).
    fn rescue_overrides(&self) -> (Option<f64>, Option<f64>, Option<f64>, Option<f64>) {
        let dx = self.dpad_x_dir();
        let dy = self.dpad_y_dir();
        (
            if self.profile.rescue_lx { dx } else { None },
            if self.profile.rescue_ly { dy } else { None },
            if self.profile.rescue_rx { dx } else { None },
            if self.profile.rescue_ry { dy } else { None },
        )
    }

    fn xinput_buttons(&self) -> u32 {
        xinput_buttons(&self.pressed, self.hat_x, self.hat_y)
    }

    fn rescue_changed(&mut self, label: &str, on: bool) {
        self.rescue_dirty = true;
        if let Err(e) = profile_store::save(&self.config_dir, &self.profile) {
            eprintln!("RestZero: profile save failed: {e}");
        }
        eprintln!(
            "RestZero: {label} D-pad rescue {}",
            if on { "ON" } else { "OFF" }
        );
    }

    /// Persist current centers/deadzones/full-scale throws to the profile.
    fn save_profile(&mut self) {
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
        if let Err(e) = profile_store::save(&self.config_dir, &self.profile) {
            eprintln!("RestZero: profile save failed: {e}");
        }
    }

    /// Corrected device units for one trigger, after rest-drift and
    /// full-pull throw correction.
    fn trigger_units(&self, i: usize) -> i32 {
        let defl = self.trig_cal[i].apply(self.trig_guard[i].current());
        let fixed = throw::scale_trigger(defl, self.trig_throw[i].values());
        (self.trig_ranges[i].min
            + fixed * (self.trig_ranges[i].max - self.trig_ranges[i].min))
            .round() as i32
    }

    /// Current corrected state for both sticks and both triggers.
    fn current_outputs(&self) -> ([(i32, i32); 2], [i32; 2]) {
        let (lox, loy, rox, roy) = self.rescue_overrides();
        let l = self.left.correct_units(lox, loy);
        let r = self.right.correct_units(rox, roy);
        (
            [l, r],
            [self.trigger_units(0), self.trigger_units(1)],
        )
    }

    /// Corrected initial values for the stick and trigger axes, for seeding
    /// the uinput device's cached state (so readers never see raw drift).
    pub fn seed_values(&self) -> Vec<(u16, i32)> {
        let (sticks, trigs) = self.current_outputs();
        vec![
            (self.left.x_code.0, sticks[0].0),
            (self.left.y_code.0, sticks[0].1),
            (self.right.x_code.0, sticks[1].0),
            (self.right.y_code.0, sticks[1].1),
            (self.trig_codes[0].0, trigs[0]),
            (self.trig_codes[1].0, trigs[1]),
        ]
    }

    /// Push the full corrected state (both sticks and both triggers) to the
    /// virtual pad with a SYN_REPORT.
    fn emit_current(&mut self, pad: &mut VirtualPad) -> io::Result<()> {
        let (sticks, trigs) = self.current_outputs();
        let mut evs = Vec::with_capacity(7);
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.left.x_code.0,
            sticks[0].0,
        ));
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.left.y_code.0,
            sticks[0].1,
        ));
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.right.x_code.0,
            sticks[1].0,
        ));
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.right.y_code.0,
            sticks[1].1,
        ));
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.trig_codes[0].0,
            trigs[0],
        ));
        evs.push(InputEvent::new_now(
            EventType::ABSOLUTE,
            self.trig_codes[1].0,
            trigs[1],
        ));
        evs.push(InputEvent::new_now(
            EventType::SYNCHRONIZATION,
            Synchronization::SYN_REPORT.0,
            0,
        ));
        pad.emit(&evs)?;
        self.left.dirty = false;
        self.right.dirty = false;
        self.rescue_dirty = false;
        self.emitted_sticks = [Some(sticks[0]), Some(sticks[1])];
        self.emitted_trigs = [Some(trigs[0]), Some(trigs[1])];
        self.update_out_stats();
        Ok(())
    }

    /// Emit a fresh corrected frame when the output no longer matches what
    /// was last sent — e.g. auto-calibration committed or drift cleared
    /// while the physical raw state (and thus evdev event stream) was still.
    fn emit_if_changed(&mut self, pad: &mut Option<VirtualPad>) -> io::Result<()> {
        let (sticks, trigs) = self.current_outputs();
        if outputs_changed(
            self.emitted_sticks,
            self.emitted_trigs,
            sticks,
            trigs,
        ) {
            if let Some(p) = pad.as_mut() {
                self.emit_current(p)?;
            } else {
                self.emitted_sticks = [Some(sticks[0]), Some(sticks[1])];
                self.emitted_trigs = [Some(trigs[0]), Some(trigs[1])];
            }
        }
        Ok(())
    }

    /// Emit the initial corrected state so games never see the raw drift.
    pub fn emit_initial(&mut self, pad: &mut Option<VirtualPad>) -> io::Result<()> {
        if let Some(p) = pad.as_mut() {
            self.emit_current(p)?;
        } else {
            self.update_out_stats();
        }
        Ok(())
    }

    /// Dry-run helpers: ingest events without emitting, then feed samplers.
    pub fn ingest_only(&mut self, events: Vec<InputEvent>) {
        let mut none = None;
        if let Err(e) = self.handle_events(events, &mut none) {
            eprintln!("RestZero: ingest error: {e}");
        }
    }

    pub fn feed_public(&mut self) {
        self.feed_samplers();
    }

    /// Run until the device errors out or `shutdown` is set.
    pub fn run(        &mut self,
        dev: &mut Device,
        pad: &mut Option<VirtualPad>,
        shutdown: &Arc<AtomicBool>,
    ) -> io::Result<()> {
        loop {
            if shutdown.load(Ordering::Relaxed) {
                self.save_profile();
                return Ok(());
            }
            if poll_readable(dev, POLL_MS)? {
                let events: Vec<InputEvent> = dev.fetch_events()?.collect();
                self.handle_events(events, pad)?;
            }
            // A perfectly still stick emits no events, but rest detection
            // needs a continuous sample stream — feed on idle polls too.
            self.feed_samplers();
            // Calibration or drift learning can change the corrected output
            // while raw input is unchanged; push the fresh frame so games
            // never keep seeing the stale pre-calibration values.
            self.emit_if_changed(pad)?;
        }
    }

    fn handle_events(
        &mut self,
        events: Vec<InputEvent>,
        pad: &mut Option<VirtualPad>,
    ) -> io::Result<()> {
        for ev in events {
            match ev.kind() {
                InputEventKind::Synchronization(Synchronization::SYN_REPORT) => {
                    self.flush_frame(pad)?;
                }
                InputEventKind::AbsAxis(ax) => {
                    if ax == AbsoluteAxisType::ABS_HAT0X {
                        let v = ev.value().signum() as i8;
                        if v != self.hat_x {
                            self.hat_x = v;
                            self.rescue_dirty = true;
                        }
                        self.frame_buf.push(ev);
                    } else if ax == AbsoluteAxisType::ABS_HAT0Y {
                        let v = ev.value().signum() as i8;
                        if v != self.hat_y {
                            self.hat_y = v;
                            self.rescue_dirty = true;
                        }
                        self.frame_buf.push(ev);
                    } else if ax == self.left.x_code || ax == self.left.y_code {
                        self.left.set_axis(ax, ev.value());
                    } else if ax == self.right.x_code || ax == self.right.y_code {
                        self.right.set_axis(ax, ev.value());
                    } else if let Some(i) = self.trig_codes.iter().position(|&c| c == ax) {
                        // Learn rest while released, then rewrite the value
                        // so drift never reaches games. The glitch guard
                        // runs FIRST: momentary dropouts and jitter from a
                        // worn trigger pot never reach the learners or the
                        // game (the dashboard still shows true raw).
                        let now = self.now_ms();
                        self.trig_units[i] = ev.value();
                        let defl = self.trig_guard[i]
                            .filter(self.trig_ranges[i].to_deflection(ev.value() as f64), now);
                        self.trig_cal[i].observe(now, defl);
                        self.trig_throw[i].observe(self.trig_cal[i].apply(defl));
                        let fixed = throw::scale_trigger(
                            self.trig_cal[i].apply(defl),
                            self.trig_throw[i].values(),
                        );
                        let out_raw = (self.trig_ranges[i].min
                            + fixed * (self.trig_ranges[i].max - self.trig_ranges[i].min))
                            .round() as i32;
                        if out_raw != ev.value() {
                            self.frame_buf
                                .push(InputEvent::new_now(ev.event_type(), ax.0, out_raw));
                        } else {
                            self.frame_buf.push(ev);
                        }
                    } else {
                        // hat etc. — pass through
                        self.frame_buf.push(ev);
                    }
                }
                InputEventKind::Key(k) => {
                    let down = ev.value() != 0;
                    let changed = if down {
                        self.pressed.insert(k)
                    } else {
                        self.pressed.remove(&k)
                    };
                    if changed && is_dpad_key(k) {
                        self.rescue_dirty = true;
                    }
                    self.frame_buf.push(ev);
                }
                _ => self.frame_buf.push(ev),
            }
        }
        Ok(())
    }

    fn flush_frame(&mut self, pad: &mut Option<VirtualPad>) -> io::Result<()> {
        let buf = std::mem::take(&mut self.frame_buf);
        let mut out = Vec::with_capacity(buf.len() + 6);

        // Corrected sticks first (order within a frame is irrelevant to
        // consumers; they apply state at SYN_REPORT).
        let (lox, loy, rox, roy) = self.rescue_overrides();
        let emit_left = self.left.dirty || self.rescue_dirty;
        let emit_right = self.right.dirty || self.rescue_dirty;
        if emit_left {
            let ev = self.left.events_for_frame(lox, loy);
            out.extend_from_slice(&ev);
        }
        if emit_right {
            let ev = self.right.events_for_frame(rox, roy);
            out.extend_from_slice(&ev);
        }
        self.rescue_dirty = false;
        let trig_emitted = [
            buf.iter().any(|e| {
                matches!(e.kind(), InputEventKind::AbsAxis(ax) if ax == self.trig_codes[0])
            }),
            buf.iter().any(|e| {
                matches!(e.kind(), InputEventKind::AbsAxis(ax) if ax == self.trig_codes[1])
            }),
        ];
        out.extend(buf);
        out.push(InputEvent::new_now(
            EventType::SYNCHRONIZATION,
            Synchronization::SYN_REPORT.0,
            0,
        ));

        if let Some(p) = pad.as_mut() {
            p.emit(&out)?;
            // Record exactly what this frame sent, before `feed_samplers`
            // below possibly commits a new calibration state.
            let (sticks, trigs) = self.current_outputs();
            if emit_left {
                self.emitted_sticks[0] = Some(sticks[0]);
            }
            if emit_right {
                self.emitted_sticks[1] = Some(sticks[1]);
            }
            if trig_emitted[0] {
                self.emitted_trigs[0] = Some(trigs[0]);
            }
            if trig_emitted[1] {
                self.emitted_trigs[1] = Some(trigs[1]);
            }
        }
        self.stats.frames += 1;
        self.update_out_stats();
        self.feed_samplers();
        Ok(())
    }

    /// Feed both samplers; apply UI commands; publish status; persist the
    /// profile when a center commits or a trigger baseline moves.
    fn feed_samplers(&mut self) {
        // 1. UI commands first, so their effect lands in this same snapshot.
        if let Some(shared) = &self.shared {
            let cmd = shared.take_commands();
            if cmd.recalibrate {
                self.force_recenter();
            }
            if cmd.reset {
                self.reset_profile();
            }
            if cmd.rescue_lx_toggle {
                self.profile.rescue_lx = !self.profile.rescue_lx;
                let on = self.profile.rescue_lx;
                self.rescue_changed("left-stick X", on);
            }
            if cmd.rescue_ly_toggle {
                self.profile.rescue_ly = !self.profile.rescue_ly;
                let on = self.profile.rescue_ly;
                self.rescue_changed("left-stick Y", on);
            }
            if cmd.rescue_rx_toggle {
                self.profile.rescue_rx = !self.profile.rescue_rx;
                let on = self.profile.rescue_rx;
                self.rescue_changed("right-stick X", on);
            }
            if cmd.rescue_ry_toggle {
                self.profile.rescue_ry = !self.profile.rescue_ry;
                let on = self.profile.rescue_ry;
                self.rescue_changed("right-stick Y", on);
            }
        }

        let now = self.now_ms();
        // Triggers drift even when no events fire — keep learning from the
        // current released position on idle polls too, in any amount and
        // whether drift is growing, changing, or clearing. [`TriggerCal`]
        // has its own pull rejection/stability rules, so this is not gated
        // by global button state or the old 25% held threshold. Firm pulls
        // recorded anywhere also grow the learned full-pull throw. The idle
        // feed also advances the glitch guard's clock, so a collapse that
        // starts between events is still bridged for its hold window.
        for i in 0..2 {
            let defl = self.trig_guard[i].filter(
                self.trig_ranges[i].to_deflection(self.trig_units[i] as f64),
                now,
            );
            self.trig_cal[i].observe(now, defl);
            self.trig_throw[i].observe(self.trig_cal[i].apply(defl));
        }
        // Compute after trigger correction so a trigger resting near zero
        // (including drift now calibrated away) does not block sticks.
        let buttons = self.buttons_held(now);
        // Learn the full-scale throw (stick short throws included) from the
        // RE-CENTERED position here — once per tick, including idle polls
        // when a stick is held still and emits no new events. That lets
        // both agreeing frames of a held peak be seen even on evdev where
        // a motionless stick produces no further input packets.
        for s in [&mut self.left, &mut self.right] {
            let c = s.cal.apply(s.raw.0, s.raw.1);
            s.throw.observe(c);
        }
        let mut updated = false;
        if let Some(c) = self.left.tick_sampler(now, buttons) {
            self.stats.left_center = c;
            updated = true;
        }
        if let Some(c) = self.right.tick_sampler(now, buttons) {
            self.stats.right_center = c;
            updated = true;
        }
        // Recompute output stats after learning so a frame that promoted a
        // learned stop publishes the corrected output immediately.
        self.update_out_stats();
        // Persist when a trigger baseline has moved noticeably too.
        let t = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
        if (t.0 - self.profile.triggers.0).abs() > 0.002
            || (t.1 - self.profile.triggers.1).abs() > 0.002
        {
            updated = true;
        }
        // …or when any full-scale throw grew (sticks or triggers).
        if self.left.throw.values() != self.profile.left.full_scale
            || self.right.throw.values() != self.profile.right.full_scale
            || self.trig_throw[0].values() != self.profile.trigger_full.0
            || self.trig_throw[1].values() != self.profile.trigger_full.1
        {
            updated = true;
        }
        if updated {
            self.save_profile();
        }
        self.stats.left_raw = self.left.raw;
        self.stats.right_raw = self.right.raw;

        // 2. Snapshot last, so it reflects everything above.
        self.publish_status();
    }

    /// Manual "Recalibrate now": commit the current raw rest position as
    /// the center immediately (bypasses sampler timing/guardrails once)
    /// AND restart full-scale learning — every stick direction and both
    /// triggers relearn from scratch.
    fn force_recenter(&mut self) {
        let l = self.left.raw;
        self.left.cal = StickCal::from_centers(l.0, l.1);
        self.left.sampler.set_center(l);
        let r = self.right.raw;
        self.right.cal = StickCal::from_centers(r.0, r.1);
        self.right.sampler.set_center(r);
        self.left.throw.clear();
        self.right.throw.clear();
        self.trig_throw = [throw::TriggerThrow::new(0.0), throw::TriggerThrow::new(0.0)];
        self.save_profile();
        eprintln!(
            "RestZero: manual recalibrate → L({:+.4},{:+.4}) R({:+.4},{:+.4})",
            l.0, l.1, r.0, r.1
        );
        eprintln!(
            "RestZero: full-scale relearning — rotate both sticks once to every edge, \
             then pull both triggers fully"
        );
    }

    /// "Reset profile": back to factory defaults (centers 0, deadzone 0.08,
    /// trigger rests unlearned), applied live and persisted.
    fn reset_profile(&mut self) {
        self.profile.left = StickProfile::default();
        self.profile.right = StickProfile::default();
        self.profile.triggers = (0.0, 0.0);
        self.profile.rescue_lx = false;
        self.profile.rescue_ly = false;
        self.profile.rescue_rx = false;
        self.profile.rescue_ry = false;

        self.left.cal = StickCal::from_centers(0.0, 0.0);
        self.left.sampler.set_center((0.0, 0.0));
        self.left.dz = Deadzone::new(StickProfile::default().deadzone);
        self.left.throw.clear();
        self.right.cal = StickCal::from_centers(0.0, 0.0);
        self.right.sampler.set_center((0.0, 0.0));
        self.right.dz = Deadzone::new(StickProfile::default().deadzone);
        self.right.throw.clear();
        self.trig_cal = [TriggerCal::new(0.0), TriggerCal::new(0.0)];
        self.trig_throw = [throw::TriggerThrow::new(0.0), throw::TriggerThrow::new(0.0)];
        self.trig_held = [HeldGate::new(), HeldGate::new()];

        self.rescue_dirty = true;
        self.save_profile();
        eprintln!("RestZero: profile reset to defaults");
    }

    /// Push a fresh snapshot to the status server (no-op if not attached).
    fn publish_status(&self) {
        let Some(shared) = &self.shared else { return };
        let trig = |i: usize, p: &Pump| -> [f64; 2] {
            // true raw (pre-filter) for diagnosis; glitch-filtered +
            // corrected for what games actually receive.
            let raw = p.trig_ranges[i].to_deflection(p.trig_units[i] as f64);
            [
                raw,
                throw::scale_trigger(
                    p.trig_cal[i].apply(p.trig_guard[i].current()),
                    p.trig_throw[i].values(),
                ),
            ]
        };
        let lt = trig(0, self);
        let rt = trig(1, self);
        shared.publish(crate::status::Status {
            connected: true,
            device: self.stats.device_name.clone(),
            virtual_node: self.stats.virtual_node.clone(),
            left: crate::status::StickStatus {
                raw: [self.stats.left_raw.0, self.stats.left_raw.1],
                out: [self.stats.left_out.0, self.stats.left_out.1],
                center: [self.stats.left_center.0, self.stats.left_center.1],
                deadzone: self.left.dz.radius,
            },
            right: crate::status::StickStatus {
                raw: [self.stats.right_raw.0, self.stats.right_raw.1],
                out: [self.stats.right_out.0, self.stats.right_out.1],
                center: [self.stats.right_center.0, self.stats.right_center.1],
                deadzone: self.right.dz.radius,
            },
            triggers: crate::status::TriggerStatus {
                raw: [lt[0], rt[0]],
                out: [lt[1], rt[1]],
                rest: [self.trig_cal[0].rest(), self.trig_cal[1].rest()],
            },
            buttons: Some(self.xinput_buttons()),
            // D-pad rescue is shared across both backends; console
            // show/hide is Windows-only, so Linux reports None for it.
            rescue_lx: Some(self.profile.rescue_lx),
            rescue_ly: Some(self.profile.rescue_ly),
            rescue_rx: Some(self.profile.rescue_rx),
            rescue_ry: Some(self.profile.rescue_ry),
            console: None,
            frames: self.stats.frames,
            uptime_sec: self.start.elapsed().as_secs(),
        });
    }

    fn update_out_stats(&mut self) {
        let (lox, loy, rox, roy) = self.rescue_overrides();
        let fix = |s: &Stick, ox: Option<f64>, oy: Option<f64>| {
            let (dx, dy) = s.out_norm();
            (ox.unwrap_or(dx), oy.unwrap_or(dy))
        };
        self.stats.left_out = fix(&self.left, lox, loy);
        self.stats.right_out = fix(&self.right, rox, roy);
    }

    /// One-line status for `--dry-run` / verbose logging.
    pub fn status_line(&self) -> String {
        format!(
            "[{}] L raw({:+.3},{:+.3}) → out({:+.3},{:+.3}) c({:+.3},{:+.3}) | \
             R raw({:+.3},{:+.3}) → out({:+.3},{:+.3}) c({:+.3},{:+.3}) | frames {}",
            self.stats.device_name,
            self.stats.left_raw.0,
            self.stats.left_raw.1,
            self.stats.left_out.0,
            self.stats.left_out.1,
            self.stats.left_center.0,
            self.stats.left_center.1,
            self.stats.right_raw.0,
            self.stats.right_raw.1,
            self.stats.right_out.0,
            self.stats.right_out.1,
            self.stats.right_center.0,
            self.stats.right_center.1,
            self.stats.frames,
        )
    }

    pub fn save_now(&mut self) {
        self.save_profile();
    }
}

/// Map evdev key/hat state to the XInput `wButtons` bitmask the dashboard
/// lamps expect (the same bits the Windows backend reports).
fn xinput_buttons(pressed: &HashSet<Key>, hat_x: i8, hat_y: i8) -> u32 {
    let mut b = 0u32;
    let has = |k: Key| pressed.contains(&k);
    if hat_y < 0 || has(Key::BTN_DPAD_UP) {
        b |= 0x0001;
    }
    if hat_y > 0 || has(Key::BTN_DPAD_DOWN) {
        b |= 0x0002;
    }
    if hat_x < 0 || has(Key::BTN_DPAD_LEFT) {
        b |= 0x0004;
    }
    if hat_x > 0 || has(Key::BTN_DPAD_RIGHT) {
        b |= 0x0008;
    }
    if has(Key::BTN_START) {
        b |= 0x0010;
    }
    if has(Key::BTN_SELECT) {
        b |= 0x0020;
    }
    if has(Key::BTN_THUMBL) {
        b |= 0x0040;
    }
    if has(Key::BTN_THUMBR) {
        b |= 0x0080;
    }
    if has(Key::BTN_TL) {
        b |= 0x0100;
    }
    if has(Key::BTN_TR) {
        b |= 0x0200;
    }
    if has(Key::BTN_SOUTH) {
        b |= 0x1000;
    }
    if has(Key::BTN_EAST) {
        b |= 0x2000;
    }
    if has(Key::BTN_WEST) {
        b |= 0x4000;
    }
    if has(Key::BTN_NORTH) {
        b |= 0x8000;
    }
    b
}

fn is_dpad_key(k: Key) -> bool {
    matches!(
        k,
        Key::BTN_DPAD_UP | Key::BTN_DPAD_DOWN | Key::BTN_DPAD_LEFT | Key::BTN_DPAD_RIGHT
    )
}

/// poll() the device fd for readability with timeout.
pub fn poll_readable(dev: &Device, ms: i32) -> io::Result<bool> {
    let mut fds = libc::pollfd {
        fd: dev.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let r = unsafe { libc::poll(&mut fds, 1, ms) };
    if r < 0 {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::Interrupted {
            return Ok(false);
        }
        return Err(e);
    }
    if r == 0 {
        return Ok(false);
    }
    if fds.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "input device disconnected",
        ));
    }
    Ok(fds.revents & libc::POLLIN != 0)
}


#[cfg(test)]
mod tests {
    use super::{outputs_changed, trigger_held, xinput_buttons, Pump};
    use evdev::Key;
    use restzero_core::{TriggerCal, TriggerGuard};
    use std::collections::HashSet;

    #[test]
    fn corrected_trigger_drift_does_not_count_as_held() {
        // Raw trigger drift above the old 25% held gate is learned as rest
        // and its corrected deflection falls to zero: it must not block
        // stick auto-recalibration once corrected.
        let mut cal = TriggerCal::new(0.0);
        let mut guard = TriggerGuard::new();
        let drifted = 0.275;
        guard.filter(drifted, 0);
        cal.observe(0, drifted);
        assert!(trigger_held(&cal, &guard), "uncorrected drift is still held");
        for t in (10..=4_000u64).step_by(10) {
            guard.filter(drifted, t);
            cal.observe(t, drifted);
        }
        assert!(cal.learned());
        assert!(
            !trigger_held(&cal, &guard),
            "auto-corrected trigger drift must not block stick sampling"
        );

        // A genuine pull above 25% after correction still blocks sampling.
        guard.filter(1.0, 4_010);
        cal.observe(4_010, 1.0);
        assert!(trigger_held(&cal, &guard));
    }

    #[test]
    fn stale_corrected_output_requests_reemission() {
        let emitted_sticks = [Some((0, 0)), Some((100, -100))];
        let emitted_trigs = [Some(0), Some(128)];
        // Identical output: no redundant frame.
        assert!(!outputs_changed(
            emitted_sticks,
            emitted_trigs,
            [(0, 0), (100, -100)],
            [0, 128]
        ));
        // Raw input unchanged, but auto-calibration recentered a stick.
        assert!(outputs_changed(
            emitted_sticks,
            emitted_trigs,
            [(0, 0), (0, 0)],
            [0, 128]
        ));
        // Trigger drift learned/cleared changes corrected trigger output.
        assert!(outputs_changed(
            emitted_sticks,
            emitted_trigs,
            [(0, 0), (100, -100)],
            [0, 0]
        ));
        // First frame (nothing emitted yet) always needs a write.
        assert!(outputs_changed(
            [None, None],
            [None, None],
            [(0, 0), (0, 0)],
            [0, 0]
        ));
    }

    #[test]
    fn dpad_dir_hat_and_keys_cancel_conflicts() {
        assert_eq!(Pump::dpad_dir(0, false, false), None);
        assert_eq!(Pump::dpad_dir(0, true, false), Some(-1.0));
        assert_eq!(Pump::dpad_dir(0, false, true), Some(1.0));
        assert_eq!(Pump::dpad_dir(0, true, true), None);
        assert_eq!(Pump::dpad_dir(-1, false, false), Some(-1.0));
        assert_eq!(Pump::dpad_dir(1, false, false), Some(1.0));
    }

    #[test]
    fn xinput_button_mask_matches_dashboard_bits() {
        let none = HashSet::new();
        assert_eq!(xinput_buttons(&none, 0, 0), 0);
        // Hat directions: up = -Y, down = +Y, left = -X, right = +X.
        assert_eq!(xinput_buttons(&none, 0, -1), 0x0001);
        assert_eq!(xinput_buttons(&none, 0, 1), 0x0002);
        assert_eq!(xinput_buttons(&none, -1, 0), 0x0004);
        assert_eq!(xinput_buttons(&none, 1, 0), 0x0008);

        let keys: HashSet<Key> = [
            Key::BTN_DPAD_UP,
            Key::BTN_START,
            Key::BTN_SELECT,
            Key::BTN_THUMBL,
            Key::BTN_THUMBR,
            Key::BTN_TL,
            Key::BTN_TR,
            Key::BTN_SOUTH,
            Key::BTN_EAST,
            Key::BTN_WEST,
            Key::BTN_NORTH,
        ]
        .into_iter()
        .collect();
        assert_eq!(
            xinput_buttons(&keys, 0, 0),
            0x0001 | 0x0010 | 0x0020 | 0x0040 | 0x0080 | 0x0100 | 0x0200 | 0x1000 | 0x2000
                | 0x4000 | 0x8000
        );
    }
}
