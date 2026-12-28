// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-593b0b0ed7487886

//! Stick Stage hero panel: two large scopes with raw/output dots, learned
//! centre ring, correction tether, state pill, readouts and lock ripples.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::api::{Status, Stick};
use crate::icons::{self, Icon};
use crate::motion::{self, Spring};
use crate::theme::*;
use crate::widgets::{inset, panel, panel_header};

const OMEGA: f32 = 48.0;

#[derive(Debug, Clone)]
struct StickAnim {
    raw: [Spring; 2],
    out: [Spring; 2],
    center: [Spring; 2],
    dz: Spring,
    pill: f32,
    initialized: bool,
}

impl Default for StickAnim {
    fn default() -> Self {
        Self {
            raw: [Spring::default(); 2],
            out: [Spring::default(); 2],
            center: [Spring::default(); 2],
            dz: Spring::new(0.08),
            pill: 0.0,
            initialized: false,
        }
    }
}

impl StickAnim {
    fn update(&mut self, s: &Stick, dt: f32, reduced: bool) {
        if !self.initialized || reduced {
            for i in 0..2 {
                self.raw[i].snap(s.raw[i] as f32);
                self.out[i].snap(s.out[i] as f32);
                self.center[i].snap(s.center[i] as f32);
            }
            self.dz.snap(s.deadzone as f32);
            let correcting = s.center[0].abs() > 0.01 || s.center[1].abs() > 0.01;
            self.pill = if correcting { 1.0 } else { 0.0 };
            self.initialized = true;
            return;
        }
        for i in 0..2 {
            self.raw[i].step(dt, s.raw[i] as f32, OMEGA);
            self.out[i].step(dt, s.out[i] as f32, OMEGA);
            self.center[i].step(dt, s.center[i] as f32, 38.0);
        }
        self.dz.step(dt, s.deadzone as f32, 38.0);
        let correcting = if s.center[0].abs() > 0.01 || s.center[1].abs() > 0.01 {
            1.0
        } else {
            0.0
        };
        self.pill = motion::transition(self.pill, correcting, dt, 0.30, false);
    }
}

#[derive(Debug, Clone, Copy)]
struct Ripple {
    stick: usize,
    start: f64,
}

pub struct StickStage {
    anim: [StickAnim; 2],
    ripples: Vec<Ripple>,
}

impl StickStage {
    pub fn new() -> Self {
        Self {
            anim: [StickAnim::default(), StickAnim::default()],
            ripples: Vec::new(),
        }
    }

    /// Used when the dashboard leaves the connected state so the next
    /// connection snaps to fresh values instead of sliding from stale ones.
    pub fn reset(&mut self) {
        self.anim = [StickAnim::default(), StickAnim::default()];
        self.ripples.clear();
    }

