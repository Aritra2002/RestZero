// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-167f0a37855bf3a1

//! Calibration Deck. The active controller and profile bind each command,
//! confirmation, measurement and diagnostic session to the same device.

use crate::api::{self, Action, Answer, Command, Output, Status};
use crate::guide::Guide;
use crate::health::Health;
use crate::live::Live;
use crate::profiles::Editor;
use crate::settings::{self, Settings};
use crate::widgets::{self, standby::StandbyKind};
use crate::{
    motion,
    theme::{self, *},
};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke, Ui, UiBuilder,
};
use restzero_core::provenance;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

pub const WINDOW: [f32; 2] = [1120., 720.];
pub const MIN_WINDOW: [f32; 2] = [960., 640.];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum Page {
    #[default]
    Live,
    Health,
    Profiles,
    Settings,
}

struct Pending {
    command: Command,
    rx: Receiver<Answer>,
    started: f64,
}

impl Pending {
    /// A successful profile command publishes its result before replying.
    /// Only that requested switch can carry a pending reply to another name.
    fn expects_switch(&self, before: &Status, after: &Status) -> bool {
        let expected = match &self.command.action {
            Action::Create { name, .. } | Action::Rename(name) => Some(name.trim()),
            Action::Switch(name) => Some(name.as_str()),
            Action::Delete => before.profiles.get(1).map(|p| p.name.as_str()),
            Action::Undelete => before.deleted_profile.as_deref(),
            _ => None,
        };
        expected == Some(after.profile_name.as_str())
            && after.revision == before.revision.saturating_add(1)
    }
}

struct Notice {
    message: String,
    at: f64,
}

struct Confirmation {
    command: Command,
    title: &'static str,
    text: String,
    destructive: bool,
}

impl Confirmation {
    fn new(s: &Status, action: Action) -> Self {
        let (title, text, destructive) = match &action {
            Action::Reset => (
                "Reset active profile",
                "This clears learned centers, travel, trigger calibration, Rescue and custom settings. \
                 Undo restores the previous values.".to_owned(),
                true,
            ),
            Action::Delete => (
                "Delete profile",
                if let Some(previous) = &s.deleted_profile {
                    format!("You can restore this profile from Profiles until another deletion. \
                             This replaces the deleted copy of {previous}.")
                } else {
                    "You can restore this profile and its history from Profiles until the next deletion.".into()
                },
                true,
            ),
            Action::Undelete => (
                "Swap profiles",
                format!(
                    "All profile slots are in use. Restore {} and move {} to the deleted slot? \
                     Both histories will be kept. You can swap back until the next deletion.",
                    s.deleted_profile.as_deref().unwrap_or("the deleted profile"),
                    s.profile_name
                ),
                false,
            ),
            Action::Import(p) => (
                "Import profile",
                format!(
                    "Replace calibration and settings, including Rescue and Calibration Lock. \
                     Imported deadzones: left {:.1}%, right {:.1}%. Your profile name and linked game \
                     stay the same. You can undo this change.",
                    p.left.deadzone * 100., p.right.deadzone * 100.
                ),
                false,
            ),
            Action::Configure { deadzones, .. } => (
                "Apply recommended deadzones",
                format!(
                    "Left: {:.1}% to {:.1}%. Right: {:.1}% to {:.1}%. \
                     The measured centers and travel will stay the same.",
                    s.left.deadzone * 100., deadzones[0] * 100.,
                    s.right.deadzone * 100., deadzones[1] * 100.
                ),
                false,
            ),
            _ => unreachable!("only changes with a review step have confirmations"),
        };
        Self {
            title,
            text,
            destructive,
            command: Command::for_status(s, action),
        }
    }
}

fn label(action: &Action) -> &'static str {
    match action {
        Action::QuickRecenter => "Stick centers",
        Action::Begin | Action::RecoverTriggers => "Rest captured",
        Action::Cancel => "Calibration cancelled",
        Action::Finish => "Guided calibration",
        Action::Reset => "Profile reset",
        Action::Rescue { .. } => "D-pad Rescue",
        Action::Configure { .. } => "Calibration settings",
        Action::Restore(_) => "Previous settings restored",
        Action::Create { .. } => "New profile",
        Action::Rename(_) => "Profile name",
        Action::Game(_) => "Game assignment",
        Action::Switch(_) | Action::ActivateGame(_) => "Profile switch",
        Action::Delete => "Profile deleted",
        Action::Undelete => "Profile restored",
        Action::Import(_) => "Imported calibration",
        Action::Console => "Console visibility",
    }
}

