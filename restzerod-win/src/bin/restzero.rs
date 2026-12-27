// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2bf63d1eedb35021

//! RestZero — the one-file app: embedded ViGEmBus installer + fix engine +
//! dashboard, all in a single double-clickable executable.
//!
//! First run installs the driver (one unavoidable UAC prompt, Windows' rule
//! for kernel drivers); every run after that starts the engine and opens the
//! dashboard with no further interaction. The console starts hidden; the
//! dashboard's Show/Hide console button reveals or hides it at runtime.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let version = args.iter().any(|a| a == "--version" || a == "-V");
    let cli_console = version
        || args.iter().any(|a| a == "--help" || a == "-h" || a == "--engine-only");
    if cli_console {
        restzerod_win::console::init_visible();
    } else {
        restzerod_win::console::init_hidden();
    }
    if version {
        println!("{}", restzero_core::provenance::version(restzero_core::provenance::APP_NAME));
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("RestZero — one-file stick-drift fix (engine + dashboard)");
        println!("  (no args)      start engine + dashboard window (console hidden;");
        println!("                 toggle it from the dashboard's Console button)");
        println!("  --monitor      no driver install, no virtual pad — dashboard");
        println!("                 and calibration only; games keep the raw input");
        println!("  --engine-only  headless engine, no dashboard window (console shown)");
        println!("  -V, --version  version, author, license and build ID");
        println!("  --help, -h     this text");
        println!();
        println!("First run asks Windows for permission once to install the");
        println!("bundled ViGEmBus driver (creates the virtual controller).");
        println!();
        println!("{}", restzero_core::provenance::version(restzero_core::provenance::APP_NAME));
        return;
    }

    let monitor = args.iter().any(|a| a == "--monitor");

    let shutdown = Arc::new(AtomicBool::new(false));
    {
        let s = shutdown.clone();
        if let Err(e) = ctrlc::set_handler(move || s.store(true, Ordering::SeqCst)) {
            eprintln!("RestZero: ctrlc handler: {e}");
        }
    }

    // Headless mode: engine on the main thread, same as restzerod-win.
    if args.iter().any(|a| a == "--engine-only") {
        if restzerod_win::run_engine(shutdown, monitor).is_err() {
            // error already printed by run_engine
            std::process::exit(1);
        }
        return;
    }

    // Default: engine on a background thread, dashboard on the main thread.
    let engine = {
        let shutdown = shutdown.clone();
        std::thread::spawn(move || {
            if restzerod_win::run_engine(shutdown.clone(), monitor).is_err() {
                // error already printed by run_engine; keep the dashboard up
                // so its header shows "engine stopped — see console".
                eprintln!("RestZero: the dashboard stays open — close it to exit.");
            }
        })
    };

    if let Err(e) = restzero_ui::run_dashboard() {
        eprintln!("RestZero: dashboard failed: {e}");
    }

    // Window closed → ask the engine to save the profile and stop.
    shutdown.store(true, Ordering::SeqCst);
    // Watchdog: if the engine is stuck (e.g. mid-driver-install), don't hang.
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_secs(3));
        std::process::exit(0);
    });
    let _ = engine.join();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RestZero: the one-file app only runs on Windows.");
    eprintln!(
        "cross-compile: cargo build --release -p restzerod-win --target x86_64-pc-windows-gnu --bin restzero"
    );
}