    /// Start the ~450 ms calibration lock ripple for one stuck.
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
            age >= 0.0 && age < 0.45
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &Ui,
        rect: Rect,
        status: &Status,
        now: f64,
        dt: f32,
        reduced: bool,
    ) {
        let p = ui.painter();
        panel(p, rect);
        let dz = if (status.left.deadzone - status.right.deadzone).abs() > 1e-4 {
            format!("DZ {:.3} / {:.3}", status.left.deadzone, status.right.deadzone)
        } else {
            format!("DZ {:.3}", status.left.deadzone)
        };
        let content = panel_header(p, rect, "STICK STAGE", Some("live centering"), Some((&dz, TEXT_FAINT)));

        self.anim[0].update(&status.left, dt, reduced);
        self.anim[1].update(&status.right, dt, reduced);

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
            self.draw_column(p, col, i, stick, &self.anim[i], now, reduced);
        }
        self.clear_finished_ripples(now);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_column(
        &self,
        p: &egui::Painter,
        col: Rect,
        idx: usize,
        stick: &Stick,
        anim: &StickAnim,
        now: f64,
        reduced: bool,
    ) {
        let label = if idx == 0 { "LEFT STICK" } else { "RIGHT STICK" };
        p.text(
            Pos2::new(col.left(), col.top()),
            Align2::LEFT_TOP,
            label,
            font_medium(12.0),
            TEXT,
        );
        p.text(
            Pos2::new(col.left() + 82.0, col.top() + 1.0),
            Align2::LEFT_TOP,
            if idx == 0 { "L" } else { "R" },
            mono_medium(9.5),
            TEXT_FAINT,
        );

        // State pill transitions over ~300 ms between Centered and Correcting.
        let pill_rect = Rect::from_min_size(
            Pos2::new(col.right() - 106.0, col.top() - 3.0),
            Vec2::new(106.0, 22.0),
        );
        let t = anim.pill.clamp(0.0, 1.0);
        let fill = mix(
            Color32::from_rgba_unmultiplied(0x4F, 0xE0, 0x8D, 22),
            Color32::from_rgba_unmultiplied(0xF0, 0xA0, 0x4B, 26),
            t,
        );
        let edge = mix(alpha(GREEN, 0.38), alpha(AMBER, 0.46), t);
        let fg = mix(GREEN, AMBER, t);
        p.rect_filled(pill_rect, 11.0, fill);
        p.rect_stroke(pill_rect, 11.0, Stroke::new(1.0_f32, edge));
        let (icon, text) = if t < 0.5 {
            (Icon::Check, "Centered")
        } else {
            (Icon::Alert, "Correcting")
        };
        let tw = p
            .layout_no_wrap(text.to_owned(), font_medium(10.5), fg)
            .size()
            .x;
        let total = 12.0 + 5.0 + tw;
        let start = pill_rect.center().x - total * 0.5;
        icons::paint(
            p,
            Rect::from_center_size(Pos2::new(start + 6.0, pill_rect.center().y), Vec2::splat(12.0)),
            icon,
            fg,
            1.6,
        );
        p.text(
            Pos2::new(start + 17.0, pill_rect.center().y),
            Align2::LEFT_CENTER,
            text,
            font_medium(10.5),
            fg,
        );

        // Laid out to fit both the default 1120x720 and minimum 960x640 sizes.
        let top_h = 22.0;
        let readout_h = 48.0;
        let scope_top = col.top() + top_h + 2.0;
        let avail_h = (col.height() - top_h - readout_h - 4.0).max(100.0);
        let radius = ((col_w_half(col.width()) - 4.0).min(avail_h * 0.5 - 2.0)).clamp(54.0, 132.0);
        let c = Pos2::new(col.center().x, scope_top + avail_h * 0.5);

        // Scope shell.
        p.circle_filled(c, radius, WELL);
        // A faint radial lift in the middle of the well.
        p.circle_filled(c, radius * 0.72, Color32::from_rgb(0x09, 0x0D, 0x12));
        p.circle_filled(c, radius * 0.42, Color32::from_rgb(0x0B, 0x10, 0x16));
        p.circle_stroke(c, radius, Stroke::new(1.3_f32, STROKE_STRONG));
        p.circle_stroke(c, radius - 1.5, Stroke::new(1.0_f32, Color32::from_white_alpha(7)));
        // crosshair
        let cross = Color32::from_rgb(0x1B, 0x24, 0x2F);
        p.line_segment(
            [Pos2::new(c.x - radius + 3.0, c.y), Pos2::new(c.x + radius - 3.0, c.y)],
            Stroke::new(1.0_f32, cross),
        );
        p.line_segment(
            [Pos2::new(c.x, c.y - radius + 3.0), Pos2::new(c.x, c.y + radius - 3.0)],
            Stroke::new(1.0_f32, cross),
        );
        // mid ring
        p.circle_stroke(c, radius * 0.5, Stroke::new(1.0_f32, Color32::from_rgb(0x12, 0x18, 0x21)));

        // Deadzone ring (dashed).
        let dzr = (anim.dz.value * radius).max(2.0);
        let pts: Vec<Pos2> = (0..49)
            .map(|i| {
                let a = i as f32 / 48.0 * std::f32::consts::TAU;
                c + Vec2::new(a.cos(), a.sin()) * dzr
            })
            .collect();
        p.extend(Shape::dashed_line(&pts, (1.0, Color32::from_rgb(0x3C, 0x4A, 0x5C)), 4.0, 4.0));

        // Amber cardinal ticks just inside the range ring.
        for dir in [
            Vec2::new(0.0, -1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(-1.0, 0.0),
        ] {
            p.line_segment(
                [
                    c + dir * (radius - 3.0),
                    c + dir * (radius - 13.0),
                ],
                Stroke::new(2.2_f32, AMBER),
            );
        }

        let map = |x: f32, y: f32| -> Pos2 {
            let v = Vec2::new(x, -y) * radius;
            let len = v.length();
            let max_len = (radius - 7.0).max(0.0);
            let v = if len > max_len && len > 0.0 { v * (max_len / len) } else { v };
            c + v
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

        // Raw hollow dot (sky = data series).
        p.circle_filled(raw_pt, 5.4, WELL);
        p.circle_stroke(raw_pt, 5.4, Stroke::new(1.8_f32, SKY));

        // Output solid dot with a soft green halo.
        p.circle_filled(out_pt, 14.0, alpha(GREEN, 0.09));
        p.circle_filled(out_pt, 9.0, alpha(GREEN, 0.16));
        p.circle_filled(out_pt, 5.8, GREEN);
        p.circle_filled(out_pt + Vec2::new(-1.5, -1.6), 1.6, Color32::from_white_alpha(100));

        // Learned centre ring last so it stays visible when raw rests on it.
        p.circle_stroke(center_pt, 8.6, Stroke::new(1.5_f32, alpha(AMBER, 0.92)));
        p.circle_filled(center_pt, 1.4, AMBER);

        // Lock ripple (~450 ms) on center change.
        if !reduced {
            for ri in self.ripples.iter().filter(|r| r.stick == idx) {
                let age = (now - ri.start) as f32;
                if !(0.0..0.45).contains(&age) {
                    continue;
                }
                let prog = age / 0.45;
                let eased = motion::ease_out_cubic(prog);
                let rr = radius * (0.18 + 0.66 * eased);
                let a = (1.0 - prog).powi(2) * 0.85;
                p.circle_stroke(c, rr, Stroke::new(2.4 * (1.0 - prog) + 0.6, alpha(GREEN, a)));
                p.circle_filled(c, rr * 0.98, alpha(GREEN, a * 0.05));
            }
        }

        // Readouts: OUT primary, RAW secondary.
        let out_y = col.bottom() - readout_h + 6.0;
        p.text(
            Pos2::new(col.left(), out_y),
            Align2::LEFT_CENTER,
            "OUT",
            mono_medium(9.5),
            GREEN,
        );
        p.text(
            Pos2::new(col.left() + 34.0, out_y),
            Align2::LEFT_CENTER,
            format_axes(anim.out[0].value, anim.out[1].value),
            mono_medium(12.5),
            TEXT,
        );
        p.text(
            Pos2::new(col.left(), out_y + 19.0),
            Align2::LEFT_CENTER,
            "RAW",
            mono_medium(9.5),
            TEXT_FAINT,
        );
        p.text(
            Pos2::new(col.left() + 34.0, out_y + 19.0),
            Align2::LEFT_CENTER,
            format_axes(anim.raw[0].value, anim.raw[1].value),
            mono(10.5),
            TEXT_DIM,
        );
        let _ = stick;
    }
}

fn col_w_half(w: f32) -> f32 {
    w * 0.5
}

fn fmt_axis(v: f32) -> String {
    if v.abs() < 0.0005 {
        "0.000".to_string()
    } else {
        format!("{v:+.3}")
    }
}

fn format_axes(x: f32, y: f32) -> String {
    format!("{}  {}", fmt_axis(x), fmt_axis(y))
}

/// Also used by the standby copy for a consistent inset style.
pub fn draw_empty_inset(p: &egui::Painter, rect: Rect) {
    inset(p, rect);
}