pub struct App {
    bridge: api::Bridge,
    pub(crate) shutdown: Option<std::sync::Arc<crate::desktop::Shutdown>>,
    status: Status,
    selected: String,
    selected_name: String,
    page: Page,
    pending: Option<Pending>,
    notice: Option<Notice>,
    error: String,
    confirm: Option<Confirmation>,
    guiding: bool,
    guide: Guide,
    health: Health,
    editor: Editor,
    settings: Settings,
    live: Live,
    minimized: bool,
    logo: Option<egui::TextureHandle>,
    last_poll: Option<f64>,
    view_start: f64,
    duration: f64,
    settle: bool,
    last_tab: Page,
}

impl App {
    pub fn new(bridge: api::Bridge) -> Self {
        Self {
            bridge,
            shutdown: None,
            status: Status {
                output: Output::Starting,
                ..Default::default()
            },
            selected: String::new(),
            selected_name: String::new(),
            page: Page::Live,
            pending: None,
            notice: None,
            error: String::new(),
            confirm: None,
            guiding: false,
            guide: Guide::default(),
            health: Health::default(),
            editor: Editor::default(),
            settings: Settings::default(),
            live: Live::default(),
            minimized: false,
            logo: None,
            last_poll: None,
            view_start: 0.,
            duration: 0.2,
            settle: true,
            last_tab: Page::Live,
        }
    }

    fn transition(&mut self, now: f64, duration: f64, settle: bool) {
        self.view_start = now;
        self.duration = duration;
        self.settle = settle;
    }

    fn flash(&mut self, message: impl Into<String>, now: f64) {
        self.notice = Some(Notice {
            message: message.into(),
            at: now,
        });
    }

    fn receive(&mut self, s: Status, now: f64) {
        if s.connected && !self.selected.is_empty() && self.selected != s.id {
            return;
        }
        if s.connected {
            self.selected.clone_from(&s.id);
            self.selected_name.clone_from(&s.device);
        }
        let old = &self.status;
        let new_pad =
            old.connected != s.connected || old.id != s.id || old.connection != s.connection;
        let new_profile = old.profile_name != s.profile_name;
        let output_changed = old.output != s.output;
        if new_pad || new_profile {
            self.health = Health::default();
            self.editor = Editor::default();
            self.guide = Guide::default();
            self.guiding = false;
            self.notice = None;
            self.error.clear();
            // A reply can arrive after an unplug and even after the same slot
            // has been reused. A console toggle belongs to the engine itself.
            if self.pending.as_ref().is_some_and(|p| {
                !matches!(p.command.action, Action::Console)
                    && (new_pad || !p.expects_switch(old, &s))
            }) {
                self.pending = None;
                self.error = if new_pad {
                    "Controller disconnected before confirmation. Check the profile before retrying."
                } else {
                    "Profile changed before confirmation. Check the previous profile before retrying."
                }.into();
            } else if s.connected && new_profile && !new_pad && self.pending.is_none() {
                self.flash(format!("Active profile: {}", s.profile_name), now);
            }
            self.transition(now, if new_pad { 0.20 } else { 0.18 }, new_pad);
        } else if output_changed {
            self.transition(now, 0.20, false);
        }
        if self
            .confirm
            .as_ref()
            .is_some_and(|c| !c.command.matches(&s))
        {
            self.confirm = None;
            self.error = "The active settings changed. Review the change again.".into();
        }
        if s.guide.is_some() {
            self.guiding = true;
            self.page = Page::Live;
        } else if self.status.guide.is_some() && self.pending.is_none() {
            self.guiding = false;
        }
        if self.live.record(&s, now)
            && self.page == Page::Health
            && !self.settings.hidden
            && !self.minimized
        {
            self.health.observe(&s, now);
        }
        self.status = s;
    }

