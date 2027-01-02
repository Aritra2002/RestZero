// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-f41ca8f652c7f4eb

//! Shared Calibration Deck surfaces and controls.

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Vec2};

use crate::icons::{self, Icon};
use crate::motion::{self, Interaction};
use crate::theme::{self, *};

pub mod history;
pub mod inputs;
pub mod standby;
pub mod stick_stage;
pub mod triggers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Ghost,
    ToggleOn,
    ToggleOff,
}

/// Soft layered drop shadow under panels.
pub fn paint_shadow(p: &egui::Painter, rect: Rect, radius: f32) {
    for (grow, y, a) in [(7.0, 6.0, 15u8), (4.0, 4.0, 22), (1.5, 2.0, 30)] {
        let r = Rect::from_min_max(
            Pos2::new(rect.left() - grow * 0.45, rect.top() - grow * 0.15 + y),
            Pos2::new(rect.right() + grow * 0.45, rect.bottom() + grow * 0.55 + y),
        );
        p.rect_filled(r, radius + grow * 0.25, Color32::from_black_alpha(a));
    }
}

/// Main panel surface: 16 px radius, hairline stroke, inner top highlight
/// and a soft shadow.
pub fn panel(p: &egui::Painter, rect: Rect) {
    paint_shadow(p, rect, RADIUS_PANEL);
    p.rect_filled(rect, RADIUS_PANEL, PANEL);
    p.rect_stroke(rect, RADIUS_PANEL, Stroke::new(1.0_f32, STROKE));
    let inner = rect.shrink(1.25);
    p.rect_stroke(
        inner,
        RADIUS_PANEL - 1.0,
        Stroke::new(1.0_f32, Color32::from_white_alpha(7)),
    );
}

/// Recessed inset well: 12 px radius.
pub fn inset(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, RADIUS_INSET, WELL);
    p.rect_stroke(
        rect,
        RADIUS_INSET,
        Stroke::new(1.0_f32, Color32::from_rgb(0x1A, 0x22, 0x2C)),
    );
}

/// Raised control fill: 10 px radius.
pub fn raised(p: &egui::Painter, rect: Rect, fill: Color32, stroke: Color32) {
    p.rect_filled(rect, RADIUS_CONTROL, fill);
    p.rect_stroke(rect, RADIUS_CONTROL, Stroke::new(1.0_f32, stroke));
}

pub fn label_width(ui: &egui::Ui, text: &str, font: FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, TEXT)
        .size()
        .x
}

pub fn panel_header(
    p: &egui::Painter,
    rect: Rect,
    title: &str,
    subtitle: Option<&str>,
    right: Option<(&str, Color32)>,
) -> Rect {
    let inner = rect.shrink2(Vec2::new(18.0, 15.0));
    p.text(
        Pos2::new(inner.left(), inner.top()),
        Align2::LEFT_TOP,
        title,
        mono_medium(10.0),
        TEXT_FAINT,
    );
    if let Some(sub) = subtitle {
        let w = p
            .layout_no_wrap(title.to_owned(), mono_medium(10.0), TEXT_FAINT)
            .size()
            .x;
        p.text(
            Pos2::new(inner.left() + w + 10.0, inner.top() + 0.5),
            Align2::LEFT_TOP,
            sub,
            font(10.5),
            TEXT_FAINT,
        );
    }
    if let Some((txt, color)) = right {
        p.text(
            Pos2::new(inner.right(), inner.top() + 0.5),
            Align2::RIGHT_TOP,
            txt,
            mono_medium(9.5),
            color,
        );
    }
    Rect::from_min_max(Pos2::new(inner.left(), inner.top() + 24.0), inner.max)
}

