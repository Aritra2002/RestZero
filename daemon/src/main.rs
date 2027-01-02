// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-22e60423de1954ba

//! Standalone developer entry point for the Linux engine.

use restzero_core::provenance;
use restzerod::Args;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn main() -> Result<(), String> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    while let Some(option) = it.next() {
        match option.as_str() {
            "-h" | "--help" => {
                println!("RestZero daemon — system-wide controller correction\n\
                    Usage: restzerod [OPTIONS]\n\
                    --list                 list input devices and exit\n\
                    --dry-run              print corrected values without grabbing input or creating a pad\n\
                    --name SUBSTR          filter compatible gamepads by name\n\
                    --vid-pid VVVV:PPPP    match by vendor:product instead of name\n\
                    --device PATH          use one /dev/input/eventN\n\
                    --deadzone R           override radius (0 = use profile)\n\
                    -V, --version          show version, author, license and build ID\n\
                    -h, --help             show this help\n\n{}",provenance::version(provenance::APP_NAME));
                return Ok(());
            }
            "--list" => {
                for (path, name, vid, pid) in restzerod::device::list() {
                    println!("{}  {name}  ({vid:04x}:{pid:04x})", path.display());
                }
                return Ok(());
            }
            "-V" | "--version" => {
                println!("{}", provenance::version(provenance::APP_NAME));
                return Ok(());
            }
            "--dry-run" => args.dry_run = true,
            "--name" => args.name = it.next().ok_or("--name needs a value")?,
            "--device" => args.device = Some(it.next().ok_or("--device needs a path")?.into()),
            "--vid-pid" => {
                let vp = it.next().ok_or("--vid-pid needs a value")?;
                let (v, p) = vp.split_once(':').ok_or("--vid-pid format: VVVV:PPPP")?;
                let parse = |s| u16::from_str_radix(s, 16).map_err(|e| e.to_string());
                args.vidpid = Some((parse(v)?, parse(p)?));
            }
            "--deadzone" => {
                args.deadzone = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|d| (0.0..=0.9).contains(d))
                    .ok_or("--deadzone expects 0 to 0.9")?
            }
            _ => return Err(format!("Unknown option {option}. See --help.")),
        }
    }
    let shutdown = Arc::new(AtomicBool::new(false));
    let close = shutdown.clone();
    ctrlc::set_handler(move || close.store(true, Ordering::Release)).map_err(|e| e.to_string())?;
    restzerod::run_engine(args, shutdown)
}