    fn tick(&mut self, now: f64) {
        if let Some(result) = self.bridge.read(&self.selected) {
            let s = match result {
                Ok(s) => s,
                Err(_) if self.last_poll.is_none() && now < 1.4 => Status {
                    output: Output::Starting,
                    ..Default::default()
                },
                Err(detail) => Status {
                    output: Output::Stopped,
                    detail,
                    ..Default::default()
                },
            };
            if s.output != Output::Starting {
                self.last_poll = Some(now);
            }
            self.receive(s, now);
        } else if self.last_poll.is_some_and(|t| now - t > 1.5) && self.status.connected {
            self.receive(
                Status {
                    output: Output::Stopped,
                    detail: "Status feed interrupted. Reconnecting…".into(),
                    ..Default::default()
                },
                now,
            );
        }
        if self.notice.as_ref().is_some_and(|m| now - m.at > 3.8) {
            self.notice = None;
        }
        let Some(pending) = &self.pending else {
            return;
        };
        let answer = match pending.rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) if now - pending.started < 3.0 => return,
            Err(_) => {
                Err("No confirmation from the engine. Check the profile before retrying.".into())
            }
        };
        let pending = self.pending.take().unwrap();
        let action = &pending.command.action;
        match answer {
            Ok(()) => {
                let state = if action.saves() { "Saved" } else { "Applied" };
                self.flash(format!("{state} · {}", label(action)), now);
                self.error.clear();
                match action {
                    Action::Cancel | Action::Finish => {
                        self.guiding = false;
                        self.guide = Guide::default();
                        self.transition(now, 0.16, false);
                    }
                    Action::Begin | Action::RecoverTriggers => self.guiding = true,
                    _ => {}
                }
                if matches!(action, Action::QuickRecenter | Action::Finish) {
                    self.live.recentered(now);
                }
            }
            Err(message) => {
                self.error = format!("{} failed: {message}", label(action));
            }
        }
    }

    fn send(&mut self, s: &Status, action: Action, now: f64) {
        if self.pending.is_some() {
            return;
        }
        self.notice = None;
        self.error.clear();
        if matches!(action, Action::Cancel) && s.guide.is_none() {
            self.guiding = false;
            self.guide = Guide::default();
            return;
        }
        let command = Command::for_status(s, action);
        match self.bridge.submit(command.clone()) {
            Ok(rx) => {
                self.pending = Some(Pending {
                    command,
                    rx,
                    started: now,
                })
            }
            Err(message) => self.error = message,
        }
    }

    fn select(&mut self, id: String, now: f64) {
        if self.selected == id {
            return;
        }
        self.selected = id;
        self.selected_name = self
            .status
            .controllers
            .iter()
            .find(|c| c.id == self.selected)
            .map(|c| c.name.clone())
            .unwrap_or_default();
        self.receive(
            Status {
                output: Output::Starting,
                ..Default::default()
            },
            now,
        );
        self.tick(now);
    }

    fn standby_kind(&self) -> StandbyKind {
        match self.status.output {
            Output::Starting => StandbyKind::Connecting,
            Output::Stopped => StandbyKind::Offline,
            _ if !self.selected.is_empty() => StandbyKind::Pinned,
            _ => StandbyKind::Waiting,
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, now: f64) {
        if ctx.memory(|m| m.any_popup_open()) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            if self.confirm.take().is_some() {
                return;
            }
            if self.guiding {
                self.send(&self.status.clone(), Action::Cancel, now);
            } else {
                self.live.rescue_open = false;
            }
        }
        if self.confirm.is_some() || self.guiding {
            return;
        }
        for (key, page) in [
            (egui::Key::Num1, Page::Live),
            (egui::Key::Num2, Page::Health),
            (egui::Key::Num3, Page::Profiles),
            (egui::Key::Num4, Page::Settings),
        ] {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                self.page = page;
            }
        }
    }

    fn frame(&mut self, ctx: &egui::Context) {
        let (now, dt) = ctx.input(|i| (i.time, i.stable_dt.clamp(0., 0.05)));
        self.minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        self.tick(now);
        self.shortcuts(ctx, now);
        let reduced = self.settings.reduced();
        ctx.style_mut(|s| s.animation_time = if reduced { 0.0 } else { 0.15 });
        ctx.request_repaint_after(Duration::from_millis(
            if self.settings.hidden || self.minimized {
                500
            } else if self.status.connected
                || self.pending.is_some()
                || now - self.view_start < 0.25
            {
                16
            } else if reduced {
                250
            } else {
                33
            },
        ));
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(CHASSIS))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                theme::paint_backdrop(ui.painter(), rect);
                let margin = if rect.width() < 720. { 12. } else { 20. };
                let inner = rect.shrink2(vec2(margin, 8.));
                let head = Rect::from_min_size(
                    inner.min,
                    vec2(inner.width(), if inner.width() < 838. { 86. } else { 52. }),
                );
                self.header(ui, head, now, reduced);
                if self.last_tab != self.page {
                    self.last_tab = self.page;
                    self.transition(
                        now,
                        if self.page == Page::Health {
                            0.22
                        } else {
                            0.18
                        },
                        self.page == Page::Health,
                    );
                }
                let footer_h =
                    if inner.width() < 620. && (self.pending.is_some() || self.notice.is_some()) {
                        48.
                    } else {
                        26.
                    };
                let footer =
                    Rect::from_min_max(pos2(inner.left(), inner.bottom() - footer_h), inner.max);
                let main = Rect::from_min_max(
                    pos2(inner.left(), head.bottom() + 11.),
                    pos2(inner.right(), footer.top() - 10.),
                );
                if main.is_positive() {
                    let mut content = ui.new_child(UiBuilder::new().max_rect(main));
                    self.feedback(&mut content);
                    let height = content.available_height();
                    let key = (
                        self.page,
                        self.guiding,
                        self.confirm.is_some(),
                        self.status.connection,
                        self.status.profile_name.clone(),
                    );
                    egui::ScrollArea::both()
                        .id_salt(key)
                        .auto_shrink([false, false])
                        .show(&mut content, |ui| {
                            ui.set_min_width(ui.available_width().max(430.));
                            self.body(ui, now, dt, height, reduced);
                        });
                }
                self.footer(ui, footer, now, reduced);
            });
    }

    /// Keep failures within reach when the action came from a scrolled page.
    /// Bound long paths or engine messages so the page stays usable at 200%.
    fn feedback(&mut self, ui: &mut Ui) {
        let failed = !self.error.is_empty();
        let (message, color) = if failed {
            (&self.error, RED)
        } else if !self.status.profile_error.is_empty() {
            (&self.status.profile_error, AMBER)
        } else {
            return;
        };
        let dismiss = egui::ScrollArea::vertical()
            .id_salt(("feedback", message))
            .max_height((ui.available_height() / 3.).clamp(32., 100.))
            .min_scrolled_height(24.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let dismiss = failed && ui.small_button("Dismiss").clicked();
                    ui.add(egui::Label::new(RichText::new(message).color(color)).wrap());
                    dismiss
                })
                .inner
            })
            .inner;
        if dismiss {
            self.error.clear();
        }
    }

    fn body(&mut self, ui: &mut Ui, now: f64, dt: f32, height: f32, reduced: bool) {
        let s = self.status.clone();
        let top = ui.cursor().top();
        let busy = self.pending.is_some();
        if !s.detail.is_empty() && self.page != Page::Settings {
            ui.colored_label(AMBER, &s.detail);
        }
        if s.connected
            && s.detail.is_empty()
            && matches!(s.output, Output::Monitor | Output::Unavailable)
        {
            ui.colored_label(
                AMBER,
                "Virtual output is off. Games receive raw input. The gauges preview correction.",
            );
        }
        if s.double_input && self.page == Page::Live && !self.guiding {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(AMBER, "Possible double input");
                settings::hint(
                    ui,
                    "If a press counts twice, choose only the virtual controller in your game.",
                );
                ui.hyperlink_to(
                    "Setup help",
                    format!(
                        "{}/blob/main/docs/windows-setup.md",
                        provenance::REPOSITORY_URL
                    ),
                );
            });
        }
        if let Some(review) = &self.confirm {
            let mut accept = false;
            let mut cancel = false;
            settings::section(ui, review.title, |ui| {
                ui.label(
                    RichText::new(format!("{}  /  {}", s.device, s.profile_name))
                        .font(mono_medium(12.))
                        .color(AMBER),
                );
                ui.label(&review.text);
                ui.add_space(10.);
                ui.horizontal_wrapped(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    let color = if review.destructive { RED } else { GREEN };
                    accept = ui
                        .button(RichText::new(review.title).color(color))
                        .clicked();
                });
            });
            if cancel || accept {
                let review = self.confirm.take().unwrap();
                if accept && review.command.matches(&s) {
                    self.send(&s, review.command.action, now);
                }
            }
            return;
        }
        let fade = if reduced {
            1.
        } else {
            motion::ease_out_cubic(((now - self.view_start) / self.duration) as f32)
        };
        if self.settle && !reduced {
            ui.add_space((1. - fade) * 6.);
        }
        let mut action = None;
        ui.scope(|ui| {
            ui.multiply_opacity(fade);
            if self.page == Page::Settings {
                if self
                    .settings
                    .draw(ui, s.console, self.bridge.is_embedded(), &mut self.error)
                {
                    action = Some(Action::Console);
                }
            } else if !s.connected {
                let h = (height - (ui.cursor().top() - top)).max(400.);
                let (_, r) = ui.allocate_space(vec2(ui.available_width(), h));
                self.standby_kind().draw(ui, r, now, reduced);
            } else if self.guiding {
                action = self.guide.draw(ui, &s, now, reduced, busy);
            } else {
                match self.page {
                    Page::Live => {
                        action = self
                            .live
                            .controls(ui, &s, now, reduced, busy, &mut self.guiding);
                        if self.guiding {
                            self.guide = Guide::default();
                            self.transition(now, 0.16, false);
                        }
                        self.live.draw(
                            ui,
                            &s,
                            height - (ui.cursor().top() - top),
                            now,
                            dt,
                            reduced,
                        );
                    }
                    Page::Health => {
                        if let Some(deadzones) = self.health.draw(ui, &s, now, reduced) {
                            if let Some(p) = &s.profile {
                                self.confirm = Some(Confirmation::new(
                                    &s,
                                    Action::Configure {
                                        deadzones,
                                        tuning: p.tuning,
                                    },
                                ));
                            } else {
                                self.error =
                                    "This engine only supports read-only diagnostics.".into();
                            }
                        }
                    }
                    Page::Profiles => {
                        ui.add_enabled_ui(!busy, |ui| {
                            action =
                                self.editor
                                    .draw(ui, &s, self.bridge.is_embedded(), &mut self.error)
                        });
                    }
                    Page::Settings => unreachable!(),
                }
            }
        });
        if let Some(action) = action {
            let swap = matches!(action, Action::Undelete)
                && s.profiles.len() == restzero_core::profile::MAX_PROFILES;
            if swap || matches!(action, Action::Delete | Action::Reset | Action::Import(_)) {
                self.confirm = Some(Confirmation::new(&s, action));
            } else {
                self.send(&s, action, now);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.settings
            .tick(ctx, self.bridge.is_embedded(), self.shutdown.as_deref());
        self.frame(ctx);
    }
}

