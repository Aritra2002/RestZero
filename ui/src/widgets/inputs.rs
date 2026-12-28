// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-544475765aafda15

//! Controller inputs panel: schematic gamepad layout (shoulders, D-pad
//! cross, face diamond, Back/Start, L3/R3) with tactile press/release
//! animation, replacing the old 7x2 lamp grid.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Stroke, Ui, Vec2};

use crate::icons::{self, Icon};
use crate::motion;
use crate::theme::*;
use crate::widgets::{inset, panel, panel_header};

const BTN_UP: usize = 0;
const BTN_DOWN: usize = 1;
const BTN_LEFT: usize = 2;
const BTN_RIGHT: usize = 3;
const BTN_START: usize = 4;
const BTN_BACK: usize = 5;
const BTN_L3: usize = 6;
const BTN_R3: usize = 7;
const BTN_LB: usize = 8;
const BTN_RB: usize = 9;
const BTN_A: usize = 10;
const BTN_B: usize = 11;
const BTN_X: usize = 12;
const BTN_Y: usize = 13;

const MASKS: [u32; 14] = [
    0x0001, 0x0002, 0x0004, 0x0008, 0x0010, 0x0020, 0x0040, 0x0080, 0x0100, 0x0200,
    0x1000, 0x2000, 0x4000, 0x8000,
];

const DARK: Color32 = Color32::from_rgb(0x05, 0x14, 0x0B);

pub struct Inputs {
    anim: [f32; 14],
}

impl Inputs {
    pub fn new() -> Self {
        Self { anim: [0.0; 14] }
    }

    pub fn reset(&mut self) {
        self.anim = [0.0; 14];
    }

