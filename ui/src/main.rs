// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-66514dada4e37b70

//! RestZero UI — native egui viewer for the RestZero daemon.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!("{}", restzero_core::provenance::version(restzero_core::provenance::APP_NAME));
        return Ok(());
    }
    restzero_ui::run_dashboard()
}
