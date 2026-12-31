// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-22e60423de1954ba

//! RestZero daemon (`restzerod`) — evdev grab → calibrate → uinput virtual pad.
//!
//! Standalone headless engine. The one-file app with the dashboard embeds
//! the same engine via [`restzerod::run_engine`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use evdev::InputEvent;
use restzero_core::profile as profile_store;

use restzerod::run_engine;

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
        for (path, name, vid, pid) in restzerod::device::list() {
            println!("{}  {name}  ({vid:04x}:{pid:04x})", path.display());
        }
        return;
    }

    if args.dry_run {
        // Dry-run path: no virtual pad, just watch and print corrected values.
        let config_dir = profile_store::default_dir();
        if let Some((ctl, mut dev)) = restzerod::device::find(&args.name, args.vidpid, &Vec::new())
            .map_err(|e| eprintln!("RestZero: scan error: {e}"))
            .ok()
            .flatten()
        {
            let mut p = match restzerod::pump::Pump::new(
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
                    std::process::exit(1);
                }
            };
            p.attach_shared(restzerod::status::Shared::new());
            let mut status_every = std::time::Instant::now();
            loop {
                if SHUTDOWN.load(Ordering::SeqCst) {
                    return;
                }
                if restzerod::pump::poll_readable(&mut dev, 100).unwrap_or(false) {
                    if let Ok(events_iter) = dev.fetch_events() {
                        let events: Vec<InputEvent> = events_iter.collect();
                        p.ingest_only(events);
                    }
                }
                p.feed_public();
                if status_every.elapsed() >= Duration::from_secs(1) {
                    println!("{}", p.status_line());
                    status_every = std::time::Instant::now();
                }
            }
        }
        return;
    }

    ctrlc::set_handler(|| SHUTDOWN.store(true, Ordering::SeqCst))
        .expect("install Ctrl-C handler");

    let shutdown = Arc::new(AtomicBool::new(false));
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

    if let Err(e) = run_engine(
        restzerod::Args {
            name: args.name,
            vidpid: args.vidpid,
            device: args.device,
            deadzone: args.deadzone,
        },
        shutdown,
    ) {
        eprintln!("RestZero: {e}");
        std::process::exit(1);
    }
}
