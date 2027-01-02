// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-141c15dabffb0bbd

//! One input source, one correction pipeline, and an optional uinput target.
//! Each SYN_REPORT (or a quiet 16 ms tick) advances learning exactly once.

use std::collections::HashSet;
use std::io;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use evdev::{
    AbsoluteAxisType as Axis, AttributeSetRef, Device, EventType, InputEvent, InputEventKind, Key,
    Synchronization,
};
use restzero_core::controller::{Controller, Sample};
use restzero_core::status::{Output, Shared};
use restzero_core::{profile, AxisRange};

use crate::{device, virtual_pad::VirtualPad};

struct Pump {
    controller: Controller,
    axes: [Axis; 6],
    ranges: [AxisRange; 6],
    values: [i32; 6],
    hat: [i8; 2],
    pressed: HashSet<Key>,
    passthrough: Vec<InputEvent>,
    emitted: Option<[i32; 6]>,
}

impl Pump {
    fn new(controller: Controller, axes: [Axis; 6], ranges: [AxisRange; 6]) -> Self {
        Self {
            controller,
            axes,
            ranges,
            values: [0; 6],
            hat: [0; 2],
            pressed: HashSet::new(),
            passthrough: Vec::new(),
            emitted: None,
        }
    }

    fn open(dev: &Device, key: String, deadzone: f64) -> io::Result<Self> {
        let mut controller = Controller::load(profile::default_dir(), key, true)?;
        controller.set_deadzone(deadzone);
        controller.set_supported_buttons(Some(supported_buttons(
            dev.supported_keys().unwrap_or_default(),
            dev.supported_absolute_axes().unwrap_or_default(),
        )));
        let axes = device::axes(dev)?;
        let abs = dev.get_abs_state()?;
        let ranges = axes.map(|axis| {
            let a = abs[axis.0 as usize];
            AxisRange::new(a.minimum as f64, a.maximum as f64)
        });
        let mut pump = Self::new(controller, axes, ranges);
        pump.values = axes.map(|axis| abs[axis.0 as usize].value);
        pump.hat = [Axis::ABS_HAT0X, Axis::ABS_HAT0Y]
            .map(|axis| abs[axis.0 as usize].value.signum() as i8);
        pump.pressed = dev.get_key_state()?.iter().collect();
        pump.sample(0);
        Ok(pump)
    }

    fn ingest(&mut self, e: InputEvent) -> bool {
        match e.kind() {
            InputEventKind::Synchronization(Synchronization::SYN_REPORT) => return true,
            InputEventKind::AbsAxis(a) => {
                if let Some(i) = self.axes.iter().position(|axis| a == *axis) {
                    self.values[i] = e.value();
                    return false;
                }
                if let Some(i) = [Axis::ABS_HAT0X, Axis::ABS_HAT0Y]
                    .iter()
                    .position(|axis| a == *axis)
                {
                    self.hat[i] = e.value().signum() as i8;
                }
            }
            InputEventKind::Key(k) => {
                if e.value() == 0 {
                    self.pressed.remove(&k);
                } else {
                    self.pressed.insert(k);
                }
            }
            InputEventKind::Switch(_) => {}
            _ => return false,
        }
        self.passthrough.push(e);
        false
    }

    fn sample(&mut self, ms: u64) {
        let norm = |i: usize| self.ranges[i].to_norm(self.values[i] as f64);
        let mut buttons = xinput_buttons(&self.pressed, self.hat[0], self.hat[1]);
        // Extra physical keys (Guide, paddles etc.) still block rest learning.
        if buttons == 0 && !self.pressed.is_empty() {
            buttons = 1 << 16;
        }
        self.controller.push(
            Sample {
                buttons,
                sticks: [[norm(0), norm(1)], [norm(2), norm(3)]],
                triggers: [4, 5].map(|i| self.ranges[i].to_deflection(self.values[i] as f64)),
            },
            ms,
        );
    }

