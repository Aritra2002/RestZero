// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-07e95bb7ead47cea

//! Drift history panel: two lanes (X/Y), auto-scaled around zero with
//! hysteresis, corrected solid traces vs raw dashed traces, recenter
//! markers and live playhead dots.

use std::collections::VecDeque;

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::theme::*;
use crate::widgets::{chip, panel};

/// The graph stores `HISTORY` samples at the 30 Hz poll rate (60 seconds).
pub const HISTORY: usize = 60 * 30;
const SCALE_STEPS: [f32; 3] = [0.25, 0.50, 1.00];

#[derive(Debug, Clone, Copy)]
pub struct GraphScale {
    /// Currently selected scale step (target of the animation).
    pub target: f32,
    /// Animated displayed scale.
    pub shown: f32,
}

impl Default for GraphScale {
    fn default() -> Self {
        Self {
            target: 0.25,
            shown: 0.25,
        }
    }
}

impl GraphScale {
    fn next_up(step: f32) -> f32 {
        for s in SCALE_STEPS {
            if s > step + 1e-5 {
                return s;
            }
        }
        *SCALE_STEPS.last().unwrap()
    }

    fn next_down(step: f32) -> f32 {
        let mut lower = SCALE_STEPS[0];
        for s in SCALE_STEPS {
            if s < step - 1e-5 {
                lower = s;
            }
        }
        lower
    }

    /// Update the target step using hysteresis so the scale does not hunt,
    /// then animate the displayed scale over ~0.28 s.
    pub fn update(&mut self, dt: f32, peak: f32, reduced: bool) {
        let mut t = self.target;
        // Step up when data approaches the current ceiling (92 %).
        while t < 1.0 && peak > t * 0.92 {
            t = Self::next_up(t);
        }
        // Step down only when comfortably below the next lower step
        // (60 % of the lower bound → clear gap from the up threshold).
        while t > 0.25 {
            let lower = Self::next_down(t);
            if peak < lower * 0.60 {
                t = lower;
            } else {
                break;
            }
        }
        self.target = t;
        if reduced {
            self.shown = t;
        } else {
            self.shown = crate::motion::transition(self.shown, t, dt, 0.28, false);
        }
    }

