// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-c4a9708e70ade715

//! Guided measurements for one selected controller. Only `observe` samples
//! the controller; repainting a frame must never advance a measurement.

use std::f64::consts::TAU;

use eframe::egui::{self, vec2, Align, Color32, Layout, RichText, Stroke, Ui, Vec2};
use serde_json::{json, Value};

use crate::api::Status;
use crate::icons::{self, Icon};
use crate::motion;
use crate::theme::*;
use crate::widgets::{self, ButtonStyle};

const REST_SECONDS: f64 = 4.0;
const MIN_SAMPLES: usize = 40;
const MAX_SUGGESTION: f64 = 0.25;
const SECTORS: usize = 32;
const EDGE: f64 = 0.60;
const STICKS: [&str; 2] = ["Left stick", "Right stick"];
const BUTTONS: [(&str, u32); 14] = [
    ("A", 0x1000),
    ("B", 0x2000),
    ("X", 0x4000),
    ("Y", 0x8000),
    ("LB", 0x0100),
    ("RB", 0x0200),
    ("L3", 0x0040),
    ("R3", 0x0080),
    ("Back", 0x0020),
    ("Start", 0x0010),
    ("Up", 0x0001),
    ("Down", 0x0002),
    ("Left", 0x0004),
    ("Right", 0x0008),
];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Step {
    #[default]
    Ready,
    Rest,
    Range,
    Results(f64),
}

/// One side of the controller, ordered as stick X, stick Y, trigger.
#[derive(Clone, Copy)]
struct Reading {
    raw: [f64; 3],
    out: [f64; 3],
}

impl Reading {
    fn valid(self) -> bool {
        [self.raw, self.out]
            .iter()
            .all(|[x, y, t]| x.abs() <= 1.0 && y.abs() <= 1.0 && (0.0..=1.0).contains(t))
    }

    fn moved(self, first: Self, previous: Self) -> bool {
        let [x, y, t] = self.raw;
        // Check both the window's starting position (slow pushes) and the
        // previous reading (a quick reversal across the starting position).
        x.hypot(y) > 0.5
            || t > 0.30
            || [first.raw, previous.raw]
                .into_iter()
                .any(|[a, b, c]| (x - a).hypot(y - b) > 0.06 || (t - c).abs() > 0.06)
    }
}

fn readings(s: &Status) -> [Reading; 2] {
    [0, 1].map(|i| {
        let stick = [&s.left, &s.right][i];
        Reading {
            raw: [stick.raw[0], stick.raw[1], s.triggers.raw[i]],
            out: [stick.out[0], stick.out[1], s.triggers.out[i]],
        }
    })
}

#[derive(serde::Serialize)]
struct RestSide {
    raw_drift: f64,
    corrected_drift: f64,
    raw_jitter: f64,
    corrected_jitter: f64,
    trigger_raw: f64,
    trigger_corrected: f64,
    trigger_jitter: f64,
    trigger_corrected_jitter: f64,
    center: [f64; 2],
    peak_before_deadzone: f64,
    recommended_deadzone: Option<f64>,
}

impl RestSide {
    fn measure(window: &[[Reading; 2]], side: usize, s: &Status) -> Self {
        let n = window.len() as f64;
        let mut raw = [0.0; 3];
        let mut out = [0.0; 3];
        // Use the final learned center throughout. The engine can recenter
        // during the check, and output alone hides noise inside the deadzone.
        let center = [&s.left, &s.right][side].center;
        let cal = restzero_core::StickCal::from_centers(center[0], center[1]);
        let full_scale = s.profile.as_ref().map_or([0.0; 4], |p| {
            let mut stops = [&p.left, &p.right][side].full_scale;
            // Match profiles::rebind: native Linux Y points down, while the
            // dashboard, XInput and portable profiles use positive-up Y.
            if !p.key.starts_with("xinput:") && p.key != "portable:y-up" {
                stops.swap(2, 3);
            }
            stops
        });
        let travel = restzero_core::throw::ThrowLearner::from_profile(full_scale);
        let mut peak = 0.0_f64;
        for pair in window {
            let r = pair[side];
            for i in 0..3 {
                raw[i] += r.raw[i] / n;
                out[i] += r.out[i] / n;
            }
            let (x, y) = cal.apply(r.raw[0], r.raw[1]);
            peak = peak.max(travel.scale(x, 0).hypot(travel.scale(y, 1)));
        }
        // Drift is the offset of the mean position. Jitter is the RMS
        // distance from that mean, so a steady offset adds no noise.
        let jitter = |mean: [f64; 3], values: fn(Reading) -> [f64; 3]| {
            let mut variance = [0.0; 3];
            for pair in window {
                let v = values(pair[side]);
                for i in 0..3 {
                    variance[i] += (v[i] - mean[i]).powi(2) / n;
                }
            }
            ((variance[0] + variance[1]).sqrt(), variance[2].sqrt())
        };
        let (raw_jitter, trigger_jitter) = jitter(raw, |r| r.raw);
        let (corrected_jitter, trigger_corrected_jitter) = jitter(out, |r| r.out);
        Self {
            raw_drift: raw[0].hypot(raw[1]),
            corrected_drift: out[0].hypot(out[1]),
            raw_jitter,
            corrected_jitter,
            trigger_raw: raw[2],
            trigger_corrected: out[2],
            trigger_jitter,
            trigger_corrected_jitter,
            center,
            peak_before_deadzone: peak,
            // Round up to whole percentage points with one point of margin.
            // A capped setting that cannot cover the measured offset would
            // cost travel without stopping the drift.
            recommended_deadzone: (peak < MAX_SUGGESTION)
                .then(|| (((peak * 100.0).ceil() + 1.0) / 100.0).clamp(0.02, MAX_SUGGESTION)),
        }
    }
}

struct Rest {
    samples: usize,
    seconds: f64,
    sides: [RestSide; 2],
}

#[derive(Default)]
struct RestWindow {
    since: f64,
    last: f64,
    samples: Vec<[Reading; 2]>,
    interruption: Option<&'static str>,
}

impl RestWindow {
    fn interrupt(&mut self, reason: &'static str) {
        self.samples.clear();
        self.interruption = Some(reason);
        self.since = 0.0;
        self.last = 0.0;
    }

