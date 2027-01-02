// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-eacd9d568eb23385

//! Normalized, per-attachment state shared by evdev and XInput. Keep the
//! platform's native Y sign in existing profiles; the dashboard always uses Y up.

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::profile::{Library, Preset, Tuning, MAX_PROFILES};
use crate::status::{filter_rescue, Answer, PresetInfo, Status, StickStatus, TriggerStatus};
use crate::throw::{self, ThrowLearner, TriggerThrow};
use crate::{
    AutoConfig, AutoEvent, AutoSampler, Deadzone, HeldGate, Profile, RestConfig, StickCal,
    TriggerCal, TriggerGuard,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    QuickRecenter,
    Begin,
    RecoverTriggers,
    Finish,
    Cancel,
    Reset,
    Rescue { axis: usize, on: bool },
    Configure { deadzones: [f64; 2], tuning: Tuning },
    Restore(usize),
    Create { name: String, duplicate: bool },
    Rename(String),
    Delete,
    Undelete,
    Game(String),
    Switch(String),
    ActivateGame(String),
    Import(Box<Profile>),
    Console,
}

impl Action {
    pub fn saves(&self) -> bool {
        !matches!(
            self,
            Self::Begin | Self::RecoverTriggers | Self::Cancel | Self::Console
        )
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Sample {
    pub sticks: [[f64; 2]; 2],
    pub triggers: [f64; 2],
    /// XInput button positions on both platforms; additional keys may use high bits.
    pub buttons: u32,
}

impl Sample {
    fn valid(&self) -> bool {
        self.sticks
            .iter()
            .flatten()
            .all(|v| (-1.0..=1.0).contains(v))
            && self.triggers.iter().all(|v| (0.0..=1.0).contains(v))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct GuideProgress {
    /// Confirmed reach in each direction: right, left, up, down.
    pub sticks: [[f64; 4]; 2],
    pub triggers: [f64; 2],
    pub verified: bool,
}

impl GuideProgress {
    pub fn complete(&self) -> bool {
        self.sticks
            .iter()
            .flatten()
            .chain(&self.triggers)
            .all(|v| *v > 0.0)
    }
}

/// Manual calibration uses a short, continuous *measured* rest. Missing
/// frames, brief releases and movement never count as time spent at rest.
#[derive(Default)]
struct Rest {
    window: VecDeque<(u64, Sample)>,
}

impl Rest {
    const MS: u64 = 800;

    fn push(&mut self, ms: u64, raw: Sample) {
        if raw.buttons != 0
            || raw
                .sticks
                .iter()
                .flatten()
                .any(|v| v.abs() > crate::calibrator::MAX_CENTER)
            || raw.triggers.iter().any(|&v| v > 0.30)
        {
            self.window.clear();
            return;
        }
        if self
            .window
            .back()
            .is_some_and(|(last, _)| ms < *last || ms - last > 100)
            || self
                .window
                .front()
                .is_some_and(|(_, first)| !near(first, &raw, 0.05))
        {
            self.window.clear();
        }
        if self.window.back().is_some_and(|(last, _)| ms - last < 5) {
            return;
        }
        self.window.push_back((ms, raw));
        while self.window.get(1).is_some_and(|(t, _)| ms - t >= Self::MS) {
            self.window.pop_front();
        }
    }

    /// Keep a stable, elevated reading available for explicit recalibration.
    /// Ordinary captures still require a release near the current baseline.
    fn elevated(&self, baselines: [f64; 2]) -> bool {
        self.window.iter().any(|(_, s)| {
            s.triggers
                .iter()
                .zip(baselines)
                .any(|(v, base)| *v > base + 0.035)
        })
    }

    fn progress(&self) -> f32 {
        match (self.window.front(), self.window.back()) {
            (Some((a, _)), Some((b, _))) => ((b - a) as f32 / Self::MS as f32)
                .min(self.window.len() as f32 / 12.0)
                .min(1.0),
            _ => 0.0,
        }
    }

    fn measured(&self) -> Result<Sample, String> {
        if self.progress() < 1.0 {
            return Err(
                "Release the sticks, triggers and buttons until the rest check is complete.".into(),
            );
        }
        let median = |get: &dyn Fn(&Sample) -> f64| {
            crate::median(self.window.iter().map(|(_, s)| get(s)).collect())
        };
        Ok(Sample {
            sticks: std::array::from_fn(|i| std::array::from_fn(|j| median(&|s| s.sticks[i][j]))),
            triggers: std::array::from_fn(|i| median(&|s| s.triggers[i])),
            buttons: 0,
        })
    }
}

fn near(a: &Sample, b: &Sample, tol: f64) -> bool {
    a.sticks
        .iter()
        .flatten()
        .chain(&a.triggers)
        .zip(b.sticks.iter().flatten().chain(&b.triggers))
        .all(|(x, y)| (x - y).abs() <= tol)
}

struct Draft {
    rest: Sample,
    sticks: [ThrowLearner; 2],
    triggers: [TriggerThrow; 2],
}

impl Draft {
    fn new(rest: Sample) -> Self {
        Self {
            rest,
            sticks: std::array::from_fn(|_| ThrowLearner::from_profile([0.0; 4])),
            triggers: std::array::from_fn(|_| TriggerThrow::new(0.0)),
        }
    }

    fn observe(&mut self, s: Sample) {
        for i in 0..2 {
            let [x, y] = self.rest.sticks[i];
            let [rx, ry] = s.sticks[i];
            self.sticks[i].observe(StickCal::from_centers(x, y).apply(rx, ry));
            self.triggers[i].observe(TriggerCal::new(self.rest.triggers[i]).apply(s.triggers[i]));
        }
    }

    fn interrupt(&mut self) {
        // Keep the confirmed stops, but require adjacent samples for the next one.
        for s in &mut self.sticks {
            *s = ThrowLearner::from_profile(s.values());
        }
        for t in &mut self.triggers {
            *t = TriggerThrow::new(t.values());
        }
    }

    fn progress(&self, rest: &Rest, y_down: bool) -> GuideProgress {
        let mut p = GuideProgress {
            sticks: self.sticks.each_ref().map(|s| s.values()),
            triggers: self.triggers.each_ref().map(|s| s.values()),
            verified: false,
        };
        if y_down {
            for s in &mut p.sticks {
                s.swap(2, 3);
            }
        }
        // Both triggers must have reached full travel after the capture and
        // returned to the proposed baseline in a second independent window.
        p.verified = p.complete()
            && rest.measured().is_ok_and(|sample| {
                near(&self.rest, &sample, 0.04)
                    && sample
                        .triggers
                        .iter()
                        .zip(self.rest.triggers)
                        .all(|(v, start)| (v - start).abs() <= 0.02)
            });
        p
    }
}

struct Learners {
    samplers: [AutoSampler; 2],
    throws: [ThrowLearner; 2],
    triggers: [TriggerCal; 2],
    travel: [TriggerThrow; 2],
    guards: [TriggerGuard; 2],
    held: [HeldGate; 2],
}

impl Learners {
    fn new(p: &Profile) -> Self {
        let t = p.tuning;
        Self {
            samplers: [&p.left, &p.right].map(|s| {
                let mut a = AutoSampler::new(
                    AutoConfig {
                        window_ms: t.sample_ms,
                        ..Default::default()
                    },
                    RestConfig {
                        hold_ms: t.hold_ms,
                        noise_floor: t.noise,
                        ..Default::default()
                    },
                );
                a.set_center(s.center);
                a
            }),
            throws: [&p.left, &p.right].map(|s| ThrowLearner::from_profile(s.full_scale)),
            triggers: std::array::from_fn(|i| {
                let rest = [p.triggers.0, p.triggers.1][i];
                if p.trigger_measured[i] {
                    TriggerCal::measured(rest)
                } else {
                    TriggerCal::new(rest)
                }
            }),
            travel: [p.trigger_full.0, p.trigger_full.1].map(TriggerThrow::new),
            guards: std::array::from_fn(|_| TriggerGuard::new()),
            held: std::array::from_fn(|_| HeldGate::new()),
        }
    }

    fn restart(&mut self, p: &Profile) {
        let mut next = Self::new(p);
        next.triggers = self.triggers;
        for t in &mut next.triggers {
            t.interrupt();
        }
        *self = next;
    }

    fn record_triggers(&self, p: &mut Profile) {
        p.triggers = self.triggers.each_ref().map(TriggerCal::rest).into();
        p.trigger_measured = self.triggers.each_ref().map(TriggerCal::learned);
    }
}

pub struct Controller {
    dir: PathBuf,
    library: Library,
    connection: u64,
    revision: u64,
    y_down: bool,
    supported_buttons: Option<u32>,
    learners: Learners,
    raw: Sample,
    filtered: [f64; 2],
    frames: u64,
    last_ms: Option<u64>,
    recent_until: [u64; 32],
    sampling: bool,
    rest: Rest,
    draft: Option<Draft>,
    warning: String,
    save_error: String,
    next_retry: u64,
}

impl Controller {
    pub fn load(dir: PathBuf, key: String, y_down: bool) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let (library, warning) = Library::open(&dir, &key)?;
        let learners = Learners::new(&library.active.data);
        Ok(Self {
            dir,
            library,
            connection: NEXT.fetch_add(1, Ordering::Relaxed),
            revision: 0,
            y_down,
            supported_buttons: None,
            learners,
            raw: Sample::default(),
            filtered: [0.0; 2],
            frames: 0,
            last_ms: None,
            recent_until: [0; 32],
            sampling: false,
            rest: Rest::default(),
            draft: None,
            warning,
            save_error: String::new(),
            next_retry: 0,
        })
    }

    pub fn profile(&self) -> &Profile {
        &self.library.active.data
    }

    pub fn set_supported_buttons(&mut self, mask: Option<u32>) {
        self.supported_buttons = mask;
    }

    fn rescue_axes(&self) -> [Option<bool>; 4] {
        let p = self.profile();
        filter_rescue(
            self.supported_buttons.unwrap_or(u32::MAX),
            [p.rescue_lx, p.rescue_ly, p.rescue_rx, p.rescue_ry].map(Some),
        )
    }

    /// Headless Linux command-line override. Does not discard per-stick values
    /// when the option is omitted.
    pub fn set_deadzone(&mut self, value: f64) {
        if value.is_finite() && value > 0.0 {
            self.library.active.data.left.deadzone = value.min(0.9);
            self.library.active.data.right.deadzone = value.min(0.9);
        }
    }

    pub fn push(&mut self, raw: Sample, ms: u64) -> Sample {
        let valid = raw.valid();
        if !valid || self.last_ms.is_some_and(|t| ms < t || ms - t > 500) {
            self.learners.restart(&self.library.active.data);
            if let Some(draft) = &mut self.draft {
                draft.interrupt();
            }
            self.rest.window.clear();
            self.recent_until = [0; 32];
        }
        let fresh = self.last_ms != Some(ms);
        self.last_ms = Some(ms);
        self.frames += 1;
        for (i, until) in self.recent_until.iter_mut().enumerate() {
            if raw.buttons & (1 << i) != 0 {
                *until = ms.saturating_add(180);
            }
        }
        self.sampling = false;
        if !valid {
            // Reject the entire analog report before correction can clamp a
            // malformed reading to an apparent physical stop. Release safely.
            let p = self.profile();
            self.raw = Sample {
                sticks: [p.left.center.into(), p.right.center.into()],
                triggers: self.learners.triggers.each_ref().map(TriggerCal::rest),
                buttons: raw.buttons,
            };
            self.filtered = self.raw.triggers;
            return self.output();
        }
        // Use the last stability window, independent of the held-trigger gate.
        // Per-packet deltas mistake a noisy resting pot for play and can miss
        // a smooth sweep entirely. Large deflections still gate immediately.
        let activity = raw.buttons != 0
            || raw.sticks.iter().flatten().any(|v| v.abs() > 0.55)
            || self.learners.samplers.iter().any(AutoSampler::moving);
        self.raw = raw;
        let p = &mut self.library.active.data;
        let t = p.tuning;
        let l = &mut self.learners;
        let learning = fresh && self.draft.is_none() && !t.locked;
        let mut held = raw.buttons != 0;
        let mut changed = false;
        for i in 0..2 {
            let v = raw.triggers[i];
            self.filtered[i] = if t.trigger_guard {
                l.guards[i].filter(v, ms)
            } else {
                v
            };
            if learning {
                l.triggers[i].observe_with_activity(
                    ms,
                    self.filtered[i],
                    activity || raw.triggers[1 - i] > 0.32,
                );
                let corrected = l.triggers[i].apply(self.filtered[i]);
                held |= l.held[i].update(ms, corrected > 0.25);
                if t.learn_range {
                    // A dropout bridged for the game is not another measurement.
                    changed |= l.travel[i].observe(l.triggers[i].apply(v));
                }
            }
        }
        let baselines = l.triggers.each_ref().map(|v| v.rest());
        self.rest.push(ms, raw);
        if learning {
            for (i, s) in [&mut p.left, &mut p.right].into_iter().enumerate() {
                let [x, y] = raw.sticks[i];
                match l.samplers[i].push(ms, (x, y), held) {
                    AutoEvent::Updated { new, .. } => {
                        changed |= s.center != new;
                        s.center = new;
                    }
                    AutoEvent::RestDetected | AutoEvent::Sampling => self.sampling = true,
                    _ => {}
                }
                if t.learn_range {
                    let cal = StickCal::from_centers(s.center.0, s.center.1);
                    changed |= l.throws[i].observe(cal.apply(x, y));
                    s.full_scale = l.throws[i].values();
                }
            }
            p.trigger_full = (l.travel[0].values(), l.travel[1].values());
            changed |= (baselines[0] - p.triggers.0).abs() > 0.002
                || (baselines[1] - p.triggers.1).abs() > 0.002;
            if ms >= self.next_retry && (changed || !self.save_error.is_empty()) {
                if let Err(e) = self.save() {
                    self.next_retry = ms.saturating_add(5000);
                    eprintln!("RestZero: profile save failed: {e}");
                }
            }
        } else if fresh {
            if let Some(draft) = &mut self.draft {
                draft.observe(raw);
            }
        }
        self.output()
    }

    pub fn output(&self) -> Sample {
        let p = self.profile();
        let rescue = self.rescue_axes();
        let mut out = self.raw;
        let dpad = |neg, pos| match (out.buttons & neg != 0, out.buttons & pos != 0) {
            (true, false) => Some(-1.0),
            (false, true) => Some(1.0),
            _ => None,
        };
        let y = if self.y_down { -1.0 } else { 1.0 };
        for (i, s) in [&p.left, &p.right].into_iter().enumerate() {
            let [x, yraw] = self.raw.sticks[i];
            let (x, yc) = StickCal::from_centers(s.center.0, s.center.1).apply(x, yraw);
            let r = &self.learners.throws[i];
            let (mut dx, mut dy) = Deadzone::new(s.deadzone).apply(r.scale(x, 0), r.scale(yc, 1));
            if p.tuning.response != 1.0 && (dx != 0.0 || dy != 0.0) {
                let gain = dx.hypot(dy).powf(p.tuning.response - 1.0);
                dx *= gain;
                dy *= gain;
            }
            if rescue[2 * i] == Some(true) {
                dx = dpad(4, 8).unwrap_or(dx);
            }
            if rescue[2 * i + 1] == Some(true) {
                dy = dpad(2, 1).map_or(dy, |v| v * y);
            }
            out.sticks[i] = [dx, dy];
            let v = throw::scale_trigger(
                self.learners.triggers[i].apply(self.filtered[i]),
                self.learners.travel[i].values(),
            );
            let d = p.tuning.trigger_deadzone;
            out.triggers[i] = ((v - d) / (1.0 - d)).clamp(0.0, 1.0);
        }
        out
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.learners.record_triggers(&mut self.library.active.data);
        let result = self.library.save(&self.dir);
        self.save_error = result
            .as_ref()
            .err()
            .map(|e| format!("Could not save profile: {e}"))
            .unwrap_or_default();
        result
    }

    pub fn apply(&mut self, cmd: &crate::status::Command) -> Answer {
        if !cmd.matches(&self.status("")) {
            return Err("The controller or profile changed. Try again.".into());
        }
        self.execute(&cmd.action)
    }

    fn capture(&self, recover: bool) -> Result<Sample, String> {
        let rest = self.rest.measured()?;
        let elevated = self
            .rest
            .elevated(self.learners.triggers.each_ref().map(TriggerCal::rest));
        if elevated != recover {
            return Err(if elevated {
                "Release both triggers. If they are already released, use guided calibration to measure a new rest."
            } else {
                "Trigger readings changed. Check the rest reading again."
            }.into());
        }
        Ok(rest)
    }

    /// Manual changes are transactional: prepare a copy, validate and persist
    /// it, then replace the live correction. Failure leaves even a draft intact.
    pub fn execute(&mut self, action: &Action) -> Answer {
        if self.draft.is_some() && !matches!(action, Action::Finish | Action::Cancel) {
            return Err("Finish or cancel the guided calibration first.".into());
        }
        let mut book = self.library.clone();
        let a = &mut book.active;
        self.learners.record_triggers(&mut a.data);
        let key = a.data.key.clone();
        match action {
            Action::Console => return Err("Console is an engine action".into()),
            Action::Begin | Action::RecoverTriggers => {
                self.draft = Some(Draft::new(
                    self.capture(matches!(action, Action::RecoverTriggers))?,
                ));
                self.sampling = false;
                self.revision += 1;
                return Ok(());
            }
            Action::Cancel => {
                self.draft.take().ok_or("No calibration in progress")?;
                self.learners.restart(&a.data);
                self.revision += 1;
                return Ok(());
            }
            Action::Finish => {
                let d = self.draft.as_ref().ok_or("No calibration in progress")?;
                if !d.progress(&self.rest, self.y_down).verified {
                    return Err("Finish all directions and trigger pulls, then return to the starting rest position.".into());
                }
                a.remember("Guided calibration");
                a.data.left.center = d.rest.sticks[0].into();
                a.data.right.center = d.rest.sticks[1].into();
                a.data.left.full_scale = d.sticks[0].values();
                a.data.right.full_scale = d.sticks[1].values();
                a.data.triggers = d.rest.triggers.into();
                a.data.trigger_measured = [true; 2];
                a.data.trigger_full = (d.triggers[0].values(), d.triggers[1].values());
            }
            Action::QuickRecenter => {
                let r = self.capture(false)?;
                a.remember("Quick Recenter");
                a.data.left.center = r.sticks[0].into();
                a.data.right.center = r.sticks[1].into();
            }
            Action::Reset => {
                a.remember("Profile reset");
                a.data = Profile::new(&key);
            }
            Action::Rescue { axis, on } => {
                if *on && self.rescue_axes().get(*axis) == Some(&None) {
                    return Err("Both D-pad directions are required for this axis.".into());
                }
                a.remember("D-pad Rescue");
                let p = &mut a.data;
                *match axis {
                    0 => &mut p.rescue_lx,
                    1 => &mut p.rescue_ly,
                    2 => &mut p.rescue_rx,
                    3 => &mut p.rescue_ry,
                    _ => return Err("Unknown rescue axis".into()),
                } = *on;
            }
            Action::Configure { deadzones, tuning } => {
                a.remember("Calibration settings");
                [a.data.left.deadzone, a.data.right.deadzone] = *deadzones;
                a.data.tuning = *tuning;
            }
            Action::Restore(index) => {
                let old = a
                    .history
                    .get(*index)
                    .ok_or("This backup is no longer available")?
                    .data
                    .clone();
                a.remember("Restore");
                a.data = old;
            }
            Action::Create { name, duplicate } => {
                let data = if *duplicate {
                    a.data.clone()
                } else {
                    Profile::new(&key)
                };
                book.presets
                    .push(std::mem::replace(a, Preset::new(data, name.trim().into())));
            }
            Action::Rename(name) => a.name = name.trim().into(),
            Action::Delete => {
                if book.presets.is_empty() {
                    return Err("Keep at least one profile for this controller.".into());
                }
                let next = book.presets.remove(0);
                book.deleted = Some(std::mem::replace(a, next));
            }
            Action::Undelete => {
                let previous = book
                    .deleted
                    .take()
                    .ok_or("No deleted profile to restore.")?;
                let current = std::mem::replace(a, previous);
                if book.presets.len() + 1 == MAX_PROFILES {
                    // The dashboard reviews this swap. Keep the displaced
                    // profile recoverable, including its linked game and history.
                    book.deleted = Some(current);
                } else {
                    book.presets.push(current);
                }
            }
            Action::Game(game) => a.game = game.trim().into(),
            Action::Switch(name) | Action::ActivateGame(name) => {
                let other = book
                    .presets
                    .iter_mut()
                    .find(|p| &p.name == name)
                    .ok_or("Profile is no longer available")?;
                if matches!(action, Action::ActivateGame(_)) {
                    if other.game.is_empty() || book.return_profile.is_some() {
                        return Err("Game profile is no longer available".into());
                    }
                    book.return_profile = Some(a.name.clone());
                }
                std::mem::swap(a, other);
            }
            Action::Import(data) => {
                a.remember("Profile import");
                a.data = (**data).clone();
                a.data.key = key.clone();
            }
        }
        if matches!(
            action,
            Action::Switch(_)
                | Action::Create { .. }
                | Action::Delete
                | Action::Undelete
                | Action::Game(_)
        ) {
            book.return_profile = None;
        }
        book.validate(&key)?;
        if let Err(e) = book.save(&self.dir) {
            self.save_error = format!("Change was not applied. Could not save profile: {e}");
            return Err(self.save_error.clone());
        }
        self.save_error.clear();
        self.next_retry = 0;
        let p = &book.active.data;
        match action {
            Action::QuickRecenter
            | Action::Configure { .. }
            | Action::Rescue { .. }
            | Action::Rename(_)
            | Action::Game(_)
            | Action::Create {
                duplicate: true, ..
            } => {
                self.learners.restart(p);
            }
            Action::Finish => self.learners = Learners::new(p),
            _ => {
                let mut next = Learners::new(p);
                for i in 0..2 {
                    next.triggers[i].inherit_pull(self.learners.triggers[i], self.raw.triggers[i]);
                }
                self.learners = next;
            }
        }
        self.filtered = self.raw.triggers;
        self.library = book;
        self.revision += 1;
        self.draft = None;
        self.sampling = false;
        Ok(())
    }

    pub fn status(&self, name: &str) -> Status {
        let y = if self.y_down { -1.0 } else { 1.0 };
        let output = self.output();
        let mut p = self.profile().clone();
        self.learners.record_triggers(&mut p);
        let [left, right] = [0, 1].map(|i| {
            let s = [&p.left, &p.right][i];
            StickStatus {
                raw: [self.raw.sticks[i][0], y * self.raw.sticks[i][1]],
                out: [output.sticks[i][0], y * output.sticks[i][1]],
                center: [s.center.0, y * s.center.1],
                deadzone: s.deadzone,
            }
        });
        let mut recent = 0;
        for (i, &until) in self.recent_until.iter().enumerate() {
            if until > self.last_ms.unwrap_or_default() {
                recent |= 1 << i;
            }
        }
        let [rescue_lx, rescue_ly, rescue_rx, rescue_ry] = self.rescue_axes();
        let elevated = self.draft.is_none() && self.rest.elevated(p.triggers.into());
        Status {
            connected: true,
            device: name.into(),
            id: p.key.clone(),
            connection: self.connection,
            revision: self.revision,
            left,
            right,
            frames: self.frames,
            buttons: Some(self.raw.buttons),
            supported_buttons: self.supported_buttons,
            recent_buttons: recent,
            triggers: TriggerStatus {
                raw: self.raw.triggers,
                out: output.triggers,
                rest: p.triggers.into(),
            },
            rescue_lx,
            rescue_ly,
            rescue_rx,
            rescue_ry,
            profile_name: self.library.active.name.clone(),
            return_profile: self.library.return_profile.clone(),
            deleted_profile: self.library.deleted.as_ref().map(|p| p.name.clone()),
            profile: Some(p),
            profiles: self
                .library
                .iter()
                .map(|p| PresetInfo {
                    name: p.name.clone(),
                    game: p.game.clone(),
                })
                .collect(),
            history: self
                .library
                .active
                .history
                .iter()
                .map(|r| (r.at, r.label.clone()))
                .collect(),
            profile_error: if self.save_error.is_empty() {
                self.warning.clone()
            } else {
                self.save_error.clone()
            },
            sampling: self.sampling,
            rest_progress: if elevated { 0. } else { self.rest.progress() },
            trigger_recovery: elevated && self.rest.progress() >= 1.,
            guide: self
                .draft
                .as_ref()
                .map(|d| d.progress(&self.rest, self.y_down)),
            ..Default::default()
        }
    }
}