    pub fn label(&self) -> String {
        format!("±{:.2}", self.target)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RecenterMarker {
    /// Absolute history sample index when the center changed.
    pub abs_index: u64,
    /// 0 = left stick, 1 = right stick.
    pub stick: usize,
    /// UI clock (seconds) when the event happened.
    pub at_time: f64,
}

pub struct HistoryPanel {
    pub scale: GraphScale,
}

impl HistoryPanel {
    pub fn new() -> Self {
        Self {
            scale: GraphScale::default(),
        }
    }

    pub fn reset(&mut self) {
        self.scale = GraphScale::default();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        history: &VecDeque<[f64; 8]>,
        total_samples: u64,
        show_l: &mut bool,
        show_r: &mut bool,
        markers: &[RecenterMarker],
        now: f64,
        dt: f32,
        reduced: bool,
    ) {
        let p = ui.painter().clone();
        panel(&p, rect);
        let inner = rect.shrink2(Vec2::new(18.0, 15.0));
        p.text(
            Pos2::new(inner.left(), inner.top()),
            Align2::LEFT_TOP,
            "DRIFT HISTORY",
            mono_medium(10.0),
            TEXT_FAINT,
        );

        // Header controls, right-to-left: R chip, L chip, scale badge.
        let chip_w = 38.0;
        let chip_h = 22.0;
        let y = inner.top() - 3.0;
        let r_rect = Rect::from_min_size(Pos2::new(inner.right() - chip_w, y), Vec2::new(chip_w, chip_h));
        let l_rect = Rect::from_min_size(
            Pos2::new(r_rect.left() - 6.0 - chip_w, y),
            Vec2::new(chip_w, chip_h),
        );
        let scale_txt = self.scale.label();
        let scale_font = mono_medium(9.5);
        let scale_w = p
            .layout_no_wrap(scale_txt.clone(), scale_font.clone(), TEXT_FAINT)
            .size()
            .x
            + 18.0;
        let scale_rect = Rect::from_min_size(
            Pos2::new(l_rect.left() - 10.0 - scale_w, y),
            Vec2::new(scale_w, chip_h),
        );
        p.rect_filled(scale_rect, 8.0, WELL);
        p.rect_stroke(scale_rect, 8.0, Stroke::new(1.0_f32, STROKE));
        p.text(
            scale_rect.center(),
            Align2::CENTER_CENTER,
            scale_txt,
            scale_font,
            TEXT_DIM,
        );

        if chip(
            ui,
            l_rect,
            "graph-l",
            "L",
            *show_l,
            Some(SKY),
            reduced,
        )
        .on_hover_text("Toggle left stick trace")
        .clicked()
        {
            *show_l = !*show_l;
        }
        if chip(
            ui,
            r_rect,
            "graph-r",
            "R",
            *show_r,
            Some(GREEN),
            reduced,
        )
        .on_hover_text("Toggle right stick trace")
        .clicked()
        {
            *show_r = !*show_r;
        }

        let graph = Rect::from_min_max(
            Pos2::new(inner.left(), inner.top() + 26.0),
            Pos2::new(inner.right(), inner.bottom()),
        );
        inset_graph(&p, graph);
        let stage = graph.shrink2(Vec2::new(10.0, 8.0));
        let plot_bottom = stage.bottom() - 14.0;

        // Peak across every visible series drives the auto-scale.
        let mut peak = 0.0f32;
        for s in history.iter() {
            if *show_l {
                for idx in [0usize, 2, 4, 6] {
                    peak = peak.max(s[idx].abs() as f32);
                }
            }
            if *show_r {
                for idx in [1usize, 3, 5, 7] {
                    peak = peak.max(s[idx].abs() as f32);
                }
            }
        }
        self.scale.update(dt, peak, reduced);

        let lane_gap = 8.0;
        let lane_h = ((plot_bottom - stage.top() - lane_gap) * 0.5).max(24.0);
        let label_w = 36.0;
        let plot_x0 = stage.left() + label_w;
        let plot_w = (stage.right() - plot_x0).max(20.0);
        let lanes = [
            Rect::from_min_size(
                Pos2::new(stage.left(), stage.top()),
                Vec2::new(stage.width(), lane_h),
            ),
            Rect::from_min_size(
                Pos2::new(stage.left(), stage.top() + lane_h + lane_gap),
                Vec2::new(stage.width(), lane_h),
            ),
        ];
        let plot = Rect::from_min_max(
            Pos2::new(plot_x0, stage.top()),
            Pos2::new(plot_x0 + plot_w, stage.top() + lane_h * 2.0 + lane_gap),
        );

        // Grid + lane labels.
        for (li, lane) in lanes.iter().enumerate() {
            let mid = lane.center().y;
            let half = (lane.height() * 0.5 - 3.0).max(4.0);
            let y_at = |frac: f32| mid - frac * half;
            // horizontal grid: ±0.5 and zero
            for (frac, col, dash) in [
                (-0.5f32, Color32::from_rgb(0x17, 0x1F, 0x29), true),
                (0.5, Color32::from_rgb(0x17, 0x1F, 0x29), true),
                (0.0, Color32::from_rgb(0x2A, 0x36, 0x45), false),
            ] {
                let yline = y_at(frac);
                let seg = [Pos2::new(plot.left(), yline), Pos2::new(plot.right(), yline)];
                if dash {
                    p.extend(Shape::dashed_line(
                        &seg,
                        (1.0, col),
                        3.0,
                        5.0,
                    ));
                } else {
                    p.line_segment(seg, Stroke::new(1.0_f32, col));
                }
            }
            // vertical time grid
            for k in 1..4 {
                let x = plot.left() + plot.width() * k as f32 / 4.0;
                p.extend(Shape::dashed_line(
                    &[
                        Pos2::new(x, lane.top() + 2.0),
                        Pos2::new(x, lane.bottom() - 2.0),
                    ],
                    (1.0, Color32::from_rgb(0x13, 0x19, 0x21)),
                    2.0,
                    6.0,
                ));
            }
            // lane label
            p.text(
                Pos2::new(lane.left() + label_w * 0.5, mid - 6.0),
                Align2::CENTER_CENTER,
                if li == 0 { "X" } else { "Y" },
                mono_bold(11.0),
                TEXT_DIM,
            );
            p.text(
                Pos2::new(lane.left() + label_w * 0.5, mid + 8.0),
                Align2::CENTER_CENTER,
                if li == 0 { "L/R" } else { "U/D" },
                mono(8.0),
                TEXT_FAINT,
            );
        }

        // Time labels along the bottom of the inset well.
        p.text(
            Pos2::new(plot.left(), stage.bottom()),
            Align2::LEFT_BOTTOM,
            "60s",
            mono(8.5),
            TEXT_FAINT,
        );
        p.text(
            Pos2::new(plot.right(), stage.bottom()),
            Align2::RIGHT_BOTTOM,
            "now",
            mono(8.5),
            TEXT_FAINT,
        );

        if history.is_empty() {
            p.text(
                Pos2::new(plot.center().x, plot.center().y),
                Align2::CENTER_CENTER,
                "Waiting for live controller data",
                font(11.5),
                TEXT_FAINT,
            );
            return;
        }

        let len = history.len() as u64;
        let base = total_samples.saturating_sub(len);
        let latest = total_samples.saturating_sub(1);
        // The live playhead is always anchored to the right edge; older
        // samples slide left across the 60 s window.
        let x_at = |abs_idx: u64| -> f32 {
            let rel = latest.saturating_sub(abs_idx);
            (plot.right() - plot.width() * (rel as f32 / (HISTORY - 1) as f32))
                .max(plot.left())
        };
        let scale = self.scale.shown.max(0.25);

        // Recenter event markers fade over ~3 s.
        for m in markers {
            let age = (now - m.at_time) as f32;
            if !(0.0..3.0).contains(&age) {
                continue;
            }
            if m.abs_index < base {
                continue;
            }
            let fade = 1.0 - age / 3.0;
            if fade <= 0.0 {
                continue;
            }
            let x = x_at(m.abs_index).clamp(plot.left(), plot.right());
            let color = if m.stick == 0 { SKY } else { GREEN };
            p.line_segment(
                [
                    Pos2::new(x, lanes[0].top() + 4.0),
                    Pos2::new(x, lanes[1].bottom() - 4.0),
                ],
                Stroke::new(1.2_f32, alpha(color, 0.35 * fade)),
            );
            // small diamond at the top of the graph
            let top = Pos2::new(x, lanes[0].top() + 5.0);
            let d = 3.2;
            p.add(Shape::convex_polygon(
                vec![
                    top + Vec2::new(0.0, -d),
                    top + Vec2::new(d, 0.0),
                    top + Vec2::new(0.0, d),
                    top + Vec2::new(-d, 0.0),
                ],
                alpha(color, 0.85 * fade),
                Stroke::NONE,
            ));
        }

        if !*show_l && !*show_r {
            p.text(
                Pos2::new(plot.center().x, plot.center().y),
                Align2::CENTER_CENTER,
                "Left and right traces hidden",
                font(11.0),
                TEXT_FAINT,
            );
            return;
        }

        // Traces. Order: raw dashed (muted), then corrected solid.
        for (li, lane) in lanes.iter().enumerate() {
            let mid = lane.center().y;
            let half = (lane.height() * 0.5 - 3.0).max(4.0);
            let y_at = |v: f64| -> f32 {
                let norm = (v as f32 / scale).clamp(-1.06, 1.06);
                mid - norm * half
            };
            for pass in 0..2u32 {
                for series in 0..2usize {
                    let visible = if series == 0 { *show_l } else { *show_r };
                    if !visible {
                        continue;
                    }
                    let color = if series == 0 { SKY } else { GREEN };
                    let idx = if li == 0 {
                        if pass == 0 {
                            2 + series
                        } else {
                            series
                        }
                    } else if pass == 0 {
                        6 + series
                    } else {
                        4 + series
                    };
                    let len = history.len();
                    let pts: Vec<Pos2> = history
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let age = (len - 1 - i) as f32;
                            Pos2::new(
                                plot.right() - plot.width() * (age / (HISTORY - 1) as f32),
                                y_at(s[idx]),
                            )
                        })
                        .collect();
                    if pts.len() < 2 {
                        // Single sample still gets its playhead dot below.
                        continue;
                    }
                    if pass == 0 {
                        p.extend(Shape::dashed_line(
                            &pts,
                            (1.2, alpha(color, 0.45)),
                            5.0,
                            4.0,
                        ));
                    } else {
                        p.add(Shape::line(pts.clone(), Stroke::new(1.9_f32, color)));
                        let last = *pts.last().unwrap();
                        p.circle_filled(last, 9.0, alpha(color, 0.10));
                        p.circle_filled(last, 5.5, alpha(color, 0.20));
                        p.circle_filled(last, 3.0, color);
                    }
                }
            }
            // For a one-sample history, draw the solid playhead dot so it
            // is visibly alive as soon as the first frame arrives.
            if history.len() == 1 {
                for series in 0..2usize {
                    let visible = if series == 0 { *show_l } else { *show_r };
                    if !visible {
                        continue;
                    }
                    let color = if series == 0 { SKY } else { GREEN };
                    let idx = if li == 0 { series } else { 4 + series };
                    let v = history[0][idx];
                    let x = plot.right();
                    let y = y_at(v);
                    p.circle_filled(Pos2::new(x, y), 5.0, alpha(color, 0.20));
                    p.circle_filled(Pos2::new(x, y), 2.6, color);
                }
            }
        }
    }
}

