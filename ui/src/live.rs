// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-fa8d93422aa15643

//! The Live page owns exactly one attachment's instrument and history state.

use crate::api::{Action, Status};
use crate::icons::Icon;
use crate::widgets::{
    self,
    history::{HistoryPanel, RecenterMarker, HISTORY},
    inputs::Inputs,
    stick_stage::StickStage,
    triggers::Triggers,
    ButtonStyle,
};
use crate::{motion, profiles, theme::*};
use eframe::egui::{self, pos2, vec2, Rect, Ui, UiBuilder};
use std::collections::VecDeque;

pub struct Live {
    source: Option<(String, u64, String)>,
    last: Option<(u64, u64)>,
    pub history: VecDeque<(f64, [f64; 8])>,
    pub markers: Vec<RecenterMarker>,
    center: [Option<[f64; 2]>; 2],
    rest: [Option<f64>; 2],
    rest_at: [f64; 2],
    sticks: StickStage,
    triggers: Triggers,
    inputs: Inputs,
    graph: HistoryPanel,
    show_l: bool,
    show_r: bool,
    pub rescue_open: bool,
    drawer: motion::Drawer,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            source: None,
            last: None,
            history: VecDeque::with_capacity(HISTORY),
            markers: Vec::new(),
            center: [None; 2],
            rest: [None; 2],
            rest_at: [-1.; 2],
            sticks: StickStage::new(),
            triggers: Triggers::new(),
            inputs: Inputs::new(),
            graph: HistoryPanel::new(),
            show_l: true,
            show_r: true,
            rescue_open: false,
            drawer: Default::default(),
        }
    }
}

impl Live {
    /// Returns true once per fresh measurement, even when egui repaints more
    /// frequently than the engine publishes. Markers share the samples' clock.
    pub fn record(&mut self, s: &Status, now: f64) -> bool {
        if !s.connected {
            if self.source.is_some() {
                *self = Self::default();
            }
            return false;
        }
        if !self.source.as_ref().is_some_and(|(id, connection, name)| {
            *id == s.id && *connection == s.connection && *name == s.profile_name
        }) {
            if self.source.is_some() {
                *self = Self::default();
            }
            self.source = Some((s.id.clone(), s.connection, s.profile_name.clone()));
        }
        let sample = (s.frames, s.revision);
        if self.last == Some(sample) {
            return false;
        }
        self.last = Some(sample);
        self.history.push_back((
            now,
            [
                s.left.out[0],
                s.right.out[0],
                s.left.raw[0],
                s.right.raw[0],
                s.left.out[1],
                s.right.out[1],
                s.left.raw[1],
                s.right.raw[1],
            ],
        ));
        while self.history.front().is_some_and(|(at, _)| now - at > 60.)
            || self.history.len() > HISTORY * 3
        {
            self.history.pop_front();
        }
        self.markers.retain(|m| now - m.at_time <= 60.);
        for (i, stick) in [&s.left, &s.right].into_iter().enumerate() {
            if self.center[i]
                .is_none_or(|[x, y]| (stick.center[0] - x).hypot(stick.center[1] - y) > 0.0025)
            {
                if self.center[i].is_some()
                    && !self
                        .markers
                        .iter()
                        .rev()
                        .any(|m| m.stick == i && now - m.at_time < 0.5)
                {
                    self.markers.push(RecenterMarker {
                        stick: i,
                        at_time: now,
                    });
                    self.sticks.trigger_lock(i, now);
                }
                self.center[i] = Some(stick.center);
            }
            let v = s.triggers.rest[i];
            if self.rest[i].is_none_or(|old| (old - v).abs() > 0.002) {
                if self.rest[i].is_some() && now - self.rest_at[i] >= 0.4 {
                    self.rest_at[i] = now;
                    self.triggers.trigger_rest(i, now);
                }
                self.rest[i] = Some(v);
            }
        }
        true
    }

    pub fn recentered(&mut self, now: f64) {
        for i in 0..2 {
            self.sticks.trigger_lock(i, now);
        }
    }

