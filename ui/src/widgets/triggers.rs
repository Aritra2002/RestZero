// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2aeb2a5151076829

//! Trigger faders: sampled percentages above smoothed raw/output tracks
//! and an amber marker for the learned rest position.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Stroke, Ui, Vec2};

use crate::api::{Status, Triggers as TriggerSample};
use crate::motion::{self, Spring};
use crate::theme::*;
use crate::widgets::{panel, panel_header};

const OMEGA: f32 = 48.0;
const REST_OMEGA: f32 = 28.0;

#[derive(Debug, Clone, Default)]
struct TriggerAnim {
    raw: Spring,
    out: Spring,
    rest: Spring,
    flash_start: Option<f64>,
    initialized: bool,
}

impl TriggerAnim {
    fn update(&mut self, raw: f64, out: f64, rest: f64, dt: f32, reduced: bool) {
        let snap = !self.initialized || reduced;
        self.raw.set(dt, raw as f32, OMEGA, snap);
        self.out.set(dt, out as f32, OMEGA, snap);
        self.rest.set(dt, rest as f32, REST_OMEGA, snap);
        self.initialized = true;
    }
}

#[derive(Default)]
pub struct Triggers {
    anim: [TriggerAnim; 2],
}

impl Triggers {
    pub fn new() -> Self {
        Self::default()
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
        let content = panel_header(
            p,
            rect,
            "TRIGGERS",
            Some("Δ = OUT − RAW (percentage points)"),
            None,
        );
        self.update(status, dt, reduced);
        let gap = 8.0;
        let row_h = (content.height() - gap) * 0.5;
        for i in 0..2 {
            let row = Rect::from_min_size(
                Pos2::new(content.left(), content.top() + i as f32 * (row_h + gap)),
                Vec2::new(content.width(), row_h),
            );
            self.draw_row(p, row, i, &status.triggers, now, reduced);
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
        sample: &TriggerSample,
        now: f64,
        reduced: bool,
    ) {
        let anim = &self.anim[i];
        let track_h = (row.height() * 0.22).clamp(12.0, 18.0);
        let track_y = row.center().y - track_h * 0.5;
        let top = track_y - 13.0;
        let (name, side) = if i == 0 {
            ("LT", "Left trigger")
        } else {
            ("RT", "Right trigger")
        };
        p.text(
            Pos2::new(row.left(), top),
            Align2::LEFT_CENTER,
            name,
            font_medium(14.0),
            TEXT,
        );
        p.text(
            Pos2::new(row.left() + 26.0, top),
            Align2::LEFT_CENTER,
            side,
            font(11.5),
            TEXT_DIM,
        );

        // Fixed-width columns stay aligned as a pull crosses 10% or 100%.
        let step = ((row.width() - 104.0) / 4.0).min(116.0);
        let delta = 100.0 * (sample.out[i] - sample.raw[i]);
        let delta = if delta.abs() < 0.05 { 0.0 } else { delta };
        for (col, (text, color)) in [
            (format!("REST {:5.1}%", sample.rest[i] * 100.0), AMBER),
            (format!("Δ {delta:+6.1} pp"), TEXT_DIM),
            (format!("RAW {:5.1}%", sample.raw[i] * 100.0), SKY),
            (format!("OUT {:5.1}%", sample.out[i] * 100.0), GREEN),
        ]
        .into_iter()
        .enumerate()
        {
            p.text(
                Pos2::new(row.right() - step * (3 - col) as f32, top),
                Align2::RIGHT_CENTER,
                text,
                if col == 3 {
                    mono_bold(12.0)
                } else {
                    mono_medium(11.0)
                },
                color,
            );
        }

        let track = Rect::from_min_size(
            Pos2::new(row.left(), track_y),
            Vec2::new(row.width(), track_h),
        );
        p.rect_filled(track, 6.5, WELL);
        p.rect_stroke(
            track,
            6.5,
            Stroke::new(1.0_f32, Color32::from_rgb(0x1D, 0x26, 0x31)),
        );

        let inner = track.shrink(1.5);
        let x_at = |v: f32| inner.left() + inner.width() * v.clamp(0.0, 1.0);
        // Separate strips keep RAW visible even when OUT matches or exceeds it.
        let split = inner.top() + inner.height() * 0.3;
        for (value, y0, y1, color) in [
            (anim.raw.value, inner.top(), split, SKY),
            (anim.out.value, split + 1.0, inner.bottom(), GREEN),
        ] {
            let fill = Rect::from_min_max(Pos2::new(inner.left(), y0), Pos2::new(x_at(value), y1));
            if fill.width() > 0.5 {
                p.rect_filled(fill, (fill.height() * 0.5).min(fill.width() * 0.5), color);
            }
        }

        // 0 / 25 / 50 / 75 / 100 ticks and labels.
        for k in 0..=4 {
            let frac = k as f32 / 4.0;
            let x = x_at(frac);
            p.line_segment(
                [
                    Pos2::new(x, track.bottom() + 2.0),
                    Pos2::new(x, track.bottom() + 4.5),
                ],
                Stroke::new(1.0_f32, TEXT_FAINT),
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
                Pos2::new(x, track.bottom() + 5.5),
                align,
                label,
                mono(11.0),
                TEXT_DIM,
            );
        }

        // Amber learned-rest notch + settle flash.
        let x_rest = x_at(anim.rest.value);
        let flash = if reduced {
            0.0
        } else {
            anim.flash_start
                .and_then(|t| motion::fade((now - t) as f32, 0.26))
                .unwrap_or(0.0)
        };
        if flash > 0.0 {
            p.circle_filled(
                Pos2::new(x_rest, track.center().y),
                13.0 + 8.0 * (1.0 - flash),
                alpha(AMBER, 0.16 * flash),
            );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_percentages_and_signed_correction_fit_while_faders_are_moving() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut faders = Triggers::new();
        let mut status = Status::default();
        faders.update(&status, 0.016, false);
        status.triggers.raw = [0.912, 0.5];
        status.triggers.out = [0.812, 1.0];
        status.triggers.rest = [0.0732, 0.0];
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(506.0, 170.0));
        let frame = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                faders.draw(ui, rect, &status, 1.0, 0.001, false);
            });
        });
        assert!(faders.anim[0].out.value < 0.5);
        let mut labels = Vec::new();
        let mut bounds = Vec::new();
        for s in &frame.shapes {
            if let egui::Shape::Text(t) = &s.shape {
                let b = t.visual_bounding_rect();
                assert!(
                    rect.shrink(8.0).contains_rect(b),
                    "{} outside panel",
                    t.galley.text()
                );
                assert!(
                    !bounds.iter().any(|r| b.intersects(*r)),
                    "overlap at {}",
                    t.galley.text()
                );
                bounds.push(b);
                labels.push(
                    t.galley
                        .text()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
        }
        for expected in [
            "RAW 91.2%",
            "OUT 81.2%",
            "REST 7.3%",
            "Δ -10.0 pp",
            "Δ +50.0 pp",
        ] {
            assert!(
                labels.iter().any(|s| s == expected),
                "{expected} missing from {labels:?}"
            );
        }
    }
}
