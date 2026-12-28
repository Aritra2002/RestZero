// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2aeb2a5151076829

//! Triggers panel: two precision faders with ticks, ghost raw fill, green
//! output fill, amber rest notch and delta label.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Stroke, Ui, Vec2};

use crate::api::Status;
use crate::motion::{self, Spring};
use crate::theme::*;
use crate::widgets::{panel, panel_header};

const OMEGA: f32 = 48.0;
const REST_OMEGA: f32 = 28.0;

#[derive(Debug, Clone)]
struct TriggerAnim {
    raw: Spring,
    out: Spring,
    rest: Spring,
    flash_start: Option<f64>,
    initialized: bool,
}

impl Default for TriggerAnim {
    fn default() -> Self {
        Self {
            raw: Spring::default(),
            out: Spring::default(),
            rest: Spring::default(),
            flash_start: None,
            initialized: false,
        }
    }
}

impl TriggerAnim {
    fn update(&mut self, raw: f64, out: f64, rest: f64, dt: f32, reduced: bool) {
        if !self.initialized || reduced {
            self.raw.snap(raw as f32);
            self.out.snap(out as f32);
            self.rest.snap(rest as f32);
            self.initialized = true;
            return;
        }
        self.raw.step(dt, raw as f32, OMEGA);
        self.out.step(dt, out as f32, OMEGA);
        self.rest.step(dt, rest as f32, REST_OMEGA);
    }
}

pub struct Triggers {
    anim: [TriggerAnim; 2],
}

impl Triggers {
    pub fn new() -> Self {
        Self {
            anim: [TriggerAnim::default(), TriggerAnim::default()],
        }
    }

    pub fn reset(&mut self) {
        self.anim = [TriggerAnim::default(), TriggerAnim::default()];
    }

    /// Start the ~260 ms amber rest-marker settle when the learned rest
    /// position changes.
    pub fn trigger_rest(&mut self, i: usize, now: f64) {
        if let Some(a) = self.anim.get_mut(i) {
            a.flash_start = Some(now);
        }
    }

    pub fn update(&mut self, status: &Status, dt: f32, reduced: bool) {
        for i in 0..2 {
            self.anim[i].update(
                status.triggers.raw[i],
                status.triggers.out[i],
                status.triggers.rest[i],
                dt,
                reduced,
            );
        }
    }

    pub fn draw(&mut self, ui: &Ui, rect: Rect, status: &Status, now: f64, dt: f32, reduced: bool) {
        let p = ui.painter();
        panel(p, rect);
        let content = panel_header(p, rect, "TRIGGERS", Some("rest correction"), None);
        for i in 0..2 {
            self.anim[i].update(
                status.triggers.raw[i],
                status.triggers.out[i],
                status.triggers.rest[i],
                dt,
                reduced,
            );
        }
        let gap = 8.0;
        let row_h = ((content.height() - gap) * 0.5).max(58.0);
        for i in 0..2 {
            let row = Rect::from_min_size(
                Pos2::new(content.left(), content.top() + i as f32 * (row_h + gap)),
                Vec2::new(content.width(), row_h),
            );
            self.draw_row(p, row, i, &self.anim[i], now, reduced);
            if i == 0 {
                let y = row.bottom() + gap * 0.5;
                p.line_segment(
                    [Pos2::new(row.left(), y), Pos2::new(row.right(), y)],
                    Stroke::new(1.0_f32, Color32::from_rgb(0x1A, 0x22, 0x2B)),
                );
            }
        }
    }