/// One custom-painted control with hover/press animation, focus ring and
/// optional vector icon. The returned response supports tooltips.
#[allow(clippy::too_many_arguments)]
pub fn button(
    ui: &mut egui::Ui,
    rect: Rect,
    id_salt: &str,
    label: &str,
    icon: Option<Icon>,
    style: ButtonStyle,
    enabled: bool,
    reduced: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let id = ui.make_persistent_id(("deck-button", id_salt));
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    let accessible = if label.is_empty() { id_salt } else { label };
    response.widget_info(|| match style {
        ButtonStyle::ToggleOn | ButtonStyle::ToggleOff => egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            enabled,
            style == ButtonStyle::ToggleOn,
            accessible,
        ),
        _ => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, accessible),
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let mut anim = ui.data_mut(|d| d.get_temp::<Interaction>(id).unwrap_or_default());
    anim.update(
        dt,
        enabled && response.hovered(),
        enabled && response.is_pointer_button_down_on(),
        reduced,
    );
    ui.data_mut(|d| d.insert_temp(id, anim));
    if enabled && response.clicked() {
        response.request_focus();
    }

    let p = ui.painter();
    let r = Rect::from_center_size(rect.center(), rect.size() * anim.scale(reduced));
    let (fill, stroke, fg) = match style {
        ButtonStyle::Primary => {
            if !enabled {
                (RAISED, STROKE, TEXT_FAINT)
            } else {
                let fill = theme::mix(
                    GREEN,
                    Color32::from_rgb(0x8C, 0xF4, 0xB8),
                    0.28 * anim.hover,
                )
                .gamma_multiply(1.0 - 0.06 * anim.press);
                (
                    fill,
                    theme::mix(GREEN, TEXT, 0.25 * anim.hover),
                    Color32::from_rgb(0x05, 0x14, 0x0B),
                )
            }
        }
        ButtonStyle::Ghost => {
            if !enabled {
                (PANEL, Color32::from_rgb(0x1B, 0x22, 0x2B), TEXT_FAINT)
            } else {
                let fill = theme::mix(RAISED, Color32::from_rgb(0x23, 0x30, 0x3E), anim.hover);
                let stroke = theme::mix(STROKE, STROKE_STRONG, anim.hover);
                (
                    fill.gamma_multiply(1.0 - 0.05 * anim.press),
                    stroke,
                    theme::mix(TEXT_DIM, TEXT, anim.hover),
                )
            }
        }
        ButtonStyle::ToggleOn => {
            let fill = theme::mix(
                GREEN,
                Color32::from_rgb(0x8C, 0xF4, 0xB8),
                0.24 * anim.hover,
            )
            .gamma_multiply(1.0 - 0.05 * anim.press);
            (
                fill,
                theme::mix(GREEN, TEXT, 0.25 * anim.hover),
                Color32::from_rgb(0x05, 0x14, 0x0B),
            )
        }
        ButtonStyle::ToggleOff => {
            if !enabled {
                (PANEL, Color32::from_rgb(0x1B, 0x22, 0x2B), TEXT_FAINT)
            } else {
                let fill = theme::mix(RAISED, Color32::from_rgb(0x23, 0x30, 0x3E), anim.hover);
                let stroke = theme::mix(STROKE, STROKE_STRONG, anim.hover);
                (fill, stroke, theme::mix(TEXT_DIM, TEXT, anim.hover))
            }
        }
    };

    if style == ButtonStyle::Primary && enabled {
        p.rect_filled(
            r.expand(2.0 + anim.hover * 1.5),
            RADIUS_CONTROL + 2.0,
            theme::alpha(GREEN, 0.08 + 0.07 * anim.hover),
        );
    }
    p.rect_filled(r, RADIUS_CONTROL, fill);
    p.rect_stroke(r, RADIUS_CONTROL, Stroke::new(1.0_f32, stroke));
    if style == ButtonStyle::ToggleOn || (style == ButtonStyle::Primary && enabled) {
        p.rect_stroke(
            r.shrink(1.2),
            RADIUS_CONTROL - 1.0,
            Stroke::new(1.0_f32, Color32::from_white_alpha(22)),
        );
    }

    let text_font = font_medium(12.5);
    let icon_size = 15.0;
    let gap = if icon.is_some() && !label.is_empty() {
        7.0
    } else {
        0.0
    };
    let text_w = if label.is_empty() {
        0.0
    } else {
        p.layout_no_wrap(label.to_owned(), text_font.clone(), fg)
            .size()
            .x
    };
    let total = if icon.is_some() { icon_size } else { 0.0 } + gap + text_w;
    let start_x = r.center().x - total * 0.5;
    if let Some(icon) = icon {
        let ir = Rect::from_center_size(
            Pos2::new(start_x + icon_size * 0.5, r.center().y),
            Vec2::splat(icon_size),
        );
        icons::paint(p, ir, icon, fg, 1.55);
    }
    if !label.is_empty() {
        p.text(
            Pos2::new(
                start_x + if icon.is_some() { icon_size + gap } else { 0.0 },
                r.center().y,
            ),
            Align2::LEFT_CENTER,
            label,
            text_font,
            fg,
        );
    }

    if response.has_focus() {
        p.rect_stroke(
            rect.expand(2.0),
            RADIUS_CONTROL + 2.0,
            Stroke::new(2.0_f32, GREEN),
        );
    }
    response
}