    pub fn draw(&mut self, ui: &Ui, rect: Rect, bits: u32, dt: f32, reduced: bool) {
        let p = ui.painter().clone();
        panel(&p, rect);
        let down = bits.count_ones();
        let (cnt, col) = if down > 0 {
            (format!("{down} DOWN"), GREEN)
        } else {
            ("IDLE".to_string(), TEXT_FAINT)
        };
        let content = panel_header(&p, rect, "INPUTS", Some("controller layout"), Some((&cnt, col)));
        for i in 0..14 {
            let target = if bits & MASKS[i] != 0 { 1.0 } else { 0.0 };
            self.anim[i] = motion::lamp_amount(self.anim[i], dt, target, reduced);
        }

        let stage = content;
        inset(&p, stage);
        let inner = stage.shrink2(Vec2::new(12.0, 9.0));
        let top_h = 20.0;
        let top_y = inner.top() + 1.0;

        // Shoulders: LB / RB.
        let shoulder_w = 70.0_f32.min(inner.width() * 0.19);
        let lb = Rect::from_min_size(Pos2::new(inner.left() + 4.0, top_y), Vec2::new(shoulder_w, top_h));
        let rb = Rect::from_min_size(
            Pos2::new(inner.right() - 4.0 - shoulder_w, top_y),
            Vec2::new(shoulder_w, top_h),
        );
        self.draw_pill(&p, lb, self.anim[BTN_LB], "LB", mono_medium(9.5), 1.0);
        self.draw_pill(&p, rb, self.anim[BTN_RB], "RB", mono_medium(9.5), 1.0);

        // Back / Start centered in the top row.
        let sys_w = 50.0_f32.min((inner.width() * 0.22).max(38.0));
        let sys_gap = 8.0;
        let sys_total = sys_w * 2.0 + sys_gap;
        let sys_x = inner.center().x - sys_total * 0.5;
        let back = Rect::from_min_size(Pos2::new(sys_x, top_y), Vec2::new(sys_w, top_h));
        let start = Rect::from_min_size(
            Pos2::new(sys_x + sys_w + sys_gap, top_y),
            Vec2::new(sys_w, top_h),
        );
        self.draw_pill(&p, back, self.anim[BTN_BACK], "BACK", mono_medium(8.0), 1.0);
        self.draw_pill(&p, start, self.anim[BTN_START], "START", mono_medium(8.0), 1.0);

        // Lower region: D-pad cross (left), L3/R3 (middle), face diamond (right).
        let lower_top = top_y + top_h + 4.0;
        let lower = Rect::from_min_max(
            Pos2::new(inner.left(), lower_top),
            Pos2::new(inner.right(), inner.bottom()),
        );
        let cy = lower.center().y;
        let side_margin = (inner.width() * 0.17).clamp(52.0, 78.0);
        let dpad_c = Pos2::new(inner.left() + side_margin, cy);
        let face_c = Pos2::new(inner.right() - side_margin, cy);

        // D-pad arms.
        let arm = 17.0_f32.min((lower.height() * 0.34).max(13.0));
        let step = arm * 0.92;
        let arms = [
            (BTN_UP, Vec2::new(0.0, -step), 0.0f32),
            (BTN_DOWN, Vec2::new(0.0, step), std::f32::consts::PI),
            (BTN_LEFT, Vec2::new(-step, 0.0), -std::f32::consts::FRAC_PI_2),
            (BTN_RIGHT, Vec2::new(step, 0.0), std::f32::consts::FRAC_PI_2),
        ];
        for (idx, off, angle) in arms {
            let center = dpad_c + off;
            let anim = self.anim[idx];
            let size = arm * (1.0 - 0.07 * anim);
            let r = Rect::from_center_size(center, Vec2::splat(size));
            if anim > 0.01 {
                p.rect_filled(r.expand(4.0), 7.0, alpha(GREEN, 0.10 * anim));
            }
            let fill = mix(RAISED, GREEN, anim);
            let stroke = mix(STROKE, alpha(GREEN, 0.8), anim);
            let fg = mix(TEXT_DIM, DARK, anim);
            p.rect_filled(r, 5.0, fill);
            p.rect_stroke(r, 5.0, Stroke::new(1.0_f32, stroke));
            icons::paint_rotated(
                &p,
                Rect::from_center_size(center, Vec2::splat(11.0)),
                Icon::ArrowUp,
                fg,
                1.5,
                angle,
            );
        }
        // Recessed centre peg so the cross reads as one D-pad.
        let peg = 7.0;
        p.circle_filled(dpad_c, peg * 0.9, Color32::from_rgb(0x0E, 0x13, 0x19));
        p.circle_stroke(dpad_c, peg * 0.9, Stroke::new(1.0_f32, Color32::from_rgb(0x1A, 0x22, 0x2C)));

        // Face buttons diamond: Y top, B right, A bottom, X left.
        let face_step = 17.0_f32.min((lower.height() * 0.30).max(13.0));
        let face_r = 11.0_f32.min((face_step * 0.64).max(8.5));
        let faces = [
            (BTN_Y, Vec2::new(0.0, -face_step), "Y"),
            (BTN_B, Vec2::new(face_step, 0.0), "B"),
            (BTN_A, Vec2::new(0.0, face_step), "A"),
            (BTN_X, Vec2::new(-face_step, 0.0), "X"),
        ];
        for (idx, off, label) in faces {
            let center = face_c + off;
            let anim = self.anim[idx];
            let rad = face_r * (1.0 - 0.07 * anim);
            if anim > 0.01 {
                p.circle_filled(center, rad + 5.0, alpha(GREEN, 0.11 * anim));
            }
            let fill = mix(RAISED, GREEN, anim);
            let stroke = mix(STROKE, alpha(GREEN, 0.8), anim);
            let fg = mix(TEXT_DIM, DARK, anim);
            p.circle_filled(center, rad, fill);
            p.circle_stroke(center, rad, Stroke::new(1.0_f32, stroke));
            p.text(center, Align2::CENTER_CENTER, label, font_bold(10.0), fg);
        }

        // Stick clicks L3 / R3 in the middle of the lower region.
        let click_w = 44.0_f32.min((inner.width() * 0.14).max(34.0));
        let click_h = 20.0;
        let gap = 8.0;
        let total = click_w * 2.0 + gap;
        let lx = inner.center().x - total * 0.5;
        let l3 = Rect::from_center_size(Pos2::new(lx + click_w * 0.5, cy), Vec2::new(click_w, click_h));
        let r3 = Rect::from_center_size(
            Pos2::new(lx + click_w + gap + click_w * 0.5, cy),
            Vec2::new(click_w, click_h),
        );
        self.draw_pill(&p, l3, self.anim[BTN_L3], "L3", mono_medium(9.5), 1.0);
        self.draw_pill(&p, r3, self.anim[BTN_R3], "R3", mono_medium(9.5), 1.0);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pill(
        &self,
        p: &egui::Painter,
        rect: Rect,
        anim: f32,
        label: &str,
        font: eframe::egui::FontId,
        _scale: f32,
    ) {
        let r = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.06 * anim));
        if anim > 0.01 {
            p.rect_filled(r.expand(4.0), 12.0, alpha(GREEN, 0.10 * anim));
        }
        let fill = mix(RAISED, GREEN, anim);
        let stroke = mix(STROKE, alpha(GREEN, 0.8), anim);
        let fg = mix(TEXT_DIM, DARK, anim);
        p.rect_filled(r, 10.0, fill);
        p.rect_stroke(r, 10.0, Stroke::new(1.0_f32, stroke));
        p.text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    }
}
