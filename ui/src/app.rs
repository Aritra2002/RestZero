// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-167f0a37855bf3a1

//! Calibration Deck — the RestZero dashboard.
//!
//! A resizable native dashboard with a fixed logical composition: header
//! brand/connection lockup and actions, collapsible rescue drawer, hero Stick
//! Stage with triggers, drift history and schematic controller inputs, plus
//! standby states for startup, missing controller and offline engine.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, UiBuilder, Vec2,
};

use crate::api::{self, Status};
use crate::icons::Icon;
use crate::motion;
use crate::theme::{self, *};
use crate::widgets::history::{HistoryPanel, RecenterMarker, HISTORY};
use crate::widgets::inputs::Inputs;
use crate::widgets::standby::{Standby, StandbyKind};
use crate::widgets::stick_stage::StickStage;
use crate::widgets::triggers::Triggers;
use crate::widgets::{self, ButtonStyle};

/// Default window size for the Calibration Deck.
pub const WINDOW: [f32; 2] = [1120.0, 720.0];
/// Minimum usable window size — everything still fits without scrolling.
pub const MIN_WINDOW: [f32; 2] = [960.0, 640.0];

const HEADER_H: f32 = 46.0;
const FOOTER_H: f32 = 22.0;
const RESCUE_H: f32 = 58.0;
const STARTUP_GRACE: f64 = 1.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewKind {
    Connecting,
    Waiting,
    Offline,
    Connected,
}

