// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-73f7c04a998cf0a2

//! Standby states: brand-ring radar for startup grace, controller-missing
//! and engine-offline. Never conflates the two failure conditions.

use eframe::egui::{self, Align2, Color32, Mesh, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::icons::Icon;
use crate::motion;
use crate::theme::*;
use crate::widgets::{self, ButtonStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StandbyKind {
    Connecting,
    Waiting,
    Offline,
}

pub struct Standby {
    pub last_copy_at: Option<f64>,
}

impl Standby {
    pub fn new() -> Self {
        Self { last_copy_at: None }
    }

    /// Draw the standby view and return true when the command chip was
    /// copied this frame.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        kind: StandbyKind,
        time: f64,
        dt: f32,
        reduced: bool,
    ) -> bool {
        let p = ui.painter().clone();
        let cx = rect.center().x;
        let col_w = (rect.width() - 80.0).clamp(300.0, 620.0);

        // Layout is centered as one calm column.
        let radar_cy = rect.center().y - 94.0;
        let radar_c = Pos2::new(cx, radar_cy);
        self.draw_radar(&p, radar_c, time, reduced);

        let mut y = radar_cy + 108.0;
        let (eyebrow, eyebrow_col, dot_col) = match kind {
            StandbyKind::Connecting => ("CONNECTING", TEXT_FAINT, AMBER),
            StandbyKind::Waiting => ("ENGINE ONLINE / WAITING", TEXT_FAINT, GREEN),
            StandbyKind::Offline => ("ENGINE OFFLINE", TEXT_FAINT, RED),
        };
        // Eyebrow with breathing status dot (only while waiting/offline).
        let ew = p
            .layout_no_wrap(eyebrow.to_owned(), mono_medium(9.5), eyebrow_col)
            .size()
            .x;
        let start = cx - (ew + 21.0) * 0.5;
        let breath = if kind == StandbyKind::Waiting || kind == StandbyKind::Offline || kind == StandbyKind::Connecting {
            motion::breathe(time as f32, reduced)
        } else {
            1.0
        };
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

        let (heading, body, hint, command): (&str, &[&str], &[&str], Option<&str>) = match kind {
            StandbyKind::Connecting => (
                "Looking for the fix engine",
                &[
                    "Checking the local status endpoint on 127.0.0.1:8477.",
                    "This window reconnects by itself.",
                ],
                &[],
                None,
            ),
            StandbyKind::Waiting => {
                #[cfg(windows)]
                {
                    (
                        "Controller not detected",
                        &[
                            "The fix engine is online and watching for a controller.",
                            "Power it on: Settings > Bluetooth > Add device.",
                        ],
                        &[
                            "If it is paired to your phone, disconnect it there first -",
                            "a controller talks to only one device at a time. Or plug in USB.",
                        ],
                        None,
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
                        &[
                            "The dashboard appears here within a second of it connecting.",
                        ],
                        None,
                    )
                }
            }
            StandbyKind::Offline => {
                #[cfg(windows)]
                {
                    (
                        "Engine offline",
                        &[
                            "The local fix engine is not responding on 127.0.0.1:8477.",
                            "Start RestZero again to bring the engine and dashboard back:",
                        ],
                        &[
                            "Closing the console stops the engine. Keep this window open -",
                            "it retries every second while the engine is offline.",
                        ],
                        Some("restzero.exe"),
                    )
                }
                #[cfg(not(windows))]
                {
                    (
                        "Engine offline",
                        &[
                            "The local fix engine is not responding on 127.0.0.1:8477.",
                            "Start it, then this window reconnects automatically:",
                        ],
                        &[
                            "Keep this window open - it retries every second while offline.",
                        ],
                        Some("sudo ./scripts/start.sh"),
                    )
                }
            }
        };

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

        let mut copied = false;
        if let Some(cmd) = command {
            y += 8.0;
            let chip_h = 40.0;
            let font = mono_medium(11.5);
            let tw = p.layout_no_wrap(cmd.to_owned(), font.clone(), TEXT).size().x;
            let chip_w = (tw + 82.0).min(col_w);
            let chip = Rect::from_min_size(Pos2::new(cx - chip_w * 0.5, y), Vec2::new(chip_w, chip_h));
            p.rect_filled(chip, 10.0, RAISED);
            p.rect_stroke(chip, 10.0, Stroke::new(1.0_f32, STROKE_STRONG));
            p.rect_stroke(
                chip.shrink(1.0),
                9.0,
                Stroke::new(1.0_f32, Color32::from_white_alpha(8)),
            );
            p.text(
                Pos2::new(chip.left() + 16.0, chip.center().y),
                Align2::LEFT_CENTER,
                cmd,
                font,
                TEXT,
            );
            // tiny divider before the copy action
            p.line_segment(
                [
                    Pos2::new(chip.right() - 44.0, chip.top() + 8.0),
                    Pos2::new(chip.right() - 44.0, chip.bottom() - 8.0),
                ],
                Stroke::new(1.0_f32, STROKE),
            );
            let copy_rect = Rect::from_min_size(
                Pos2::new(chip.right() - 38.0, chip.top() + 5.0),
                Vec2::new(32.0, chip_h - 10.0),
            );
            let recently_copied = self
                .last_copy_at
                .is_some_and(|t| time - t < 1.4);
            let resp = widgets::button(
                ui,
                copy_rect,
                "copy-command",
                "",
                Some(if recently_copied {
                    Icon::Check
                } else {
                    Icon::Copy
                }),
                ButtonStyle::Ghost,
                true,
                reduced,
            )
            .on_hover_text(if recently_copied {
                "Copied"
            } else {
                "Copy command"
            });
            if resp.clicked() {
                ui.ctx().copy_text(cmd.to_owned());
                self.last_copy_at = Some(time);
                copied = true;
            }
            let _ = dt;
            y += chip_h + 14.0;
        } else {
            y += 6.0;
        }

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
        copied
    }

    fn draw_radar(&self, p: &egui::Painter, c: Pos2, time: f64, reduced: bool) {
        let r_total = 76.0;
        let r_ring = 54.0;
        let r_inner = 47.0;

        // soft halo + outer bezel
        p.circle_filled(c, r_total + 18.0, alpha(GREEN, 0.045));
        p.circle_filled(c, r_total + 8.0, alpha(GREEN, 0.05));
        p.circle_filled(c, r_total, Color32::from_rgb(0x0A, 0x0F, 0x14));
        p.circle_stroke(c, r_total, Stroke::new(1.2_f32, STROKE_STRONG));
        p.circle_stroke(c, r_total - 1.5, Stroke::new(1.0_f32, Color32::from_white_alpha(8)));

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
                [
                    c + dir * (r_ring + 9.0),
                    c + dir * (r_ring + 17.0),
                ],
                Stroke::new(3.4_f32, AMBER),
            );
        }
        p.circle_filled(c, 7.0, Color32::from_rgb(0x0A, 0x0F, 0x14));
        p.circle_filled(c, 5.2, AMBER);
    }
}
