// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2599857a8b925667

//! Preferences are separate from portable controller profiles.

use crate::{
    desktop::{self, Tray, TrayEvent},
    motion,
    theme::*,
};
use eframe::egui::{self, RichText, Ui, ViewportCommand};
use restzero_core::{profile, provenance};
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

#[derive(Default, Copy, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    motion: Option<bool>,
    close_to_tray: bool,
    check_updates: bool,
}

impl Preferences {
    fn reduced(self, system: bool, env: Option<bool>) -> bool {
        env.or(self.motion).unwrap_or(system)
    }

    fn load() -> Self {
        motion::pref_path()
            .and_then(|p| std::fs::read(p.with_file_name("dashboard.json")).ok())
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_else(|| Self {
                motion: motion::legacy_preference(),
                ..Default::default()
            })
    }

    fn save(&self) -> Result<(), String> {
        let path = motion::pref_path()
            .ok_or("No user settings directory")?
            .with_file_name("dashboard.json");
        profile::atomic_write(
            &path,
            &serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| {
            format!(
                "Settings only apply this session. Cannot save {}: {e}",
                path.display()
            )
        })
    }
}

#[cfg(windows)]
fn system_reduced() -> bool {
    use winapi::um::winuser::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut enabled: i32 = 1;
    // SPI_GETCLIENTAREAANIMATION writes one Win32 BOOL into pvParam.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        ) != 0
            && enabled == 0
    }
}

#[cfg(not(windows))]
fn system_reduced() -> bool {
    // Plasma and GTK also work without a running desktop portal.
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
    {
        for (name, key) in [
            ("kdeglobals", "AnimationDurationFactor"),
            ("gtk-4.0/settings.ini", "gtk-enable-animations"),
            ("gtk-3.0/settings.ini", "gtk-enable-animations"),
        ] {
            if let Ok(text) = std::fs::read_to_string(dir.join(name)) {
                if text
                    .lines()
                    .filter_map(|line| line.split_once('='))
                    .any(|(k, v)| k.trim() == key && matches!(v.trim(), "0" | "0.0" | "false"))
                {
                    return true;
                }
            }
        }
    }
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedValue, Value},
    };
    let Ok(connection) = Connection::session() else {
        return false;
    };
    let Ok(proxy) = Proxy::new(
        &connection,
        "org.freedesktop.portal.Desktop",
        "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings",
    ) else {
        return false;
    };
    let value: zbus::Result<OwnedValue> = proxy.call(
        "Read",
        &("org.gnome.desktop.interface", "enable-animations"),
    );
    value
        .ok()
        .and_then(|v| Value::from(v).downcast::<bool>().ok())
        == Some(false)
}

type Release = Result<Option<String>, String>;

fn new_release(tag: &str, current: &str) -> Release {
    fn parse(s: &str) -> Option<[u32; 3]> {
        let mut parts = s.trim_start_matches('v').split('.');
        let version = [
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        ];
        parts.next().is_none().then_some(version)
    }
    let remote = parse(tag).ok_or("Unexpected GitHub release version")?;
    Ok((remote > parse(current).ok_or("Unknown local version")?).then(|| tag.to_owned()))
}

fn latest() -> Release {
    let json = ureq::get("https://api.github.com/repos/aritra2002/restzero/releases/latest")
        .set(
            "User-Agent",
            concat!("RestZero/", env!("CARGO_PKG_VERSION")),
        )
        .timeout(Duration::from_secs(8))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    let release: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    new_release(
        release["tag_name"]
            .as_str()
            .ok_or("Missing release version")?,
        provenance::VERSION,
    )
}

fn background<T: Send + 'static>(f: fn() -> T) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}

pub struct Settings {
    prefs: Preferences,
    env: Option<bool>,
    system: bool,
    animations: Option<Receiver<bool>>,
    updates: Option<Receiver<Release>>,
    release: Option<Release>,
    login: bool,
    tray: Option<Tray>,
    tray_error: String,
    started: bool,
    quitting: bool,
    pub hidden: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            prefs: Preferences::load(),
            env: std::env::var_os("RESTZERO_REDUCED_MOTION").map(|_| motion::env_reduced_motion()),
            system: false,
            animations: None,
            updates: None,
            release: None,
            login: false,
            tray: None,
            tray_error: String::new(),
            started: false,
            quitting: false,
            hidden: false,
        }
    }
}