    fn units(&self) -> [i32; 6] {
        let s = self.controller.output();
        std::array::from_fn(|i| {
            let r = self.ranges[i];
            if i < 4 {
                (r.from_norm(s.sticks[i / 2][i % 2]) + 0.5).floor() as i32
            } else {
                (r.min + s.triggers[i - 4] * (r.max - r.min)).round() as i32
            }
        })
    }

    fn events(&mut self) -> Vec<InputEvent> {
        let mut events = std::mem::take(&mut self.passthrough);
        for (i, v) in self.units().into_iter().enumerate() {
            if self.emitted.is_none_or(|last| last[i] != v) {
                events.push(InputEvent::new_now(EventType::ABSOLUTE, self.axes[i].0, v));
            }
        }
        events
    }

    fn emit(&mut self, pad: &mut VirtualPad) -> io::Result<()> {
        let mut events = self.events();
        if !events.is_empty() {
            pad.emit(&events)?; // evdev appends SYN_REPORT
            self.emitted = Some(self.units());
            events.clear();
            self.passthrough = events;
        }
        Ok(())
    }

    fn attach(&mut self, dev: &mut Device) -> io::Result<VirtualPad> {
        dev.grab()
            .map_err(|e| io::Error::new(e.kind(), format!("Physical controller is in use: {e}")))?;
        let units = self.units();
        let seed: Vec<_> = self
            .axes
            .iter()
            .enumerate()
            .map(|(i, a)| (a.0, units[i]))
            .collect();
        let result = VirtualPad::clone_from(dev, &seed).and_then(|mut pad| {
            self.emitted = None;
            self.passthrough.clear();
            self.passthrough.extend(
                self.pressed
                    .iter()
                    .map(|k| InputEvent::new_now(EventType::KEY, k.0, 1)),
            );
            self.emit(&mut pad)?;
            Ok(pad)
        });
        if result.is_err() {
            dev.ungrab()?;
        }
        result
    }

    fn neutral_events(
        &self,
        keys: &AttributeSetRef<Key>,
        axes: &AttributeSetRef<Axis>,
    ) -> Vec<InputEvent> {
        // A failed emit or an unfinished report can leave the target holding
        // a key the physical device already released. Clear all mapped keys.
        let mut events: Vec<_> = keys
            .iter()
            .map(|k| InputEvent::new_now(EventType::KEY, k.0, 0))
            .collect();
        for (i, a) in self.axes.iter().enumerate() {
            let v = if i < 4 {
                (self.ranges[i].mid() + 0.5).floor()
            } else {
                self.ranges[i].min
            };
            events.push(InputEvent::new_now(EventType::ABSOLUTE, a.0, v as i32));
        }
        for a in [Axis::ABS_HAT0X, Axis::ABS_HAT0Y] {
            if axes.contains(a) {
                events.push(InputEvent::new_now(EventType::ABSOLUTE, a.0, 0));
            }
        }
        events
    }

    fn neutralize(&self, pad: &mut VirtualPad, dev: &Device) {
        let events = self.neutral_events(
            dev.supported_keys().unwrap_or_default(),
            dev.supported_absolute_axes().unwrap_or_default(),
        );
        let _ = pad.emit(&events);
    }
}

#[derive(Default)]
struct Target {
    pad: Option<VirtualPad>,
    detail: String,
    retry: Option<Instant>,
}

impl Target {
    fn failed(&mut self, e: io::Error) {
        self.pad = None;
        self.detail = format!(
            "{e}. Check /dev/uinput access. Games receive raw input. Retrying automatically."
        );
        self.retry = Some(Instant::now() + Duration::from_secs(3));
    }

    fn send(&mut self, p: &mut Pump, dev: &mut Device) -> io::Result<()> {
        if let Some(pad) = &mut self.pad {
            if let Err(e) = p.emit(pad) {
                p.neutralize(pad, dev);
                self.failed(e);
                dev.ungrab()?;
            }
        } else {
            p.passthrough.clear();
        }
        Ok(())
    }
}

