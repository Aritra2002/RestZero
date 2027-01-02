// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-593b0b0ed7487886

//! Stick scopes. Only the graphics ease toward the sample. The readouts
//! and the deflection state always describe the current controller report.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::api::{Status, Stick};
use crate::icons::{self, Icon};
use crate::motion::{self, Spring};
use crate::theme::*;
use crate::widgets::{panel, panel_header};

const OMEGA: f32 = 48.0;
const LOCK_DURATION: f32 = 0.45;

#[derive(Debug, Clone)]
struct StickAnim {
    raw: [Spring; 2],
    out: [Spring; 2],
    center: [Spring; 2],
    dz: Spring,
    activity: f32,
    initialized: bool,
}

impl Default for StickAnim {
    fn default() -> Self {
        Self {
            raw: [Spring::default(); 2],
            out: [Spring::default(); 2],
            center: [Spring::default(); 2],
            dz: Spring::new(0.08),
            activity: 0.0,
            initialized: false,
        }
    }
}

impl StickAnim {
    fn update(&mut self, s: &Stick, dt: f32, reduced: bool) {
        let snap = !self.initialized || reduced;
        for i in 0..2 {
            self.raw[i].set(dt, s.raw[i] as f32, OMEGA, snap);
            self.out[i].set(dt, s.out[i] as f32, OMEGA, snap);
            self.center[i].set(dt, s.center[i] as f32, 38.0, snap);
        }
        self.dz.set(dt, s.deadzone as f32, 38.0, snap);
        let active = if deflected(s) { 1.0 } else { 0.0 };
        self.activity = motion::transition(self.activity, active, dt, 0.12, snap);
        self.initialized = true;
    }
}

#[derive(Debug, Clone, Copy)]
struct Ripple {
    stick: usize,
    start: f64,
}

#[derive(Default)]
pub struct StickStage {
    anim: [StickAnim; 2],
    ripples: Vec<Ripple>,
}

impl StickStage {
    pub fn new() -> Self {
        Self::default()
    }

    /// Used when the dashboard leaves the connected state so the next
    /// connection snaps to fresh values instead of sliding from stale ones.
    pub fn reset(&mut self) {
        self.anim = [StickAnim::default(), StickAnim::default()];
        self.ripples.clear();
    }

    /// Start the calibration lock ripple for one stick.
    pub fn trigger_lock(&mut self, stick: usize, now: f64) {
        self.ripples.push(Ripple { stick, start: now });
        if self.ripples.len() > 12 {
            self.ripples.remove(0);
        }
    }

    pub fn update(&mut self, status: &Status, dt: f32, reduced: bool) {
        self.anim[0].update(&status.left, dt, reduced);
        self.anim[1].update(&status.right, dt, reduced);
    }

