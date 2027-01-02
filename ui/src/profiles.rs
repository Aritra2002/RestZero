// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-f1bc5dab1662be97

//! Profile management and explicit, validated calibration edits.

use crate::api::{Action, Status};
use crate::settings::{hint, section};
use crate::theme::*;
use eframe::egui::{self, RichText, Ui};
use restzero_core::{
    profile::{self, Tuning, MAX_PROFILES},
    Profile,
};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const PORTABLE: &str = "portable:y-up";
const MAX_JSON: usize = 65536;

fn y_down(key: &str) -> bool {
    key != PORTABLE && !key.starts_with("xinput:")
}

/// v1 profiles keep native coordinates. Exchanges use positive-up Y and
/// carry no controller serial, game association or revision history.
fn rebind(p: &mut Profile, key: &str) {
    if y_down(&p.key) != y_down(key) {
        for stick in [&mut p.left, &mut p.right] {
            stick.center.1 = -stick.center.1;
            stick.full_scale.swap(2, 3);
        }
    }
    p.key = key.into();
}

fn portable(p: &Profile) -> String {
    let mut copy = p.clone();
    rebind(&mut copy, PORTABLE);
    copy.to_json()
}

fn imported(text: &str, key: &str) -> Result<Profile, String> {
    if text.len() > MAX_JSON {
        return Err("Profile exceeds 64 KiB. Use a single exported profile.".into());
    }
    let mut p = Profile::from_json(text).map_err(|e| format!("Cannot read profile JSON: {e}"))?;
    p.validate()?;
    rebind(&mut p, key);
    Ok(p)
}

fn load_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    if !path.is_file() {
        return Err("Choose a regular JSON file.".into());
    }
    let mut data = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((MAX_JSON + 1) as u64).read_to_string(&mut data))
        .map_err(|e| format!("Cannot open file: {e}"))?;
    Ok(data)
}

fn export(p: &Profile) -> Result<String, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = profile::default_dir()
        .join("exports")
        .join(format!("restzero-{stamp}.json"));
    profile::atomic_write(&path, portable(p).as_bytes())
        .map_err(|e| format!("Cannot export profile: {e}"))?;
    Ok(format!("Saved {}", path.display()))
}

#[derive(Default)]
pub struct Editor {
    revision: Option<u64>,
    name: String,
    game: String,
    json: String,
    file: String,
    exported: String,
    tuning: Tuning,
    deadzones: [f64; 2],
}

