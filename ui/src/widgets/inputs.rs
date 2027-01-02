// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-544475765aafda15

//! Live gamepad layout. A solid green button is down; a sky outline marks
//! a recent tap that has already ended, even between rendered frames.

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Stroke, Ui, Vec2};

use crate::api::Status;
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
    0x0001, 0x0002, 0x0004, 0x0008, 0x0010, 0x0020, 0x0040, 0x0080, 0x0100, 0x0200, 0x1000, 0x2000,
    0x4000, 0x8000,
];

const DARK: Color32 = Color32::from_rgb(0x05, 0x14, 0x0B);

#[derive(Clone, Copy)]
struct Lamp {
    fill: Color32,
    edge: Color32,
    fg: Color32,
    press: f32,
}

impl Lamp {
    fn scale(self) -> f32 {
        1.0 - 0.06 * self.press
    }

    fn rect(self, p: &egui::Painter, center: Pos2, size: Vec2, radius: f32) {
        let r = Rect::from_center_size(center, size * self.scale());
        if self.press > 0.01 {
            p.rect_filled(r.expand(3.0), radius + 3.0, alpha(GREEN, 0.10 * self.press));
        }
        p.rect(r, radius, self.fill, Stroke::new(1.0_f32, self.edge));
    }
}

#[derive(Default)]
pub struct Inputs {
    anim: [f32; 14],
}