    fn observe(&mut self, s: &Status, pair: [Reading; 2], now: f64) -> Option<Rest> {
        if !self.samples.is_empty() && !(0.0..=0.4).contains(&(now - self.last)) {
            self.interrupt("Readings paused. Restarting the timer.");
        }
        let first = self.samples.first().unwrap_or(&pair);
        let previous = self.samples.last().unwrap_or(&pair);
        if s.buttons.unwrap_or_default() | s.recent_buttons != 0
            || pair[0].moved(first[0], previous[0])
            || pair[1].moved(first[1], previous[1])
        {
            self.interrupt("Movement detected. Release all controls to restart the timer.");
            return None;
        }
        if self.samples.is_empty() {
            self.since = now;
        } else if now - self.last < 0.005 {
            // Do not turn a batch drained at one timestamp into elapsed time.
            return None;
        }
        self.last = now;
        self.samples.push(pair);
        let seconds = self.last - self.since;
        (now >= self.since + REST_SECONDS && self.samples.len() >= MIN_SAMPLES).then(|| Rest {
            seconds,
            samples: self.samples.len(),
            sides: [0, 1].map(|i| RestSide::measure(&self.samples, i, s)),
        })
    }
}

#[derive(Default)]
struct Sweep {
    radii: [Option<f64>; SECTORS],
    raw_peak: f64,
    corrected_peak: f64,
    trigger_raw_peak: f64,
    trigger_corrected_peak: f64,
}

impl Sweep {
    fn observe(&mut self, r: Reading) {
        let [x, y, t] = r.raw;
        let radius = x.hypot(y);
        self.raw_peak = self.raw_peak.max(radius);
        self.corrected_peak = self.corrected_peak.max(r.out[0].hypot(r.out[1]));
        self.trigger_raw_peak = self.trigger_raw_peak.max(t);
        self.trigger_corrected_peak = self.trigger_corrected_peak.max(r.out[2]);
        // The radial deadzone caps output at 1. Use raw travel so diagonal
        // overshoot remains visible. A sweep near center earns no coverage.
        if radius >= EDGE {
            let angle = y.atan2(x).rem_euclid(TAU);
            let i = (angle * SECTORS as f64 / TAU).round() as usize % SECTORS;
            self.radii[i] = Some(radius.max(self.radii[i].unwrap_or_default()));
        }
    }

    fn coverage(&self) -> usize {
        self.radii.iter().flatten().count()
    }

    fn circle_error(&self) -> Option<f64> {
        let mut total = 0.0;
        for radius in self.radii {
            total += (radius? - 1.0).abs();
        }
        Some(total / SECTORS as f64)
    }

    fn report(&self) -> Value {
        json!({
            "raw_peak": self.raw_peak,
            "corrected_peak": self.corrected_peak,
            "trigger_raw_peak": self.trigger_raw_peak,
            "trigger_corrected_peak": self.trigger_corrected_peak,
            "coverage": self.coverage(),
            "circle_error": self.circle_error(),
            "raw_radii_ccw_from_right": self.radii,
        })
    }
}

#[derive(Default)]
pub struct Health {
    step: Step,
    window: RestWindow,
    rest: Option<Rest>,
    sweep: [Sweep; 2],
    range_samples: usize,
    buttons: Option<u32>,
    copied_until: f64,
}

impl Health {
    /// Build only on request. Missing tests, sectors and button support stay
    /// null. Deliberately omit the device ID and profile history.
    fn report(&self, s: &Status) -> Value {
        json!({
            "schema": "restzero.health.v1",
            "units": "fraction of full travel",
            "engine": {
                "device": s.device,
                "battery": s.battery,
                "output": format!("{:?}", s.output),
                "detail": s.detail,
                "possible_double_input": s.double_input,
                "profile": s.profile_name,
                "current_deadzones": { "left": s.left.deadzone, "right": s.right.deadzone },
            },
            "rest": self.rest.as_ref().map(|rest| json!({
                "seconds": rest.seconds,
                "samples": rest.samples,
                "left": rest.sides[0],
                "right": rest.sides[1],
            })),
            "range": (self.range_samples > 0).then(|| json!({
                "samples": self.range_samples,
                "sectors": SECTORS,
                "minimum_radius": EDGE,
                "left": self.sweep[0].report(),
                "right": self.sweep[1].report(),
            })),
            "buttons": self.buttons.map(|mask| json!({
                "total": s.button_mask().count_ones(),
                "supported": BUTTONS.iter().filter_map(|&(name, bit)| (s.button_mask() & bit != 0).then_some(name)).collect::<Vec<_>>(),
                "seen": BUTTONS.iter().filter_map(|&(name, bit)| (mask & bit != 0).then_some(name)).collect::<Vec<_>>(),
            })),
        })
    }

    fn start(&mut self) {
        *self = Self {
            step: Step::Rest,
            ..Self::default()
        };
    }

    /// Feed each fresh status once while Health Check is visible. Use the same
    /// monotonic seconds as `draw`. Reset on controller or profile change.
    pub fn observe(&mut self, s: &Status, now: f64) {
        if !s.connected {
            *self = Self::default();
            return;
        }
        if matches!(self.step, Step::Ready | Step::Results(_)) {
            return;
        }
        let pair = readings(s);
        if !now.is_finite()
            || !pair.iter().all(|r| r.valid())
            || ![s.left.center, s.right.center]
                .iter()
                .flatten()
                .all(|c| c.is_finite())
        {
            self.window
                .interrupt("Invalid reading. Waiting for fresh data.");
            return;
        }
        if self.step == Step::Range {
            self.range_samples += 1;
            for (sweep, reading) in self.sweep.iter_mut().zip(pair) {
                sweep.observe(reading);
            }
            let mask = s.button_mask();
            if mask != 0 {
                *self.buttons.get_or_insert(0) |=
                    (s.buttons.unwrap_or_default() | s.recent_buttons) & mask;
            }
        } else if let Some(result) = self.window.observe(s, pair, now) {
            self.rest = Some(result);
            self.window = RestWindow::default();
            self.step = Step::Range;
        }
    }