    pub fn controls(
        &mut self,
        ui: &mut Ui,
        s: &Status,
        now: f64,
        reduced: bool,
        busy: bool,
        guide: &mut bool,
    ) -> Option<Action> {
        let p = s.profile.as_ref()?;
        let mut action = None;
        let enabled = !busy && !s.id.is_empty();
        let locked = p.tuning.locked;
        let axes = s.rescue_axes();
        let count = axes.iter().filter(|v| **v == Some(true)).count();
        let width = ui.available_width();
        let rescue = axes.iter().any(Option::is_some);
        self.rescue_open &= rescue;
        ui.horizontal_wrapped(|ui| {
            const GAP: f32 = 8.;
            const UNDO: f32 = 65.;
            const RESCUE: f32 = 105.;
            const QUICK: f32 = 136.;
            const GUIDED: f32 = 163.;
            ui.spacing_mut().interact_size.y = 34.;
            ui.spacing_mut().item_spacing.x = GAP;
            ui.add_enabled_ui(enabled, |ui| {
                if let Some(name) = profiles::selector(ui, s, (width - 660.).clamp(134., 205.)) {
                    action = Some(Action::Switch(name));
                }
            });
            let lock_label = if locked {
                "Locked"
            } else if s.sampling {
                "Sampling"
            } else {
                "Auto learning"
            };
            let (_, rect) = ui.allocate_space(vec2(127., 34.));
            let tip = if locked {
                "Calibration Lock is on. Click to resume automatic learning."
            } else {
                "Calibration Lock is off. Click to pause automatic learning and keep correction active."
            };
            let response = widgets::button(
                ui, rect, "lock", lock_label,
                Some(if locked { Icon::Lock } else { Icon::Unlock }),
                if locked { ButtonStyle::ToggleOn } else { ButtonStyle::ToggleOff },
                enabled, reduced,
            );
            if response.on_hover_text(tip).clicked() {
                let mut tuning = p.tuning;
                tuning.locked = !locked;
                action = Some(Action::Configure {
                    deadzones: [p.left.deadzone, p.right.deadzone],
                    tuning,
                });
            }

            // In a wrapping layout available_width() is the width of a new row.
            // Keep the calibration actions together as the display zoom changes.
            let group = QUICK + GAP + GUIDED + if rescue { RESCUE + GAP } else { 0. };
            let spare = ui.available_size_before_wrap().x - UNDO - GAP - group;
            ui.add_space((spare - 1.).max(0.));
            let (_, rect) = ui.allocate_space(vec2(UNDO, 34.));
            let undo = widgets::button(
                ui, rect, "undo", "Undo", None, ButtonStyle::Ghost,
                enabled && !s.history.is_empty(), reduced,
            );
            let tip = s.history.first()
                .map(|(_, label)| format!("Restore settings before {label}"))
                .unwrap_or_else(|| "No saved changes to undo".into());
            if undo.on_hover_text(tip).clicked() {
                action = Some(Action::Restore(0));
            }
            if spare < 0. {
                ui.end_row();
            }
            if rescue {
                let (_, rect) = ui.allocate_space(vec2(RESCUE, 34.));
                let label = if count > 0 { format!("Rescue · {count}") } else { "Rescue".into() };
                let response = widgets::button(
                    ui, rect, "rescue", &label, Some(Icon::Rescue),
                    if self.rescue_open { ButtonStyle::ToggleOn } else { ButtonStyle::ToggleOff },
                    true, reduced,
                );
                if response.on_hover_text("Drive a failed stick axis with the D-pad").clicked() {
                    self.rescue_open = !self.rescue_open;
                }
            }
            let (_, rect) = ui.allocate_space(vec2(QUICK, 34.));
            let ready = s.rest_progress >= 1.;
            let quick = widgets::button(
                ui, rect, "quick", "Quick Recenter", Some(Icon::Recalibrate),
                ButtonStyle::Ghost, enabled && ready, reduced,
            );
            let tip = if ready {
                "Set measured stick centers. Keep learned travel, triggers and settings."
            } else if s.trigger_recovery {
                "Release both triggers. If the reading stays high, use Guided calibration to measure trigger rest."
            } else {
                "Release all controls for 0.8 seconds before recentering."
            };
            if quick.on_hover_text(tip).clicked() {
                action = Some(Action::QuickRecenter);
            }
            if !ready {
                let bar = rect.shrink(9.);
                ui.painter().hline(
                    bar.left()..=bar.left() + bar.width() * s.rest_progress.clamp(0., 1.),
                    rect.bottom() - 3., egui::Stroke::new(2.0_f32, AMBER),
                );
            }
            let (_, rect) = ui.allocate_space(vec2(GUIDED, 34.));
            let calibrate = widgets::button(
                ui, rect, "calibrate", "Guided calibration", Some(Icon::Recalibrate),
                ButtonStyle::Primary, enabled, reduced,
            );
            if calibrate
                .on_hover_text("Measure both sticks and triggers, verify rest and review before saving")
                .clicked()
            {
                *guide = true;
            }
        });
        let amount = self.drawer.value(now, self.rescue_open, reduced);
        if rescue && amount > 0.001 {
            let narrow = width < 680.;
            let height = if narrow { 96. } else { 60. };
            let (_, clip) = ui.allocate_space(vec2(width, height * amount));
            let rect = Rect::from_min_size(clip.min, vec2(width, height));
            let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
            child.set_clip_rect(clip.intersect(ui.clip_rect()));
            child.multiply_opacity(amount);
            widgets::panel(child.painter(), rect);
            let mut child =
                child.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(14., 10.))));
            child.horizontal_wrapped(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(if narrow {
                        ui.available_width()
                    } else {
                        (width - 427.).max(235.)
                    });
                    ui.label(
                        egui::RichText::new("D-PAD RESCUE")
                            .font(mono_medium(10.))
                            .color(AMBER),
                    );
                    ui.label(
                        egui::RichText::new("Hold a direction to drive the selected axes.")
                            .font(font(11.5))
                            .color(TEXT_DIM),
                    );
                });
                for (i, title) in ["Left X", "Left Y", "Right X", "Right Y"]
                    .iter()
                    .enumerate()
                {
                    let Some(on) = axes[i] else { continue };
                    let (_, r) = ui.allocate_space(vec2(85., 34.));
                    if widgets::button(
                        ui,
                        r,
                        title,
                        title,
                        None,
                        if on {
                            ButtonStyle::ToggleOn
                        } else {
                            ButtonStyle::ToggleOff
                        },
                        enabled && amount > 0.95,
                        reduced,
                    )
                    .on_hover_text(if i % 2 == 0 {
                        "D-pad left and right"
                    } else {
                        "D-pad up and down"
                    })
                    .clicked()
                    {
                        action = Some(Action::Rescue { axis: i, on: !on });
                    }
                }
            });
        }
        ui.add_space(2.);
        action
    }

    pub fn draw(&mut self, ui: &mut Ui, s: &Status, height: f32, now: f64, dt: f32, reduced: bool) {
        let gap = 14.;
        let width = ui.available_width();
        let supported = s.button_mask();
        let (stage, triggers, graph, inputs) = if width >= 902. {
            let h = height.max(465.);
            let (_, rect) = ui.allocate_space(vec2(width, h));
            let w = (width - gap) * 0.57;
            let stage_h = ((h - gap) * 0.63).min(h - gap - 170.);
            let left = Rect::from_min_size(rect.min, vec2(w, stage_h));
            let bottom = Rect::from_min_max(
                pos2(rect.left(), left.bottom() + gap),
                pos2(left.right(), rect.bottom()),
            );
            let right = Rect::from_min_max(pos2(left.right() + gap, rect.top()), rect.max);
            let (graph, inputs) = if supported != 0 {
                let h = (h * 0.30).clamp(168., 196.);
                let split = right.bottom() - h;
                (
                    Rect::from_min_max(right.min, pos2(right.right(), split - gap)),
                    Some(Rect::from_min_max(pos2(right.left(), split), right.max)),
                )
            } else {
                (right, None)
            };
            (left, bottom, graph, inputs)
        } else {
            let mut rect = |h| ui.allocate_space(vec2(width, h)).1;
            (
                rect(320.),
                rect(182.),
                rect(300.),
                (supported != 0).then(|| rect(178.)),
            )
        };
        self.sticks.draw(ui, stage, s, now, dt, reduced);
        self.triggers.draw(ui, triggers, s, now, dt, reduced);
        self.graph.draw(
            ui,
            graph,
            &self.history,
            &mut self.show_l,
            &mut self.show_r,
            &self.markers,
            now,
            dt,
            reduced,
        );
        if let Some(r) = inputs {
            self.inputs.draw(ui, r, s, dt, reduced);
            describe(ui, r, "inputs", || {
                let bits = s.buttons.unwrap_or_default() & supported;
                format!(
                    "Buttons held: {}. Recent releases: {}.",
                    bits.count_ones(),
                    (s.recent_buttons & supported & !bits).count_ones()
                )
            });
        }
        describe(ui, stage, "sticks", || {
            format!(
                "Left stick, raw {:.2?}, corrected {:.2?}. Right stick, raw {:.2?}, corrected {:.2?}.",
                s.left.raw, s.left.out, s.right.raw, s.right.out
            )
        });
        describe(ui, triggers, "triggers", || {
            format!(
                "Triggers left and right, raw {:.2?}, corrected {:.2?}.",
                s.triggers.raw, s.triggers.out
            )
        });
    }
}

fn describe(ui: &Ui, rect: Rect, id: &str, text: impl Fn() -> String) {
    let response = ui.interact(
        rect,
        ui.make_persistent_id(id),
        egui::Sense::focusable_noninteractive(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, text()));
    if response.has_focus() {
        ui.painter()
            .rect_stroke(rect, RADIUS_PANEL, egui::Stroke::new(1.5_f32, GREEN));
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}