/// The console is rate-limited independently of dashboard telemetry. Health
/// Check needs fresh measurements even with `--dry-run` and no virtual output.
struct Reports {
    publish_at: Instant,
    log_at: Instant,
}

impl Reports {
    fn new(now: Instant) -> Self {
        Self {
            publish_at: now,
            log_at: now,
        }
    }

    fn publish(&mut self, now: Instant, immediate: bool) -> bool {
        if !immediate && now < self.publish_at {
            return false;
        }
        self.publish_at = now + Duration::from_millis(16);
        true
    }

    fn log(&mut self, now: Instant) -> bool {
        if now < self.log_at {
            return false;
        }
        self.log_at = now + Duration::from_secs(1);
        true
    }
}

pub(crate) fn run(
    ctl: &device::Controller,
    mut dev: Device,
    key: String,
    args: &crate::Args,
    shared: &Shared,
    shutdown: &AtomicBool,
) -> io::Result<()> {
    let mut p = Pump::open(&dev, key, args.deadzone)?;
    let start = Instant::now();
    let mut reports = Reports::new(start);
    let mut battery_at = start;
    let mut battery = None;
    let mut target = Target::default();
    let mut partial = false;
    let result = (|| -> io::Result<()> {
        while !shutdown.load(Ordering::Acquire) {
            let now = Instant::now();
            if !partial
                && !args.dry_run
                && target.pad.is_none()
                && target.retry.is_none_or(|at| now >= at)
            {
                match p.attach(&mut dev) {
                    Ok(pad) => {
                        target.pad = Some(pad);
                        target.detail.clear();
                    }
                    Err(e) => target.failed(e),
                }
                reports.publish_at = now;
            }
            if poll_readable(&dev, 16)? {
                let events: Vec<_> = dev.fetch_events()?.collect();
                for event in events {
                    partial = !p.ingest(event);
                    if !partial {
                        p.sample(start.elapsed().as_millis() as u64);
                        target.send(&mut p, &mut dev)?;
                    }
                }
            } else if !partial {
                p.sample(start.elapsed().as_millis() as u64);
                target.send(&mut p, &mut dev)?;
            }
            if let Some(pad) = &mut target.pad {
                if let Err(e) = pad.pump_rumble(&mut dev, p.controller.profile().tuning.rumble) {
                    target.detail = format!("Rumble unavailable: {e}");
                }
            }
            if partial {
                continue;
            }
            let reply = shared.take(&p.controller.profile().key).map(|ticket| {
                let result = p.controller.apply(&ticket.command);
                (ticket, result)
            });
            if reply.is_some() {
                target.send(&mut p, &mut dev)?;
            }
            if reports.publish(now, reply.is_some()) {
                if now >= battery_at {
                    battery = device::battery(&ctl.path);
                    battery_at = now + Duration::from_secs(30);
                }
                let mut s = p.controller.status(&ctl.name);
                s.output = if let Some(pad) = &target.pad {
                    s.rumble_supported = pad.rumble_supported();
                    s.virtual_node = pad
                        .node
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "uinput".into());
                    Output::Active
                } else if args.dry_run {
                    Output::Monitor
                } else {
                    Output::Unavailable
                };
                s.detail = target.detail.clone();
                s.battery = battery.clone();
                if args.dry_run && reports.log(now) {
                    println!(
                        "{}  left {:.3?}  right {:.3?}  triggers {:.3?}",
                        s.device, s.left.out, s.right.out, s.triggers.out
                    );
                }
                shared.publish(s);
            }
            if let Some((ticket, result)) = reply {
                ticket.finish(result);
            }
        }
        Ok(())
    })();
    if let Some(mut pad) = target.pad.take() {
        p.neutralize(&mut pad, &dev);
        let _ = pad.pump_rumble(&mut dev, false);
        drop(pad);
        let _ = dev.ungrab();
    }
    shared.remove(&p.controller.profile().key);
    if let Err(e) = p.controller.save() {
        eprintln!("RestZero: save failed for {}: {e}", ctl.name);
    }
    result
}

