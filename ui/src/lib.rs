// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a8ff8d761d05307b

//! RestZero UI library — the egui Calibration Deck dashboard, embeddable in
//! the one-file Windows app (`restzero.exe`) as well as built standalone
//! (`restzero-ui`).

pub mod api;
pub mod app;
pub mod icons;
pub mod motion;
pub mod theme;
pub mod widgets;

use std::sync::mpsc;
use std::sync::Arc;

/// Window title shown in the OS title bar.
fn window_title() -> String {
    format!(
        "{} {}",
        restzero_core::provenance::APP_NAME,
        restzero_core::provenance::VERSION
    )
}

/// Open the dashboard window. Blocks until the window is closed.
pub fn run_dashboard() -> eframe::Result<()> {
    let (tx, rx) = mpsc::channel();
    api::spawn_poller(tx);

    let icon = eframe::icon_data::from_png_bytes(include_bytes!(
        "../../assets/branding/restzero-256.png"
    ))
    .expect("embedded RestZero icon PNG is valid");
    let title = window_title();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size(app::WINDOW)
            .with_min_inner_size(app::MIN_WINDOW)
            .with_resizable(true)
            .with_maximize_button(true)
            .with_icon(Arc::new(icon))
            .with_title(title),
        ..Default::default()
    };
    eframe::run_native(
        "RestZero",
        options,
        Box::new(|cc| {
            // Font definitions take effect on the next pass; install them
            // before the first frame so named families are always bound.
            theme::install(&cc.egui_ctx);
            Ok(Box::new(app::App::new(rx)))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_title_is_brand_and_version_only() {
        let title = window_title();
        assert_eq!(
            title,
            format!("RestZero {}", restzero_core::provenance::VERSION)
        );
        assert!(!title.contains(restzero_core::provenance::AUTHOR));
        assert!(!title.contains(restzero_core::provenance::GITHUB_USER));
    }

    #[test]
    fn embedded_brand_icon_decodes() {
        let icon = eframe::icon_data::from_png_bytes(include_bytes!(
            "../../assets/branding/restzero-256.png"
        ))
        .expect("embedded RestZero icon is a valid PNG");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        assert!(
            icon.rgba.chunks_exact(4).any(|px| px[3] == 0),
            "rounded tile corners stay transparent"
        );
    }
}
