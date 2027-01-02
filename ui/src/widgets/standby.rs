// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-73f7c04a998cf0a2

//! Standby states: brand-ring radar for startup grace, controller-missing
//! and engine-offline. Never conflates the two failure conditions.

use eframe::egui::{self, Align2, Color32, Mesh, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::motion;
use crate::theme::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyKind {
    Connecting,
    Waiting,
    Offline,
    Pinned,
}

impl StandbyKind {
    pub fn draw(self, ui: &mut Ui, rect: Rect, time: f64, reduced: bool) {
        let p = ui.painter().clone();
        let cx = rect.center().x;

        // Layout is centered as one calm column.
        let radar_cy = rect.center().y - 94.0;
        let radar_c = Pos2::new(cx, radar_cy);
        Self::draw_radar(&p, radar_c, time, reduced);

        let mut y = radar_cy + 108.0;
        let (eyebrow, eyebrow_col, dot_col) = match self {
            StandbyKind::Connecting => ("CONNECTING", TEXT_FAINT, AMBER),
            StandbyKind::Waiting => ("ENGINE ONLINE / WAITING", TEXT_FAINT, GREEN),
            StandbyKind::Offline => ("ENGINE OFFLINE", TEXT_FAINT, RED),
            StandbyKind::Pinned => ("WAITING FOR SELECTED CONTROLLER", TEXT_FAINT, AMBER),
        };
        // Eyebrow with breathing status dot (only while waiting/offline).
        let ew = p
            .layout_no_wrap(eyebrow.to_owned(), mono_medium(9.5), eyebrow_col)
            .size()
            .x;
        let start = cx - (ew + 21.0) * 0.5;
        let breath = motion::breathe(time as f32, reduced);
        p.circle_filled(
            Pos2::new(start + 6.0, y),
            3.0,
            alpha(dot_col, 0.35 + 0.65 * breath),
        );
        p.text(
            Pos2::new(start + 18.0, y),
            Align2::LEFT_CENTER,
            eyebrow,
            mono_medium(9.5),
            eyebrow_col,
        );
        y += 22.0;

        let (heading, body, hint): (&str, &[&str], &[&str]) = match self {
            StandbyKind::Connecting => (
                "Starting the controller engine",
                &[
                    "Checking for controllers and virtual output.",
                    "The dashboard connects automatically.",
                ],
                &[],
            ),
            StandbyKind::Waiting => {
                #[cfg(windows)]
                {
                    (
                        "Controller not detected",
                        &[
                            "The fix engine is online and watching for a controller.",
                            "Connect it by USB or use Settings > Bluetooth > Add device.",
                        ],
                        &[
                            "Use XInput mode if your controller has a mode switch.",
                            "If it is connected to another device, disconnect it there first.",
                        ],
                    )
                }
                #[cfg(not(windows))]
                {
                    (
                        "Controller not detected",
                        &[
                            "The fix engine is online and watching for a controller.",
                            "Connect it by USB or pair it over Bluetooth.",
                        ],
                        &["The dashboard opens automatically when the controller connects."],
                    )
                }
            }
            StandbyKind::Pinned => (
                "Controller disconnected",
                &[
                    "Reconnect the selected controller or pick another one above.",
                    "Your saved profiles will be ready when it returns.",
                ],
                &[],
            ),
            StandbyKind::Offline => (
                "Engine offline",
                &[
                    "RestZero cannot confirm controller output.",
                    "If the engine has stopped, quit and reopen RestZero.",
                ],
                &[],
            ),
        };

        ui.interact(rect, ui.make_persistent_id("standby"), egui::Sense::hover())
            .widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Label,
                    true,
                    format!("{heading}. {} {}", body.join(" "), hint.join(" ")),
                )
            });
        p.text(
            Pos2::new(cx, y),
            Align2::CENTER_TOP,
            heading,
            font_bold(23.0),
            TEXT,
        );
        y += 36.0;
        for line in body {
            p.text(
                Pos2::new(cx, y),
                Align2::CENTER_TOP,
                *line,
                font(12.5),
                TEXT_DIM,
            );
            y += 19.0;
        }

        y += 6.0;
        for line in hint {
            p.text(
                Pos2::new(cx, y),
                Align2::CENTER_TOP,
                *line,
                font(11.0),
                TEXT_FAINT,
            );
            y += 17.0;
        }
    }

    fn draw_radar(p: &egui::Painter, c: Pos2, time: f64, reduced: bool) {
        let r_total = 76.0;
        let r_ring = 54.0;
        let r_inner = 47.0;

        // soft halo + outer bezel
        p.circle_filled(c, r_total + 18.0, alpha(GREEN, 0.045));
        p.circle_filled(c, r_total + 8.0, alpha(GREEN, 0.05));
        p.circle_filled(c, r_total, Color32::from_rgb(0x0A, 0x0F, 0x14));
        p.circle_stroke(c, r_total, Stroke::new(1.2_f32, STROKE_STRONG));
        p.circle_stroke(
            c,
            r_total - 1.5,
            Stroke::new(1.0_f32, Color32::from_white_alpha(8)),
        );

        // radar well inside the brand ring
        p.circle_filled(c, r_inner, WELL);
        for frac in [0.34f32, 0.67] {
            p.circle_stroke(
                c,
                r_inner * frac,
                Stroke::new(1.0_f32, Color32::from_rgb(0x14, 0x1C, 0x24)),
            );
        }
        p.line_segment(
            [
                Pos2::new(c.x - r_inner + 2.0, c.y),
                Pos2::new(c.x + r_inner - 2.0, c.y),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(0x16, 0x1F, 0x28)),
        );
        p.line_segment(
            [
                Pos2::new(c.x, c.y - r_inner + 2.0),
                Pos2::new(c.x, c.y + r_inner - 2.0),
            ],
            Stroke::new(1.0_f32, Color32::from_rgb(0x16, 0x1F, 0x28)),
        );

        // radar sweep: trailing wedge + leading radial line
        let angle = if reduced {
            0.65f32
        } else {
            (time as f32 * 1.35) % std::f32::consts::TAU
        };
        let sweep = 1.25f32;
        let mut mesh = Mesh::default();
        mesh.colored_vertex(c, alpha(GREEN, 0.10));
        let segments = 20usize;
        for k in 0..=segments {
            let frac = k as f32 / segments as f32;
            let ang = angle - frac * sweep;
            let a = (1.0 - frac).powi(2) * 0.24;
            mesh.colored_vertex(
                c + Vec2::new(ang.cos(), ang.sin()) * r_inner,
                alpha(GREEN, a),
            );
        }
        for k in 0..segments {
            mesh.add_triangle(0, 1 + k as u32, 2 + k as u32);
        }
        p.add(Shape::mesh(mesh));
        let dir = Vec2::new(angle.cos(), angle.sin()) * (r_inner - 2.0);
        p.line_segment([c, c + dir], Stroke::new(1.7_f32, alpha(GREEN, 0.85)));
        p.circle_filled(c + dir, 2.2, alpha(GREEN, 0.95));

        // Brand ring (green) + amber cardinal ticks + centre dot.
        p.circle_stroke(c, r_ring, Stroke::new(6.5_f32, GREEN));
        for dir in [
            Vec2::new(0.0, -1.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(-1.0, 0.0),
        ] {
            p.line_segment(
                [c + dir * (r_ring + 9.0), c + dir * (r_ring + 17.0)],
                Stroke::new(3.4_f32, AMBER),
            );
        }
        p.circle_filled(c, 7.0, Color32::from_rgb(0x0A, 0x0F, 0x14));
        p.circle_filled(c, 5.2, AMBER);
    }
}