    /// The enclosing page owns scrolling and confirmation. A returned pair
    /// is a user request in left/right order, in fractions of full travel.
    pub fn draw(&mut self, ui: &mut Ui, s: &Status, now: f64, reduced: bool) -> Option<[f64; 2]> {
        if !s.connected {
            hint(ui, "Connect a controller to start a health check.");
            return None;
        }
        let before = self.step;
        let mut apply = None;
        ui.push_id("controller-health", |ui| {
            ui.spacing_mut().interact_size.y = 36.0;
            self.steps(ui, s, now, reduced);
            ui.add_space(4.0);
            match self.step {
                Step::Ready | Step::Rest => self.rest_test(ui, s, reduced),
                Step::Range => self.range_test(ui, s, now, reduced),
                Step::Results(started) => {
                    let reveal = if reduced { 1.0 } else {
                        motion::ease_out_cubic(((now - started) / 0.22) as f32)
                    };
                    if reveal < 1.0 {
                        ui.ctx().request_repaint();
                    }
                    // Keep the controls in the header stationary. Reserve the
                    // same total height throughout to avoid scrolling jumps.
                    ui.add_space(6.0 * (1.0 - reveal));
                    ui.scope(|ui| {
                        if reveal < 0.5 {
                            ui.disable();
                        }
                        ui.multiply_opacity(reveal);
                        apply = self.results(ui, s, reduced);
                        ui.add_space(6.0);
                        self.range_test(ui, s, now, reduced);
                    });
                    ui.add_space(6.0 * reveal);
                }
            }
            if s.double_input {
                ui.add_space(6.0);
                ui.spacing_mut().interact_size.y = 20.0;
                ui.horizontal(|ui| {
                    let (_, rect) = ui.allocate_space(Vec2::splat(18.0));
                    icons::paint(ui.painter(), rect, Icon::Alert, AMBER, 1.6);
                    ui.label(RichText::new("Possible double input").font(font_bold(15.0)).color(AMBER));
                });
                hint(ui, "Games may see your physical and virtual controllers. If inputs repeat, select only the virtual one.");
            }
        });
        if self.step != before {
            ui.ctx().request_repaint();
        }
        apply
    }

