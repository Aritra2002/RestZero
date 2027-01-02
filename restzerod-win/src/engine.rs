// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-f4e86b59594c272d

//! XInput supervision. A failing virtual output must never take another
//! controller down, or turn the last input into a permanently held button.

use std::ops::ControlFlow;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::{
    can_attach, console, input_route, output_needs_emit,
    pad::{connect_or_install, VirtualPad},
    pipeline::{Pipeline, RawPad},
    reserve_output, xinput, Attachment, InputRoute,
};
use restzero_core::status::{self, Output, Shared, Status};

const RETRY: Duration = Duration::from_secs(3);
const UNPLUG_GRACE: Duration = Duration::from_millis(250);

pub fn run_engine(shutdown: Arc<AtomicBool>, monitor: bool) -> Result<(), String> {
    let shared = Shared::new();
    status::spawn(shared.clone());
    run_embedded(shutdown, monitor, shared)
}

struct Device {
    slot: u32,
    pipe: Pipeline,
    pad: Option<VirtualPad>,
    last_raw: Option<RawPad>,
    sent: Option<RawPad>,
    sent_at: Instant,
    retry_at: Instant,
    next_publish: Instant,
    next_battery: Instant,
    battery: Option<String>,
    motors: bool,
    detail: String,
    monitor: bool,
}

impl Device {
    fn new(slot: u32, monitor: bool) -> Result<Self, String> {
        let mut pipe = Pipeline::new(
            restzero_core::profile::default_dir(),
            format!("xinput:slot{slot}"),
        )
        .map_err(|e| format!("Cannot load profile for slot {slot}: {e}"))?;
        let (buttons, motors) = xinput::capabilities(slot);
        pipe.controller.set_supported_buttons(buttons);
        let now = Instant::now();
        Ok(Self {
            slot,
            pipe,
            pad: None,
            last_raw: None,
            sent: None,
            sent_at: now,
            retry_at: now,
            next_publish: now,
            next_battery: now,
            battery: None,
            motors,
            monitor,
            detail: if monitor {
                "Monitor mode: games receive the physical controller's raw input.".into()
            } else {
                "Connecting virtual controller…".into()
            },
        })
    }

    fn lost_output(&mut self, reason: String) {
        self.pad = None; // Drop stops rumble and neutralizes before unplugging.
        self.sent = None;
        self.retry_at = Instant::now() + RETRY;
        self.detail = format!("{reason} Games receive raw input. Retrying automatically.");
        self.next_publish = Instant::now();
    }

    fn attach(&mut self, result: Result<VirtualPad, String>, valid: bool) {
        match result {
            Ok(pad) if valid => {
                self.pad = Some(pad);
                self.sent = None;
                self.detail.clear();
                self.next_publish = Instant::now();
            }
            Ok(_) => self.lost_output("No free XInput slot for virtual output.".into()),
            Err(e) => self.lost_output(e),
        }
    }

    /// XInput does not guarantee a physical identity across a slot handoff.
    /// Release held controls once before an unassigned target can appear.
    fn pause_output(&mut self) {
        if let Some(pad) = self.pad.as_mut() {
            let _ = pad.pump_rumble(self.slot, false);
            if self.sent.take().is_some() {
                if let Err(e) = pad.update(&RawPad::default()) {
                    self.lost_output(e);
                }
            }
        }
    }