impl App {
    fn header(&mut self, ui: &mut Ui, r: Rect, now: f64, reduced: bool) {
        let p = ui.painter().clone();
        let narrow = r.width() < 838.;
        let cy = r.top() + 23.;
        let logo = self.logo.get_or_insert_with(|| {
            let image = eframe::icon_data::from_png_bytes(include_bytes!(
                "../../assets/branding/restzero-64.png"
            ))
            .expect("embedded brand icon");
            ui.ctx().load_texture(
                "restzero-logo",
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.width as usize, image.height as usize],
                    &image.rgba,
                ),
                egui::TextureOptions::LINEAR,
            )
        });
        let mark = Rect::from_center_size(pos2(r.left() + 17., cy), vec2(34., 34.));
        p.image(
            logo.id(),
            mark,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let name = p.text(
            pos2(mark.right() + 9., cy - 5.),
            Align2::LEFT_CENTER,
            "Rest",
            font_bold(18.5),
            TEXT,
        );
        p.text(
            pos2(name.right(), cy - 5.),
            Align2::LEFT_CENTER,
            "Zero",
            font_bold(18.5),
            GREEN,
        );
        p.text(
            pos2(name.left(), cy + 12.),
            Align2::LEFT_CENTER,
            "CALIBRATION DECK",
            mono_medium(8.),
            TEXT_FAINT,
        );
        ui.interact(
            Rect::from_min_size(r.min, vec2(136., 44.)),
            ui.make_persistent_id("brand"),
            Sense::hover(),
        )
        .on_hover_text(provenance::dashboard_version("RestZero"));
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0_f32, STROKE));
        let mut x = if narrow { r.left() } else { r.left() + 155. };
        let locked = self.guiding || self.confirm.is_some();
        for (i, (page, label, w)) in [
            (Page::Live, "Live", 60.),
            (Page::Health, "Health Check", 115.),
            (Page::Profiles, "Profiles", 82.),
            (Page::Settings, "Settings", 87.),
        ]
        .into_iter()
        .enumerate()
        {
            let active = page == self.page;
            let rect = Rect::from_min_size(
                pos2(x, if narrow { r.top() + 48. } else { r.top() + 4. }),
                vec2(w, 37.),
            );
            let response = ui.interact(
                rect,
                ui.make_persistent_id(page),
                if locked {
                    Sense::hover()
                } else {
                    Sense::click()
                },
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    !locked,
                    active,
                    label,
                )
            });
            let amount = if reduced {
                f32::from(active)
            } else {
                ui.ctx()
                    .animate_bool_with_time(response.id.with("active"), active, 0.16)
            };
            if response.hovered() && !locked {
                p.rect_filled(rect.shrink(2.), 8., RAISED);
            }
            if response.has_focus() {
                p.rect_stroke(rect, 9., Stroke::new(1.5_f32, GREEN));
            }
            let color = if locked {
                TEXT_FAINT
            } else if active {
                GREEN
            } else if response.hovered() {
                TEXT
            } else {
                TEXT_DIM
            };
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                font_medium(14.),
                color,
            );
            if amount > 0. {
                let half = (rect.width() - 24.) * 0.5 * amount;
                p.hline(
                    rect.center().x - half..=rect.center().x + half,
                    r.bottom() - 1.,
                    Stroke::new(2.0_f32, alpha(GREEN, amount)),
                );
            }
            if page == Page::Settings && self.settings.available().is_some() {
                p.circle_filled(rect.right_center() - vec2(4., 6.), 3., SKY);
            }
            if response
                .on_hover_text(if locked {
                    "Finish or cancel this step first.".to_owned()
                } else {
                    format!("{label}  ·  Ctrl+{}", i + 1)
                })
                .clicked()
            {
                self.page = page;
            }
            x = rect.right();
        }
        let status_left = r.right() - 139.;
        let start = if narrow { r.left() + 139. } else { x + 16. };
        let can_select = !locked && self.pending.is_none();
        let mut next = None;
        if !self.status.controllers.is_empty() || !self.selected.is_empty() || self.status.connected
        {
            let width = (status_left - start - 16.).clamp(94., 306.);
            let field =
                Rect::from_min_size(pos2(status_left - 16. - width, cy - 16.), vec2(width, 32.));
            let mut child = ui.new_child(UiBuilder::new().max_rect(field));
            child.spacing_mut().interact_size.y = 32.;
            if !can_select {
                child.disable();
            }
            let selected = if self.status.connected {
                self.status.device.as_str()
            } else if self.selected_name.is_empty() {
                "Choose controller"
            } else {
                &self.selected_name
            };
            egui::ComboBox::from_id_salt("controller")
                .width(width)
                .truncate()
                .selected_text(selected)
                .show_ui(&mut child, |ui| {
                    ui.label(
                        RichText::new("CONTROLLER")
                            .font(mono_medium(10.))
                            .color(TEXT_FAINT),
                    );
                    for c in &self.status.controllers {
                        if ui
                            .selectable_label(c.id == self.selected, &c.name)
                            .clicked()
                        {
                            next = Some(c.id.clone());
                        }
                    }
                    if !self.status.connected
                        && !self.selected.is_empty()
                        && ui.button("Wait for any controller").clicked()
                    {
                        next = Some(String::new());
                    }
                })
                .response
                .on_hover_text(format!(
                    "Controller: {selected}\nSelection stays pinned through disconnects."
                ));
        }
        if let Some(id) = next {
            self.select(id, now);
        }
        let s = &self.status;
        let (state, color) = match (s.connected, s.output) {
            (_, Output::Stopped) => ("Engine offline", RED),
            (false, Output::Starting) => ("Starting…", AMBER),
            (false, _) if !self.selected.is_empty() => ("Disconnected", AMBER),
            (false, _) => ("Waiting for pad", TEXT_DIM),
            (true, Output::Active) => ("Output active", GREEN),
            (true, Output::Monitor) => ("Monitor only", AMBER),
            (true, Output::Unavailable) => ("Output off", AMBER),
            (true, _) => ("Output unknown", AMBER),
        };
        let connection = if s.connected {
            s.battery.as_ref().map_or_else(
                || "Connected".to_owned(),
                |battery| format!("Connected · {battery}"),
            )
        } else if s.output == Output::Stopped {
            "No telemetry".into()
        } else if s.output == Output::Starting {
            "Checking devices".into()
        } else {
            "Engine online".into()
        };
        let glow = motion::breathe(now as f32, reduced || !s.connected);
        let dot = pos2(status_left + 6., cy - 8.);
        p.circle_filled(dot, 6.5, alpha(color, 0.14 * glow));
        p.circle_filled(dot, 3.5, color);
        p.text(
            pos2(status_left + 18., cy - 8.),
            Align2::LEFT_CENTER,
            state,
            font_medium(13.0),
            color,
        );
        p.text(
            pos2(status_left + 18., cy + 10.),
            Align2::LEFT_CENTER,
            &connection,
            mono(10.),
            TEXT_DIM,
        );
        let detail = if s.virtual_node.is_empty() {
            s.detail.clone()
        } else {
            format!("Virtual output: {}", s.virtual_node)
        };
        let readout = ui.interact(
            Rect::from_min_size(pos2(status_left, cy - 20.), vec2(139., 40.)),
            ui.make_persistent_id("output"),
            Sense::hover(),
        );
        readout.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Label,
                true,
                format!("{connection}. {state}. {detail}"),
            )
        });
        if !detail.is_empty() {
            readout.on_hover_text(detail);
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect, now: f64, reduced: bool) {
        let p = ui.painter().clone();
        let cy = rect.bottom() - 13.;
        let up = if self.last_poll.is_none() {
            "starting…".into()
        } else {
            format!("up {}", format_uptime(self.status.uptime_sec))
        };
        let uptime = p.text(
            pos2(rect.left(), cy),
            Align2::LEFT_CENTER,
            up,
            mono(9.5),
            TEXT_FAINT,
        );
        let credit = p.text(
            pos2(
                uptime.right() + if rect.width() < 460. { 12. } else { 24. },
                cy,
            ),
            Align2::LEFT_CENTER,
            provenance::credit(),
            mono(9.5),
            TEXT_FAINT,
        );
        ui.interact(
            credit,
            ui.make_persistent_id("footer-credit"),
            Sense::hover(),
        )
        .on_hover_text(provenance::dashboard_version("RestZero"));
        let toggle = Rect::from_center_size(pos2(rect.right() - 52., cy), vec2(104., 24.));
        let motion = widgets::chip(
            ui,
            toggle,
            "reduced-motion",
            "REDUCED MOTION",
            reduced,
            None,
            reduced,
        )
        .on_hover_text("Toggle reduced motion. Choose Follow system in Settings.");
        if motion.clicked() {
            match self.settings.toggle_motion() {
                Ok(()) => self.flash(
                    if self.settings.reduced() {
                        "Reduced motion enabled"
                    } else {
                        "Full motion enabled"
                    },
                    now,
                ),
                Err(e) => self.error = e,
            }
        }
        let message = if let Some(pending) = &self.pending {
            Some((
                format!("Pending · {}", label(&pending.command.action)),
                AMBER,
            ))
        } else if let Some(info) = &self.notice {
            let age = (now - info.at) as f32;
            let intensity = if reduced {
                1.0
            } else {
                motion::ease_out_cubic(age / 0.16).min(((3.8 - age) / 0.16).clamp(0., 1.))
            };
            Some((info.message.clone(), alpha(GREEN, intensity)))
        } else if rect.width() > 730. {
            self.settings
                .available()
                .map(|v| (format!("Update {v} available in Settings"), SKY))
        } else {
            None
        };
        if let Some((message, color)) = message {
            let row = if rect.height() > 30. {
                Rect::from_min_size(rect.min, vec2(rect.width(), 20.))
            } else {
                Rect::from_min_max(
                    pos2(credit.right() + 12., cy - 10.),
                    pos2(toggle.left() - 14., cy + 10.),
                )
            };
            let mut child = ui.new_child(
                UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            child
                .add(
                    egui::Label::new(RichText::new(&message).font(font_medium(12.)).color(color))
                        .truncate(),
                )
                .on_hover_text(message);
        }
    }
}

fn format_uptime(total_secs: u64) -> String {
    let days = total_secs / 86400;
    let hours = total_secs % 86400 / 3600;
    let mins = total_secs % 3600 / 60;
    let secs = total_secs % 60;
    if days > 0 {
        format!("{days}d {hours:02}h {mins:02}m")
    } else if hours > 0 {
        format!("{hours}h {mins:02}m {secs:02}s")
    } else if mins > 0 {
        format!("{mins}m {secs:02}s")
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests;