    fn steps(&mut self, ui: &mut Ui, s: &Status, now: f64, reduced: bool) {
        let active = match self.step {
            Step::Ready | Step::Rest => 0,
            Step::Range => 1,
            Step::Results(_) => 2,
        };
        ui.horizontal_wrapped(|ui| {
            let range = if s.button_mask() != 0 {
                "2. Range and buttons"
            } else {
                "2. Full range"
            };
            for (i, title) in ["1. At rest", range, "3. Results"].iter().enumerate() {
                if i != 0 {
                    let (_, r) = ui.allocate_space(vec2(32.0, 1.0));
                    ui.painter().hline(
                        r.x_range(),
                        r.center().y,
                        Stroke::new(1.0_f32, STROKE_STRONG),
                    );
                }
                let (face, color) = if active == i {
                    (font_bold(14.5), GREEN)
                } else {
                    (font_medium(14.5), TEXT_DIM)
                };
                ui.label(RichText::new(*title).font(face).color(color));
            }
            if self.step == Step::Ready {
                return;
            }
            let mut controls_width = button_width(ui, "Restart", true);
            if matches!(self.step, Step::Results(_)) {
                controls_width +=
                    ui.spacing().item_spacing.x + button_width(ui, "Copy JSON report", true);
            }
            if ui.available_size_before_wrap().x < controls_width {
                ui.end_row();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(
                    ui,
                    "Restart",
                    Some(Icon::Reset),
                    ButtonStyle::Ghost,
                    true,
                    reduced,
                ) {
                    self.start();
                }
                if matches!(self.step, Step::Results(_)) {
                    let icon = if self.copied_until > now {
                        Icon::Check
                    } else {
                        Icon::Copy
                    };
                    if button(
                        ui,
                        "Copy JSON report",
                        Some(icon),
                        ButtonStyle::Ghost,
                        true,
                        reduced,
                    ) {
                        ui.ctx().copy_text(format!("{:#}", self.report(s)));
                        self.copied_until = now + 2.0;
                        ui.ctx().request_repaint_after_secs(2.0);
                    }
                }
            });
        });
    }

    fn rest_test(&mut self, ui: &mut Ui, s: &Status, reduced: bool) {
        let mut skip = false;
        panel().show(ui, |ui| {
            if self.step == Step::Ready {
                if heading(ui, "Set the controller down", |ui| {
                    button(ui, "Start check", None, ButtonStyle::Primary, true, reduced)
                }) {
                    self.start();
                }
                hint(ui, "Release all controls for 4 seconds. Then you’ll test how far the sticks and triggers move.");
            } else {
                skip = heading(ui, "Keep the controller still", |ui| {
                    button(ui, "Skip rest", None, ButtonStyle::Ghost, true, reduced)
                });
                let w = &self.window;
                let seconds = w.last - w.since;
                let n = w.samples.len();
                if let Some(reason) = w.interruption.filter(|_| seconds < 1.0) {
                    ui.label(RichText::new(reason).font(font(14.0)).color(AMBER));
                } else {
                    hint(ui, "Movement restarts the timer. Skipping this step leaves out the deadzone suggestions.");
                }
                ui.horizontal(|ui| {
                    let progress = (seconds / REST_SECONDS).min(n as f64 / MIN_SAMPLES as f64);
                    let status = if seconds < REST_SECONDS {
                        format!("{seconds:.1} / {REST_SECONDS:.0} s   {n} readings")
                    } else {
                        format!("{n} / {MIN_SAMPLES} readings")
                    };
                    ui.label(RichText::new(status).font(mono(13.0)).color(TEXT_DIM));
                    ui.add(egui::ProgressBar::new(progress as f32).desired_height(6.0).fill(GREEN));
                });
            }
            ui.add_space(8.0);
            self.instruments(ui, s);
            ui.add_space(6.0);
            hint(ui, "Live readings compare the raw input with the corrected signal from RestZero.");
        });
        if skip {
            self.window = RestWindow::default();
            self.step = Step::Range;
        }
    }

    fn range_test(&mut self, ui: &mut Ui, s: &Status, now: f64, reduced: bool) {
        let reviewing = matches!(self.step, Step::Results(_));
        panel().show(ui, |ui| {
            let change = if reviewing {
                let title = if self.buttons.is_some() { "Range and buttons" } else { "Full range" };
                heading(ui, title, |ui| {
                    button(ui, "Keep testing", None, ButtonStyle::Ghost, true, reduced)
                })
            } else {
                heading(ui, "Rotate both sticks", |ui| {
                    button(ui, "View results", None, ButtonStyle::Primary, self.range_samples > 0, reduced)
                })
            };
            if !reviewing {
                let instruction = if s.button_mask() != 0 {
                    "Trace each rim slowly to fill the ring. Pull both triggers fully and press each button once."
                } else {
                    "Trace each rim slowly to fill the ring. Pull both triggers all the way in."
                };
                hint(ui, instruction);
            }
            ui.add_space(6.0);
            self.instruments(ui, s);
            ui.add_space(6.0);
            ui.separator();
            match self.buttons {
                Some(mask) => button_progress(ui, mask, s.button_mask()),
                None if s.button_mask() != 0 && self.range_samples == 0 => hint(ui, "Waiting for button readings."),
                None => hint(ui, "Button readings are unavailable on this controller."),
            }
            hint(ui, "Circle error is the average gap from a perfect circle. Reach 60% in all 32 directions to measure it.");
            if change {
                self.copied_until = 0.0;
                self.step = if reviewing { Step::Range } else { Step::Results(now) };
            }
        });
    }

    fn instruments(&self, ui: &mut Ui, s: &Status) {
        let live = readings(s);
        let range = matches!(self.step, Step::Range | Step::Results(_));
        sides(ui, |ui, i| {
            let current =
                (live[i].valid() && !matches!(self.step, Step::Results(_))).then_some(live[i]);
            let diameter = (ui.available_width() - 196.0).clamp(132.0, 196.0);
            // Header and divider plus four live or six range readings.
            let readout_height = 36.0 + 21.0 * if range { 6.0 } else { 4.0 };
            let height = diameter.max(readout_height);
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), height),
                Layout::left_to_right(Align::Center),
                |ui| {
                    plot(ui, diameter, current, range.then_some(&self.sweep[i]));
                    ui.vertical(|ui| {
                        ui.add_space((height - readout_height) * 0.5);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.spacing_mut().interact_size.y = 19.0;
                        ui.label(RichText::new(STICKS[i]).font(font_bold(17.0)));
                        ui.add_space(4.0);
                        if range {
                            self.range_readings(ui, i);
                        } else {
                            live_readings(ui, i, current);
                        }
                    });
                },
            );
        });
    }

    fn range_readings(&self, ui: &mut Ui, i: usize) {
        let sweep = &self.sweep[i];
        let count = sweep.coverage();
        let color = if count == SECTORS { GREEN } else { TEXT };
        metric(ui, "Directions", format!("{count} / {SECTORS}"), color);
        metric(ui, "Circle error", percent(sweep.circle_error()), TEXT);
        let peak = |v| percent((self.range_samples > 0).then_some(v));
        metric(ui, "Raw peak", peak(sweep.raw_peak), SKY);
        metric(ui, "Corrected peak", peak(sweep.corrected_peak), GREEN);
        ui.separator();
        let raw = ["LT raw max", "RT raw max"][i];
        let out = ["LT corrected max", "RT corrected max"][i];
        metric(ui, raw, peak(sweep.trigger_raw_peak), SKY);
        metric(ui, out, peak(sweep.trigger_corrected_peak), GREEN);
    }

    fn results(&self, ui: &mut Ui, s: &Status, reduced: bool) -> Option<[f64; 2]> {
        let Some(rest) = &self.rest else {
            panel().show(ui, |ui| {
                ui.label(RichText::new("Rest test skipped").font(font_bold(20.0)));
                hint(
                    ui,
                    "Restart the check to measure drift and get deadzone suggestions.",
                );
            });
            return None;
        };
        let [left, right] = rest.sides.each_ref().map(|r| r.recommended_deadzone);
        let suggested = left.zip(right).map(|(l, r)| [l, r]);
        let current = [s.left.deadzone, s.right.deadzone];
        let clicked = panel().show(ui, |ui| {
            let apply = heading(ui, "Suggested deadzones", |ui| {
                let Some(pair) = suggested else { return false };
                let label = if current == pair { "Already in use" } else { "Apply deadzones" };
                button(ui, label, None, ButtonStyle::Primary, current != pair, reduced)
            });
            sides(ui, |ui, i| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(STICKS[i]).font(font_medium(16.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, color) = match rest.sides[i].recommended_deadzone {
                            Some(value) => (format!("{:.0}%", value * 100.0), GREEN),
                            None => ("—".into(), AMBER),
                        };
                        ui.label(RichText::new(text).font(mono_bold(22.0)).color(color));
                        ui.label(RichText::new(format!("Current: {}", percent(Some(current[i])))).font(mono(13.0)).color(TEXT_DIM));
                    });
                });
            });
            if suggested.is_some() {
                hint(ui, "A deadzone ignores small movements near center. These estimates cover the largest movement after calibration, plus a small margin (2–25% total).");
            } else {
                ui.label(RichText::new("At least one stick is still 25% or more off center. Recenter the controller, then restart the check.").font(font(14.0)).color(AMBER));
            }
            ui.add_space(6.0);
            ui.separator();
            metric(ui, "At rest", format!("{} readings in {:.1} s", rest.samples, rest.seconds), TEXT_DIM);
            sides(ui, |ui, i| {
                let side = &rest.sides[i];
                ui.spacing_mut().interact_size.y = 20.0;
                ui.spacing_mut().item_spacing.y = 3.0;
                comparison(ui, STICKS[i], "Raw".into(), "Corrected".into());
                for (label, raw, out) in [
                    ("Drift", side.raw_drift, side.corrected_drift),
                    ("Stick jitter", side.raw_jitter, side.corrected_jitter),
                    (["LT at rest", "RT at rest"][i], side.trigger_raw, side.trigger_corrected),
                    (["LT jitter", "RT jitter"][i], side.trigger_jitter, side.trigger_corrected_jitter),
                ] {
                    comparison(ui, label, percent(Some(raw)), percent(Some(out)));
                }
            });
            ui.add_space(5.0);
            hint(ui, "Drift is the average offset from center. Jitter shows how much the readings varied.");
            apply
        }).inner;
        suggested.filter(|_| clicked)
    }
}

fn panel() -> egui::Frame {
    egui::Frame::none()
        .fill(PANEL)
        .stroke(Stroke::new(1.0_f32, STROKE))
        .rounding(RADIUS_PANEL)
        .inner_margin(egui::Margin::symmetric(20.0, 16.0))
}

