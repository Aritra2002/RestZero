// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-3c9e938b3f3a1c1f

//! RestZero Windows backend: XInput → calibration core → ViGEmBus virtual pad.
//!
//! The correction pipeline ([`pipeline`]) is platform-neutral so it compiles
//! and its tests run on any OS; the XInput / ViGEm / driver-install glue is
//! `#[cfg(windows)]`-gated. Two binaries share this library:
//!
//! - `restzerod-win.exe` — headless engine (console, log output)
//! - `restzero.exe` — the one-file app: engine + embedded driver installer
//!   + in-process dashboard

#[cfg(windows)]
pub mod console;
#[cfg(windows)]
pub mod driver;
#[cfg(windows)]
pub mod pad;
#[cfg(windows)]
pub mod xinput;

// Platform-neutral correction pipeline: the Windows build runs it for real;
// any OS compiles it so `cargo test` exercises its unit tests here.
pub mod pipeline;

/// True when a poll must be pushed to the virtual pad: either the physical
/// input changed or the corrector produced a new output (e.g. auto-calibration
/// committed while the raw stick/trigger stayed still).
#[cfg(any(windows, test))]
fn output_needs_emit(
    last_raw: Option<pipeline::RawPad>,
    raw: pipeline::RawPad,
    last_corrected: Option<pipeline::CorrectedPad>,
    corrected: pipeline::CorrectedPad,
) -> bool {
    last_raw != Some(raw) || last_corrected != Some(corrected)
}

/// Run the fix engine until `shutdown` is set. Owns the status API server
/// (`127.0.0.1:8477`) — the dashboard, in-process or separate, connects to it.
///
/// `monitor = true` runs without ViGEmBus: no driver install, no virtual
/// pad. Dashboard, calibration and profiles all work; games keep seeing
/// the raw controller. If the driver is missing/declined and
/// `monitor = false`, the engine also falls back to monitor mode instead
/// of exiting — the app stays usable entirely driver-free.
#[cfg(windows)]
pub fn run_engine(
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    monitor: bool,
) -> Result<(), String> {
    // Status API for the dashboard — same contract as the Linux daemon.
    let shared = restzero_core::status::Shared::new();
    restzero_core::status::spawn(shared.clone());

    let result = engine_loop(&shared, shutdown, monitor);
    if let Err(e) = &result {
        // The status server thread outlives this function — reveal the
        // console (it starts hidden) and publish the reason so the
        // dashboard shows "engine stopped" instead of implying it is
        // still running.
        crate::console::show();
        shared.publish(restzero_core::status::Status {
            device: "engine stopped — see console".into(),
            console: Some(crate::console::is_visible()),
            ..Default::default()
        });
        eprintln!("RestZero: {e}");
    }
    result
}

#[cfg(windows)]
struct Device {
    slot: u32,
    pipe: pipeline::Pipeline,
    pad: Option<pad::VirtualPad>,
    last_sent: Option<pipeline::RawPad>,
    /// Last corrected frame actually pushed to the virtual pad — also
    /// changes after auto-calibration commits with unchanged raw input, so
    /// games see the newly corrected state rather than a stale frame.
    last_corrected: Option<pipeline::CorrectedPad>,
    /// Dashboard tap-latch: presses linger ~250 ms so a quick click is
    /// never invisible at any poll rate.
    latched: u16,
    last_change: std::time::Instant,
    /// When this controller last produced input — the dashboard shows the
    /// one that was touched most recently.
    last_active: std::time::Instant,
}