    pub fn clear_finished_ripples(&mut self, now: f64) {
        self.ripples.retain(|r| {
            let age = (now - r.start) as f32;
            (0.0..LOCK_DURATION).contains(&age)
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, ui: &Ui, rect: Rect, status: &Status, now: f64, dt: f32, reduced: bool) {
        let p = ui.painter();
        panel(p, rect);
        let left = format!("{:.1}%", status.left.deadzone * 100.0);
        let right = format!("{:.1}%", status.right.deadzone * 100.0);
        let dz = if left == right {
            format!("DEADZONE {left}")
        } else {
            format!("DEADZONE L {left}  R {right}")
        };
        let content = panel_header(
            p,
            rect,
            "STICK STAGE",
            Some("offset = learned center"),
            Some((&dz, TEXT_DIM)),
        );

        self.update(status, dt, reduced);
        self.clear_finished_ripples(now);

        let gap = 18.0;
        let col_w = ((content.width() - gap) * 0.5).max(80.0);
        // subtle column divider
        let mid_x = content.left() + col_w + gap * 0.5;
        p.line_segment(
            [
                Pos2::new(mid_x, content.top() + 8.0),
                Pos2::new(mid_x, content.bottom() - 8.0),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(0x1C, 0x24, 0x2E)),
        );

        for i in 0..2 {
            let col = Rect::from_min_size(
                Pos2::new(content.left() + i as f32 * (col_w + gap), content.top()),
                Vec2::new(col_w, content.height()),
            );
            let stick = if i == 0 { &status.left } else { &status.right };
            self.draw_column(p, col, i, stick, now, reduced);
        }
    }

    fn draw_column(
        &self,
        p: &egui::Painter,
        col: Rect,
        idx: usize,
        stick: &Stick,
        now: f64,
        reduced: bool,
    ) {
        let anim = &self.anim[idx];
        let label = if idx == 0 {
            "LEFT STICK"
        } else {
            "RIGHT STICK"
        };
        p.text(
            Pos2::new(col.left(), col.top() + 9.0),
            Align2::LEFT_CENTER,
            label,
            font_medium(12.0),
            TEXT,
        );

        // A learned hardware offset can coexist with perfectly centered output.
        let pill_rect = Rect::from_center_size(
            Pos2::new(col.right() - 48.0, col.top() + 9.0),
            Vec2::new(96.0, 21.0),
        );
        let fg = mix(GREEN, TEXT_DIM, anim.activity);
        p.rect_filled(pill_rect, 11.0, alpha(fg, 0.09));
        p.rect_stroke(pill_rect, 11.0, Stroke::new(1.0_f32, alpha(fg, 0.4)));
        let (icon, text) = if deflected(stick) {
            (Icon::Motion, "Deflected")
        } else {
            (Icon::Check, "Centered")
        };
        let tw = p
            .layout_no_wrap(text.to_owned(), font_medium(11.5), fg)
            .size()
            .x;
        let total = 12.0 + 5.0 + tw;
        let start = pill_rect.center().x - total * 0.5;
        icons::paint(
            p,
            Rect::from_center_size(
                Pos2::new(start + 6.0, pill_rect.center().y),
                Vec2::splat(12.0),
            ),
            icon,
            fg,
            1.6,
        );
        p.text(
            Pos2::new(start + 17.0, pill_rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font_medium(11.5),
            fg,
        );

        // Budget space for a full-throw dot *outside* the rim. The entire
        // radius remains usable right up to 100% deflection.
        let scope = Rect::from_min_max(
            col.min + Vec2::new(0.0, 21.0),
            col.max - Vec2::new(0.0, 54.0),
        );
        let radius = (scope.width().min(scope.height()) * 0.5 - 7.0).clamp(10.0, 132.0);
        let c = scope.center();

        // Scope shell.
        p.circle_filled(c, radius, WELL);
        // A faint radial lift in the middle of the well.
        p.circle_filled(c, radius * 0.72, Color32::from_rgb(0x09, 0x0D, 0x12));
        p.circle_filled(c, radius * 0.42, Color32::from_rgb(0x0B, 0x10, 0x16));
        p.circle_stroke(c, radius, Stroke::new(1.3_f32, STROKE_STRONG));
        p.circle_stroke(
            c,
            radius - 1.5,
            Stroke::new(1.0_f32, Color32::from_white_alpha(7)),
        );
        // crosshair
        let cross = mix(STROKE_STRONG, TEXT_DIM, 0.25);
        p.line_segment(
            [
                Pos2::new(c.x - radius + 3.0, c.y),
                Pos2::new(c.x + radius - 3.0, c.y),
            ],
            Stroke::new(1.0_f32, cross),
        );
        p.line_segment(
            [
                Pos2::new(c.x, c.y - radius + 3.0),
                Pos2::new(c.x, c.y + radius - 3.0),
            ],
            Stroke::new(1.0_f32, cross),
        );
        // mid ring
        p.circle_stroke(c, radius * 0.5, Stroke::new(1.0_f32, STROKE));

        // Deadzone is applied to the recentered axes. Keep it to scale,
        // even when the default 8% ring is just five points in radius.
        let dzr = anim.dz.value.clamp(0.0, 1.0) * radius;
        if dzr > 0.0 {
            p.circle_filled(c, dzr, alpha(TEXT_DIM, 0.08));
            p.circle_stroke(c, dzr, Stroke::new(1.25_f32, alpha(TEXT_DIM, 0.9)));
        }

        // Amber cardinal ticks just inside the range ring.
        for dir in [
            Vec2::new(0.0, -1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(-1.0, 0.0),
        ] {
            p.line_segment(
                [c + dir * (radius - 3.0), c + dir * (radius - 13.0)],
                Stroke::new(2.2_f32, AMBER),
            );
        }

        let map = |x: f32, y: f32| -> Pos2 {
            let v = Vec2::new(x, -y);
            c + v * (radius / v.length().max(1.0))
        };
        let raw_pt = map(anim.raw[0].value, anim.raw[1].value);
        let out_pt = map(anim.out[0].value, anim.out[1].value);
        let center_pt = map(anim.center[0].value, anim.center[1].value);

        // Dashed amber correction tether from raw to corrected output.
        if (raw_pt - out_pt).length() > 2.0 {
            p.extend(Shape::dashed_line(
                &[raw_pt, out_pt],
                (1.4, alpha(AMBER, 0.85)),
                4.0,
                3.5,
            ));
        }

        // The lock originates at the newly learned position even if the
        // previous center marker is still settling.
        if !reduced {
            let lock = map(stick.center[0] as f32, stick.center[1] as f32);
            for ri in self.ripples.iter().filter(|r| r.stick == idx) {
                let age = (now - ri.start) as f32;
                let prog = age / LOCK_DURATION;
                let eased = motion::ease_out_cubic(prog);
                let rr = radius * (0.18 + 0.66 * eased);
                let a = (1.0 - prog).powi(2) * 0.85;
                p.circle_stroke(
                    lock,
                    rr,
                    Stroke::new(2.4 * (1.0 - prog) + 0.6, alpha(GREEN, a)),
                );
                p.circle_filled(lock, rr * 0.98, alpha(GREEN, a * 0.05));
            }
        }

        // Concentric marks are readable even when both reports are zero.
        let raw_r = (radius * 0.05).clamp(3.2, 6.0);
        p.circle_filled(out_pt, raw_r * 2.6, alpha(GREEN, 0.09));
        p.circle_filled(out_pt, raw_r * 1.6, alpha(GREEN, 0.13));
        p.circle_stroke(raw_pt, raw_r, Stroke::new(1.45_f32, SKY));
        p.circle_filled(out_pt, raw_r * 0.62, GREEN);
        offset_mark(p, center_pt, raw_r + 4.0, 3.5);

        let half = (col.width() * 0.5).min(125.0);
        for (row, (label, axes, color)) in [
            ("OUT", stick.out, GREEN),
            ("RAW", stick.raw, SKY),
            ("OFFSET", stick.center, AMBER),
        ]
        .into_iter()
        .enumerate()
        {
            let y = scope.bottom() + 9.0 + row as f32 * 18.0;
            let key = Pos2::new(c.x - half + 5.0, y);
            match row {
                0 => {
                    p.circle_filled(key, 3.25, GREEN);
                }
                1 => {
                    p.circle_stroke(key, 3.25, Stroke::new(1.4_f32, SKY));
                }
                _ => offset_mark(p, key, 1.5, 2.5),
            }
            p.text(
                key + Vec2::new(11.0, 0.0),
                Align2::LEFT_CENTER,
                label,
                mono_medium(11.0),
                color,
            );
            p.text(
                Pos2::new(c.x + half, y),
                Align2::RIGHT_CENTER,
                format_axes(axes),
                mono_medium(11.5),
                if row == 0 { TEXT } else { TEXT_DIM },
            );
        }
    }
}

fn offset_mark(p: &egui::Painter, at: Pos2, inner: f32, length: f32) {
    for dir in [Vec2::X, -Vec2::X, Vec2::Y, -Vec2::Y] {
        p.line_segment(
            [at + dir * inner, at + dir * (inner + length)],
            Stroke::new(1.6_f32, AMBER),
        );
    }
}

fn deflected(stick: &Stick) -> bool {
    stick.out.iter().any(|v| v.abs() >= 0.0005)
}

fn format_axes(axes: [f64; 2]) -> String {
    let percent = |v: f64| {
        if v.abs() < 0.0005 {
            "   0.0%".to_owned()
        } else {
            format!("{:+6.1}%", v * 100.0)
        }
    };
    format!("X {}   Y {}", percent(axes[0]), percent(axes[1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(stage: &mut StickStage, status: &Status) -> egui::FullOutput {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(506.0, 281.0));
                stage.draw(ui, rect, status, 10.0, 0.001, false);
            });
        })
    }

    #[test]
    fn sampled_axes_and_activity_do_not_wait_for_the_springs() {
        let mut stage = StickStage::new();
        let mut status = Status::default();
        stage.update(&status, 0.016, false);
        status.left.raw = [1.0, -0.124];
        status.left.out = [0.937, -0.0001];
        status.right.center = [-0.062, 0.011];
        status.left.deadzone = 0.08;
        status.right.deadzone = 0.125;
        let frame = paint(&mut stage, &status);
        assert!(
            stage.anim[0].out[0].value < 0.5,
            "dot should still be moving"
        );
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(
                    t.galley
                        .text()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            })
            .collect();
        for expected in [
            "X +100.0% Y -12.4%",
            "X +93.7% Y 0.0%",
            "X -6.2% Y +1.1%",
            "Deflected",
            "Centered",
            "8.0%",
            "12.5%",
        ] {
            assert!(
                labels.iter().any(|s| s.contains(expected)),
                "{expected} missing from {labels:?}"
            );
        }
    }

    #[test]
    fn near_full_deflection_still_moves_and_default_deadzone_clears_the_dots() {
        let mut status = Status::default();
        status.left.raw = [0.96, 0.0];
        status.left.deadzone = 0.08;
        status.right.deadzone = 0.08;
        let frame = paint(&mut StickStage::new(), &status);
        let circles = frame.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Circle(c) => Some(c),
            _ => None,
        });
        let shell = circles
            .clone()
            .filter(|c| c.fill == WELL)
            .max_by(|a, b| a.radius.total_cmp(&b.radius))
            .unwrap();
        let radius = shell.radius;
        let raw = circles.clone().find(|c| c.stroke.color == SKY).unwrap();
        let left_x = 506.0 - shell.center.x;
        assert!((raw.center.x - left_x - radius * 0.96).abs() < 0.1);
        let idle_out = circles
            .clone()
            .find(|c| c.center == shell.center && c.fill == GREEN)
            .unwrap();
        let idle_raw = circles
            .clone()
            .find(|c| c.center == shell.center && c.stroke.color == SKY)
            .unwrap();
        assert!(idle_out.radius < idle_raw.radius);
        assert!(idle_raw.radius + idle_raw.stroke.width * 0.5 < radius * 0.08);
    }

    #[test]
    fn lock_ripple_starts_at_the_learned_position() {
        let mut status = Status::default();
        status.left.center = [0.12, -0.08];
        let mut stage = StickStage::new();
        stage.trigger_lock(0, 10.0);
        let frame = paint(&mut stage, &status);
        let circles = frame.shapes.iter().filter_map(|s| match &s.shape {
            Shape::Circle(c) if c.center.x < 253.0 => Some(c),
            _ => None,
        });
        let shell = circles
            .clone()
            .max_by(|a, b| a.radius.total_cmp(&b.radius))
            .unwrap();
        let ripple = circles.clone().find(|c| c.stroke.width > 2.5).unwrap();
        let expected = shell.center + Vec2::new(0.12, 0.08) * shell.radius;
        assert!(ripple.center.distance(expected) < 0.1);
    }
}