/// A hat axis provides both directions even if the device has no D-pad keys.
fn supported_buttons(keys: &AttributeSetRef<Key>, axes: &AttributeSetRef<Axis>) -> u32 {
    let keys = keys.iter().collect();
    let x = i8::from(axes.contains(Axis::ABS_HAT0X));
    let y = i8::from(axes.contains(Axis::ABS_HAT0Y));
    xinput_buttons(&keys, -x, -y) | xinput_buttons(&keys, x, y)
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
    use super::*;
    use restzero_core::controller::Action;

    #[test]
    fn dry_run_keeps_live_telemetry_between_console_updates() {
        let start = Instant::now();
        let mut reports = Reports::new(start);
        let mut readings = 0;
        let mut messages = 0;
        for ms in (0..1000).step_by(16) {
            let now = start + Duration::from_millis(ms);
            if reports.publish(now, false) {
                readings += 1;
                if reports.log(now) {
                    messages += 1;
                }
            }
        }
        assert!(
            readings >= 60,
            "Health Check needs a continuous stream of samples"
        );
        assert_eq!(messages, 1);
        let next = start + Duration::from_millis(999);
        assert!(!reports.publish(next, false));
        assert!(reports.publish(next, true), "publish a reply immediately");
        assert!(reports.log(start + Duration::from_secs(1)));
    }

    fn synthetic(name: &str) -> Pump {
        let dir = std::env::temp_dir().join(format!("restzero-pump-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let axes = [
            Axis::ABS_X,
            Axis::ABS_Y,
            Axis::ABS_Z,
            Axis::ABS_RZ,
            Axis::ABS_BRAKE,
            Axis::ABS_GAS,
        ];
        let ranges = std::array::from_fn(|i| {
            if i < 4 {
                AxisRange::new(-32768., 32767.)
            } else {
                AxisRange::new(0., 1023.)
            }
        });
        Pump::new(
            Controller::load(dir, "pad".into(), true).unwrap(),
            axes,
            ranges,
        )
    }

    #[test]
    fn learning_runs_once_per_report_and_uses_the_current_frame() {
        let mut p = synthetic("report");
        for (axis, v) in [
            (Axis::ABS_Z, 29000),
            (Axis::ABS_BRAKE, 940),
            (Axis::ABS_HAT0Y, -1),
        ] {
            assert!(!p.ingest(InputEvent::new(EventType::ABSOLUTE, axis.0, v)));
        }
        assert_eq!(p.controller.status("").frames, 0);
        assert!(p.ingest(InputEvent::new(EventType::SYNCHRONIZATION, 0, 0)));
        p.sample(0);
        let s = p.controller.status("");
        assert_eq!(s.frames, 1);
        assert_eq!(s.buttons, Some(1));
        assert_eq!(s.profile.unwrap().right.full_scale, [0.; 4]);
        assert!(s.right.raw[0] > 0.88);
        assert!(s.triggers.raw[0] > 0.90);
        assert_eq!(p.passthrough.len(), 1, "only hat goes through raw");
        p.sample(16);
        assert_eq!(p.units()[2], 32767);
        assert_eq!(p.units()[4], 1023);
    }

    #[test]
    fn corrected_trigger_drift_does_not_count_as_held() {
        // Raw trigger drift above the old 25% held gate is learned as rest
        // and its corrected deflection falls to zero: it must not block
        // stick auto-recalibration once corrected.
        let mut p = synthetic("drift");
        p.values[4] = 281;
        p.sample(0);
        assert!(p.controller.output().triggers[0] > 0.25);
        for t in (10..=4_000u64).step_by(10) {
            p.sample(t);
        }
        assert!(p.controller.status("").triggers.rest[0] > 0.25);
        assert_eq!(p.units()[4], 0);

        // A genuine pull above 25% after correction still blocks sampling.
        p.values[4] = 1023;
        p.sample(4010);
        assert_eq!(p.units()[4], 1023);
    }

    #[test]
    fn teardown_releases_keys_and_hats_even_if_the_last_report_was_incomplete() {
        let mut p = synthetic("neutral");
        let buttons = evdev::AttributeSet::from_iter([Key::BTN_SOUTH, Key::BTN_START]);
        let axes = evdev::AttributeSet::from_iter([Axis::ABS_HAT0Y]);
        p.ingest(InputEvent::new(EventType::KEY, Key::BTN_START.0, 1));
        p.ingest(InputEvent::new(EventType::ABSOLUTE, Axis::ABS_HAT0Y.0, -1));
        p.sample(0);
        // A release that never reached SYN_REPORT was never sent to uinput.
        p.ingest(InputEvent::new(EventType::KEY, Key::BTN_START.0, 0));
        p.ingest(InputEvent::new(EventType::ABSOLUTE, Axis::ABS_HAT0Y.0, 0));
        let release = p.neutral_events(&buttons, &axes);
        assert!(release.iter().all(|event| event.value() == 0));
        assert!(release
            .iter()
            .any(|event| event.kind() == InputEventKind::Key(Key::BTN_START)));
        assert!(release
            .iter()
            .any(|event| event.kind() == InputEventKind::AbsAxis(Axis::ABS_HAT0Y)));
        assert!(!release
            .iter()
            .any(|event| event.kind() == InputEventKind::AbsAxis(Axis::ABS_HAT0X)));
    }

    #[test]
    fn stale_corrected_output_requests_reemission() {
        let mut p = synthetic("emit");
        p.values[0] = 4200;
        for t in (0..1000).step_by(10) {
            p.sample(t);
        }
        assert_eq!(p.events().len(), 6);
        p.emitted = Some(p.units());
        assert!(p.events().is_empty());
        p.controller.execute(&Action::QuickRecenter).unwrap();
        assert_eq!(p.events().len(), 1);
        assert_eq!(p.events()[0].value(), 0);
        p.emitted = Some([0, 0, 0, 0, 128, 0]);
        assert_eq!(p.events()[0].code(), Axis::ABS_BRAKE.0);
    }

    #[test]
    fn dpad_dir_hat_and_keys_cancel_conflicts() {
        let mut p = synthetic("polarity");
        p.controller
            .execute(&Action::Rescue { axis: 1, on: true })
            .unwrap();
        for (i, (hat, up, down, expected)) in [
            (0, false, false, 0),
            (0, true, false, -32768),
            (0, false, true, 32767),
            (0, true, true, 0),
            (-1, false, false, -32768),
            (1, false, false, 32767),
            (1, true, false, 0),
        ]
        .into_iter()
        .enumerate()
        {
            p.hat[1] = hat;
            p.pressed.clear();
            if up {
                p.pressed.insert(Key::BTN_DPAD_UP);
            }
            if down {
                p.pressed.insert(Key::BTN_DPAD_DOWN);
            }
            p.sample(i as u64 * 10);
            assert_eq!(p.units()[1], expected);
        }
    }

    #[test]
    fn button_support_includes_each_advertised_hat_axis_and_mapped_keys_only() {
        let keys = evdev::AttributeSet::from_iter([Key::BTN_SOUTH, Key::BTN_EAST, Key::BTN_MODE]);
        let mut axes = evdev::AttributeSet::from_iter([Axis::ABS_X, Axis::ABS_HAT0Y]);
        assert_eq!(supported_buttons(&keys, &axes), 0x3003);
        axes.insert(Axis::ABS_HAT0X);
        assert_eq!(supported_buttons(&keys, &axes), 0x300f);
        let digital = evdev::AttributeSet::from_iter([Key::BTN_DPAD_RIGHT, Key::BTN_START]);
        assert_eq!(
            supported_buttons(&digital, &evdev::AttributeSet::new()),
            0x0018
        );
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
            0x0001
                | 0x0010
                | 0x0020
                | 0x0040
                | 0x0080
                | 0x0100
                | 0x0200
                | 0x1000
                | 0x2000
                | 0x4000
                | 0x8000
        );
    }
}