fn live_readings(ui: &mut Ui, i: usize, current: Option<Reading>) {
    let raw = current.map(|r| r.raw[0].hypot(r.raw[1]));
    let out = current.map(|r| r.out[0].hypot(r.out[1]));
    metric(ui, "Raw offset", percent(raw), SKY);
    metric(ui, "Corrected", percent(out), GREEN);
    ui.separator();
    let raw = ["LT raw", "RT raw"][i];
    let out = ["LT corrected", "RT corrected"][i];
    metric(ui, raw, percent(current.map(|r| r.raw[2])), SKY);
    metric(ui, out, percent(current.map(|r| r.out[2])), GREEN);
}

fn button_progress(ui: &mut Ui, mask: u32, supported: u32) {
    let missing: Vec<_> = BUTTONS
        .iter()
        .filter_map(|&(name, bit)| (supported & !mask & bit != 0).then_some(name))
        .collect();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Buttons").font(font_medium(15.0)));
        let count = format!(
            "{} / {}",
            (mask & supported).count_ones(),
            supported.count_ones()
        );
        let color = if missing.is_empty() { GREEN } else { TEXT };
        ui.label(RichText::new(count).font(mono_medium(14.0)).color(color));
        if missing.is_empty() {
            hint(ui, "All buttons registered.");
        } else {
            let text = format!("Still to press: {}", missing.join(", "));
            if ui.available_size_before_wrap().x < widgets::label_width(ui, &text, font(14.0)) {
                ui.end_row();
            }
            hint(ui, &text);
        }
    });
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(font(14.0)).color(TEXT_DIM));
}

fn heading(ui: &mut Ui, title: &str, action: impl FnOnce(&mut Ui) -> bool) -> bool {
    let size = if ui.available_width() < 500.0 {
        19.0
    } else {
        22.0
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).font(font_bold(size)));
        ui.with_layout(Layout::right_to_left(Align::Center), action)
            .inner
    })
    .inner
}

fn button_width(ui: &Ui, label: &str, icon: bool) -> f32 {
    widgets::label_width(ui, label, font_medium(12.5)) + if icon { 54.0 } else { 32.0 }
}

fn button(
    ui: &mut Ui,
    label: &str,
    icon: Option<Icon>,
    style: ButtonStyle,
    enabled: bool,
    reduced: bool,
) -> bool {
    let width = button_width(ui, label, icon.is_some());
    let (_, rect) = ui.allocate_space(vec2(width, 36.0));
    widgets::button(ui, rect, label, label, icon, style, enabled, reduced).clicked()
}

fn sides(ui: &mut Ui, mut show: impl FnMut(&mut Ui, usize)) {
    if ui.available_width() < 700.0 {
        ui.scope(|ui| show(ui, 0));
        ui.separator();
        ui.scope(|ui| show(ui, 1));
        return;
    }
    let rect = ui
        .scope(|ui| {
            ui.spacing_mut().item_spacing.x = 36.0;
            ui.columns(2, |columns| {
                for (i, side) in columns.iter_mut().enumerate() {
                    side.spacing_mut().item_spacing.x = 12.0;
                    show(side, i);
                }
            });
        })
        .response
        .rect;
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0_f32, STROKE),
    );
}

fn percent(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |x| format!("{:.1}%", x * 100.0))
}

fn metric(ui: &mut Ui, label: &str, value: String, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(font(14.0)).color(TEXT_DIM));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).font(mono_medium(13.5)).color(color));
        });
    });
}

fn comparison(ui: &mut Ui, label: &str, raw: String, out: String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(font_medium(14.0)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let w = ui
                .label(RichText::new(out).font(mono_medium(13.0)).color(GREEN))
                .rect
                .width();
            ui.add_space(88.0 - w);
            ui.label(RichText::new(raw).font(mono_medium(13.0)).color(SKY));
        });
    });
}

