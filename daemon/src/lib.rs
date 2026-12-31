// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-7280013879ab6482

//! RestZero daemon library: exposes [`run_engine`] so the UI can embed the
//! fix engine in-process (single double-clickable binary on Linux).
//!
//! The engine loop is identical to the standalone `restzerod` binary; only
//! the entry point differs.

pub mod device;
pub mod pump;
mod virtual_pad;

pub use restzero_core::status;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use restzero_core::profile as profile_store;

use pump::Pump;
use virtual_pad::VirtualPad;

const SCAN_INTERVAL: Duration = Duration::from_millis(750);

pub struct Args {
    pub name: String,
    pub vidpid: Option<(u16, u16)>,
    pub device: Option<PathBuf>,
    pub deadzone: f64,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            name: "Xbox Wireless Controller".into(),
            vidpid: None,
            device: None,
            deadzone: 0.0,
        }
    }
}

/// Run the fix engine until `shutdown` is set. Owns the status API server
/// (`127.0.0.1:8477`) — the dashboard, in-process or separate, connects to it.
///
/// Intended for in-process embedding by the UI binary; pass [`Args::default`]
/// for a double-click-and-go experience.
pub fn run_engine(args: Args, shutdown: Arc<AtomicBool>) -> Result<(), String> {

    // Status API for the UI — independent of the fix: if this fails, the
    // daemon still runs.
    let shared = status::Shared::new();
    status::spawn(shared.clone());

    // Bridge ctrlc into the shutdown flag.
    {
        let shutdown = shutdown.clone();
        std::thread::spawn(move || loop {
            if shutdown.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        });
    }

    let config_dir = profile_store::default_dir();
    let mut exclude: Vec<PathBuf> = Vec::new();

    'outer: while !shutdown.load(Ordering::SeqCst) {
        // --- discovery -------------------------------------------------
        let found = if let Some(path) = &args.device {
            match evdev::Device::open(path) {
                Ok(dev) => {
                    let id = dev.input_id();
                    let ctl = device::Controller {
                        path: path.clone(),
                        name: dev.name().unwrap_or("?").to_string(),
                        vid: id.vendor(),
                        pid: id.product(),
                        uniq: dev.unique_name().unwrap_or("").to_string(),
                    };
                    Some((ctl, dev))
                }
                Err(e) => {
                    eprintln!("RestZero: open {}: {e}", path.display());
                    None
                }
            }
        } else {
            match device::find(&args.name, args.vidpid, &exclude) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("RestZero: scan error: {e}");
                    None
                }
            }
        };

        let Some((ctl, mut dev)) = found else {
            std::thread::sleep(SCAN_INTERVAL);
            continue;
        };

        // --- pump state first (its corrected values seed the pad) -------
        let mut p = match Pump::new(
            &dev,
            &ctl.name,
            ctl.vid,
            ctl.pid,
            &ctl.uniq,
            config_dir.clone(),
            args.deadzone,
        ) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("RestZero: pump init failed: {e}");
                let _ = dev.ungrab();
                std::thread::sleep(SCAN_INTERVAL);
                continue;
            }
        };
        p.attach_shared(shared.clone());

        // --- grab + virtual pad ---------------------------------------
        if let Err(e) = dev.grab() {
            eprintln!("RestZero: grab {}: {e} (already grabbed?)", ctl.path.display());
            std::thread::sleep(SCAN_INTERVAL);
            continue;
        }

        let mut pad = match VirtualPad::clone_from(&dev, &p.seed_values()) {
            Ok(p) => {
                if let Some(node) = &p.node {
                    exclude.push(node.clone());
                    eprintln!("RestZero: virtual pad at {}", node.display());
                }
                Some(p)
            }
            Err(e) => {
                eprintln!("RestZero: uinput clone failed: {e}");
                let _ = dev.ungrab();
                std::thread::sleep(SCAN_INTERVAL);
                continue;
            }
        };
        if let Some(node) = pad.as_ref().and_then(|p| p.node.as_ref()) {
            p.stats.virtual_node = node.display().to_string();
        }

        eprintln!(
            "RestZero: attached to '{}' ({:04x}:{:04x} uniq={}) key={}",
            ctl.name,
            ctl.vid,
            ctl.pid,
            ctl.uniq,
            ctl.device_key()
        );
        if let Err(e) = p.emit_initial(&mut pad) {
            eprintln!("RestZero: initial emit failed: {e}");
        }

        // --- pump ------------------------------------------------------
        let res = p.run(&mut dev, &mut pad, &shutdown);

        // --- teardown / reconnect -------------------------------------
        let _ = dev.ungrab();
        p.save_now();
        match res {
            Ok(()) => break 'outer,
            Err(e) => {
                eprintln!("RestZero: device lost ({e}); rescanning…");
                shared.publish(status::Status {
                    device: ctl.name.clone(),
                    ..Default::default()
                });
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    shared.publish(status::Status::default());
    eprintln!("RestZero: exited");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_args_have_expected_name() {
        let args = Args::default();
        assert_eq!(args.name, "Xbox Wireless Controller");
        assert!(args.device.is_none());
        assert_eq!(args.deadzone, 0.0);
    }
}
