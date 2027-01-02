// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-289d41c64d0b9dfd

// Visual language for the Calibration Deck: palette, embedded type, surfaces.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, FontData, FontDefinitions, FontFamily, FontId, Mesh, Pos2, Rect, Shape, Stroke,
    Vec2,
};

// Palette (approved Calibration Deck tokens).
pub const CHASSIS: Color32 = Color32::from_rgb(0x08, 0x0A, 0x0D);
pub const PANEL: Color32 = Color32::from_rgb(0x10, 0x14, 0x1A);
pub const RAISED: Color32 = Color32::from_rgb(0x16, 0x1C, 0x24);
pub const WELL: Color32 = Color32::from_rgb(0x07, 0x09, 0x0C);
pub const STROKE: Color32 = Color32::from_rgb(0x23, 0x2C, 0x37);
pub const STROKE_STRONG: Color32 = Color32::from_rgb(0x34, 0x40, 0x50);
pub const TEXT: Color32 = Color32::from_rgb(0xEF, 0xF3, 0xF8);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xA9, 0xB4, 0xC4);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x7C, 0x8A, 0x9D);
pub const GREEN: Color32 = Color32::from_rgb(0x4F, 0xE0, 0x8D);
pub const AMBER: Color32 = Color32::from_rgb(0xF0, 0xA0, 0x4B);
pub const SKY: Color32 = Color32::from_rgb(0x69, 0xC0, 0xFF);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);

pub const RADIUS_PANEL: f32 = 16.0;
pub const RADIUS_INSET: f32 = 12.0;
pub const RADIUS_CONTROL: f32 = 10.0;

// Named font families registered in [`install`].
const FAM_SG_REGULAR: &str = "sg-regular";
const FAM_SG_MEDIUM: &str = "sg-medium";
const FAM_SG_BOLD: &str = "sg-bold";
const FAM_JB_REGULAR: &str = "jb-regular";
const FAM_JB_MEDIUM: &str = "jb-medium";
const FAM_JB_BOLD: &str = "jb-bold";

fn named(name: &'static str) -> FontFamily {
    FontFamily::Name(Arc::from(name))
}

pub fn font(size: f32) -> FontId {
    FontId::new(size, named(FAM_SG_REGULAR))
}

pub fn font_medium(size: f32) -> FontId {
    FontId::new(size, named(FAM_SG_MEDIUM))
}

pub fn font_bold(size: f32) -> FontId {
    FontId::new(size, named(FAM_SG_BOLD))
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, named(FAM_JB_REGULAR))
}

pub fn mono_medium(size: f32) -> FontId {
    FontId::new(size, named(FAM_JB_MEDIUM))
}

pub fn mono_bold(size: f32) -> FontId {
    FontId::new(size, named(FAM_JB_BOLD))
}