impl Inputs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.anim = [0.0; 14];
    }

    pub fn draw(&mut self, ui: &Ui, rect: Rect, s: &Status, dt: f32, reduced: bool) {
        let supported = s.button_mask();
        let bits = s.buttons.unwrap_or_default() & supported;
        let recent = s.recent_buttons & supported;
        let p = ui.painter();
        panel(p, rect);
        let stage = panel_header(p, rect, "INPUTS", Some("controller layout"), None);
        let mut down = 0;
        let mut released = 0;
        let lamps: [Lamp; 14] = std::array::from_fn(|i| {
            let held = bits & MASKS[i] != 0;
            let target = if held { 1.0 } else { 0.0 };
            let amount = motion::lamp_amount(self.anim[i], dt, target, reduced);
            self.anim[i] = amount;
            // State changes immediately; the press depth and glow ease out.
            let (fill, edge, fg) = if held {
                down += 1;
                (mix(RAISED, GREEN, 0.75 + 0.25 * amount), GREEN, DARK)
            } else if recent & MASKS[i] != 0 {
                released += 1;
                (mix(RAISED, SKY, 0.12), SKY, SKY)
            } else {
                (RAISED, STROKE_STRONG, TEXT_DIM)
            };
            Lamp {
                fill,
                edge,
                fg,
                press: if reduced { 0.0 } else { amount },
            }
        });

        let mut at = Pos2::new(stage.right(), rect.top() + 21.5);
        if down > 0 {
            let count = p.text(
                at,
                Align2::RIGHT_CENTER,
                format!("{down} DOWN"),
                mono_medium(11.0),
                GREEN,
            );
            at.x = count.left() - 14.0;
        }
        if released > 0 {
            p.text(
                at,
                Align2::RIGHT_CENTER,
                format!("{released} RECENT"),
                mono_medium(11.0),
                SKY,
            );
        } else if down == 0 {
            p.text(
                at,
                Align2::RIGHT_CENTER,
                "IDLE",
                mono_medium(11.0),
                TEXT_DIM,
            );
        }

        inset(p, stage);
        let inner = stage.shrink2(Vec2::new(10.0, 9.0));
        let top = inner.top() + 11.0;
        let lower = Rect::from_min_max(Pos2::new(inner.left(), top + 17.0), inner.max);
        let cy = lower.center().y;
        let margin = (inner.width() * 0.17).min(85.0);
        let dpad_c = Pos2::new(inner.left() + margin, cy);
        let face_c = Pos2::new(inner.right() - margin, cy);

        // Align each shoulder with the controls beneath it.
        let shoulder = (inner.width() * 0.20).min(72.0);
        let width = (inner.width() * 0.17).min(56.0);
        let left = inner.center().x - width * 0.5 - 5.0;
        let right = inner.center().x + width * 0.5 + 5.0;
        for (idx, label, x, y, w) in [
            (BTN_LB, "LB", dpad_c.x, top, shoulder),
            (BTN_RB, "RB", face_c.x, top, shoulder),
            (BTN_BACK, "BACK", left, top, width),
            (BTN_START, "START", right, top, width),
            (BTN_L3, "L3", left, cy, width - 6.0),
            (BTN_R3, "R3", right, cy, width - 6.0),
        ] {
            if supported & MASKS[idx] == 0 {
                continue;
            }
            let center = Pos2::new(x, y);
            lamps[idx].rect(p, center, Vec2::new(w, 22.0), 11.0);
            p.text(
                center,
                Align2::CENTER_CENTER,
                label,
                mono_medium(11.0),
                lamps[idx].fg,
            );
        }

        // D-pad arms.
        let arm = (lower.height() / 3.45).clamp(13.0, 20.0);
        let step = arm + 1.0;
        let arms = [
            (BTN_UP, Vec2::new(0.0, -step), 0.0f32),
            (BTN_DOWN, Vec2::new(0.0, step), std::f32::consts::PI),
            (
                BTN_LEFT,
                Vec2::new(-step, 0.0),
                -std::f32::consts::FRAC_PI_2,
            ),
            (BTN_RIGHT, Vec2::new(step, 0.0), std::f32::consts::FRAC_PI_2),
        ];
        for (idx, off, angle) in arms {
            if supported & MASKS[idx] == 0 {
                continue;
            }
            let center = dpad_c + off;
            lamps[idx].rect(p, center, Vec2::splat(arm), 5.0);
            icons::paint_rotated(
                p,
                Rect::from_center_size(center, Vec2::splat(15.0)),
                Icon::ArrowUp,
                lamps[idx].fg,
                1.5,
                angle,
            );
        }
        // Recessed centre peg so the cross reads as one D-pad.
        if supported & 0x000f != 0 {
            p.circle(dpad_c, arm * 0.37, PANEL, Stroke::new(1.0_f32, STROKE));
        }

        // Face buttons diamond: Y top, B right, A bottom, X left.
        let face_step = (lower.height() * 0.28).clamp(13.0, 20.0);
        let face_r = face_step * 0.58;
        let faces = [
            (BTN_Y, Vec2::new(0.0, -face_step), "Y"),
            (BTN_B, Vec2::new(face_step, 0.0), "B"),
            (BTN_A, Vec2::new(0.0, face_step), "A"),
            (BTN_X, Vec2::new(-face_step, 0.0), "X"),
        ];
        for (idx, off, label) in faces {
            if supported & MASKS[idx] == 0 {
                continue;
            }
            let center = face_c + off;
            let lamp = lamps[idx];
            let rad = face_r * lamp.scale();
            if lamp.press > 0.01 {
                p.circle_filled(center, rad + 4.0, alpha(GREEN, 0.11 * lamp.press));
            }
            p.circle(center, rad, lamp.fill, Stroke::new(1.0_f32, lamp.edge));
            p.text(
                center,
                Align2::CENTER_CENTER,
                label,
                font_bold(11.5),
                lamp.fg,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paint(bits: u32, recent: u32) -> egui::FullOutput {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(382.0, 168.0));
                let s = Status {
                    buttons: Some(bits),
                    recent_buttons: recent,
                    ..Default::default()
                };
                Inputs::new().draw(ui, rect, &s, 0.016, true);
            });
        })
    }

    #[test]
    fn reduced_motion_keeps_face_dpad_and_pill_sizes_fixed() {
        let sizes = |frame: egui::FullOutput, color| {
            frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Circle(c) if c.fill == color => Some(Vec2::splat(2.0 * c.radius)),
                    egui::Shape::Rect(r) if r.fill == color => Some(r.rect.size()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let idle = sizes(paint(0, 0), RAISED);
        let held = sizes(paint(0xf3ff, 0), GREEN);
        assert_eq!(idle.len(), 14);
        assert_eq!(idle, held);
    }

    #[test]
    fn recent_taps_are_outlined_and_never_double_count_held_buttons() {
        // RB currently held; RB, A and Up were all pressed recently.
        let frame = paint(0x0200, 0x1201);
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text()),
                _ => None,
            })
            .collect();
        assert!(labels.contains(&"1 DOWN"));
        assert!(labels.contains(&"2 RECENT"));
        assert!(frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Circle(c) if c.stroke.color == SKY)));
        assert!(frame
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == SKY)));
        let released = paint(0, 0x1000);
        assert!(!released
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains("DOWN"))));
    }
}