impl Editor {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        s: &Status,
        embedded: bool,
        error: &mut String,
    ) -> Option<Action> {
        let Some(p) = &s.profile else {
            hint(ui, "Connect a controller to manage profiles.");
            return None;
        };
        if self.revision != Some(s.revision) {
            self.revision = Some(s.revision);
            self.name = s.profile_name.clone();
            self.game = s
                .profiles
                .first()
                .map(|p| p.game.clone())
                .unwrap_or_default();
            self.tuning = p.tuning;
            self.deadzones = [p.left.deadzone, p.right.deadzone];
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Profiles").font(font_bold(23.)));
            ui.label(
                RichText::new(format!("{} / {MAX_PROFILES}", s.profiles.len()))
                    .font(mono(11.))
                    .color(TEXT_FAINT),
            );
        });
        ui.add_space(4.);
        if ui.available_width() >= 880. {
            ui.columns(2, |cols| {
                self.library(&mut cols[0], s, embedded, &mut action);
                self.transfer(&mut cols[0], p, &mut action, error);
                self.adjust(&mut cols[1], p, s.rumble_supported, &mut action);
                self.history(&mut cols[1], s, &mut action);
            });
        } else {
            self.library(ui, s, embedded, &mut action);
            self.adjust(ui, p, s.rumble_supported, &mut action);
            self.transfer(ui, p, &mut action, error);
            self.history(ui, s, &mut action);
        }
        action
    }

    fn library(&mut self, ui: &mut Ui, s: &Status, embedded: bool, action: &mut Option<Action>) {
        section(ui, "Controller profiles", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Active");
                if let Some(name) = selector(ui, s, (ui.available_width() - 10.).clamp(140., 315.))
                {
                    *action = Some(Action::Switch(name));
                }
            });
            if let Some(name) = &s.return_profile {
                hint(
                    ui,
                    &format!(
                        "Game profile active. RestZero will return to {name} when the game closes."
                    ),
                );
            }
            ui.add_space(3.);
            let label = ui.label("Profile name");
            ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .char_limit(40)
                    .desired_width(f32::INFINITY)
                    .hint_text("For example, Racing"),
            )
            .labelled_by(label.id);
            ui.horizontal_wrapped(|ui| {
                let unique = !self.name.trim().is_empty()
                    && !s
                        .profiles
                        .iter()
                        .any(|p| p.name.to_lowercase() == self.name.trim().to_lowercase());
                let room = unique && s.profiles.len() < MAX_PROFILES;
                for (duplicate, label, tip) in [
                    (false, "New", "Start from defaults"),
                    (
                        true,
                        "Duplicate",
                        "Copy the current calibration and settings",
                    ),
                ] {
                    if ui
                        .add_enabled(room, egui::Button::new(label))
                        .on_hover_text(tip)
                        .on_disabled_hover_text(
                            "Enter a new profile name first. Up to 32 profiles per controller.",
                        )
                        .clicked()
                    {
                        *action = Some(Action::Create {
                            name: self.name.clone(),
                            duplicate,
                        });
                    }
                }
                if ui
                    .add_enabled(
                        !self.name.trim().is_empty() && self.name.trim() != s.profile_name,
                        egui::Button::new("Rename"),
                    )
                    .clicked()
                {
                    *action = Some(Action::Rename(self.name.clone()));
                }
                if ui
                    .add_enabled(
                        s.profiles.len() > 1,
                        egui::Button::new(RichText::new("Delete").color(RED)),
                    )
                    .on_disabled_hover_text("Keep at least one profile")
                    .clicked()
                {
                    *action = Some(Action::Delete);
                }
            });
            hint(
                ui,
                "Type a new name to create, duplicate or rename a profile.",
            );
            if let Some(deleted) = &s.deleted_profile {
                if ui
                    .button(format!("Restore deleted profile: {deleted}"))
                    .clicked()
                {
                    *action = Some(Action::Undelete);
                }
            }
            ui.add_space(5.);
            ui.separator();
            let game = ui.label("Game executable");
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 104.).max(100.);
                ui.add(
                    egui::TextEdit::singleline(&mut self.game)
                        .desired_width(w)
                        .char_limit(120)
                        .hint_text(if cfg!(windows) {
                            "game.exe"
                        } else {
                            "Executable name"
                        }),
                )
                .labelled_by(game.id);
                let changed = s
                    .profiles
                    .first()
                    .is_some_and(|p| p.game != self.game.trim());
                if ui
                    .add_enabled(
                        embedded && changed,
                        egui::Button::new(if self.game.trim().is_empty() {
                            "Unlink"
                        } else {
                            "Link game"
                        }),
                    )
                    .clicked()
                {
                    *action = Some(Action::Game(self.game.clone()));
                }
            });
            hint(
                ui,
                if embedded {
                    "Link a game to switch when it starts and restore the previous profile on exit. Matching uses local process names. Clear the field to unlink."
                } else {
                    "Automatic switching requires the embedded desktop engine."
                },
            );
        });
    }

    fn adjust(&mut self, ui: &mut Ui, p: &Profile, rumble: bool, action: &mut Option<Action>) {
        section(ui, "Calibration settings", |ui| {
            let t = &mut self.tuning;
            ui.checkbox(&mut t.locked, "Calibration Lock");
            hint(
                ui,
                "Lock holds centers, trigger rest and learned travel steady. Correction stays active.",
            );
            ui.add_space(2.);
            ui.spacing_mut().slider_width = (ui.available_width() - 187.).clamp(100., 250.);
            for (i, label) in ["Left deadzone", "Right deadzone"].iter().enumerate() {
                percent(ui, &mut self.deadzones[i], 0., 90., label);
            }
            percent(ui, &mut t.trigger_deadzone, 0., 40., "Trigger deadzone");
            ui.add(
                egui::Slider::new(&mut t.response, 0.5..=2.)
                    .fixed_decimals(2)
                    .text("Stick response"),
            );
            hint(
                ui,
                "1.00 is linear. A higher value softens small movements.",
            );
            ui.checkbox(&mut t.rumble, "Forward game vibration");
            if !rumble {
                hint(ui, "Vibration is unavailable on this connection.");
            }
            ui.collapsing("Advanced calibration", |ui| {
                ui.checkbox(&mut t.learn_range, "Learn stick and trigger travel");
                ui.checkbox(&mut t.trigger_guard, "Suppress brief trigger dropouts");
                ui.add(
                    egui::Slider::new(&mut t.hold_ms, 1000..=15000)
                        .step_by(100.)
                        .suffix(" ms")
                        .text("Rest delay"),
                );
                ui.add(
                    egui::Slider::new(&mut t.sample_ms, 500..=5000)
                        .step_by(100.)
                        .suffix(" ms")
                        .text("Sample window"),
                );
                percent(ui, &mut t.noise, 0.5, 8., "Noise tolerance");
                hint(
                    ui,
                    "A longer rest delay helps avoid learning slow, deliberate input. \
                     Increase noise tolerance only for an unstable resting stick.",
                );
                if ui.button("Use default settings").clicked() {
                    *t = Tuning::default();
                    self.deadzones = [0.08; 2];
                }
            });
            ui.add_space(4.);
            ui.horizontal_wrapped(|ui| {
                let changed =
                    self.deadzones != [p.left.deadzone, p.right.deadzone] || *t != p.tuning;
                if ui
                    .add_enabled(changed, egui::Button::new("Apply settings"))
                    .clicked()
                {
                    *action = Some(Action::Configure {
                        deadzones: self.deadzones,
                        tuning: *t,
                    });
                }
                if ui
                    .add_enabled(changed, egui::Button::new("Discard"))
                    .clicked()
                {
                    self.revision = None;
                }
                if changed {
                    ui.colored_label(AMBER, "Unsaved changes");
                }
            });
        });
    }

    fn transfer(
        &mut self,
        ui: &mut Ui,
        p: &Profile,
        action: &mut Option<Action>,
        error: &mut String,
    ) {
        section(ui, "Import and export", |ui| {
            hint(
                ui,
                "Share the active calibration and settings. Device IDs, linked games and history stay private.",
            );
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy JSON").clicked() {
                    ui.ctx().copy_text(portable(p));
                    self.exported = "Profile copied to clipboard".into();
                }
                if ui.button("Export file").clicked() {
                    match export(p) {
                        Ok(note) => self.exported = note,
                        Err(e) => *error = e,
                    }
                }
            });
            if !self.exported.is_empty() {
                ui.colored_label(GREEN, &self.exported);
            }
            ui.collapsing("Import a JSON profile", |ui| {
                if let Some(path) =
                    ui.input(|i| i.raw.dropped_files.first().and_then(|f| f.path.clone()))
                {
                    self.file = path.display().to_string();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.file)
                        .desired_width(f32::INFINITY)
                        .hint_text("Drop a file here or enter its path"),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut self.json)
                        .desired_width(f32::INFINITY)
                        .desired_rows(3)
                        .char_limit(MAX_JSON + 1)
                        .hint_text("Or paste the exported JSON here"),
                );
                ui.horizontal_wrapped(|ui| {
                    let file = ui
                        .add_enabled(
                            !self.file.trim().is_empty(),
                            egui::Button::new("Review file"),
                        )
                        .clicked();
                    let paste = ui
                        .add_enabled(
                            !self.json.trim().is_empty(),
                            egui::Button::new("Review JSON"),
                        )
                        .clicked();
                    if file || paste {
                        let data = if file {
                            load_file(Path::new(self.file.trim()))
                        } else {
                            Ok(self.json.clone())
                        };
                        match data.and_then(|text| imported(&text, &p.key)) {
                            Ok(profile) => *action = Some(Action::Import(Box::new(profile))),
                            Err(e) => *error = e,
                        }
                    }
                });
            });
        });
    }

    fn history(&self, ui: &mut Ui, s: &Status, action: &mut Option<Action>) {
        section(ui, "History and reset", |ui| {
            hint(
                ui,
                "The last eight manual changes are kept for each profile.",
            );
            for (index, (when, label)) in s.history.iter().enumerate() {
                let age = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_sub(*when);
                let age = match age {
                    0..=59 => "Just now".to_string(),
                    60..=3599 => format!("{} min ago", age / 60),
                    3600..=86399 => format!("{} h ago", age / 3600),
                    _ => format!("{} d ago", age / 86400),
                };
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .button(if index == 0 { "Undo" } else { "Restore" })
                        .clicked()
                    {
                        *action = Some(Action::Restore(index));
                    }
                    ui.label(format!("Before {label}"));
                    ui.label(RichText::new(age).font(mono(10.5)).color(TEXT_DIM));
                });
            }
            if s.history.is_empty() {
                hint(ui, "No saved revisions yet.");
            }
            ui.add_space(4.);
            if ui
                .button(RichText::new("Reset active profile").color(RED))
                .clicked()
            {
                *action = Some(Action::Reset);
            }
        });
    }
}