impl ViewKind {
    fn standby(self) -> Option<StandbyKind> {
        match self {
            ViewKind::Connecting => Some(StandbyKind::Connecting),
            ViewKind::Waiting => Some(StandbyKind::Waiting),
            ViewKind::Offline => Some(StandbyKind::Offline),
            ViewKind::Connected => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderAction {
    Recalibrate,
    Reset,
    Console { shown: bool },
    Rescue,
}

pub struct App {
    rx: Receiver<Result<Status, String>>,
    status: Option<Status>,
    /// Rolling samples for 60 s, 8 channels:
    /// `[L out x, R out x, L raw x, R raw x, L out y, R out y, L raw y, R raw y]`.
    history: VecDeque<[f64; 8]>,
    total_samples: u64,
    markers: Vec<RecenterMarker>,
    /// (text, shown-until) flash feedback for actions.
    notice: Option<(String, Instant)>,
    logo: Option<egui::TextureHandle>,
    styled: bool,

    reduced: bool,
    started_at: Option<f64>,
    seen_api: bool,
    view_kind: Option<ViewKind>,
    view_start: f64,
    conn_mix: f32,

    rescue_open: bool,
    rescue_anim: f32,

    show_l: bool,
    show_r: bool,

    last_center: [Option<[f64; 2]>; 2],
    last_rest: [Option<f64>; 2],
    last_recenter_at: [Option<f64>; 2],
    last_rest_flash_at: [Option<f64>; 2],

    stick_stage: StickStage,
    triggers: Triggers,
    inputs: Inputs,
    history_panel: HistoryPanel,
    standby: Standby,
}

impl App {
    pub fn new(rx: Receiver<Result<Status, String>>) -> Self {
        Self {
            rx,
            status: None,
            history: VecDeque::with_capacity(HISTORY),
            total_samples: 0,
            markers: Vec::new(),
            notice: None,
            logo: None,
            styled: false,
            reduced: motion::preferred_reduced_motion(),
            started_at: None,
            seen_api: false,
            view_kind: None,
            view_start: 0.0,
            conn_mix: 0.0,
            rescue_open: false,
            rescue_anim: 0.0,
            show_l: true,
            show_r: true,
            last_center: [None, None],
            last_rest: [None, None],
            last_recenter_at: [None, None],
            last_rest_flash_at: [None, None],
            stick_stage: StickStage::new(),
            triggers: Triggers::new(),
            inputs: Inputs::new(),
            history_panel: HistoryPanel::new(),
            standby: Standby::new(),
        }
    }

    fn clear_live_state(&mut self) {
        self.history.clear();
        self.markers.clear();
        self.last_center = [None, None];
        self.last_rest = [None, None];
        self.last_recenter_at = [None, None];
        self.last_rest_flash_at = [None, None];
        self.stick_stage.reset();
        self.triggers.reset();
        self.inputs.reset();
        self.history_panel.reset();
    }

    fn drain_poller(&mut self, now: f64) {
        loop {
            match self.rx.try_recv() {
                Ok(Ok(s)) => {
                    self.seen_api = true;
                    if s.connected {
                        self.history.push_back([
                            s.left.out[0],
                            s.right.out[0],
                            s.left.raw[0],
                            s.right.raw[0],
                            s.left.out[1],
                            s.right.out[1],
                            s.left.raw[1],
                            s.right.raw[1],
                        ]);
                        if self.history.len() > HISTORY {
                            self.history.pop_front();
                        }
                        self.total_samples = self.total_samples.wrapping_add(1);

                        let sticks = [&s.left, &s.right];
                        for (i, stick) in sticks.into_iter().enumerate() {
                            match self.last_center[i] {
                                Some(prev) => {
                                    let dx = stick.center[0] - prev[0];
                                    let dy = stick.center[1] - prev[1];
                                    if (dx * dx + dy * dy).sqrt() > 0.0025 {
                                        self.last_center[i] = Some(stick.center);
                                        let throttled = self.last_recenter_at[i]
                                            .is_some_and(|t| now - t < 0.5);
                                        if !throttled {
                                            self.last_recenter_at[i] = Some(now);
                                            self.markers.push(RecenterMarker {
                                                abs_index: self
                                                    .total_samples
                                                    .saturating_sub(1),
                                                stick: i,
                                                at_time: now,
                                            });
                                            self.stick_stage.trigger_lock(i, now);
                                        }
                                    }
                                }
                                None => self.last_center[i] = Some(stick.center),
                            }
                            if self.markers.len() > 48 {
                                self.markers.remove(0);
                            }
                        }
                        for i in 0..2 {
                            let rest = s.triggers.rest[i];
                            match self.last_rest[i] {
                                Some(prev) if (rest - prev).abs() > 0.002 => {
                                    self.last_rest[i] = Some(rest);
                                    let throttled = self.last_rest_flash_at[i]
                                        .is_some_and(|t| now - t < 0.4);
                                    if !throttled {
                                        self.last_rest_flash_at[i] = Some(now);
                                        self.triggers.trigger_rest(i, now);
                                    }
                                }
                                None => self.last_rest[i] = Some(rest),
                                _ => {}
                            }
                        }
                    } else {
                        self.clear_live_state();
                    }
                    self.status = Some(s);
                }
                Ok(Err(_)) => {
                    self.status = None;
                    self.clear_live_state();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }

        let base = self.total_samples.saturating_sub(self.history.len() as u64);
        self.markers
            .retain(|m| (now - m.at_time) < 3.0 && m.abs_index >= base);
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.notice = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
    }

    fn connected(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.connected)
    }

    fn current_kind(&self, now: f64) -> ViewKind {
        match &self.status {
            Some(s) if s.connected => ViewKind::Connected,
            Some(_) => ViewKind::Waiting,
            None => {
                let in_grace = !self.seen_api
                    && now - self.started_at.unwrap_or(now) < STARTUP_GRACE;
                if in_grace {
                    ViewKind::Connecting
                } else {
                    ViewKind::Offline
                }
            }
        }
    }

    /// View crossfade progress: `(alpha, settle_y)`.
    fn view_progress(&self, now: f64, reduced: bool, kind: ViewKind) -> (f32, f32) {
        let elapsed = (now - self.view_start).max(0.0) as f32;
        let duration = if kind == ViewKind::Connecting {
            0.20
        } else if reduced {
            0.10
        } else {
            0.22
        };
        let raw = (elapsed / duration).clamp(0.0, 1.0);
        let eased = motion::ease_out_cubic(raw);
        let settle = if reduced {
            0.0
        } else {
            (1.0 - eased) * 6.0
        };
        (eased, settle)
    }

    /// Dark visuals, embedded typefaces and the brand mark; runs once.
    fn apply_style(&mut self, ctx: &egui::Context) {
        if self.styled {
            return;
        }
        self.styled = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        theme::install(ctx);

        let icon = eframe::icon_data::from_png_bytes(include_bytes!(
            "../../assets/branding/restzero-64.png"
        ))
        .expect("embedded RestZero logo PNG is valid");
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [icon.width as usize, icon.height as usize],
            &icon.rgba,
        );
        self.logo = Some(ctx.load_texture(
            "restzero-logo",
            image,
            egui::TextureOptions::LINEAR,
        ));
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt).clamp(0.0, 0.05);
        if self.started_at.is_none() {
            self.started_at = Some(now);
        }
        self.apply_style(ctx);
        self.drain_poller(now);

        // Expire flash notices.
        if let Some((_, until)) = &self.notice {
            if Instant::now() >= *until {
                self.notice = None;
            }
        }

        let kind = self.current_kind(now);
        if self.view_kind != Some(kind) {
            self.view_kind = Some(kind);
            self.view_start = now;
        }
        let target_mix = if self.connected() { 1.0 } else { 0.0 };
        self.conn_mix = motion::transition(
            self.conn_mix,
            target_mix,
            dt,
            0.22,
            self.reduced,
        );

        let rescue_supported = self.rescue_supported();
        if !rescue_supported {
            self.rescue_open = false;
        }
        let rescue_target = if self.rescue_open && rescue_supported {
            1.0
        } else {
            0.0
        };
        self.rescue_anim = motion::transition(
            self.rescue_anim,
            rescue_target,
            dt,
            0.22,
            self.reduced,
        );

        // The poller runs on its own thread; repaint on a 60 fps cadence so
        // telemetry springs, ripples and radar sweeps stay smooth.
        let repaint_ms = if self.status.is_some() || !self.reduced {
            16
        } else {
            120
        };
        ctx.request_repaint_after(Duration::from_millis(repaint_ms));

        let reduced = self.reduced;
        egui::CentralPanel::default()
            .frame(egui::Frame {
                inner_margin: egui::Margin::same(0.0),
                fill: CHASSIS,
                ..Default::default()
            })
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let painter = ui.painter().clone();
                theme::paint_backdrop(&painter, full);

                let margin = if full.width() < 1000.0 { 16.0 } else { 18.0 };
                let inner = full.shrink(margin);
                let header_rect = Rect::from_min_size(
                    inner.min,
                    Vec2::new(inner.width(), HEADER_H),
                );
                let (alpha, settle) = self.view_progress(now, reduced, kind);
                self.header(ui, header_rect, now, dt, reduced, alpha, settle);

                let mut y = header_rect.bottom() + 10.0;
                if self.rescue_anim > 0.002 && rescue_supported {
                    let eased = motion::ease_out_cubic(self.rescue_anim);
                    let h = RESCUE_H * eased;
                    let drawer = Rect::from_min_size(
                        Pos2::new(inner.left(), y),
                        Vec2::new(inner.width(), h),
                    );
                    let connected = self.connected();
                    let a = self.rescue_anim;
                    ui.scope_builder(UiBuilder::new().max_rect(drawer), |ui| {
                        ui.set_clip_rect(drawer);
                        ui.multiply_opacity(a);
                        self.rescue_drawer(ui, drawer, connected, reduced);
                    });
                    y += h + 10.0 * eased;
                }

                let footer_rect = Rect::from_min_size(
                    Pos2::new(inner.left(), inner.bottom() - FOOTER_H),
                    Vec2::new(inner.width(), FOOTER_H),
                );
                let main = Rect::from_min_max(
                    Pos2::new(inner.left(), y),
                    Pos2::new(inner.right(), (footer_rect.top() - 8.0).max(y + 120.0)),
                );

                if alpha > 0.001 {
                    let shifted = main.translate(Vec2::new(0.0, settle));
                    ui.scope_builder(UiBuilder::new().max_rect(shifted), |ui| {
                        ui.set_clip_rect(full);
                        ui.multiply_opacity(alpha);
                        match kind {
                            ViewKind::Connected => {
                                self.dashboard(ui, shifted, now, dt, reduced);
                            }
                            other => {
                                if let Some(sk) = other.standby() {
                                    let copied = self.standby.draw(
                                        ui, shifted, sk, now, dt, reduced,
                                    );
                                    if copied {
                                        self.flash("Command copied to clipboard");
                                    }
                                }
                            }
                        }
                    });
                }

                self.footer(ui, footer_rect, reduced);
            });
    }
}

