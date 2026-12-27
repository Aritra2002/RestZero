// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-413e70c3433b28f7

//! RestZero headless engine (restzerod-win): XInput → calibration → ViGEmBus virtual pad.
//!
//! The one-file app with the dashboard is `restzero.exe`; this binary is the
//! engine alone (useful for running at login / without a window).

#[cfg(windows)]
fn main() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    restzerod_win::console::init_visible();

    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!(
            "{}",
            restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
        );
        return;
    }
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("RestZero headless engine (Windows): XInput → calibration → ViGEmBus virtual pad");
        println!("  --help, -h   this text");
        println!("  --version    version, author, license and build ID");
        println!("  --monitor    no driver, no virtual pad — diagnostics only,");
        println!("               games keep the raw input");
        println!();
        println!("One-file app (driver + engine + dashboard): restzero.exe");
        println!("Status API:   http://127.0.0.1:8477/api/status");
        println!();
        println!(
            "{}",
            restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
        );
        return;
    }

    let monitor = std::env::args().any(|a| a == "--monitor");
    let shutdown = Arc::new(AtomicBool::new(false));
    {
        let s = shutdown.clone();
        if let Err(e) = ctrlc::set_handler(move || s.store(true, Ordering::SeqCst)) {
            eprintln!("RestZero: ctrlc handler: {e}");
        }
    }
    if restzerod_win::run_engine(shutdown, monitor).is_err() {
        // error already printed by run_engine
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("RestZero: the Windows daemon only runs on Windows.");
    eprintln!(
        "cross-compile: cargo build --release -p restzerod-win --target x86_64-pc-windows-gnu"
    );
}