fn inset_graph(p: &egui::Painter, rect: Rect) {
    p.rect_filled(rect, RADIUS_INSET, WELL);
    p.rect_stroke(
        rect,
        RADIUS_INSET,
        Stroke::new(1.0_f32, Color32::from_rgb(0x1A, 0x22, 0x2C)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_steps_up_and_down_with_hysteresis() {
        let mut s = GraphScale::default();
        // Small drift stays at 0.25.
        for _ in 0..60 {
            s.update(1.0 / 60.0, 0.15, false);
        }
        assert_eq!(s.target, 0.25);
        // Crossing 92 % of 0.25 steps to 0.5 (then 1.0 only when needed).
        for _ in 0..60 {
            s.update(1.0 / 60.0, 0.24, false);
        }
        assert_eq!(s.target, 0.5);
        assert!((s.shown - 0.5).abs() < 0.02, "shown = {}", s.shown);

        // Between 0.15 and 0.30 the 0.5 step is sticky (hysteresis).
        for _ in 0..120 {
            s.update(1.0 / 60.0, 0.20, false);
        }
        assert_eq!(s.target, 0.5);
        // Dropping well below 60 % of 0.25 (0.15) steps back down.
        for _ in 0..180 {
            s.update(1.0 / 60.0, 0.10, false);
        }
        assert_eq!(s.target, 0.25);
        assert!((s.shown - 0.25).abs() < 0.02, "shown = {}", s.shown);
    }

    #[test]
    fn peak_reaches_full_scale_and_reduced_motion_snaps() {
        let mut s = GraphScale::default();
        s.update(1.0 / 60.0, 0.70, true);
        assert_eq!(s.target, 1.0);
        assert_eq!(s.shown, 1.0);
        assert_eq!(s.label(), "±1.00");
    }
}
