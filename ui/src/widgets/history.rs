// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-07e95bb7ead47cea

//! Sixty seconds of drift, in two lanes. Color distinguishes raw and
//! output; a solid or dashed stroke identifies the stick in both lanes.

use std::collections::VecDeque;

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Shape, Stroke, Ui, Vec2};

use crate::theme::*;
use crate::widgets::{button, chip, inset, panel, ButtonStyle};

/// Capacity hint for a 30 Hz caller. Only timestamps determine position.
pub const HISTORY: usize = 60 * 30;
const WINDOW_SECONDS: f64 = 60.0;
// Allow scheduling jitter, but never draw or inspect through an outage.
const MAX_GAP: f64 = 0.25;
const SCALE_STEPS: [f32; 3] = [0.25, 0.50, 1.00];

/// Each axis has four channels: L out, R out, L raw, R raw. X precedes Y.
type Sample = (f64, [f64; 8]);
const SIGNALS: [(usize, &str, Color32); 2] = [(2, "RAW", SKY), (0, "OUT", GREEN)];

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
        // Keep a new peak on screen while easing the remaining headroom.
        self.shown = crate::motion::transition(self.shown, t, dt, 0.28, reduced).max(peak.min(1.0));
    }

    pub fn label(&self) -> String {
        format!("±{:.2}", self.shown)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RecenterMarker {
    /// 0 = left stick, 1 = right stick.
    pub stick: usize,
    /// UI clock (seconds) when the event happened.
    pub at_time: f64,
}

struct Snapshot {
    end: f64,
    samples: VecDeque<Sample>,
    markers: Vec<RecenterMarker>,
}

#[derive(Default)]
pub struct HistoryPanel {
    pub scale: GraphScale,
    paused: Option<Snapshot>,
}

impl HistoryPanel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        history: &VecDeque<(f64, [f64; 8])>,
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
        let title_y = inner.top() + 9.0;
        p.text(
            Pos2::new(inner.left(), title_y),
            Align2::LEFT_CENTER,
            "DRIFT HISTORY",
            mono_medium(11.0),
            TEXT_DIM,
        );
        let pause = Rect::from_center_size(
            Pos2::new(inner.right() - 38.0, title_y),
            Vec2::new(76.0, 26.0),
        );
        let action = if self.paused.is_some() {
            "Resume"
        } else {
            "Pause"
        };
        let pause_clicked = button(
            ui,
            pause,
            "history-pause",
            action,
            None,
            ButtonStyle::Ghost,
            true,
            reduced,
        )
        .clicked();
        if pause_clicked {
            // Only pause takes a copy. The controller's rolling buffer keeps
            // collecting reports and can be replaced or pruned independently.
            self.paused = self.paused.is_none().then(|| Snapshot {
                end: now,
                samples: history.clone(),
                markers: markers.to_vec(),
            });
        }

        let previous = [*show_l, *show_r];
        legend(ui, inner, show_l, show_r, reduced);
        let visible = [*show_l, *show_r];
        let paused = self.paused.is_some();
        let (end, history, markers) = match &self.paused {
            Some(s) => (s.end, &s.samples, s.markers.as_slice()),
            None => (now, history, markers),
        };
        let samples: Vec<_> = history
            .iter()
            .filter(|(t, _)| (0.0..=WINDOW_SECONDS).contains(&(end - t)))
            .collect();
        // The report received on the click frame belongs to the snapshot too.
        // Once paused, rescale only in response to a visibility change.
        if !paused || pause_clicked || visible != previous {
            let mut peak = 0.0_f32;
            for (_, channels) in &samples {
                for (i, v) in channels.iter().enumerate() {
                    if visible[i % 2] {
                        peak = peak.max(v.abs() as f32);
                    }
                }
            }
            self.scale
                .update(dt, peak, reduced || (paused && visible != previous));
        }
        let scale_rect = Rect::from_center_size(
            Pos2::new(pause.left() - 40.0, title_y),
            Vec2::new(60.0, 24.0),
        );
        p.rect(scale_rect, 8.0, WELL, Stroke::new(1.0_f32, STROKE));
        p.text(
            scale_rect.center(),
            Align2::CENTER_CENTER,
            self.scale.label(),
            mono_medium(11.5),
            TEXT_DIM,
        );

        let well = Rect::from_min_max(inner.min + Vec2::new(0.0, 62.0), inner.max);
        inset(&p, well);
        let plot = Plot {
            rect: Rect::from_min_max(
                well.min + Vec2::new(55.0, 9.0),
                well.max - Vec2::new(10.0, 28.0),
            ),
            end,
            scale: self.scale.shown,
            visible,
        };
        plot.grid(&p, paused);
        if !visible.contains(&true) || samples.is_empty() {
            let message = if !visible.contains(&true) {
                "Select Left or Right to show a trace"
            } else if paused {
                "No samples in this snapshot"
            } else {
                "Waiting for live controller data"
            };
            p.text(
                plot.rect.center(),
                Align2::CENTER_CENTER,
                message,
                font(12.0),
                TEXT_DIM,
            );
            return;
        }
        plot.markers(&p, markers, reduced);
        plot.traces(&p, &samples);
        plot.inspect(ui, &samples, paused);
    }
}