impl App {
    fn rescue_supported(&self) -> bool {
        self.status.as_ref().is_some_and(|s| {
            s.rescue_lx.is_some()
                || s.rescue_ly.is_some()
                || s.rescue_rx.is_some()
                || s.rescue_ry.is_some()
        })
    }

    fn rescue_active_count(&self) -> usize {
        self.status.as_ref().map_or(0, |s| {
            [s.rescue_lx, s.rescue_ly, s.rescue_rx, s.rescue_ry]
                .iter()
                .filter(|v| **v == Some(true))
                .count()
        })
    }

    fn header(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        now: f64,
        _dt: f32,
        reduced: bool,
        fade: f32,
        settle: f32,
    ) {
        let connected = self.connected();
        let status_kind = self.view_kind.unwrap_or(ViewKind::Connecting);
        let device = self
            .status
            .as_ref()
            .map(|s| s.device.clone())
            .unwrap_or_default();
        let node = self
            .status
            .as_ref()
            .map(|s| s.virtual_node.clone())
            .unwrap_or_default();
        let console_shown = self.status.as_ref().and_then(|s| s.console);
        let show_console = console_shown.is_some() || cfg!(windows);
        let rescue_supported = self.rescue_supported();
        let rescue_count = self.rescue_active_count();
        let p = ui.painter().clone();

        // ── actions, right-to-left ───────────────────────────────────────
        let gap = 8.0;
        let mut x = rect.right();
        let btn_h = 34.0;
        let btn_y = rect.center().y - btn_h * 0.5;
        let mut buttons: Vec<(HeaderAction, Rect, &'static str, Icon, ButtonStyle, bool)> =
            Vec::new();

        if rescue_supported {
            let w = 104.0;
            x -= w;
            buttons.push((
                HeaderAction::Rescue,
                Rect::from_min_size(Pos2::new(x, btn_y), Vec2::new(w, btn_h)),
                "Rescue",
                Icon::Rescue,
                ButtonStyle::Ghost,
                connected,
            ));
            x -= gap;
        }
        if show_console {
            let shown = console_shown.unwrap_or(false);
            let w = 98.0;
            x -= w;
            buttons.push((
                HeaderAction::Console { shown },
                Rect::from_min_size(Pos2::new(x, btn_y), Vec2::new(w, btn_h)),
                "Console",
                Icon::Terminal,
                if shown {
                    ButtonStyle::ToggleOn
                } else {
                    ButtonStyle::Ghost
                },
                self.status.is_some() || cfg!(windows),
            ));
            x -= gap;
        }
        {
            let w = 88.0;
            x -= w;
            buttons.push((
                HeaderAction::Reset,
                Rect::from_min_size(Pos2::new(x, btn_y), Vec2::new(w, btn_h)),
                "Reset",
                Icon::Reset,
                ButtonStyle::Ghost,
                connected,
            ));
            x -= gap;
        }
        {
            let w = 126.0;
            x -= w;
            buttons.push((
                HeaderAction::Recalibrate,
                Rect::from_min_size(Pos2::new(x, btn_y), Vec2::new(w, btn_h)),
                "Recalibrate",
                Icon::Recalibrate,
                ButtonStyle::Primary,
                connected,
            ));
        }
        let buttons_left = x;

        // ── brand lockup ─────────────────────────────────────────────────
        let logo_size = 34.0;
        let logo_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - logo_size * 0.5),
            Vec2::splat(logo_size),
        );
        if let Some(logo) = &self.logo {
            let uv = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0));
            p.image(logo.id(), logo_rect, uv, Color32::WHITE);
        } else {
            p.rect_filled(logo_rect, 10.0, RAISED);
            p.rect_stroke(logo_rect, 10.0, Stroke::new(1.0_f32, STROKE));
        }
        let word_x = logo_rect.right() + 10.0;
        let rest_font = font_bold(18.5);
        let rest_w = p
            .layout_no_wrap("Rest".to_owned(), rest_font.clone(), TEXT)
            .size()
            .x;
        let word_y = rect.center().y - 13.0;
        p.text(
            Pos2::new(word_x, word_y),
            Align2::LEFT_TOP,
            "Rest",
            rest_font,
            TEXT,
        );
        p.text(
            Pos2::new(word_x + rest_w, word_y),
            Align2::LEFT_TOP,
            "Zero",
            font_bold(18.5),
            GREEN,
        );
        p.text(
            Pos2::new(word_x + 0.5, word_y + 21.0),
            Align2::LEFT_TOP,
            "CALIBRATION DECK",
            mono_medium(8.0),
            TEXT_FAINT,
        );
        let brand_w = 34.0 + 10.0 + (rest_w + 52.0).max(98.0);
        let brand_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.center().y - 20.0),
            Vec2::new(brand_w, 40.0),
        );
        ui.interact(
            brand_rect,
            ui.make_persistent_id("brand-lockup"),
            Sense::hover(),
        )
        .on_hover_text(restzero_core::provenance::dashboard_version("RestZero"));

        // ── connection pill ──────────────────────────────────────────────
        let pill_left = brand_rect.right() + 14.0;
        let pill_right = buttons_left - 12.0;
        if pill_right - pill_left > 90.0 {
            let pill = Rect::from_min_max(
                Pos2::new(pill_left, rect.center().y - 17.0),
                Pos2::new(pill_right, rect.center().y + 17.0),
            );
            let mix = self.conn_mix;
            let fill = theme::mix(RAISED, Color32::from_rgb(0x12, 0x1B, 0x17), mix);
            let edge = theme::mix(STROKE, alpha(GREEN, 0.34), mix);
            p.rect_filled(pill, 17.0, fill);
            p.rect_stroke(pill, 17.0, Stroke::new(1.0_f32, edge));
            p.rect_stroke(
                pill.shrink(1.0),
                16.0,
                Stroke::new(1.0_f32, Color32::from_white_alpha(7)),
            );

            let (dot_col, label) = match status_kind {
                ViewKind::Connected => (
                    GREEN,
                    if device.is_empty() {
                        "Controller connected".to_string()
                    } else {
                        device.clone()
                    },
                ),
                ViewKind::Waiting => (AMBER, "Waiting for controller".to_string()),
                ViewKind::Offline => (RED, "Engine offline".to_string()),
                ViewKind::Connecting => (AMBER, "Connecting to engine".to_string()),
            };
            let text_a = 0.25 + 0.75 * fade;
            let cy = pill.center().y + settle;
            let inner_l = pill.left() + 14.0;
            let inner_r = pill.right() - 14.0;

            // reserve room for the virtual node when there is space
            let node_font = mono(9.5);
            let node_w = if !node.is_empty() && status_kind == ViewKind::Connected {
                p.layout_no_wrap(node.clone(), node_font.clone(), TEXT_FAINT)
                    .size()
                    .x
            } else {
                0.0
            };
            let node_reserve = if node_w > 0.0 && pill.width() > 250.0 {
                node_w + 20.0
            } else {
                0.0
            };
            let label_font = font_medium(12.5);
            let max_label = (inner_r - inner_l - 16.0 - node_reserve).max(20.0);
            let label = truncate_to_width(&p, &label, label_font.clone(), max_label);
            let label_w = p
                .layout_no_wrap(label.clone(), label_font.clone(), TEXT)
                .size()
                .x;

            let pulse = if connected {
                1.0
            } else {
                0.4 + 0.6 * motion::breathe(now as f32, reduced)
            };
            let dot_pos = Pos2::new(inner_l + 3.5, cy);
            if connected {
                p.circle_filled(dot_pos, 8.0, alpha(GREEN, 0.10 * fade));
            }
            p.circle_filled(dot_pos, 3.5, alpha(dot_col, pulse * fade));

            let label_color = theme::mix(
                TEXT_DIM,
                TEXT,
                if connected { 1.0 } else { 0.15 },
            );
            p.text(
                Pos2::new(inner_l + 16.0, cy),
                Align2::LEFT_CENTER,
                label,
                label_font,
                alpha(label_color, text_a),
            );

            if node_reserve > 0.0 {
                let sep_x = inner_l + 16.0 + label_w + 11.0;
                let node_x = sep_x + 9.0;
                if node_x + node_w <= inner_r + 1.0 {
                    p.line_segment(
                        [
                            Pos2::new(sep_x, cy - 7.0),
                            Pos2::new(sep_x, cy + 7.0),
                        ],
                        Stroke::new(1.0_f32, alpha(STROKE_STRONG, text_a)),
                    );
                    p.text(
                        Pos2::new(node_x, cy),
                        Align2::LEFT_CENTER,
                        node.clone(),
                        node_font,
                        alpha(TEXT_FAINT, text_a),
                    );
                }
            }
        }

        // ── action buttons ───────────────────────────────────────────────
        let mut actions: Vec<HeaderAction> = Vec::new();
        for (action, brect, label, icon, style, enabled) in buttons {
            let id_salt = match action {
                HeaderAction::Recalibrate => "header-recalibrate",
                HeaderAction::Reset => "header-reset",
                HeaderAction::Console { .. } => "header-console",
                HeaderAction::Rescue => "header-rescue",
            };
            let resp = widgets::button(
                ui, brect, id_salt, label, Some(icon), style, enabled, reduced,
            );
            let resp = match action {
                HeaderAction::Recalibrate => resp.on_hover_text(
                    "Re-center both sticks at their current rest and relearn full range",
                ),
                HeaderAction::Reset => resp.on_hover_text(
                    "Reset learned centers, trigger rests and calibration profile",
                ),
                HeaderAction::Console { shown } => resp.on_hover_text(if shown {
                    "Hide the engine log console"
                } else {
                    "Show the engine log console (starts hidden)"
                }),
                HeaderAction::Rescue => resp.on_hover_text(
                    "D-pad rescue for dead stick sensors",
                ),
            };
            if resp.clicked() {
                actions.push(action);
            }
            if action == HeaderAction::Rescue && enabled && rescue_count > 0 {
                let badge_c = Pos2::new(brect.right() - 9.0, brect.top() + 8.0);
                p.circle_filled(badge_c, 7.2, AMBER);
                p.text(
                    badge_c,
                    Align2::CENTER_CENTER,
                    rescue_count.to_string(),
                    mono_bold(8.5),
                    Color32::from_rgb(0x1B, 0x13, 0x08),
                );
            }
        }
        for action in actions {
            match action {
                HeaderAction::Recalibrate => match api::post("recalibrate") {
                    Ok(()) => {
                        self.flash("Recalibrated - current rest is the new center");
                        self.stick_stage.trigger_lock(0, now);
                        self.stick_stage.trigger_lock(1, now);
                    }
                    Err(e) => self.flash(format!("Recalibrate failed: {e}")),
                },
                HeaderAction::Reset => match api::post("reset") {
                    Ok(()) => self.flash("Profile reset to defaults"),
                    Err(e) => self.flash(format!("Reset failed: {e}")),
                },
                HeaderAction::Console { shown } => match api::post("console") {
                    Ok(()) => self.flash(if shown {
                        "Console hidden"
                    } else {
                        "Console shown"
                    }),
                    Err(e) => self.flash(format!("Console toggle failed: {e}")),
                },
                HeaderAction::Rescue => {
                    self.rescue_open = !self.rescue_open;
                }
            }
        }
    }

    fn rescue_drawer(&mut self, ui: &mut Ui, rect: Rect, connected: bool, reduced: bool) {
        let p = ui.painter().clone();
        widgets::panel(&p, rect);
        let inner = rect.shrink2(Vec2::new(18.0, 0.0));
        let cy = rect.center().y;
        p.text(
            Pos2::new(inner.left(), cy - 9.0),
            Align2::LEFT_CENTER,
            "D-PAD RESCUE",
            mono_medium(10.0),
            TEXT_FAINT,
        );
        p.text(
            Pos2::new(inner.left(), cy + 9.0),
            Align2::LEFT_CENTER,
            "D-pad drives the selected dead sensor axis",
            font(11.5),
            TEXT_DIM,
        );

        let vals = self.status.as_ref().map(|s| {
            [s.rescue_lx, s.rescue_ly, s.rescue_rx, s.rescue_ry]
        });
        let Some(vals) = vals else { return };

        let specs: [(&str, Option<bool>, &str, &str, &str); 4] = [
            (
                "Left X",
                vals[0],
                "rescue-lx",
                "Left stick X rescue ON - D-pad left/right drives left stick X",
                "Left stick X rescue OFF - D-pad is D-pad again",
            ),
            (
                "Left Y",
                vals[1],
                "rescue-ly",
                "Left stick Y rescue ON - D-pad up/down drives left stick Y",
                "Left stick Y rescue OFF - D-pad is D-pad again",
            ),
            (
                "Right X",
                vals[2],
                "rescue-rx",
                "Right stick X rescue ON - D-pad left/right drives right stick X",
                "Right stick X rescue OFF - D-pad is D-pad again",
            ),
            (
                "Right Y",
                vals[3],
                "rescue-ry",
                "Right stick Y rescue ON - D-pad up/down drives right stick Y",
                "Right stick Y rescue OFF - D-pad is D-pad again",
            ),
        ];

        let w = 84.0;
        let h = 30.0;
        let y = cy - h * 0.5;
        let x0 = inner.right() - (w * 4.0 + 8.0 + 16.0 + 8.0);
        let xs = [x0, x0 + w + 8.0, x0 + w * 2.0 + 8.0 + 16.0, x0 + w * 3.0 + 8.0 + 16.0 + 8.0];
        let mut clicked: Option<(usize, bool)> = None;

        for (i, (label, on_opt, cmd, _, _)) in specs.into_iter().enumerate() {
            let on = on_opt.unwrap_or(false);
            let brect = Rect::from_min_size(Pos2::new(xs[i], y), Vec2::new(w, h));
            let resp = widgets::button(
                ui,
                brect,
                &format!("rescue-toggle-{i}"),
                label,
                None,
                if on {
                    ButtonStyle::ToggleOn
                } else {
                    ButtonStyle::ToggleOff
                },
                connected && on_opt.is_some(),
                reduced,
            )
            .on_hover_text(format!(
                "Dead stick sensor fallback for {label}. {cmd} toggles it."
            ));
            if resp.clicked() {
                clicked = Some((i, on));
            }
        }

        if let Some((i, was_on)) = clicked {
            let (label, _, cmd, on_msg, off_msg) = specs[i];
            match api::post(cmd) {
                Ok(()) => self.flash(if was_on { off_msg } else { on_msg }),
                Err(e) => self.flash(format!("{label} failed: {e}")),
            }
        }
    }

    fn dashboard(&mut self, ui: &mut Ui, main: Rect, now: f64, dt: f32, reduced: bool) {
        let Some(status) = self.status.clone() else { return };
        let gap = 14.0;
        let left_w = (main.width() - gap) * 0.57;
        let left = Rect::from_min_size(main.min, Vec2::new(left_w, main.height()));
        let right = Rect::from_min_size(
            Pos2::new(main.left() + left_w + gap, main.top()),
            Vec2::new(main.width() - left_w - gap, main.height()),
        );

        let vgap = 14.0;
        let stage_h = (left.height() - vgap) * 0.63;
        let stage_r = Rect::from_min_size(left.min, Vec2::new(left.width(), stage_h));
        let trig_r = Rect::from_min_size(
            Pos2::new(left.left(), left.top() + stage_h + vgap),
            Vec2::new(left.width(), (left.height() - stage_h - vgap).max(120.0)),
        );

        let show_inputs = status.buttons.is_some();
        let (graph_r, input_r) = if show_inputs {
            let ih = (main.height() * 0.30).clamp(168.0, 188.0);
            let gh = (main.height() - vgap - ih).max(160.0);
            (
                Rect::from_min_size(right.min, Vec2::new(right.width(), gh)),
                Some(Rect::from_min_size(
                    Pos2::new(right.left(), right.top() + gh + vgap),
                    Vec2::new(right.width(), ih),
                )),
            )
        } else {
            (right, None)
        };

        self.stick_stage
            .draw(ui, stage_r, &status, now, dt, reduced);
        self.triggers.draw(ui, trig_r, &status, now, dt, reduced);
        self.history_panel.draw(
            ui,
            graph_r,
            &self.history,
            self.total_samples,
            &mut self.show_l,
            &mut self.show_r,
            &self.markers,
            now,
            dt,
            reduced,
        );
        if let Some(ir) = input_r {
            self.inputs
                .draw(ui, ir, status.buttons.unwrap_or(0), dt, reduced);
        }
    }

    fn footer(&mut self, ui: &mut Ui, rect: Rect, reduced: bool) {
        let p = ui.painter().clone();
        let cy = rect.center().y;
        let left = match &self.status {
            Some(s) => format!("up {}", format_uptime(s.uptime_sec)),
            None => "polling 127.0.0.1:8477 ...".to_string(),
        };
        let left_font = mono(9.5);
        let left_w = p
            .layout_no_wrap(left.clone(), left_font.clone(), TEXT_FAINT)
            .size()
            .x;
        p.text(
            Pos2::new(rect.left(), cy),
            Align2::LEFT_CENTER,
            left,
            left_font,
            TEXT_FAINT,
        );

        let credit = restzero_core::provenance::credit();
        let credit_font = mono(9.5);
        let credit_x = rect.left() + left_w + 14.0;
        let credit_w = p
            .layout_no_wrap(credit.clone(), credit_font.clone(), TEXT_FAINT)
            .size()
            .x;
        p.text(
            Pos2::new(credit_x, cy),
            Align2::LEFT_CENTER,
            credit,
            credit_font,
            TEXT_FAINT,
        );
        let credit_rect = Rect::from_min_size(
            Pos2::new(credit_x, cy - 8.0),
            Vec2::new(credit_w, 16.0),
        );
        ui.interact(
            credit_rect,
            ui.make_persistent_id("footer-credit"),
            Sense::hover(),
        )
        .on_hover_text(restzero_core::provenance::dashboard_version("RestZero"));

        // Reduced-motion toggle chip on the right.
        let chip_label = "REDUCED MOTION";
        let chip_font = mono_medium(9.5);
        let chip_text_w = p
            .layout_no_wrap(chip_label.to_owned(), chip_font, TEXT)
            .size()
            .x;
        let chip_w = chip_text_w + 20.0;
        let chip_rect = Rect::from_min_size(
            Pos2::new(rect.right() - chip_w, cy - 11.0),
            Vec2::new(chip_w, 22.0),
        );
        let chip_resp = widgets::chip(
            ui,
            chip_rect,
            "reduced-motion",
            chip_label,
            reduced,
            None,
            reduced,
        )
        .on_hover_text("Reduce motion: remove ripples, breathing and sliding (or set RESTZERO_REDUCED_MOTION=1)");
        let toggled = chip_resp.clicked();

        // Flash notice to the left of the chip.
        if let Some((msg, until)) = &self.notice {
            let remaining = until.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                let alpha_mul = (remaining.as_secs_f32() / 0.35).clamp(0.0, 1.0);
                let color = if msg.to_lowercase().contains("fail") {
                    RED
                } else {
                    GREEN
                };
                let font = font_medium(11.0);
                let max_w = (chip_rect.left() - 18.0 - (credit_x + credit_w + 12.0)).max(60.0);
                let text = truncate_to_width(&p, msg, font.clone(), max_w);
                let w = p
                    .layout_no_wrap(text.clone(), font.clone(), color)
                    .size()
                    .x;
                p.text(
                    Pos2::new(chip_rect.left() - 16.0, cy),
                    Align2::RIGHT_CENTER,
                    text,
                    font,
                    alpha(color, alpha_mul),
                );
                let _ = w;
            }
        }

        if toggled {
            self.reduced = !self.reduced;
            motion::save_reduced_motion(self.reduced);
            self.flash(if self.reduced {
                "Reduced motion enabled"
            } else {
                "Full motion enabled"
            });
        }
    }
}