    fn poll(&mut self, shared: &Shared, raw: RawPad, ms: u64) {
        let mut corrected = self.pipe.push(raw, ms);
        let reply = shared.take(self.pipe.slot_key()).map(|ticket| {
            let result = self.pipe.controller.apply(&ticket.command);
            corrected = Pipeline::encode(self.pipe.controller.output());
            (ticket, result)
        });
        let now = Instant::now();
        let changed = self.last_raw.is_none_or(|old| old.buttons != raw.buttons);
        if let Some(pad) = &mut self.pad {
            let enabled = self.motors && self.pipe.controller.profile().tuning.rumble;
            if let Err(e) = pad.pump_rumble(self.slot, enabled) {
                self.detail = format!("Rumble unavailable: {e}");
            }
            if output_needs_emit(self.last_raw, raw, self.sent, corrected, now - self.sent_at) {
                match pad.update(&corrected) {
                    Ok(()) => {
                        self.sent = Some(corrected);
                        self.sent_at = now;
                    }
                    Err(e) => self.lost_output(e),
                }
            }
        }
        self.last_raw = Some(raw);
        if now >= self.next_battery {
            self.battery = xinput::battery(self.slot);
            self.next_battery = now + Duration::from_secs(30);
        }
        if now >= self.next_publish || changed || reply.is_some() {
            let mut s = self
                .pipe
                .status(&format!("XInput controller · Slot {}", self.slot + 1), 0);
            s.output = if let Some(p) = &self.pad {
                if let Some(slot) = p.user_index() {
                    s.virtual_node = format!("ViGEm Xbox 360 · Slot {}", slot + 1);
                    // Visibility to this process is a risk signal. A game's
                    // own device preferences or HidHide rules may differ.
                    s.double_input = xinput::poll_slot(slot).is_some();
                }
                s.rumble_supported = self.motors && p.rumble_supported();
                Output::Active
            } else if self.monitor {
                Output::Monitor
            } else {
                Output::Unavailable
            };
            s.detail = self.detail.clone();
            s.battery = self.battery.clone();
            shared.publish(s);
            self.next_publish = now + Duration::from_millis(16);
        }
        if let Some((ticket, result)) = reply {
            ticket.finish(result);
        }
    }

    fn detach(mut self, shared: &Shared) {
        self.pad = None;
        shared.remove(self.pipe.slot_key());
        if let Err(e) = self.pipe.save() {
            eprintln!("RestZero: save failed for slot {}: {e}", self.slot);
        }
    }
}

