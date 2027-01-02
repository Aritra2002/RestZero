// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-37546c52e4771af2

//! The engine supplies all calibration progress, including verification.

use crate::api::{Action, Status};
use crate::icons::Icon;
use crate::motion;
use crate::settings::{hint, section};
use crate::theme::*;
use crate::widgets::{self, ButtonStyle};
use eframe::egui::{self, RichText, Ui};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Rest,
    Sticks,
    Triggers,
    Verify,
    Save,
}

fn step(s: &Status) -> Step {
    match &s.guide {
        None => Step::Rest,
        Some(g) if g.sticks.iter().flatten().any(|&v| v <= 0.0) => Step::Sticks,
        Some(g) if !g.complete() => Step::Triggers,
        Some(g) if !g.verified => Step::Verify,
        Some(_) => Step::Save,
    }
}

#[derive(Default)]
pub struct Guide {
    last: Option<Step>,
    started: f64,
}

impl Guide {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        s: &Status,
        now: f64,
        reduced: bool,
        busy: bool,
    ) -> Option<Action> {
        let mut action = None;
        let stage = step(s);
        let recovery = stage == Step::Rest && s.trigger_recovery;
        if self.last != Some(stage) {
            self.last = Some(stage);
            self.started = now;
        }
        let (title, text) = match stage {
            Step::Rest if recovery => ("Check the trigger reading", "A trigger is above its saved rest. Release both triggers. If the reading stays high with your hands off, capture a new rest and verify it after a full pull."),
            Step::Rest => ("Release all controls", "Set the controller down. Once the rest reading is stable, capture both stick centers and trigger baselines."),
            Step::Sticks => ("Rotate both sticks slowly", "Trace the outer rim a few times. Pause at each missing direction. If a stick has short travel, release and repeat the push."),
            Step::Triggers => ("Pull both triggers fully", "Press each trigger all the way, hold briefly, then release. You can test them one at a time."),
            Step::Verify => ("Let the controls return to rest", "Release both sticks, triggers and buttons. RestZero checks that the readings return to the starting position."),
            Step::Save => ("Rest verified", "Review the measured travel below. Keep the controller at rest until the new calibration is saved."),
        };
        ui.label(RichText::new("Guided calibration").font(font_bold(23.)));
        ui.horizontal_wrapped(|ui| {
            for (i, name) in ["Rest", "Sticks", "Triggers", "Verify", "Save"]
                .into_iter()
                .enumerate()
            {
                let color = match i.cmp(&(stage as usize)) {
                    std::cmp::Ordering::Less => GREEN,
                    std::cmp::Ordering::Equal => AMBER,
                    _ => TEXT_FAINT,
                };
                ui.label(
                    RichText::new(format!("{:02}  {name}", i + 1))
                        .font(mono_medium(12.))
                        .color(color),
                );
                if i < 4 {
                    ui.add_space(10.);
                }
            }
        });
        ui.add_space(6.);
        section(ui, title, |ui| {
            ui.scope(|ui| {
                if !reduced {
                    ui.multiply_opacity(motion::ease_out_cubic(
                        ((now - self.started) / 0.16) as f32,
                    ));
                }
                ui.label(RichText::new(text).font(font(14.)).color(TEXT_DIM));
            });
            ui.add_space(6.);
            if matches!(stage, Step::Rest | Step::Verify | Step::Save) {
                let ready = stage == Step::Save || (stage == Step::Rest && s.rest_progress >= 1.0);
                let label = if recovery {
                    format!(
                        "Saved rest   LT {:.1}%   RT {:.1}%",
                        100. * s.triggers.rest[0],
                        100. * s.triggers.rest[1]
                    )
                } else if ready {
                    "Stable".into()
                } else if s.rest_progress >= 1.0 {
                    "Rest differs from the first reading. Release or restart.".into()
                } else {
                    format!("Checking rest  {:.0}%", 100. * s.rest_progress)
                };
                ui.add(
                    egui::ProgressBar::new(if recovery { 1. } else { s.rest_progress })
                        .fill(if ready { GREEN } else { AMBER })
                        .desired_height(8.),
                );
                ui.colored_label(if ready { GREEN } else { AMBER }, label);
            }
            if let Some(g) = &s.guide {
                ui.add_space(2.);
                egui::Grid::new("travel").spacing([18., 7.]).show(ui, |ui| {
                    for label in ["Travel", "Right", "Left", "Up", "Down"] {
                        ui.label(RichText::new(label).font(mono(11.)).color(TEXT_DIM));
                    }
                    ui.end_row();
                    for (i, name) in ["Left stick", "Right stick"].iter().enumerate() {
                        ui.label(*name);
                        for direction in g.sticks[i] {
                            measurement(ui, direction);
                        }
                        ui.end_row();
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for (i, name) in ["LT", "RT"].iter().enumerate() {
                        ui.label(*name);
                        measurement(ui, g.triggers[i]);
                        ui.add_space(12.);
                    }
                });
            }
            ui.add_space(6.);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("RAW").font(mono_medium(11.)).color(SKY));
                for (name, stick) in [("L", &s.left), ("R", &s.right)] {
                    ui.label(
                        RichText::new(format!(
                            "{name}  {:+.2}  {:+.2}",
                            stick.raw[0], stick.raw[1]
                        ))
                        .font(mono(12.))
                        .color(SKY),
                    );
                }
                ui.label(
                    RichText::new(format!(
                        "LT {:3.0}%   RT {:3.0}%",
                        100. * s.triggers.raw[0],
                        100. * s.triggers.raw[1]
                    ))
                    .font(mono(12.))
                    .color(SKY),
                );
            });
        });
        ui.horizontal_wrapped(|ui| {
            if stage == Step::Rest || matches!(stage, Step::Verify | Step::Save) {
                let beginning = stage == Step::Rest;
                let label = if recovery {
                    "Capture new rest"
                } else if beginning {
                    "Capture rest"
                } else {
                    "Save calibration"
                };
                let enabled = !busy
                    && (stage == Step::Save || recovery || (beginning && s.rest_progress >= 1.0));
                let (_, r) = ui.allocate_space(egui::vec2(160., 36.));
                if widgets::button(
                    ui,
                    r,
                    "guide-save",
                    label,
                    Some(Icon::Check),
                    ButtonStyle::Primary,
                    enabled,
                    reduced,
                )
                .clicked()
                {
                    action = Some(if recovery {
                        Action::RecoverTriggers
                    } else if beginning {
                        Action::Begin
                    } else {
                        Action::Finish
                    });
                }
            }
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new("Cancel").min_size(egui::vec2(80., 36.)),
                )
                .clicked()
            {
                action = Some(Action::Cancel);
            }
            hint(ui, "Your current profile stays active until you save.");
        });
        action
    }
}

fn measurement(ui: &mut Ui, v: f64) {
    let (value, color) = if v > 0.0 {
        (format!("{:.1}%", v * 100.), GREEN)
    } else {
        ("Missing".into(), AMBER)
    };
    ui.label(RichText::new(value).font(mono_medium(11.5)).color(color));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guided_steps_follow_evidence_and_return_to_verify_if_the_pad_moves() {
        let mut s = Status::default();
        assert_eq!(step(&s), Step::Rest);
        s.guide = Some(Default::default());
        assert_eq!(step(&s), Step::Sticks);
        s.guide.as_mut().unwrap().sticks = [[0.89; 4]; 2];
        assert_eq!(step(&s), Step::Triggers);
        s.guide.as_mut().unwrap().triggers = [1.; 2];
        assert_eq!(step(&s), Step::Verify);
        s.guide.as_mut().unwrap().verified = true;
        assert_eq!(step(&s), Step::Save);
        s.guide.as_mut().unwrap().verified = false;
        assert_eq!(step(&s), Step::Verify);
    }
}