/// The inner circle is 100% travel; leave room for real diagonal overshoot.
/// Only join neighbouring visited sectors, so missing arcs remain visible.
fn plot(ui: &mut Ui, diameter: f32, live: Option<Reading>, sweep: Option<&Sweep>) {
    let (_, rect) = ui.allocate_space(Vec2::splat(diameter));
    let p = ui.painter();
    let center = rect.center();
    let edge = diameter * 0.5 - 4.0;
    let radius = (edge - 8.0) / std::f32::consts::SQRT_2;
    p.circle_filled(center, edge + 2.5, WELL);
    p.circle_stroke(center, radius, Stroke::new(1.4_f32, STROKE_STRONG));
    p.circle_stroke(center, radius * 0.5, Stroke::new(1.0_f32, STROKE));
    for d in [Vec2::X, Vec2::Y] {
        p.line_segment(
            [center - d * radius, center + d * radius],
            Stroke::new(1.0_f32, STROKE),
        );
    }
    if let Some(sweep) = sweep {
        let dir = |i: usize| {
            let (y, x) = (i as f64 * TAU / SECTORS as f64).sin_cos();
            vec2(x as f32, -y as f32)
        };
        for (i, sample) in sweep.radii.iter().enumerate() {
            let v = dir(i);
            let mark = center + v * edge;
            let half = v.rot90() * (edge * 0.75 * std::f32::consts::PI / SECTORS as f32);
            let stroke = if sample.is_some() {
                Stroke::new(3.5_f32, GREEN)
            } else {
                Stroke::new(1.8_f32, TEXT_FAINT)
            };
            p.line_segment([mark - half, mark + half], stroke);
            if let Some(r) = sample {
                let at = center + v * (radius * *r as f32);
                if let Some(next) = sweep.radii[(i + 1) % SECTORS] {
                    let end = center + dir(i + 1) * (radius * next as f32);
                    p.line_segment([at, end], Stroke::new(1.6_f32, SKY));
                }
                p.circle_filled(at, 2.0, SKY);
            }
        }
    }
    if let Some(r) = live {
        let at = |[x, y, _]: [f64; 3]| center + vec2(x as f32, -y as f32) * radius;
        p.circle_stroke(at(r.raw), 6.0, Stroke::new(1.7_f32, SKY));
        p.circle_filled(at(r.out), 3.6, GREEN);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad() -> Status {
        Status {
            connected: true,
            buttons: Some(0),
            ..Status::default()
        }
    }

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-8, "{actual} vs {expected}");
    }

    fn feed(h: &mut Health, s: &Status, from: u32, to: u32) {
        for tick in from..=to {
            h.observe(s, tick as f64 / 20.0);
        }
    }

    #[test]
    fn only_a_started_uninterrupted_window_yields_a_rest_result() {
        let mut h = Health::default();
        let mut s = pad();
        s.left.raw = [0.03, 0.04];
        s.left.out = [0.0, 0.01];
        s.triggers.raw = [0.024, 0.06];
        s.triggers.out = [0.0, 0.01];
        feed(&mut h, &s, 0, 90);
        assert!(h.rest.is_none());
        h.start();
        feed(&mut h, &s, 100, 179);
        assert!(h.rest.is_none());
        feed(&mut h, &s, 180, 180);
        assert_eq!(h.step, Step::Range);
        let rest = h.rest.unwrap();
        assert_eq!(rest.samples, 81);
        near(rest.seconds, 4.0);
        near(rest.sides[0].raw_drift, 0.05);
        near(rest.sides[0].corrected_drift, 0.01);
        near(rest.sides[0].trigger_raw, 0.024);
        near(rest.sides[1].trigger_raw, 0.06);
        near(rest.sides[1].trigger_corrected, 0.01);
    }

    #[test]
    fn recommendations_account_for_recenter_and_noise_hidden_by_the_deadzone() {
        let mut h = Health::default();
        let mut s = pad();
        s.left.center = [0.2, 0.0];
        s.right.raw = [0.05, 0.0];
        s.left.deadzone = 0.08;
        s.right.deadzone = 0.08;
        h.start();
        for i in 0..100 {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            s.left.raw = [0.2 + sign * 0.023, 0.0];
            s.triggers.raw[0] = 0.03 + sign * 0.01;
            h.observe(&s, i as f64 * 4.0 / 99.0);
        }
        let [left, right] = h.rest.unwrap().sides;
        near(left.raw_drift, 0.2);
        near(left.raw_jitter, 0.023);
        near(left.trigger_jitter, 0.01);
        // 2.3% / (1 - 20%) after recenter, then 1 point of headroom.
        near(left.recommended_deadzone.unwrap(), 0.04);
        near(right.recommended_deadzone.unwrap(), 0.06);
    }

    #[test]
    fn recommendations_use_learned_travel_in_the_correct_direction() {
        // The profile stores native Y; the dashboard always shows positive up.
        for (key, up) in [("xinput:slot0", 2), ("linux-pad", 3)] {
            let mut s = pad();
            let mut p = restzero_core::Profile::new(key);
            p.left.full_scale[1] = 0.5;
            p.right.full_scale[up] = 0.5;
            s.profile = Some(p);
            s.left.raw = [-0.044, 0.0];
            s.right.raw = [0.0, 0.034];
            let mut h = Health::default();
            h.start();
            feed(&mut h, &s, 0, 80);
            let [left, right] = h.rest.unwrap().sides;
            near(left.recommended_deadzone.unwrap(), 0.10);
            near(right.recommended_deadzone.unwrap(), 0.08);
        }
    }

    #[test]
    fn movement_taps_and_invalid_data_discard_the_entire_rest_window() {
        for disturb in [
            |s: &mut Status| s.right.raw[1] = -0.08,
            |s: &mut Status| s.triggers.raw[0] = 0.10,
            |s: &mut Status| s.buttons = Some(0x1000),
            |s: &mut Status| s.recent_buttons = 0x4000,
            |s: &mut Status| s.left.raw[0] = f64::NAN,
            |s: &mut Status| s.triggers.out[1] = f64::INFINITY,
        ] {
            let mut h = Health::default();
            h.start();
            feed(&mut h, &pad(), 0, 60);
            let mut moving = pad();
            disturb(&mut moving);
            feed(&mut h, &moving, 61, 61);
            feed(&mut h, &pad(), 62, 141);
            assert!(h.rest.is_none());
            feed(&mut h, &pad(), 142, 142);
            let rest = h.rest.unwrap();
            assert_eq!(rest.samples, 81);
            near(rest.sides[1].raw_jitter, 0.0);
        }
    }

    #[test]
    fn holding_a_stick_or_trigger_cannot_be_learned_as_rest() {
        let mut h = Health::default();
        h.start();
        let mut s = pad();
        s.left.raw = [0.0, -0.9];
        feed(&mut h, &s, 0, 100);
        assert!(h.rest.is_none());
        s.left.raw = [0.0, 0.0];
        s.triggers.raw[1] = 0.65;
        feed(&mut h, &s, 101, 200);
        assert!(h.rest.is_none());
    }

    #[test]
    fn a_fast_reversal_across_the_start_position_resets_the_timer() {
        let mut h = Health::default();
        let mut s = pad();
        h.start();
        feed(&mut h, &s, 0, 60);
        s.left.raw[1] = 0.05;
        h.observe(&s, 3.05);
        s.left.raw[1] = -0.05;
        h.observe(&s, 3.1);
        assert!(h.window.samples.is_empty());
    }

    #[test]
    fn a_polling_gap_or_too_few_fresh_samples_cannot_finish_rest() {
        let mut h = Health::default();
        h.start();
        feed(&mut h, &pad(), 0, 50);
        h.observe(&pad(), 10.0);
        assert!(h.rest.is_none());
        for i in 0..=20 {
            h.observe(&pad(), 10.0 + i as f64 / 5.0);
        }
        assert!(h.rest.is_none());
        feed(&mut h, &pad(), 281, 310);
        assert!(h.rest.is_some());
    }

    #[test]
    fn circularity_uses_the_farthest_raw_point_in_each_direction_on_each_stick() {
        let mut h = Health {
            step: Step::Range,
            ..Health::default()
        };
        let mut s = pad();
        for i in 0..32 {
            let (y, x) = (i as f64 * std::f64::consts::TAU / 32.0).sin_cos();
            s.left.raw = [0.8 * x, 0.8 * y];
            s.left.out = [x, y];
            s.right.raw = [x * 0.1, y * 0.1];
            h.observe(&s, i as f64);
        }
        let [l, r] = &h.sweep;
        assert_eq!(l.coverage(), 32);
        near(l.circle_error().unwrap(), 0.2);
        near(l.raw_peak, 0.8);
        near(l.corrected_peak, 1.0);
        assert_eq!(r.coverage(), 0);
        assert_eq!(r.circle_error(), None);

        s.right.raw = [0.0, 1.0];
        s.left.raw = [1.0, 1.0];
        h.observe(&s, 40.0);
        s.left.raw = [0.6, 0.6];
        h.observe(&s, 41.0);
        let [l, r] = &h.sweep;
        assert_eq!(r.coverage(), 1);
        assert_eq!(r.radii[8], Some(1.0));
        assert_eq!(r.circle_error(), None);
        near(l.raw_peak, 2.0_f64.sqrt());
        near(
            l.circle_error().unwrap(),
            (31.0 * 0.2 + 2.0_f64.sqrt() - 1.0) / 32.0,
        );
    }

    #[test]
    fn trigger_peaks_and_supported_buttons_include_taps_and_freeze_on_review() {
        let mut h = Health::default();
        h.start();
        feed(&mut h, &pad(), 0, 80);
        let mut s = pad();
        s.buttons = Some(0x1001);
        s.recent_buttons = 0x4800; // X plus a reserved bit
        s.triggers.raw = [0.9, 0.02];
        s.triggers.out = [1.0, 0.0];
        h.observe(&s, 4.1);
        s.buttons = Some(0x0020);
        s.recent_buttons = 0;
        s.triggers.raw = [0.05, 0.85];
        s.triggers.out = [0.0, 0.95];
        h.observe(&s, 4.2);
        h.step = Step::Results(5.0);
        s.triggers.raw = [1.0; 2];
        s.buttons = Some(0xFFFF);
        h.observe(&s, 5.1);
        assert_eq!(h.range_samples, 2);
        assert_eq!(h.buttons, Some(0x5021));
        near(h.sweep[0].trigger_raw_peak, 0.9);
        near(h.sweep[1].trigger_raw_peak, 0.85);
        near(h.sweep[0].trigger_corrected_peak, 1.0);
        near(h.sweep[1].trigger_corrected_peak, 0.95);
        h.start();
        assert_eq!(h.range_samples, 0);
        assert!(h.buttons.is_none() && h.rest.is_none());
    }

    #[test]
    fn report_distinguishes_unmeasured_values_and_unsupported_buttons_from_zero() {
        let mut h = Health {
            step: Step::Range,
            ..Health::default()
        };
        let mut s = pad();
        s.buttons = None;
        s.recent_buttons = 0x1000;
        s.double_input = true;
        s.detail = "Select only the virtual pad".into();
        s.left.raw = [0.0, 0.9];
        h.observe(&s, 1.0);
        let report = h.report(&s);
        assert_eq!(report["engine"]["possible_double_input"], true);
        assert_eq!(report["engine"]["detail"], s.detail);
        assert_eq!(report["rest"], Value::Null);
        assert_eq!(report["buttons"], Value::Null);
        assert_eq!(report["range"]["left"]["coverage"], 1);
        assert_eq!(report["range"]["left"]["circle_error"], Value::Null);
        assert_eq!(report["range"]["left"]["raw_radii_ccw_from_right"][8], 0.9);
        assert_eq!(report["range"]["right"]["raw_peak"], 0.0);
    }

    #[test]
    fn report_includes_stable_recommendations_and_named_button_progress() {
        let mut h = Health::default();
        let mut s = pad();
        h.start();
        feed(&mut h, &s, 0, 80);
        s.recent_buttons = 0x1010;
        h.observe(&s, 4.1);
        let report = h.report(&s);
        assert_eq!(report["rest"]["left"]["recommended_deadzone"], 0.02);
        assert_eq!(report["rest"]["samples"], 81);
        assert_eq!(report["buttons"]["seen"], serde_json::json!(["A", "Start"]));
        assert_eq!(report["buttons"]["total"], 14);
    }

    #[test]
    fn coverage_only_asks_for_the_buttons_the_pad_advertises() {
        let mut d = Deck::new();
        let mut wire = serde_json::to_value(&d.s).unwrap();
        // A, B and Start. The reserved bit must not count as a fourth button.
        wire["supported_buttons"] = json!(0x3410);
        d.s = serde_json::from_value(wire).unwrap();
        d.health.step = Step::Range;
        d.s.buttons = Some(0x1000);
        d.s.recent_buttons = 0x2410;
        d.health.observe(&d.s, 0.1);
        let buttons = &d.health.report(&d.s)["buttons"];
        assert_eq!(buttons["total"], 3);
        assert_eq!(buttons["seen"], json!(["A", "B", "Start"]));
        assert!(text_rect(&d.paint(), "3 / 3").is_some());
        assert!(text_rect(&d.paint(), "All buttons registered.").is_some());
    }

    #[test]
    fn jitter_is_measured_before_and_after_correction() {
        let mut h = Health::default();
        let mut s = pad();
        h.start();
        for i in 0..100 {
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            s.right.raw[1] = sign * 0.025;
            s.right.out[1] = sign * 0.012;
            s.triggers.raw[1] = 0.03 + sign * 0.015;
            s.triggers.out[1] = 0.01 + sign * 0.008;
            h.observe(&s, i as f64 * 4.0 / 99.0);
        }
        let report = h.report(&s);
        let right = &report["rest"]["right"];
        near(right["corrected_jitter"].as_f64().unwrap(), 0.012);
        near(right["trigger_corrected_jitter"].as_f64().unwrap(), 0.008);
        assert_eq!(report["range"], Value::Null);
    }

    // Headless egui; drive the same hit targets and output as the desktop app.
    struct Deck {
        ctx: egui::Context,
        health: Health,
        s: Status,
        size: egui::Vec2,
        now: f64,
        reduced: bool,
    }

    impl Deck {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::theme::install(&ctx);
            Self {
                ctx,
                health: Health::default(),
                s: pad(),
                size: egui::vec2(800.0, 460.0),
                now: 0.0,
                reduced: true,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> (egui::FullOutput, Option<[f64; 2]>) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                time: Some(self.now),
                events,
                ..Default::default()
            };
            let mut requested = None;
            let out = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::both()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width().max(430.0));
                            requested = self.health.draw(ui, &self.s, self.now, self.reduced);
                        });
                });
            });
            (out, requested)
        }

        fn paint(&mut self) -> egui::FullOutput {
            let (out, requested) = self.frame(vec![]);
            assert!(requested.is_none());
            out
        }

        fn click(&mut self, label: &str) -> (egui::FullOutput, Option<[f64; 2]>) {
            let pos = text_rect(&self.paint(), label)
                .unwrap_or_else(|| panic!("missing: {label}"))
                .center();
            assert!(
                pos.x < self.size.x && pos.y < self.size.y,
                "{label} is offscreen"
            );
            let event = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                event(true),
                event(false),
            ])
        }
    }

    fn text_rect(out: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        out.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.visual_bounding_rect()),
            _ => None,
        })
    }

    #[test]
    fn only_an_explicit_apply_returns_deadzones_and_copy_exports_the_report() {
        let mut d = Deck::new();
        d.s.left.raw[0] = 0.05;
        d.s.double_input = true;
        assert!(text_rect(&d.paint(), "Possible double input").is_some());
        assert_eq!(d.click("Start check").1, None);
        d.now = 5.0;
        d.paint();
        assert_eq!(d.health.step, Step::Rest);
        assert!(d.health.window.samples.is_empty());
        feed(&mut d.health, &d.s, 100, 182);
        d.now = 10.0;
        assert_eq!(d.click("View results").1, None);
        assert_eq!(d.health.step, Step::Results(d.now));
        let (frame, applied) = d.click("Copy JSON report");
        assert_eq!(applied, None);
        let report: Value = serde_json::from_str(&frame.platform_output.copied_text).unwrap();
        assert_eq!(report["rest"]["left"]["recommended_deadzone"], 0.06);
        assert_eq!(d.click("Apply deadzones").1, Some([0.06, 0.02]));
        assert_eq!(d.s.left.deadzone, 0.0);
        d.paint();
        assert_eq!(d.click("Restart").1, None);
        assert!(d.health.rest.is_none() && d.health.range_samples == 0);
    }

    #[test]
    fn excessive_drift_keeps_the_measurement_but_withholds_an_ineffective_setting() {
        let mut d = Deck::new();
        d.s.left.raw[0] = 0.31;
        d.health.start();
        feed(&mut d.health, &d.s, 0, 82);
        d.now = 5.0;
        d.click("View results");
        let report = d.health.report(&d.s);
        near(report["rest"]["left"]["raw_drift"].as_f64().unwrap(), 0.31);
        assert_eq!(report["rest"]["left"]["recommended_deadzone"], Value::Null);
        assert_eq!(report["rest"]["right"]["recommended_deadzone"], 0.02);
        assert!(text_rect(&d.paint(), "Apply deadzones").is_none());
    }

    #[test]
    fn start_check_is_keyboard_accessible() {
        let mut d = Deck::new();
        d.paint();
        for key in [egui::Key::Tab, egui::Key::Enter] {
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            };
            let (frame, request) = d.frame(vec![event]);
            assert_eq!(request, None);
            if key == egui::Key::Enter {
                let clicks = frame.platform_output.events.iter().filter(|event| matches!(
                    event,
                    egui::output::OutputEvent::Clicked(info) if info.label.as_deref() == Some("Start check")
                ));
                assert_eq!(clicks.count(), 1);
            }
        }
        assert_eq!(d.health.step, Step::Rest);
    }

    #[test]
    fn a_skipped_rest_test_allows_range_readings_without_an_apply_action() {
        let mut d = Deck::new();
        d.health.start();
        d.s.buttons = None;
        d.s.left.raw = [0.0, 1.0];
        feed(&mut d.health, &d.s, 0, 30);
        d.now = 1.6;
        d.click("Skip rest");
        d.health.observe(&d.s, d.now);
        let range = d.paint();
        assert!(range.shapes.iter().all(|s| !matches!(
            &s.shape,
            egui::Shape::Text(t) if t.galley.text().contains("press each button")
        )));
        d.click("View results");
        assert_eq!(d.health.step, Step::Results(d.now));
        assert!(text_rect(&d.paint(), "Apply deadzones").is_none());
        assert!(d.health.rest.is_none());
        assert_eq!(d.health.sweep[0].coverage(), 1);
        d.click("Keep testing");
        assert_eq!(d.health.step, Step::Range);
        assert_eq!(d.health.sweep[0].coverage(), 1);
    }

    #[test]
    fn results_ease_in_once_and_reduced_motion_is_immediate() {
        let mut d = Deck::new();
        d.health.start();
        feed(&mut d.health, &d.s, 0, 81);
        d.health.step = Step::Results(5.0);
        let mut title = |now, reduced| {
            d.now = now;
            d.reduced = reduced;
            text_rect(&d.paint(), "Suggested deadzones").unwrap().top()
        };
        let snap = title(5.0, true);
        let early = title(5.005, false);
        let late = title(5.22, false);
        assert!((5.0..=6.5).contains(&(early - late)));
        assert_eq!(late, snap);
    }

    #[test]
    fn measurement_labels_fit_at_compact_and_regular_widths() {
        let mut d = Deck::new();
        d.s.double_input = true;
        d.health.start();
        feed(&mut d.health, &d.s, 0, 80);
        d.s.left.raw = [1.0, 1.0];
        d.s.right.raw = [-1.0, -1.0];
        d.s.triggers.raw = [1.0; 2];
        d.health.observe(&d.s, 4.1);
        d.now = 5.0;
        for width in [446.0, 640.0, 800.0, 1000.0] {
            d.size = egui::vec2(width, 1800.0);
            for step in [Step::Ready, Step::Rest, Step::Range, Step::Results(5.0)] {
                d.health.step = step;
                let frame = d.paint();
                let mut bounds: Vec<egui::Rect> = vec![];
                for shape in frame.shapes {
                    if let egui::Shape::Text(t) = shape.shape {
                        let b = t.visual_bounding_rect();
                        let label = t.galley.text();
                        assert!(
                            b.left() >= 0.0 && b.right() <= width,
                            "{step:?} {label} outside {width}: {b:?}"
                        );
                        assert!(
                            bounds.iter().all(|r| !r.intersects(b)),
                            "{step:?} {label} overlaps at {width}: {b:?}"
                        );
                        bounds.push(b);
                    }
                }
                assert!(bounds.len() > 10);
            }
        }
    }
}