/// Small toggle chip used for graph series visibility.
pub fn chip(
    ui: &mut egui::Ui,
    rect: Rect,
    id_salt: &str,
    label: &str,
    active: bool,
    dot: Option<Color32>,
    reduced: bool,
) -> Response {
    let id = ui.make_persistent_id(("deck-chip", id_salt));
    let response = ui.interact(rect, id, Sense::click());
    let accessible = match label {
        "L" => "Left stick history",
        "R" => "Right stick history",
        _ => label,
    };
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            active,
            accessible,
        )
    });
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let mut anim = ui.data_mut(|d| d.get_temp::<Interaction>(id).unwrap_or_default());
    anim.update(
        dt,
        response.hovered(),
        response.is_pointer_button_down_on(),
        reduced,
    );
    ui.data_mut(|d| d.insert_temp(id, anim));
    if response.clicked() {
        response.request_focus();
    }

    let p = ui.painter();
    let r = Rect::from_center_size(rect.center(), rect.size() * anim.scale(reduced));
    let accent = dot.unwrap_or(GREEN);
    let (fill, stroke, fg) = if active {
        (
            theme::mix(RAISED, accent, 0.12 + 0.06 * anim.hover),
            theme::mix(STROKE_STRONG, accent, 0.45 + 0.15 * anim.hover),
            if dot.is_some() {
                TEXT
            } else {
                theme::mix(TEXT, accent, 0.75)
            },
        )
    } else {
        (
            theme::mix(WELL, RAISED, 0.7 + 0.3 * anim.hover),
            STROKE,
            TEXT_FAINT,
        )
    };
    p.rect_filled(r, 8.0, fill);
    p.rect_stroke(r, 8.0, Stroke::new(1.0_f32, stroke));
    let dot_w = if dot.is_some() { 12.0 } else { 0.0 };
    let text_w = p
        .layout_no_wrap(label.to_owned(), mono_medium(9.5), fg)
        .size()
        .x;
    let total = dot_w + text_w;
    let start = r.center().x - total * 0.5;
    if let Some(color) = dot {
        p.circle_filled(
            Pos2::new(start + 3.0, r.center().y),
            2.7,
            if active {
                color
            } else {
                theme::alpha(color, 0.35)
            },
        );
    }
    p.text(
        Pos2::new(start + dot_w, r.center().y),
        Align2::LEFT_CENTER,
        label,
        mono_medium(9.5),
        fg,
    );
    if response.has_focus() {
        p.rect_stroke(rect.expand(2.0), 10.0, Stroke::new(2.0_f32, GREEN));
    }
    response
}

/// Draw a small rounded status badge with optional icon or dot.
#[allow(clippy::too_many_arguments)]
pub fn badge(
    p: &egui::Painter,
    center: Pos2,
    text: &str,
    fill: Color32,
    stroke: Color32,
    fg: Color32,
    icon: Option<Icon>,
    dot: Option<Color32>,
    alpha_mul: f32,
) {
    let font = mono_medium(9.5);
    let tw = p.layout_no_wrap(text.to_owned(), font.clone(), fg).size().x;
    let lead = if icon.is_some() || dot.is_some() {
        14.0
    } else {
        0.0
    };
    let w = tw + lead + 18.0;
    let rect = Rect::from_center_size(center, Vec2::new(w, 22.0));
    let f = theme::alpha(fill, (fill.a() as f32 / 255.0) * alpha_mul);
    let s = theme::alpha(stroke, (stroke.a() as f32 / 255.0) * alpha_mul);
    let t = theme::alpha(fg, alpha_mul);
    p.rect_filled(rect, 11.0, f);
    p.rect_stroke(rect, 11.0, Stroke::new(1.0_f32, s));
    let start = rect.left() + 9.0;
    if let Some(ic) = icon {
        icons::paint(
            p,
            Rect::from_center_size(Pos2::new(start + 5.0, center.y), Vec2::splat(11.0)),
            ic,
            t,
            1.5,
        );
    } else if let Some(c) = dot {
        p.circle_filled(
            Pos2::new(start + 4.0, center.y),
            2.8,
            theme::alpha(c, alpha_mul),
        );
    }
    p.text(
        Pos2::new(start + lead, center.y),
        Align2::LEFT_CENTER,
        text,
        font,
        t,
    );
}

/// Draw text with a soft 1-line alpha multiplier (used by standby crossfades).
pub fn faded_text(
    p: &egui::Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    alpha_mul: f32,
) {
    p.text(pos, align, text, font, theme::alpha(color, alpha_mul));
}

/// Shared helper to move a rect down/up by a settle offset.
pub fn settled(rect: Rect, offset_y: f32) -> Rect {
    rect.translate(Vec2::new(0.0, offset_y))
}

/// Marker helper for a tiny section divider.
pub fn hairline(p: &egui::Painter, a: Pos2, b: Pos2, color: Color32) {
    p.line_segment([a, b], Stroke::new(1.0_f32, color));
}

/// Update an interaction value stored in egui temp memory without painting.
pub fn tick_interaction(
    ui: &mut egui::Ui,
    id_salt: &str,
    hovered: bool,
    pressed: bool,
    reduced: bool,
) -> Interaction {
    let id = ui.make_persistent_id(("deck-anim", id_salt));
    let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.1);
    let mut anim = ui.data_mut(|d| d.get_temp::<Interaction>(id).unwrap_or_default());
    anim.update(dt, hovered, pressed, reduced);
    ui.data_mut(|d| d.insert_temp(id, anim));
    anim
}

pub use motion::breathe;