/// Only the first driver connection may offer installation. Later recovery
/// happens independently of input polling, without another UAC prompt.
pub fn run_embedded(
    shutdown: Arc<AtomicBool>,
    monitor: bool,
    shared: Arc<Shared>,
) -> Result<(), String> {
    let start = Instant::now();
    shared.publish(Status {
        console: Some(console::is_visible()),
        output: Output::Starting,
        ..Default::default()
    });
    // Wait for physical input and a spare slot before creating the first
    // target. Keep polling the real pads during the one possible UAC prompt.
    let mut first = true;
    let mut devices: Vec<Device> = Vec::new();
    let mut setup: Option<JoinHandle<Result<vigem_client::Client, String>>> = None;
    let mut attach: Option<(u32, Attachment<VirtualPad>)> = None;
    let mut resume_at = start;
    let mut scan_at = start;
    let mut detail = String::new();
    while !shutdown.load(Ordering::Acquire) {
        let now = Instant::now();
        let toggle = shared.take("").map(|t| {
            let before = console::is_visible();
            let ok = before != console::toggle();
            (t, ok)
        });
        let physical: Vec<_> = devices.iter().map(|d| d.slot).collect();
        let mut outputs = Vec::new();
        let rescan = now >= scan_at && attach.is_none();
        for d in &mut devices {
            if let Some(p) = &mut d.pad {
                // With no motor events the last LED can outlive the XInput
                // slot. Verify it before each scan and on any slot change.
                let previous = p.user_index();
                let visible =
                    |i| (!rescan && previous == Some(i)) || xinput::poll_slot(i).is_some();
                let reason = match p.refresh_index() {
                    Ok(slot) if reserve_output(slot, &physical, &mut outputs, visible) => continue,
                    Ok(_) => "Lost the virtual controller's XInput slot.".into(),
                    Err(e) => e,
                };
                d.lost_output(reason);
                scan_at = Instant::now() + UNPLUG_GRACE;
            }
        }
        if let Some((slot, pending)) = attach.take() {
            match pending.advance(now, |pad| {
                Ok(pad
                    .refresh_index()?
                    .is_some_and(|i| xinput::poll_slot(i).is_some()))
            }) {
                ControlFlow::Continue(next) => attach = Some((slot, next)),
                ControlFlow::Break(result) => {
                    // advance() just confirmed the new slot with XInput.
                    let valid = result.as_ref().is_ok_and(|pad| {
                        reserve_output(pad.user_index(), &physical, &mut outputs, |_| true)
                    });
                    if let Some(d) = devices.iter_mut().find(|d| d.slot == slot) {
                        d.attach(result, valid);
                    }
                    scan_at = Instant::now() + UNPLUG_GRACE;
                    if !valid {
                        // An unidentified target may still be leaving XInput.
                        resume_at = scan_at;
                    }
                }
            }
        }
        // Only plugging a target can introduce a new virtual XInput slot.
        // Keep discovering physical controllers while setup awaits permission.
        if now >= scan_at && attach.is_none() {
            let present = xinput::connected_slots(&outputs);
            detail.clear();
            for &slot in &present {
                if devices.iter().any(|d| d.slot == slot) {
                    continue;
                }
                match Device::new(slot, monitor) {
                    Ok(d) => devices.push(d),
                    Err(e) => detail = e,
                }
            }
            if !monitor {
                let mut prepared = None;
                if let Some(job) = setup.take_if(|job| job.is_finished()) {
                    match job
                        .join()
                        .unwrap_or_else(|_| Err("Driver setup stopped.".into()))
                    {
                        Ok(client) => prepared = Some(client),
                        Err(reason) => {
                            for d in devices.iter_mut().filter(|d| d.pad.is_none()) {
                                d.lost_output(reason.clone());
                            }
                        }
                    }
                }
                // Device and slot availability may have changed during UAC.
                // Bind only after a fresh scan, never to a pre-prompt slot.
                if let Some(d) = devices.iter_mut().find(|d| {
                    setup.is_none()
                        && d.pad.is_none()
                        && present.contains(&d.slot)
                        && now >= d.retry_at
                }) {
                    if can_attach(monitor, present.len(), outputs.len()) {
                        let shutdown = shutdown.clone();
                        if let Some(client) = prepared {
                            let slot = d.slot;
                            for device in &mut devices {
                                device.pause_output();
                            }
                            let job = thread::spawn(move || VirtualPad::connect(client, &shutdown));
                            attach = Some((slot, Attachment::Plugging(job)));
                        } else {
                            let allow_install = std::mem::take(&mut first);
                            setup = Some(thread::spawn(move || {
                                connect_or_install(allow_install, &shutdown)
                            }));
                        }
                    } else {
                        d.lost_output(
                            "No free XInput slot. Disconnect an unused controller.".into(),
                        );
                    }
                }
            }
            scan_at = now + Duration::from_millis(500);
        }
        let ms = start.elapsed().as_millis() as u64;
        let mut i = 0;
        while i < devices.len() {
            let slot = devices[i].slot;
            let raw = match input_route(slot, &outputs, attach.is_some() || now < resume_at) {
                InputRoute::Wait => {
                    i += 1;
                    continue;
                }
                InputRoute::Detach => None,
                InputRoute::Poll => xinput::poll_slot(slot),
            };
            if let Some(raw) = raw {
                let had_output = devices[i].pad.is_some();
                devices[i].poll(&shared, raw, ms);
                if had_output && devices[i].pad.is_none() {
                    // An update failure also unplugs the target. Let XInput
                    // remove it before discovering new physical controllers.
                    scan_at = Instant::now() + UNPLUG_GRACE;
                }
                i += 1;
            } else {
                devices.swap_remove(i).detach(&shared);
                scan_at = Instant::now() + UNPLUG_GRACE;
            }
        }
        shared.publish(Status {
            output: Output::Waiting,
            console: Some(console::is_visible()),
            detail: detail.clone(),
            ..Default::default()
        });
        if let Some((ticket, ok)) = toggle {
            ticket.finish(if ok {
                Ok(())
            } else {
                Err("This console is shared with another process.".into())
            });
        }
        thread::sleep(Duration::from_millis(if devices.is_empty() {
            80
        } else {
            5
        }));
    }
    for d in devices {
        d.detach(&shared);
    }
    // A completed but unclaimed target must also be neutralized and unplugged.
    if attach.is_some() || setup.is_some() {
        crate::finish_attachment(
            move || {
                if let Some((_, pending)) = attach {
                    match pending {
                        Attachment::Plugging(job) => drop(job.join()),
                        Attachment::Identifying(pad, _) => drop(pad),
                    }
                }
                if let Some(job) = setup {
                    drop(job.join());
                }
            },
            Duration::from_secs(3),
        );
    }
    shared.stop("Engine stopped");
    Ok(())
}