/// Human-readable uptime shown in the footer.
fn format_uptime(total_secs: u64) -> String {
    let days = total_secs / 86_400;
    let hours = (total_secs % 86_400) / 3_600;
    let mins = (total_secs % 3_600) / 60;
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

/// Truncate text to fit `max_w` using an ASCII ellipsis (no glyph tofu).
fn truncate_to_width(
    p: &egui::Painter,
    text: &str,
    font: FontId,
    max_w: f32,
) -> String {
    if p.layout_no_wrap(text.to_owned(), font.clone(), TEXT)
        .size()
        .x
        <= max_w
    {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let mut candidate: String = chars[..mid].iter().collect();
        candidate.push_str("...");
        if p.layout_no_wrap(candidate, font.clone(), TEXT)
            .size()
            .x
            <= max_w
        {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 {
        String::new()
    } else {
        let mut out: String = chars[..lo].iter().collect();
        out.push_str("...");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::format_uptime;

    #[test]
    fn uptime_formats_by_magnitude() {
        assert_eq!(format_uptime(0), "0s");
        assert_eq!(format_uptime(5), "5s");
        assert_eq!(format_uptime(59), "59s");
        assert_eq!(format_uptime(60), "1m 00s");
        assert_eq!(format_uptime(125), "2m 05s");
        assert_eq!(format_uptime(3599), "59m 59s");
        assert_eq!(format_uptime(3600), "1h 00m 00s");
        assert_eq!(format_uptime(3725), "1h 02m 05s");
        assert_eq!(format_uptime(86_400), "1d 00h 00m");
        assert_eq!(format_uptime(90_065), "1d 01h 01m");
    }
}