    fn draw_row(
        &self,
        p: &egui::Painter,
        row: Rect,
        i: usize,
        anim: &TriggerAnim,
        now: f64,
        reduced: bool,
    ) {
        let name = if i == 0 { "LT" } else { "RT" };
        let full = if i == 0 { "LEFT TRIGGER" } else { "RIGHT TRIGGER" };
        let top = row.top() + 2.0;

        p.text(Pos2::new(row.left(), top), Align2::LEFT_TOP, name, font_medium(13.5), TEXT);
        let name_w = p
            .layout_no_wrap(name.to_owned(), font_medium(13.5), TEXT)
            .size()
            .x;
        p.text(
            Pos2::new(row.left() + name_w + 7.0, top + 4.0),
            Align2::LEFT_TOP,
            full,
            font(9.5),
            TEXT_FAINT,
        );
        let rest = anim.rest.value.clamp(0.0, 1.0);
        let delta_txt = format!("REST {:+.1}%", rest * 100.0);
        let sub_w = p
            .layout_no_wrap(full.to_owned(), font(9.5), TEXT_FAINT)
            .size()
            .x;
        p.text(
            Pos2::new(row.left() + name_w + 14.0 + sub_w, top + 2.5),
            Align2::LEFT_TOP,
            delta_txt,
            mono_medium(9.5),
            AMBER,
        );

        let raw = anim.raw.value.clamp(0.0, 1.0);
        let out = anim.out.value.clamp(0.0, 1.0);
        let out_txt = format!("OUT {:.1}%", out * 100.0);
        let raw_txt = format!("RAW {:.1}%", raw * 100.0);
        let out_w = p
            .layout_no_wrap(out_txt.clone(), mono_bold(12.5), GREEN)
            .size()
            .x;
        let raw_w = p
            .layout_no_wrap(raw_txt.clone(), mono(9.5), TEXT_FAINT)
            .size()
            .x;
        p.text(
            Pos2::new(row.right(), top + 1.0),
            Align2::RIGHT_TOP,
            out_txt,
            mono_bold(12.5),
            GREEN,
        );
        p.text(
            Pos2::new(row.right() - out_w - 12.0, top + 4.0),
            Align2::RIGHT_TOP,
            raw_txt,
            mono(9.5),
            TEXT_FAINT,
        );
        let _ = raw_w;

        let track_h = 13.0;
        let track_y = row.top() + (row.height() * 0.33).clamp(20.0, 27.0);
        let track = Rect::from_min_size(
            Pos2::new(row.left(), track_y),
            Vec2::new(row.width(), track_h),
        );
        p.rect_filled(track, 6.5, WELL);
        p.rect_stroke(track, 6.5, Stroke::new(1.0_f32, Color32::from_rgb(0x1D, 0x26, 0x31)));

        let inner_l = track.left() + 1.5;
        let inner_r = track.right() - 1.5;
        let inner_w = (inner_r - inner_l).max(1.0);
        let inner_h = track.height() - 3.0;
        let fill_rect = |frac: f32| -> Option<Rect> {
            let w = inner_w * frac.clamp(0.0, 1.0);
            if w <= 0.5 {
                None
            } else {
                Some(Rect::from_min_size(
                    Pos2::new(inner_l, track.top() + 1.5),
                    Vec2::new(w, inner_h),
                ))
            }
        };
        // Ghost raw fill.
        if let Some(r) = fill_rect(raw) {
            p.rect_filled(r, 4.5, alpha(SKY, 0.30));
            p.rect_stroke(r, 4.5, Stroke::new(1.0_f32, alpha(SKY, 0.12)));
        }
        // Output fill.
        if let Some(r) = fill_rect(out) {
            p.rect_filled(r, 4.5, GREEN);
            p.rect_filled(
                Rect::from_min_size(r.min + Vec2::new(1.0, 1.0), Vec2::new((r.width() - 2.0).max(0.0), 1.0)),
                1.0,
                Color32::from_white_alpha(55),
            );
        }

        // 0 / 25 / 50 / 75 / 100 ticks and labels.
        for k in 0..=4 {
            let frac = k as f32 / 4.0;
            let x = track.left() + track.width() * frac;
            p.line_segment(
                [
                    Pos2::new(x, track.bottom() + 2.0),
                    Pos2::new(x, track.bottom() + 5.0),
                ],
                Stroke::new(1.0_f32, Color32::from_rgb(0x30, 0x3B, 0x4A)),
            );
            let label = match k {
                0 => "0",
                1 => "25",
                2 => "50",
                3 => "75",
                _ => "100",
            };
            let align = match k {
                0 => Align2::LEFT_TOP,
                4 => Align2::RIGHT_TOP,
                _ => Align2::CENTER_TOP,
            };
            p.text(
                Pos2::new(x, track.bottom() + 8.0),
                align,
                label,
                mono(8.5),
                TEXT_FAINT,
            );
        }

        // Amber learned-rest notch + settle flash.
        let x_rest = track.left() + track.width() * rest;
        let flash = if reduced {
            0.0
        } else {
            anim.flash_start
                .and_then(|t| motion::fade((now - t) as f32, 0.26))
                .unwrap_or(0.0)
        };
        if flash > 0.0 {
            p.circle_filled(Pos2::new(x_rest, track.center().y), 13.0 + 8.0 * (1.0 - flash), alpha(AMBER, 0.16 * flash));
            p.line_segment(
                [
                    Pos2::new(x_rest, track.top() - 5.0),
                    Pos2::new(x_rest, track.bottom() + 5.0),
                ],
                Stroke::new(2.8_f32, alpha(AMBER, 0.55 * flash)),
            );
        }
        p.line_segment(
            [
                Pos2::new(x_rest, track.top() - 3.0),
                Pos2::new(x_rest, track.bottom() + 4.0),
            ],
            Stroke::new(1.8_f32, AMBER),
        );
        p.circle_filled(Pos2::new(x_rest, track.top() - 2.0), 2.7, AMBER);
        p.circle_stroke(
            Pos2::new(x_rest, track.top() - 2.0),
            2.7,
            Stroke::new(1.0_f32, Color32::from_rgb(0x3A, 0x22, 0x0C)),
        );
        let glow = 0.35 + 0.65 * flash;
        p.circle_filled(
            Pos2::new(x_rest, track.center().y),
            8.0,
            alpha(AMBER, 0.08 * glow),
        );
    }
}