/// Embed Space Grotesk (UI) and JetBrains Mono (telemetry) with their
/// default-font fallbacks, then apply the dark Calibration Deck visuals.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        FAM_SG_REGULAR.into(),
        FontData::from_static(include_bytes!(
            "../../assets/fonts/SpaceGrotesk-Regular.ttf"
        )),
    );
    fonts.font_data.insert(
        FAM_SG_MEDIUM.into(),
        FontData::from_static(include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf")),
    );
    fonts.font_data.insert(
        FAM_SG_BOLD.into(),
        FontData::from_static(include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf")),
    );
    fonts.font_data.insert(
        FAM_JB_REGULAR.into(),
        FontData::from_static(include_bytes!(
            "../../assets/fonts/JetBrainsMono-Regular.ttf"
        )),
    );
    fonts.font_data.insert(
        FAM_JB_MEDIUM.into(),
        FontData::from_static(include_bytes!(
            "../../assets/fonts/JetBrainsMono-Medium.ttf"
        )),
    );
    fonts.font_data.insert(
        FAM_JB_BOLD.into(),
        FontData::from_static(include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf")),
    );

    let old_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let old_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let with_fallback = |primary: &str, fallback: &[String]| -> Vec<String> {
        let mut v = vec![primary.to_owned()];
        for f in fallback {
            if !v.iter().any(|x| x == f) {
                v.push(f.clone());
            }
        }
        v
    };

    fonts.families.insert(
        FontFamily::Proportional,
        with_fallback(FAM_SG_REGULAR, &old_prop),
    );
    fonts.families.insert(
        FontFamily::Monospace,
        with_fallback(FAM_JB_REGULAR, &old_mono),
    );
    fonts.families.insert(
        named(FAM_SG_REGULAR),
        with_fallback(FAM_SG_REGULAR, &old_prop),
    );
    fonts.families.insert(
        named(FAM_SG_MEDIUM),
        with_fallback(FAM_SG_MEDIUM, &old_prop),
    );
    fonts
        .families
        .insert(named(FAM_SG_BOLD), with_fallback(FAM_SG_BOLD, &old_prop));
    fonts.families.insert(
        named(FAM_JB_REGULAR),
        with_fallback(FAM_JB_REGULAR, &old_mono),
    );
    fonts.families.insert(
        named(FAM_JB_MEDIUM),
        with_fallback(FAM_JB_MEDIUM, &old_mono),
    );
    fonts
        .families
        .insert(named(FAM_JB_BOLD), with_fallback(FAM_JB_BOLD, &old_mono));
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = CHASSIS;
    v.window_fill = PANEL;
    v.extreme_bg_color = WELL;
    v.faint_bg_color = RAISED;
    v.window_stroke = Stroke::new(1.0_f32, STROKE_STRONG);
    v.window_rounding = RADIUS_INSET.into();
    v.hyperlink_color = SKY;
    v.selection.bg_fill = mix(RAISED, GREEN, 0.20);
    v.selection.stroke = Stroke::new(1.5_f32, GREEN);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, STROKE);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    let control = |fill, border, text| egui::style::WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0_f32, border),
        fg_stroke: Stroke::new(1.5_f32, text),
        rounding: 8.0.into(),
        expansion: 0.,
    };
    v.widgets.inactive = control(RAISED, STROKE_STRONG, TEXT);
    v.widgets.hovered = control(mix(RAISED, SKY, 0.09), TEXT_FAINT, TEXT);
    v.widgets.active = control(mix(RAISED, GREEN, 0.10), GREEN, TEXT);
    v.widgets.open = control(RAISED, GREEN, GREEN);
    ctx.set_visuals(v);

    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(12.0, 7.0);
        s.spacing.interact_size = Vec2::new(36.0, 28.0);
        s.text_styles.insert(egui::TextStyle::Body, font(13.0));
        s.text_styles
            .insert(egui::TextStyle::Button, font_medium(12.5));
        s.text_styles.insert(egui::TextStyle::Small, font(11.0));
        s.text_styles.insert(egui::TextStyle::Monospace, mono(12.0));
    });
}

/// Blend two palette colors (linear on the sRGB bytes is fine for subtle
/// UI transitions).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| -> u8 {
        (x as f32 + (y as f32 - x as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        ch(a.r(), b.r()),
        ch(a.g(), b.g()),
        ch(a.b(), b.b()),
        ch(a.a(), b.a()),
    )
}

pub fn alpha(color: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (a.clamp(0.0, 1.0) * 255.0) as u8,
    )
}

/// Subtle matte radial wash + vignette painted as a single mesh over the
/// chassis. Keeps the large dark areas from reading like flat black.
pub fn paint_backdrop(p: &egui::Painter, rect: Rect) {
    let cols = 24usize;
    let rows = 16usize;
    let mut mesh = Mesh::default();
    for iy in 0..=rows {
        for ix in 0..=cols {
            let u = ix as f32 / cols as f32;
            let v = iy as f32 / rows as f32;
            let pos = Pos2::new(
                rect.left() + rect.width() * u,
                rect.top() + rect.height() * v,
            );
            // Focus glow sits up-left behind the brand/stick stage; the
            // vignette pulls the outer corners toward black.
            let dx = (u - 0.34) / 0.82;
            let dy = (v - 0.28) / 0.78;
            let glow = (1.0 - (dx * dx + dy * dy)).clamp(0.0, 1.0).powf(1.6);
            let centered = 1.0 - ((u - 0.5).abs().powf(1.7) + (v - 0.5).abs().powf(1.7));
            let vignette = centered.clamp(0.0, 1.0);

            let base = mix(CHASSIS, Color32::from_rgb(0x0C, 0x16, 0x18), glow * 0.5);
            let color = mix(
                mix(
                    Color32::from_rgb(0x04, 0x05, 0x07),
                    base,
                    vignette.powf(0.65),
                ),
                Color32::from_rgb(0x13, 0x2A, 0x23),
                glow * 0.16,
            );
            mesh.colored_vertex(pos, color);
        }
    }
    let stride = cols + 1;
    for iy in 0..rows {
        for ix in 0..cols {
            let i = (iy * stride + ix) as u32;
            mesh.add_triangle(i, i + 1, i + stride as u32);
            mesh.add_triangle(i + 1, i + stride as u32 + 1, i + stride as u32);
        }
    }
    p.add(Shape::mesh(mesh));
}
