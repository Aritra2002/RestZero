// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-66514dada4e37b70

//! RestZero UI — native egui viewer for the RestZero daemon.
//!
//! On Linux this binary auto-starts the fix engine in a background thread
//! before opening the dashboard — double-click and go, no separate engine
//! binary needed. On Windows, `restzero.exe` (built from `restzerod-win`)
//! already embeds the engine in-process.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Spawn the fix engine in a background thread so the dashboard has the
/// status API to connect to. Returns the shutdown flag and the engine
/// thread handle.
///
/// On Windows this is a no-op — `restzero.exe` starts the engine in-process
/// via `restzerod-win`.
#[cfg(not(windows))]
fn start_engine() -> (Arc<AtomicBool>, Option<std::thread::JoinHandle<Result<(), String>>>) {
    let shutdown = Arc::new(AtomicBool::new(false));
    let engine_shutdown = shutdown.clone();
    let engine = std::thread::spawn(move || -> Result<(), String> {
        restzerod::run_engine(restzerod::Args::default(), engine_shutdown)
    });
    (shutdown, Some(engine))
}

#[cfg(windows)]
fn start_engine() -> (Arc<AtomicBool>, Option<std::thread::JoinHandle<Result<(), String>>>) {
    (Arc::new(AtomicBool::new(false)), None)
}

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("{}", restzero_core::provenance::version(restzero_core::provenance::APP_NAME));
        return Ok(());
    }

    let (shutdown, engine) = start_engine();

    let result = restzero_ui::run_dashboard();

    // Window closed → ask the engine to save the profile and stop.
    shutdown.store(true, Ordering::SeqCst);
    // Watchdog: if the engine is stuck, don't hang.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::process::exit(0);
    });
    if let Some(engine) = engine {
        if let Ok(Err(e)) = engine.join() {
            eprintln!("RestZero: engine exited: {e}");
        }
    }

    result
}