fn percent(ui: &mut Ui, v: &mut f64, min: f64, max: f64, label: &str) {
    let mut pct = *v * 100.;
    if ui
        .add(
            egui::Slider::new(&mut pct, min..=max)
                .fixed_decimals(1)
                .suffix("%")
                .text(label),
        )
        .changed()
    {
        *v = pct / 100.;
    }
}

pub fn selector(ui: &mut Ui, s: &Status, width: f32) -> Option<String> {
    let mut choice = None;
    egui::ComboBox::from_id_salt("active-profile")
        .selected_text(if s.profile_name.is_empty() {
            "Profile"
        } else {
            &s.profile_name
        })
        .width(width)
        .truncate()
        .show_ui(ui, |ui| {
            for item in &s.profiles {
                let active = item.name == s.profile_name;
                if ui.selectable_label(active, &item.name).clicked() && !active {
                    choice = Some(item.name.clone());
                }
            }
        })
        .response
        .on_hover_text(format!("Active profile: {}", s.profile_name));
    choice
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_excludes_identity_and_import_preserves_y_direction_and_limits() {
        let mut linux = Profile::new("045e:1234:private");
        linux.left.center = (0.1, -0.1);
        linux.right.full_scale = [0.9, 0.8, 0.77, 0.88];
        let json = portable(&linux);
        assert!(!json.contains("private"));
        let win = imported(&json, "xinput:slot2").unwrap();
        assert_eq!(win.left.center, (0.1, 0.1));
        assert_eq!(win.right.full_scale, [0.9, 0.8, 0.88, 0.77]);
        assert_eq!(imported(&portable(&win), &linux.key).unwrap(), linux);
        assert_eq!(imported(&linux.to_json(), &linux.key).unwrap(), linux);
    }

    #[test]
    fn import_rejects_corrupt_or_unreasonable_data_before_confirmation() {
        let mut p = Profile::new("pad");
        p.tuning.response = 77.;
        assert!(imported(&p.to_json(), "pad").is_err());
        assert!(imported("{", "pad").is_err());
        assert!(imported(&"x".repeat(65537), "pad").is_err());
    }
}
