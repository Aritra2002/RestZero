// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-22e60423de1954ba

//! RestZero daemon (`restzerod`) — evdev grab → calibrate → uinput virtual pad.
//!
//! Loop: find physical controller → grab it → build a uinput clone →
//! pump corrected events → on disconnect, ungrab and rescan.

mod device;
mod pump;
// Status API lives in core so both daemons (Linux/Windows) serve it.
pub use restzero_core::status;
mod virtual_pad;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use restzero_core::profile as profile_store;

use pump::Pump;
use virtual_pad::VirtualPad;

const SCAN_INTERVAL: Duration = Duration::from_millis(750);

struct Args {
    list: bool,
    dry_run: bool,
    version: bool,
    name: String,
    vidpid: Option<(u16, u16)>,
    device: Option<PathBuf>,
    deadzone: f64,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args {
        list: false,
        dry_run: false,
        version: false,
        name: "Xbox Wireless Controller".into(),
        vidpid: None,
        device: None,
        deadzone: 0.0,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--list" => a.list = true,
            "--dry-run" => a.dry_run = true,
            "-V" | "--version" => a.version = true,
            "--name" => {
                a.name = it.next().ok_or("--name needs a value")?;
            }
            "--vid-pid" => {
                let v = it.next().ok_or("--vid-pid needs VVVV:PPPP")?;
                let (x, y) = v.split_once(':').ok_or("--vid-pid format VVVV:PPPP")?;
                let vid = u16::from_str_radix(x, 16).map_err(|e| e.to_string())?;
                let pid = u16::from_str_radix(y, 16).map_err(|e| e.to_string())?;
                a.vidpid = Some((vid, pid));
            }
            "--device" => {
                a.device = Some(PathBuf::from(it.next().ok_or("--device needs a path")?));
            }
            "--deadzone" => {
                let d = it.next().ok_or("--deadzone needs a value")?;
                a.deadzone = d.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?;
            }
            "-h" | "--help" => {
                return Err(usage());
            }
            other => return Err(format!("unknown argument: {other}\n{}", usage())),
        }
    }
    Ok(a)
}

fn usage() -> String {
    format!(
        "RestZero daemon — system-wide stick-drift fix\n\
         \n\
         Usage: restzerod [OPTIONS]\n\
         \x20 --list             list input devices and exit\n\
         \x20 --dry-run          don't grab/create pad; print corrected values\n\
         \x20 --name SUBSTR      device name filter (default: 'Xbox Wireless Controller')\n\
         \x20 --vid-pid VVVV:PPPP match by vendor:product instead of name\n\
         \x20 --device PATH      use a specific /dev/input/eventN\n\
         \x20 --deadzone R       override deadzone radius (0 = use profile)\n\
         \x20 -V, --version      print version, author, license and build ID\n\
         \x20 -h, --help         show this help\n\
         \n\
         {}",
        restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
    )
}

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(if msg.starts_with("RestZero daemon") { 0 } else { 2 });
        }
    };

    if args.version {
        println!("{}", restzero_core::provenance::version(restzero_core::provenance::APP_NAME));
        return;
    }

    if args.list {
        for (path, name, vid, pid) in device::list() {
            println!(
                "{}  {name}  ({vid:04x}:{pid:04x})",
                path.display()
            );
        }
        return;
    }

    ctrlc::set_handler(|| SHUTDOWN.store(true, Ordering::SeqCst))
        .expect("install Ctrl-C handler");

    let config_dir = profile_store::default_dir();
    let shutdown = Arc::new(AtomicBool::new(false));
    // Bridge ctrlc's static flag into the Arc the pump watches.
    {
        let shutdown = shutdown.clone();
        std::thread::spawn(move || loop {
            if SHUTDOWN.load(Ordering::SeqCst) {
                shutdown.store(true, Ordering::SeqCst);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        });
    }

    let mut exclude: Vec<PathBuf> = Vec::new();
    let mut status_every = std::time::Instant::now();

    // Status API for the UI — independent of the fix: if this fails, the
    // daemon still runs (spawn logs and returns on bind errors).
    let shared = status::Shared::new();
    status::spawn(shared.clone());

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
                if !args.dry_run {
                    let _ = dev.ungrab();
                }
                std::thread::sleep(SCAN_INTERVAL);
                continue;
            }
        };
        p.attach_shared(shared.clone());

        // --- grab + virtual pad ---------------------------------------
        if !args.dry_run {
            if let Err(e) = dev.grab() {
                eprintln!("RestZero: grab {}: {e} (already grabbed?)", ctl.path.display());
                std::thread::sleep(SCAN_INTERVAL);
                continue;
            }
        }

        let mut pad = if args.dry_run {
            None
        } else {
            match VirtualPad::clone_from(&dev, &p.seed_values()) {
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
        let res = if args.dry_run {
            dry_run_loop(&mut p, &mut dev, &shutdown, &mut status_every)
        } else {
            p.run(&mut dev, &mut pad, &shutdown)
        };

        // --- teardown / reconnect -------------------------------------
        if !args.dry_run {
            let _ = dev.ungrab();
        }
        p.save_now();
        match res {
            Ok(()) => break 'outer, // clean shutdown
            Err(e) => {
                eprintln!("RestZero: device lost ({e}); rescanning…");
                // Flip the UI to its disconnected state right away.
                shared.publish(status::Status {
                    device: ctl.name.clone(),
                    ..Default::default()
                });
                // Give BT a moment to re-enumerate before scanning again.
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }

    shared.publish(status::Status::default());
    eprintln!("RestZero: exited");
}

/// Dry-run: no grab, no uinput — just watch and print corrected values.
fn dry_run_loop(
    p: &mut Pump,
    dev: &mut evdev::Device,
    shutdown: &Arc<AtomicBool>,
    status_every: &mut std::time::Instant,
) -> std::io::Result<()> {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            return Ok(());
        }
        if pump::poll_readable(dev, 100)? {
            let events: Vec<evdev::InputEvent> = dev.fetch_events()?.collect();
            p.ingest_only(events);
        }
        p.feed_public();
        if status_every.elapsed() >= Duration::from_secs(1) {
            println!("{}", p.status_line());
            *status_every = std::time::Instant::now();
        }
    }
}
