// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-66514dada4e37b70

//! Linux desktop app. Windows packages this dashboard in `restzero.exe`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    if std::env::args().any(|a| a == "--version" || a == "-V") {
        println!(
            "{}",
            restzero_core::provenance::version(restzero_core::provenance::APP_NAME)
        );
        return Ok(());
    }
    #[cfg(windows)]
    return restzero_ui::run_dashboard();

    #[cfg(not(windows))]
    {
        // An explicitly selected developer API must not grab any devices.
        if std::env::var_os("RESTZERO_API").is_some() {
            return restzero_ui::run_dashboard();
        }
        restzero_ui::run_embedded(|shutdown, shared| {
            restzerod::run_embedded(restzerod::Args::default(), shutdown, shared)
        })
    }
}
