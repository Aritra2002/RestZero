// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2bf63d1eedb35021

//! RestZero — the one-file app: embedded ViGEmBus installer + fix engine +
//! dashboard, all in a single double-clickable executable.
//!
//! The first controller that has a free output slot may prompt for the driver
//! if it is missing. Settings can show or hide the engine console at runtime.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let version = args.iter().any(|a| a == "--version" || a == "-V");
    let cli_console = version
        || args
            .iter()
            .any(|a| a == "--help" || a == "-h" || a == "--engine-only");
    if cli_console {
        restzerod_win::console::init_visible();
    } else {
        restzerod_win::console::init_hidden();
    }
    if version {
        println!(
            "{}",
            restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
        );
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("RestZero — one-file stick-drift fix (engine + dashboard)");
        println!("  (no args)      start engine + dashboard window (console hidden;");
        println!("                 show it from Settings > Desktop)");
        println!("  --monitor      no driver install, no virtual pad — dashboard");
        println!("                 and calibration only; games keep the raw input");
        println!("  --engine-only  headless engine, no dashboard window (console shown)");
        println!("  -V, --version  version, author, license and build ID");
        println!("  --help, -h     this text");
        println!();
        println!("Virtual output needs one free XInput slot per controller.");
        println!("If ViGEmBus is missing, Windows may ask to install it when");
        println!("a controller connects. Use --monitor to skip driver setup.");
        println!();
        println!(
            "{}",
            restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
        );
        return;
    }

    let monitor = args.iter().any(|a| a == "--monitor");

    // Headless mode: engine on the main thread, same as restzerod-win.
    if args.iter().any(|a| a == "--engine-only") {
        let shutdown = Arc::new(AtomicBool::new(false));
        let s = shutdown.clone();
        if let Err(e) = ctrlc::set_handler(move || s.store(true, Ordering::SeqCst)) {
            eprintln!("RestZero: ctrlc handler: {e}");
        }
        if let Err(e) = restzerod_win::run_engine(shutdown, monitor) {
            eprintln!("RestZero: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(e) = restzero_ui::run_embedded(move |shutdown, shared| {
        restzerod_win::run_embedded(shutdown, monitor, shared)
    }) {
        eprintln!("RestZero: dashboard failed: {e}");
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RestZero: the one-file app only runs on Windows.");
    eprintln!(
        "cross-compile: cargo build --release -p restzerod-win --target x86_64-pc-windows-gnu --bin restzero"
    );
}