fn legend(ui: &mut Ui, inner: Rect, show_l: &mut bool, show_r: &mut bool, reduced: bool) {
    let p = ui.painter().clone();
    let y = inner.top() + 41.0;
    for (i, (base, label, color)) in SIGNALS.into_iter().enumerate() {
        let at = Pos2::new(inner.left() + 5.0 + i as f32 * 62.0, y);
        signal_dot(&p, at, base);
        p.text(
            at + Vec2::new(11.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            mono_medium(11.5),
            color,
        );
    }
    for (stick, (label, active)) in [("Left", show_l), ("Right", show_r)]
        .into_iter()
        .enumerate()
    {
        let x = inner.right() - 27.0 - (1 - stick) as f32 * 99.0;
        let r = Rect::from_center_size(Pos2::new(x, y), Vec2::new(54.0, 24.0));
        if chip(ui, r, label, label, *active, None, reduced)
            .on_hover_text(format!("Toggle {label} stick traces"))
            .clicked()
        {
            *active = !*active;
        }
        let swatch = [Pos2::new(r.left() - 34.0, y), Pos2::new(r.left() - 8.0, y)];
        let color = if *active { TEXT } else { TEXT_FAINT };
        stick_line(&p, swatch, stick, Stroke::new(1.8_f32, color));
    }
}

fn signal_dot(p: &egui::Painter, at: Pos2, base: usize) {
    if base == 0 {
        p.circle_filled(at, 2.6, GREEN);
    } else {
        p.circle_stroke(at, 4.1, Stroke::new(1.4_f32, SKY));
    }
}

fn stick_line(p: &egui::Painter, line: [Pos2; 2], stick: usize, stroke: Stroke) {
    if stick == 0 {
        p.line_segment(line, stroke);
    } else {
        p.extend(Shape::dashed_line(&line, stroke, 6.0, 4.0));
    }
}

/// The grid, traces, calibration events and pointer use a single time base.
struct Plot {
    rect: Rect,
    end: f64,
    scale: f32,
    visible: [bool; 2],
}

impl Plot {
    fn x(&self, time: f64) -> f32 {
        self.rect.right() - self.rect.width() * ((self.end - time) / WINDOW_SECONDS) as f32
    }

    fn y(&self, axis: usize, value: f32) -> f32 {
        let height = self.rect.height() * 0.5;
        let zero = self.rect.top() + (axis as f32 + 0.5) * height;
        zero - (value / self.scale).clamp(-1.0, 1.0) * (height * 0.5 - 9.0)
    }

    fn grid(&self, p: &egui::Painter, paused: bool) {
        let end_label = if paused { "paused" } else { "now" };
        for (age, text, align) in [
            (60.0, "−60s", Align2::LEFT_CENTER),
            (45.0, "−45s", Align2::CENTER_CENTER),
            (30.0, "−30s", Align2::CENTER_CENTER),
            (15.0, "−15s", Align2::CENTER_CENTER),
            (0.0, end_label, Align2::RIGHT_CENTER),
        ] {
            let x = self.x(self.end - age);
            p.text(
                Pos2::new(x, self.rect.bottom() + 12.0),
                align,
                text,
                mono(11.0),
                TEXT_DIM,
            );
            for axis in 0..2 {
                let top = self.y(axis, self.scale);
                let bottom = self.y(axis, -self.scale);
                p.line_segment(
                    [Pos2::new(x, top), Pos2::new(x, bottom)],
                    Stroke::new(1.0_f32, STROKE),
                );
            }
        }
        let left = self.rect.left();
        for (axis, name) in ["X", "Y"].into_iter().enumerate() {
            p.text(
                Pos2::new(left - 44.0, self.y(axis, 0.0)),
                Align2::LEFT_CENTER,
                name,
                mono_bold(13.0),
                TEXT,
            );
            for value in [self.scale, 0.0, -self.scale] {
                let y = self.y(axis, value);
                let (label, color) = if value == 0.0 {
                    ("0".to_owned(), mix(STROKE_STRONG, TEXT_DIM, 0.42))
                } else {
                    (format!("{value:+.2}"), STROKE)
                };
                p.line_segment(
                    [Pos2::new(left, y), Pos2::new(self.rect.right(), y)],
                    Stroke::new(1.0_f32, color),
                );
                p.text(
                    Pos2::new(left - 8.0, y),
                    Align2::RIGHT_CENTER,
                    label,
                    mono(11.0),
                    TEXT_DIM,
                );
            }
        }
    }

    fn markers(&self, p: &egui::Painter, markers: &[RecenterMarker], reduced: bool) {
        for marker in markers {
            let age = self.end - marker.at_time;
            if !(0.0..=WINDOW_SECONDS).contains(&age)
                || self.visible.get(marker.stick) != Some(&true)
            {
                continue;
            }
            let x = self.x(marker.at_time);
            let top = Pos2::new(x, self.rect.top() + 4.0);
            let bottom = Pos2::new(x, self.rect.bottom() - 4.0);
            let glow = if reduced {
                0.0
            } else {
                crate::motion::fade(age as f32, 3.0).unwrap_or(0.0)
            };
            stick_line(
                p,
                [top, bottom],
                marker.stick,
                Stroke::new(1.2_f32, alpha(AMBER, 0.25 + 0.25 * glow)),
            );
            let at = if marker.stick == 0 { top } else { bottom };
            let x = Vec2::X * 3.2;
            let y = Vec2::Y * 3.2;
            p.add(Shape::convex_polygon(
                vec![at - y, at + x, at + y, at - x],
                alpha(AMBER, 0.75 + 0.25 * glow),
                Stroke::NONE,
            ));
        }
    }

    fn trace_points(&self, run: &[&Sample], axis: usize, channel: usize) -> Vec<Pos2> {
        // egui splits dashes at every vertex. Keep both ends of a flat
        // stretch, with every change (even a one-report spike) intact.
        let mut points: Vec<Pos2> = Vec::new();
        for (time, values) in run {
            let point = Pos2::new(self.x(*time), self.y(axis, values[channel] as f32));
            match points.as_mut_slice() {
                [.., a, b] if a.y == b.y && b.y == point.y => *b = point,
                _ => points.push(point),
            }
        }
        points
    }

    fn traces(&self, p: &egui::Painter, samples: &[&Sample]) {
        for run in samples.chunk_by(|a, b| (0.0..=MAX_GAP).contains(&(b.0 - a.0))) {
            let show_tip = run.len() == 1 || run.last() == samples.last();
            for axis in 0..2 {
                for (base, _, color) in SIGNALS {
                    for (stick, visible) in self.visible.into_iter().enumerate() {
                        if !visible {
                            continue;
                        }
                        let channel = axis * 4 + base + stick;
                        let points = self.trace_points(run, axis, channel);
                        let last = points[points.len() - 1];
                        if points.len() > 1 {
                            // A wider raw trace remains legible behind matching output.
                            let width = if base == 0 { 1.5_f32 } else { 2.4_f32 };
                            let stroke = Stroke::new(width, color);
                            if stick == 0 {
                                p.add(Shape::line(points, stroke));
                            } else {
                                p.extend(Shape::dashed_line(&points, stroke, 6.0, 4.0));
                            }
                        }
                        if show_tip {
                            signal_dot(p, last, base);
                        }
                    }
                }
            }
        }
    }

    fn inspect(&self, ui: &Ui, samples: &[&Sample], paused: bool) {
        let id = ui.make_persistent_id("history-inspect");
        let response = ui
            .interact(self.rect, id, egui::Sense::hover())
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        let Some(mouse) = response.hover_pos() else {
            return;
        };
        let fraction = (self.rect.right() - mouse.x) / self.rect.width();
        let cursor = self.end - f64::from(fraction) * WINDOW_SECONDS;
        let distance = |t: f64| (cursor - t).abs();
        let nearest = samples
            .iter()
            .copied()
            .rev()
            .min_by(|a, b| distance(a.0).total_cmp(&distance(b.0)))
            .filter(|s| distance(s.0) <= MAX_GAP * 0.5);
        let time = nearest.map_or(cursor, |s| s.0);
        let x = self.x(time);
        ui.painter().line_segment(
            [
                Pos2::new(x, self.rect.top()),
                Pos2::new(x, self.rect.bottom()),
            ],
            Stroke::new(1.0_f32, TEXT_DIM),
        );
        egui::show_tooltip_at_pointer(ui.ctx(), ui.layer_id(), id, |ui| {
            let suffix = if paused { "before pause" } else { "ago" };
            ui.label(
                egui::RichText::new(format!("{:.2} s {suffix}", self.end - time))
                    .font(mono_medium(11.5)),
            );
            let Some((_, v)) = nearest else {
                ui.label("No sample");
                return;
            };
            for (stick, side) in ["L", "R"].into_iter().enumerate() {
                if !self.visible[stick] {
                    continue;
                }
                for (base, label, color) in SIGNALS {
                    let i = base + stick;
                    let text = format!("{side} {label}  X {:+.3}  Y {:+.3}", v[i], v[i + 4]);
                    ui.label(egui::RichText::new(text).font(mono(11.5)).color(color));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Graph {
        ctx: egui::Context,
        panel: HistoryPanel,
        samples: VecDeque<(f64, [f64; 8])>,
        markers: Vec<RecenterMarker>,
        left: bool,
        right: bool,
        now: f64,
    }

    impl Graph {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            Self {
                ctx,
                panel: HistoryPanel::new(),
                samples: VecDeque::new(),
                markers: Vec::new(),
                left: true,
                right: false,
                now: 100.0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(382.0, 280.0));
                    self.panel.draw(
                        ui,
                        rect,
                        &self.samples,
                        &mut self.left,
                        &mut self.right,
                        &self.markers,
                        self.now,
                        0.016,
                        true,
                    );
                });
            })
        }

        fn click(&mut self, label: &str) {
            let pos = text_pos(&self.frame(vec![]), label);
            self.pointer(pos, true);
            self.pointer(pos, false);
        }

        fn pointer(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }

    fn text_pos(frame: &egui::FullOutput, label: &str) -> Pos2 {
        frame
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    #[test]
    fn time_gaps_break_traces_and_keep_their_real_width() {
        let mut graph = Graph::new();
        graph.samples = [55.0, 55.1, 85.0, 85.1].map(|t| (t, [0.12; 8])).into();
        let frame = graph.frame(vec![]);
        let traces: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Path(p) if !p.closed => Some(&p.points),
                _ => None,
            })
            .collect();
        assert_eq!(traces.len(), 8, "two runs of raw and output for each axis");
        let x1 = text_pos(&frame, "−45s").x;
        let x2 = text_pos(&frame, "−15s").x;
        assert!(x2 - x1 > 100.0);
        for run in traces {
            assert_eq!(run.len(), 2);
            assert!((run[0].x - x1).abs() < 1.0 || (run[0].x - x2).abs() < 1.0);
            assert!((run[1].x - run[0].x).abs() < 1.0);
        }
    }

    #[test]
    fn a_minute_of_flat_reports_keeps_single_sample_peaks_without_redundant_dashes() {
        let mut graph = Graph::new();
        graph.right = true;
        graph.samples = (0..HISTORY)
            .map(|i| (graph.now - (HISTORY - i) as f64 / 30.0, [0.0; 8]))
            .collect();
        graph.samples[HISTORY / 2].1[0] = 0.4;
        let frame = graph.frame(vec![]);
        let peak = text_pos(&frame, "−30s").x;
        let mut segments = 0;
        let mut saw_peak = false;
        for s in &frame.shapes {
            match &s.shape {
                Shape::LineSegment { .. } => segments += 1,
                Shape::Path(path) if !path.closed => {
                    saw_peak |= path
                        .points
                        .iter()
                        .any(|p| (p.x - peak).abs() < 1.0 && p.y < path.points[0].y - 10.0);
                }
                _ => {}
            }
        }
        assert!(saw_peak);
        // Four dashed channels across a plot 281 points wide, plus the grid.
        assert!(segments < 200, "emitted {segments} line segments");
    }

    #[test]
    fn expired_data_and_hidden_stick_do_not_affect_scale_or_markers() {
        let mut graph = Graph::new();
        graph.samples.push_back((39.99, [1.0; 8]));
        graph
            .samples
            .push_back((99.97, [0.12, 1.0, 0.0, 1.0, 0.0, 1.0, 0.32, 1.0]));
        let frame = graph.frame(vec![]);
        assert_eq!(graph.panel.scale.shown, 0.5);
        text_pos(&frame, "±0.50");
        graph.markers.push(RecenterMarker {
            stick: 1,
            at_time: 99.97,
        });
        let hidden = graph.frame(vec![]);
        assert!(frame.shapes == hidden.shapes, "hidden stick left a marker");
        graph.click("Right");
        assert!(graph.right);
        let shown = graph.frame(vec![]);
        assert_eq!(graph.panel.scale.shown, 1.0);
        graph.markers.clear();
        assert!(shown.shapes != graph.frame(vec![]).shapes);
    }

    #[test]
    fn pause_freezes_samples_markers_and_clock_until_resume_or_reset() {
        let mut graph = Graph::new();
        graph.samples.push_back((99.5, [0.85; 8]));
        graph.markers.push(RecenterMarker {
            stick: 0,
            at_time: 99.5,
        });
        graph.click("Pause");
        let frozen = graph.frame(vec![]);
        text_pos(&frozen, "Resume");
        graph.samples = [(195.0, [0.0; 8])].into();
        graph.markers.clear();
        graph.now = 195.0;
        assert!(frozen.shapes == graph.frame(vec![]).shapes);
        graph.click("Resume");
        text_pos(&graph.frame(vec![]), "±0.25");
        graph.click("Pause");
        graph.panel.reset();
        text_pos(&graph.frame(vec![]), "Pause");
    }

    #[test]
    fn pause_scales_for_a_new_peak_on_the_click_frame() {
        let mut graph = Graph::new();
        let pos = text_pos(&graph.frame(vec![]), "Pause");
        graph.pointer(pos, true);
        graph.samples.push_back((graph.now, [0.9; 8]));
        graph.pointer(pos, false);
        let paused = graph.frame(vec![]);
        text_pos(&paused, "Resume");
        text_pos(&paused, "±1.00");
    }

    #[test]
    fn hover_reports_the_sample_time_and_xy_channels_or_a_gap() {
        let mut graph = Graph::new();
        graph
            .samples
            .push_back((70.0, [0.01, 0.02, 0.03, 0.04, -0.05, -0.06, -0.07, -0.08]));
        let graph_frame = graph.frame(vec![]);
        let mut hover = |tick| {
            let pos = Pos2::new(text_pos(&graph_frame, tick).x, 120.0);
            graph.frame(vec![egui::Event::PointerMoved(pos)]);
            graph
                .frame(vec![])
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    Shape::Text(t) => Some(t.galley.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        let values = hover("−30s");
        assert!(values.contains("30.00 s ago"), "{values}");
        assert!(values.contains("L RAW  X +0.030  Y -0.070"));
        assert!(values.contains("L OUT  X +0.010  Y -0.050"));
        assert!(!values.contains("R OUT"));
        let gap = hover("−15s");
        assert!(gap.contains("No sample"));
        assert!(!gap.contains("L OUT"));
    }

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

    #[test]
    fn scale_badge_describes_the_visible_range_mid_transition() {
        let scale = GraphScale {
            target: 1.0,
            shown: 0.72,
        };
        assert_eq!(scale.label(), "±0.72");
    }

    #[test]
    fn sudden_deflection_is_in_range_on_the_first_frame() {
        let mut scale = GraphScale::default();
        scale.update(1.0 / 60.0, 0.88, false);
        assert!(scale.shown >= 0.88 && scale.shown <= 1.0);
    }
}