impl Settings {
    pub fn reduced(&self) -> bool {
        self.prefs.reduced(self.system, self.env)
    }

    pub fn toggle_motion(&mut self) -> Result<(), String> {
        if self.env.is_some() {
            return Err(
                "Motion is set by RESTZERO_REDUCED_MOTION. Remove it to use the dashboard setting."
                    .into(),
            );
        }
        self.prefs.motion = Some(!self.reduced());
        self.prefs.save()
    }

    pub fn available(&self) -> Option<&str> {
        self.release
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|s| s.as_deref())
    }

    fn ready(&self) -> bool {
        self.tray.as_ref().is_some_and(Tray::ready)
    }

    fn hide(&mut self, ctx: &egui::Context) {
        if self.ready() {
            self.hidden = true;
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        }
    }

    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        embedded: bool,
        shutdown: Option<&desktop::Shutdown>,
    ) {
        if shutdown.is_some_and(desktop::Shutdown::requested) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if !self.started {
            self.started = true;
            self.login = desktop::login_enabled();
            self.animations = Some(background(system_reduced));
            if self.prefs.check_updates {
                self.updates = Some(background(latest));
            }
            if embedded {
                match Tray::start(ctx.clone()) {
                    Ok(tray) => {
                        if let Some(shutdown) = shutdown {
                            shutdown.bind(&tray);
                        }
                        self.tray = Some(tray);
                    }
                    Err(e) => self.tray_error = e,
                }
            } else {
                self.tray_error = "Tray integration is available in the desktop app.".into();
            }
        }
        if let Some(value) = self.animations.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.system = value;
            self.animations = None;
        }
        if let Some(release) = self.updates.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.release = Some(release);
            self.updates = None;
        }
        while let Some(event) = self.tray.as_ref().and_then(Tray::poll) {
            match event {
                TrayEvent::Show => self.hidden = false,
                TrayEvent::Quit => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                TrayEvent::Unavailable(e) => {
                    self.tray_error = e;
                    self.hidden = false;
                }
            }
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !self.quitting
            && self.prefs.close_to_tray
            && self.ready()
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide(ctx);
        }
    }

    /// Return true when the user requests a console toggle.
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        console: Option<bool>,
        embedded: bool,
        error: &mut String,
    ) -> bool {
        let before = self.prefs;
        let mut toggle = false;
        let mut login = self.login;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Settings").font(font_bold(23.0)));
            ui.label(
                RichText::new(format!("RestZero {}", provenance::VERSION))
                    .font(mono(11.))
                    .color(TEXT_FAINT),
            );
        });
        ui.add_space(4.0);
        section(ui, "Motion and display", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(self.env.is_none(), |ui| {
                    ui.selectable_value(&mut self.prefs.motion, None, "Follow system");
                    ui.selectable_value(&mut self.prefs.motion, Some(false), "Full motion");
                    ui.selectable_value(&mut self.prefs.motion, Some(true), "Reduced motion");
                });
                if before.motion != self.prefs.motion && self.prefs.motion.is_none() {
                    self.animations = Some(background(system_reduced));
                }
            });
            hint(
                ui,
                if self.env.is_some() {
                    "RESTZERO_REDUCED_MOTION overrides dashboard preferences."
                } else if self.reduced() {
                    "Reduced motion is active. Readings and state changes appear immediately."
                } else {
                    "Full motion is active. Only the graphics ease toward each sample."
                },
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("Zoom  {:.0}%", 100. * ui.ctx().zoom_factor()));
                if ui.button("Smaller").clicked() {
                    ui.ctx()
                        .set_zoom_factor((ui.ctx().zoom_factor() - 0.1).max(0.8));
                }
                if ui.button("Larger").clicked() {
                    ui.ctx()
                        .set_zoom_factor((ui.ctx().zoom_factor() + 0.1).min(2.0));
                }
                if ui.button("100%").clicked() {
                    ui.ctx().set_zoom_factor(1.0);
                }
                hint(ui, "Ctrl + / −    ·    Ctrl 0 resets");
            });
        });
        section(ui, "Desktop", |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        embedded,
                        egui::Checkbox::new(&mut login, "Start RestZero at login"),
                    )
                    .changed()
                {
                    match desktop::set_login(login) {
                        Ok(()) => self.login = login,
                        Err(e) => *error = e,
                    }
                }
                ui.add_enabled(
                    self.ready(),
                    egui::Checkbox::new(&mut self.prefs.close_to_tray, "Close to system tray"),
                );
                if ui
                    .add_enabled(self.ready(), egui::Button::new("Hide to tray"))
                    .clicked()
                {
                    self.hide(ui.ctx());
                }
                if let Some(shown) = console {
                    toggle = ui
                        .button(if shown {
                            "Hide console"
                        } else {
                            "Show console"
                        })
                        .clicked();
                }
                if ui.button("Quit RestZero").clicked() {
                    self.quitting = true;
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
            if self.ready() {
                hint(
                    ui,
                    "The engine keeps correcting input while hidden. Choose Show or Quit from the tray icon.",
                );
            } else if !self.tray_error.is_empty() {
                hint(
                    ui,
                    &format!("{} Closing the window quits RestZero.", self.tray_error),
                );
            } else {
                hint(ui, "Checking for a compatible system tray…");
            }
        });
        section(ui, "Updates and source", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut self.prefs.check_updates,
                    "Check GitHub Releases at startup",
                );
                let manual = ui
                    .add_enabled(self.updates.is_none(), egui::Button::new("Check now"))
                    .clicked();
                if manual || (self.prefs.check_updates && !before.check_updates) {
                    self.updates = Some(background(latest));
                }
                if self.updates.is_some() {
                    ui.label("Checking…");
                } else {
                    match &self.release {
                        Some(Ok(Some(tag))) => {
                            ui.hyperlink_to(
                                format!("Download {tag}"),
                                format!("{}/releases/latest", provenance::REPOSITORY_URL),
                            );
                        }
                        Some(Ok(None)) => {
                            ui.colored_label(GREEN, "Up to date");
                        }
                        Some(Err(e)) => {
                            ui.colored_label(AMBER, format!("Update check failed: {e}"));
                        }
                        None => {}
                    }
                }
            });
            hint(
                ui,
                "Checks contact GitHub for the latest version. Controller data stays local. Updates install manually.",
            );
            ui.horizontal_wrapped(|ui| {
                ui.hyperlink_to("Source and setup", provenance::REPOSITORY_URL);
                ui.hyperlink_to(provenance::LICENSE_SPDX, provenance::LICENSE_URL);
                if ui
                    .button("Copy build ID")
                    .on_hover_text(provenance::BUILD_ID)
                    .clicked()
                {
                    ui.ctx().copy_text(provenance::BUILD_ID.to_string());
                }
            });
        });
        if self.prefs != before {
            if let Err(e) = self.prefs.save() {
                *error = e;
            }
        }
        toggle
    }
}