#[cfg(windows)]
fn engine_loop(
    shared: &std::sync::Arc<restzero_core::status::Shared>,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    monitor: bool,
) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};

    let mut monitor = monitor;
    if monitor {
        eprintln!("RestZero: MONITOR MODE — no virtual pad; games keep the raw input.");
    }
    // One spare pad is created up front — this is where the first-run
    // driver install (the single UAC prompt) happens, and it is handed
    // to the first physical controller that appears.
    let mut spare: Option<pad::VirtualPad> = None;
    if !monitor {
        match pad::VirtualPad::new() {
            Ok(p) if p.user_index().is_some() => spare = Some(p),
            Ok(p) => {
                eprintln!("RestZero: the virtual pad got no XInput slot — monitor mode.");
                drop(p);
                monitor = true;
            }
            Err(e) => {
                eprintln!("RestZero: {e}");
                eprintln!(
                    "RestZero: continuing in MONITOR MODE — dashboard and calibration work,"
                );
                eprintln!("RestZero: but games still see the raw pad. Run again and");
                eprintln!("RestZero: approve the Windows prompt to enable the fix.");
                monitor = true;
            }
        }
    }

    let config_dir = restzero_core::profile::default_dir();
    let mut devices: Vec<Device> = Vec::new();
    let start = Instant::now();
    let mut last_publish = Instant::now();
    let mut last_pub_buttons: Option<u16> = None;
    let mut wait_log = Instant::now();
    let mut last_hb = Instant::now();
    eprintln!("RestZero: watching for physical XInput controllers…");

    while !shutdown.load(Ordering::SeqCst) {
        // --- discover / attach / detach ------------------------------
        if let Some(p) = spare.as_mut() {
            p.refresh_index();
        }
        for d in &mut devices {
            if let Some(p) = d.pad.as_mut() {
                p.refresh_index();
            }
        }
        let virt: Vec<u32> = devices
            .iter()
            .filter_map(|d| d.pad.as_ref().and_then(|p| p.user_index()))
            .chain(spare.as_ref().and_then(|p| p.user_index()))
            .collect();
        let present = xinput::connected_slots(&virt);

        // Detach controllers that went away: save the profile, keep the
        // virtual pad as the spare for an instant reconnect (dropped —
        // i.e. unplugged — if the spare slot is already taken).
        let mut i = 0;
        while i < devices.len() {
            if !present.contains(&devices[i].slot) {
                let mut d = devices.swap_remove(i);
                let _ = d.pipe.save();
                if spare.is_none() {
                    spare = d.pad.take();
                }
                eprintln!(
                    "RestZero: controller on XInput slot {} disconnected; waiting…",
                    d.slot
                );
            } else {
                i += 1;
            }
        }

        // Attach newly connected controllers. Every controller gets its
        // own profile AND its own virtual pad — each one is checked and
        // auto-calibrated for drift independently.
        for &slot in &present {
            if devices.iter().any(|d| d.slot == slot) {
                continue;
            }
            let key = format!("xinput:slot{slot}");
            let pipe = pipeline::Pipeline::new(config_dir.clone(), key)
                .map_err(|e| format!("profile load: {e}"))?;
            let mut new_pad: Option<pad::VirtualPad> = None;
            if !monitor {
                // XInput has 4 slots total — physical + virtual must fit.
                let need_new = spare.is_none();
                let fits = virt.len() + present.len() + usize::from(need_new)
                    <= xinput::XUSER_MAX_COUNT as usize;
                if fits {
                    let cand = match spare.take() {
                        Some(p) => Some(p),
                        None => match pad::VirtualPad::new() {
                            Ok(p) => Some(p),
                            Err(e) => {
                                eprintln!("RestZero: {e}");
                                eprintln!(
                                    "RestZero: continuing in MONITOR MODE — dashboard and"
                                );
                                eprintln!(
                                    "RestZero: calibration work, but games see the raw pad."
                                );
                                monitor = true;
                                None
                            }
                        },
                    };
                    match cand {
                        Some(p) if p.user_index().is_some() => new_pad = Some(p),
                        Some(p) => {
                            eprintln!(
                                "RestZero: virtual pad got no XInput slot — monitor mode for slot {slot}."
                            );
                            drop(p);
                        }
                        None => {}
                    }
                } else {
                    eprintln!(
                        "RestZero: no free XInput slot for a virtual pad — slot {slot} runs in monitor mode."
                    );
                }
            }
            eprintln!(
                "RestZero: tracking XInput slot {slot} (key xinput:slot{slot}){}",
                if new_pad.is_some() { "" } else { " [monitor]" }
            );
            devices.push(Device {
                slot,
                pipe,
                pad: new_pad,
                last_sent: None,
                last_corrected: None,
                latched: 0,
                last_change: Instant::now(),
                last_active: Instant::now(),
            });
        }

        // --- drive every controller ----------------------------------
        let cmd = shared.take_commands();
        let now = Instant::now();
        let now_ms = start.elapsed().as_millis() as u64;
        let mut console_changed = false;
        if cmd.console_toggle {
            crate::console::toggle();
            console_changed = true;
        }
        let mut best: Option<(usize, Instant)> = None;
        for (idx, d) in devices.iter_mut().enumerate() {
            let Some(raw) = xinput::poll_slot(d.slot) else {
                continue; // vanished mid-tick; detached on the next tick
            };
            // Dashboard commands apply to every connected controller.
            if cmd.recalibrate {
                d.pipe.force_recenter();
            }
            if cmd.reset {
                d.pipe.reset_profile();
            }
            if cmd.rescue_lx_toggle {
                let on = !d.pipe.rescue_lx();
                d.pipe.set_rescue_lx(on);
            }
            if cmd.rescue_ly_toggle {
                let on = !d.pipe.rescue_ly();
                d.pipe.set_rescue_ly(on);
            }
            if cmd.rescue_rx_toggle {
                let on = !d.pipe.rescue_rx();
                d.pipe.set_rescue_rx(on);
            }
            if cmd.rescue_ry_toggle {
                let on = !d.pipe.rescue_ry();
                d.pipe.set_rescue_ry(on);
            }

            // Tap latch: a press keeps glowing ~250 ms after release so
            // the dashboard shows every click, however quick.
            let prev_buttons = d.last_sent.map(|s| s.buttons);
            if prev_buttons != Some(raw.buttons) {
                if raw.buttons != 0 {
                    d.latched |= raw.buttons;
                }
                d.last_change = now;
            }
            if d.last_change.elapsed() >= Duration::from_millis(250) {
                d.latched = 0;
            }

            if d.last_sent != Some(raw) {
                d.last_active = now;
            }
            let corrected = d.pipe.push(raw, now_ms);
            if output_needs_emit(d.last_sent, raw, d.last_corrected, corrected) {
                let mut pad_err = None;
                if let Some(v) = d.pad.as_mut() {
                    if let Err(e) = v.update(&corrected) {
                        pad_err = Some(e);
                    }
                }
                if let Some(e) = pad_err {
                    eprintln!("RestZero: virtual pad error ({e}); dropping it (slot {})", d.slot);
                    d.pad = None;
                }
                d.last_sent = Some(raw);
                d.last_corrected = Some(corrected);
            }

            if best.map_or(true, |(_, t)| d.last_active > t) {
                best = Some((idx, d.last_active));
            }
        }

        // --- publish the dashboard snapshot --------------------------
        let sel = best.map(|(i, _)| i);
        let display = sel.map(|i| {
            let d = &devices[i];
            d.last_sent.map(|s| s.buttons).unwrap_or(0) | d.latched
        });
        if devices.is_empty() {
            // Heartbeat: proves the engine is alive even with no controller
            // attached (the footer uptime keeps ticking; if it freezes,
            // the engine is gone).
            last_pub_buttons = None;
            if console_changed || last_hb.elapsed() >= Duration::from_millis(500) {
                shared.publish(restzero_core::status::Status {
                    device: "engine running — waiting for controller".into(),
                    console: Some(crate::console::is_visible()),
                    uptime_sec: start.elapsed().as_secs(),
                    ..Default::default()
                });
                last_hb = now;
            }
            // The console would otherwise sit silent forever — nag with
            // actionable pairing advice every 10 s.
            if wait_log.elapsed() >= Duration::from_secs(10) {
                eprintln!(
                    "RestZero: still waiting for a controller — turn it on (pair it in \
                     Windows Bluetooth settings first; it can't stay connected to your \
                     phone at the same time) or plug it in via USB."
                );
                wait_log = now;
            }
            std::thread::sleep(Duration::from_millis(100));
        } else {
            // Immediate publish when the displayed buttons change (a tap
            // must show up instantly), otherwise at 30 Hz.
            if display != last_pub_buttons
                || console_changed
                || last_publish.elapsed() >= Duration::from_millis(33)
            {
                if let Some(i) = sel {
                    let d = &devices[i];
                    let name = if devices.len() > 1 {
                        format!("{} controllers — showing slot {}", devices.len(), d.slot)
                    } else {
                        format!("Xbox controller (XInput slot {})", d.slot)
                    };
                    let mut st = d.pipe.status(&name, start.elapsed().as_secs());
                    st.buttons = display.map(|b| b as u32);
                    st.console = Some(crate::console::is_visible());
                    if d.pad.is_none() {
                        // Monitor mode: say it where the dashboard shows it.
                        st.virtual_node =
                            "monitor mode — no virtual pad; games see raw input".into();
                    }
                    shared.publish(st);
                }
                last_publish = now;
                last_pub_buttons = display;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // --- shutdown ----------------------------------------------------
    for d in &mut devices {
        let _ = d.pipe.save();
    }
    devices.clear(); // pads unplug via Drop
    drop(spare);
    shared.publish(restzero_core::status::Status::default());
    eprintln!("RestZero: exited");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipeline::{CorrectedPad, RawPad};

    #[test]
    fn emits_when_either_raw_or_corrected_state_changes() {
        let raw = RawPad {
            thumb_lx: 100,
            ..Default::default()
        };
        let corrected = CorrectedPad {
            thumb_lx: 100,
            ..Default::default()
        };
        // First frame always emits.
        assert!(output_needs_emit(None, raw, None, corrected));
        // Same raw AND same corrected output: no redundant pad write.
        assert!(!output_needs_emit(
            Some(raw),
            raw,
            Some(corrected),
            corrected
        ));
        // Raw unchanged, but auto-calibration changed the corrected state:
        // the new output must reach the pad instead of staying stale.
        let recentered = CorrectedPad {
            thumb_lx: 0,
            ..Default::default()
        };
        assert!(output_needs_emit(
            Some(raw),
            raw,
            Some(corrected),
            recentered
        ));
        // Raw changed (even if the corrected result happens to match old).
        let raw2 = RawPad {
            thumb_lx: 200,
            ..Default::default()
        };
        assert!(output_needs_emit(
            Some(raw),
            raw2,
            Some(corrected),
            corrected
        ));
    }
}