pub fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    egui::Frame::none()
        .fill(PANEL)
        .stroke(egui::Stroke::new(1.0_f32, STROKE))
        .rounding(RADIUS_PANEL)
        .inner_margin(16.)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(title).font(font_bold(16.0)));
            ui.add_space(2.);
            add(ui);
        });
    ui.add_space(5.);
}

pub fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(font(12.)).color(TEXT_DIM));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_checks_only_offer_newer_stable_triplets() {
        assert_eq!(new_release("v1.1.1", "1.1.1").unwrap(), None);
        assert_eq!(
            new_release("v1.1.10", "1.1.9").unwrap().as_deref(),
            Some("v1.1.10")
        );
        assert_eq!(new_release("v1.12.0", "2.0.0").unwrap(), None);
        assert!(new_release("v1.2.0-preview", "1.1.1").is_err());
        assert!(new_release("v1.2.3.4", "1.1.1").is_err());
    }

    #[test]
    fn motion_uses_system_unless_the_user_overrode_it() {
        let mut p = Preferences::default();
        assert!(!p.check_updates && !p.close_to_tray);
        assert!(p.reduced(true, None));
        assert!(!p.reduced(false, None));
        p.motion = Some(false);
        assert!(!p.reduced(true, None));
        assert!(p.reduced(false, Some(true)));
    }
}
