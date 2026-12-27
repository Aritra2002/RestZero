// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-167f0a37855bf3a1

//! Single-window dashboard — a fixed, non-resizable bento layout.
//!
//! Every section derives its rectangle from the window rect, so all
//! controls fit without scrolling at the default size (920x620) and
//! grow proportionally when the window is maximized. The window itself
//! cannot be resized manually; the maximize button still works.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, Shape, Vec2};

use crate::api::{self, Status};

/// 60 seconds of history at the 30 Hz poll rate.
const HISTORY: usize = 60 * 30;

/// XInput `wButtons` bits in dashboard order: dpad, system, shoulders,
/// face. (The Guide bit 0x0400 is never reported by XInput — skipped.)
/// Split 7 + 7 into two lamp rows.
const BUTTONS: [(&str, u32); 14] = [
    ("↑", 0x0001),
    ("↓", 0x0002),
    ("←", 0x0004),
    ("→", 0x0008),
    ("Start", 0x0010),
    ("Back", 0x0020),
    ("L3", 0x0040),
    ("R3", 0x0080),
    ("LB", 0x0100),
    ("RB", 0x0200),
    ("A", 0x1000),
    ("B", 0x2000),
    ("X", 0x4000),
    ("Y", 0x8000),
];

/// Fixed default window size — the layout is computed to fit exactly.
pub const WINDOW: [f32; 2] = [920.0, 620.0];

// ── palette ────────────────────────────────────────────────────────────
const BG: Color32 = Color32::from_rgb(12, 12, 15);
const CARD: Color32 = Color32::from_rgb(20, 20, 25);
const CARD_EDGE: Color32 = Color32::from_rgb(34, 34, 42);
const INSET: Color32 = Color32::from_rgb(9, 9, 12);
const GREEN: Color32 = Color32::from_rgb(77, 208, 128);
const BLUE: Color32 = Color32::from_rgb(116, 176, 255);
const ORANGE: Color32 = Color32::from_rgb(232, 158, 66);
const TEXT: Color32 = Color32::from_gray(232);
const DIM: Color32 = Color32::from_gray(152);
const FAINT: Color32 = Color32::from_gray(105);
const LAMP_OFF: Color32 = Color32::from_rgb(28, 28, 34);
const LAMP_OFF_TXT: Color32 = Color32::from_gray(120);

pub struct App {
    rx: Receiver<Result<Status, String>>,
    status: Option<Status>,
    /// Rolling samples for 60 s, 8 channels:
    /// `[L out x, R out x, L raw x, R raw x, L out y, R out y, L raw y, R raw y]`.
    history: VecDeque<[f64; 8]>,
    /// (text, shown-until) flash feedback for button presses.
    notice: Option<(String, Instant)>,
    /// Logo mark texture, loaded once from the embedded PNG.
    logo: Option<egui::TextureHandle>,
    /// One-time theme/viewport setup.
    styled: bool,
}

impl App {
    pub fn new(rx: Receiver<Result<Status, String>>) -> Self {
        Self {
            rx,
            status: None,
            history: VecDeque::with_capacity(HISTORY),
            notice: None,
            logo: None,
            styled: false,
        }
    }

    fn drain_poller(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Ok(s)) => {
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
                    } else {
                        self.history.clear();
                    }
                    self.status = Some(s);
                }
                Ok(Err(_)) => {
                    self.status = None;
                    self.history.clear();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.notice = Some((msg.into(), Instant::now() + Duration::from_secs(3)));
    }

    fn connected(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.connected)
    }

    /// Dark theme with the dashboard palette; runs once.
    fn apply_style(&mut self, ctx: &egui::Context) {
        if self.styled {
            return;
        }
        self.styled = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(
            egui::SystemTheme::Dark,
        ));
        let mut v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = BG;
        v.extreme_bg_color = INSET;
        v.selection.bg_fill = GREEN;
        v.selection.stroke = egui::Stroke::new(1.0_f32, Color32::from_gray(90));
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, CARD_EDGE);
        v.widgets.inactive.bg_fill = LAMP_OFF;
        v.widgets.hovered.bg_fill = Color32::from_rgb(40, 40, 50);
        v.widgets.active.bg_fill = GREEN;
        v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, Color32::BLACK);
        v.slider_trailing_fill = true;
        ctx.set_visuals(v);
        ctx.style_mut(|s| {
            s.spacing.item_spacing = Vec2::new(8.0, 6.0);
            s.spacing.button_padding = Vec2::new(10.0, 4.0);
        });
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
        self.drain_poller();
        // The poller thread can't wake egui itself — keep repainting so
        // fresh status (and every button tap) appears instantly, even
        // with the mouse motionless. 30 Hz while data flows, slower when
        // the backend is unreachable (also expires any notice).
        ctx.request_repaint_after(if self.status.is_some() {
            Duration::from_millis(33)
        } else {
            Duration::from_millis(250)
        });
        self.apply_style(ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame {
                inner_margin: egui::Margin::same(14.0),
                fill: BG,
                ..Default::default()
            })
            .show(ctx, |ui| {
                self.header(ui);
                ui.separator();
                // Reserve the footer row first, then hand the rest of
                // the window to the cards: nothing ever overflows.
                let sp = ui.spacing().item_spacing.y;
                let footer_h =
                    sp + 1.0 + sp + ui.text_style_height(&egui::TextStyle::Small);
                let main_h = (ui.available_height() - footer_h).max(160.0);
                let (main, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), main_h),
                    egui::Sense::hover(),
                );
                if self.connected() {
                    self.dashboard(ui, main);
                } else {
                    self.disconnected(ui, main);
                }
                ui.separator();
                self.footer(ui);
            });
    }
}

impl App {
    /// Two-row header: identity + app actions on top, dedicated D-pad
    /// rescue controls below when the backend supports them. Every control
    /// stays visible at 920x620 and scales with the window.
    fn header(&mut self, ui: &mut egui::Ui) {
        // Row 1 — live identity on the left, console + actions on the right.
        ui.horizontal(|ui| {
            let (dot, text) = match &self.status {
                Some(s) if s.connected => (
                    Color32::from_rgb(70, 200, 120),
                    s.device.clone(),
                ),
                Some(s) => (
                    Color32::from_rgb(230, 120, 60),
                    if s.device.is_empty() {
                        "waiting for controller".to_string()
                    } else {
                        s.device.clone()
                    },
                ),
                None => (
                    Color32::from_rgb(230, 120, 60),
                    "backend not reachable — is the engine running?".to_string(),
                ),
            };
            // RestZero mark + Rest (white) / Zero (green) wordmark.
            if let Some(logo) = &self.logo {
                ui.add(
                    egui::Image::new(egui::load::SizedTexture::new(
                        logo.id(),
                        Vec2::splat(28.0),
                    ))
                    .fit_to_exact_size(Vec2::splat(28.0)),
                )
                .on_hover_text(restzero_core::provenance::version("RestZero"));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(
                    egui::RichText::new("Rest")
                        .size(16.5)
                        .strong()
                        .color(TEXT),
                );
                ui.label(
                    egui::RichText::new("Zero")
                        .size(16.5)
                        .strong()
                        .color(GREEN),
                );
            })
            .response
            .on_hover_text(restzero_core::provenance::version("RestZero"));
            ui.add_space(4.0);

            // Painted dot — the "●" glyph isn't in egui's bundled fonts
            // and renders as tofu on some systems.
            let (dot_rect, _) = ui.allocate_exact_size(
                Vec2::new(10.0, 10.0),
                egui::Sense::hover(),
            );
            ui.painter().circle_filled(dot_rect.center(), 4.0, dot);
            ui.label(egui::RichText::new(text).size(14.5).color(TEXT));
            if let Some(s) = &self.status {
                if !s.virtual_node.is_empty() {
                    ui.add_space(3.0);
                    ui.label(egui::RichText::new("·").color(FAINT));
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(&s.virtual_node)
                            .monospace()
                            .size(11.0)
                            .color(FAINT),
                    );
                }
            }

            let connected = self.connected();
            let console = self.status.as_ref().and_then(|s| s.console);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        connected,
                        action_button(egui::RichText::new("↺ Reset profile")),
                    )
                    .clicked()
                {
                    match api::post("reset") {
                        Ok(()) => self.flash("Profile reset to defaults"),
                        Err(e) => self.flash(format!("Reset failed: {e}")),
                    }
                }
                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        connected,
                        action_button(
                            egui::RichText::new("⚡ Recalibrate now").color(GREEN),
                        ),
                    )
                    .on_hover_text(
                        "Re-center both sticks at their current rest and relearn full range",
                    )
                    .clicked()
                {
                    match api::post("recalibrate") {
                        Ok(()) => {
                            self.flash("Recalibrated — current rest is the new center")
                        }
                        Err(e) => self.flash(format!("Recalibrate failed: {e}")),
                    }
                }
                // Shown when the backend reports console support (Windows),
                // and on Windows even while the backend is unreachable.
                if console.is_some() || cfg!(windows) {
                    let shown = console.unwrap_or(false);
                    ui.add_space(10.0);
                    if ui
                        .add(toggle_button(
                            if shown { "Hide console" } else { "Show console" },
                            shown,
                        ))
                        .on_hover_text(
                            "Show or hide the engine's log console window (starts hidden)",
                        )
                        .clicked()
                    {
                        match api::post("console") {
                            Ok(()) => self.flash(if shown {
                                "Console hidden"
                            } else {
                                "Console shown"
                            }),
                            Err(e) => self.flash(format!("Console toggle failed: {e}")),
                        }
                    }
                }
            });
        });

        // Row 2 — dead-sensor fallbacks, grouped by stick so the left
        // and right sections read at a glance. Hidden on backends that
        // don't support rescue (all four report None).
        let connected = self.connected();
        let rescue_lx = self.status.as_ref().and_then(|s| s.rescue_lx);
        let rescue_ly = self.status.as_ref().and_then(|s| s.rescue_ly);
        let rescue_rx = self.status.as_ref().and_then(|s| s.rescue_rx);
        let rescue_ry = self.status.as_ref().and_then(|s| s.rescue_ry);
        if [rescue_lx, rescue_ly, rescue_rx, rescue_ry]
            .iter()
            .any(|v| v.is_some())
        {
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("D-PAD RESCUE")
                        .monospace()
                        .size(10.0)
                        .color(FAINT),
                );
                ui.add_space(6.0);

                ui.label(
                    egui::RichText::new("LEFT STICK")
                        .monospace()
                        .size(10.0)
                        .color(DIM),
                );
                ui.add_space(2.0);
                if let Some(on) = rescue_lx {
                    self.rescue_toggle(
                        ui,
                        connected,
                        "X: D-pad",
                        "rescue-lx",
                        on,
                        "Dead left-stick X sensor: D-pad left/right drives full left-stick \
                         horizontal. Can be on with any other rescue.",
                        "Left stick X rescue ON — D-pad left/right drives left stick X",
                        "Left stick X rescue OFF — D-pad is D-pad again",
                    );
                }
                if let Some(on) = rescue_ly {
                    self.rescue_toggle(
                        ui,
                        connected,
                        "Y: D-pad",
                        "rescue-ly",
                        on,
                        "Dead left-stick Y sensor: D-pad up/down drives full left-stick \
                         vertical. Can be on with any other rescue.",
                        "Left stick Y rescue ON — D-pad up/down drives left stick Y",
                        "Left stick Y rescue OFF — D-pad is D-pad again",
                    );
                }

                ui.add_space(6.0);
                let (sep, _) = ui.allocate_exact_size(
                    Vec2::new(1.0, 16.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(sep, 0.0, CARD_EDGE);
                ui.add_space(6.0);

                ui.label(
                    egui::RichText::new("RIGHT STICK")
                        .monospace()
                        .size(10.0)
                        .color(DIM),
                );
                ui.add_space(2.0);
                if let Some(on) = rescue_rx {
                    self.rescue_toggle(
                        ui,
                        connected,
                        "X: D-pad",
                        "rescue-rx",
                        on,
                        "Dead right-stick X sensor: D-pad left/right drives full right-stick \
                         horizontal. Can be on with any other rescue.",
                        "Right stick X rescue ON — D-pad left/right drives right stick X",
                        "Right stick X rescue OFF — D-pad is D-pad again",
                    );
                }
                if let Some(on) = rescue_ry {
                    self.rescue_toggle(
                        ui,
                        connected,
                        "Y: D-pad",
                        "rescue-ry",
                        on,
                        "Dead right-stick Y sensor: D-pad up/down drives full right-stick \
                         vertical. Can be on with any other rescue.",
                        "Right stick Y rescue ON — D-pad up/down drives right stick Y",
                        "Right stick Y rescue OFF — D-pad is D-pad again",
                    );
                }
            });
        }
        ui.add_space(7.0);
    }

    /// One D-pad rescue toggle. Active state is the green fill; the
    /// tooltip names the broken axis and the flash confirms the change.
    #[allow(clippy::too_many_arguments)]
    fn rescue_toggle(
        &mut self,
        ui: &mut egui::Ui,
        connected: bool,
        label: &str,
        cmd: &str,
        on: bool,
        tooltip: &str,
        on_msg: &str,
        off_msg: &str,
    ) {
        if ui
            .add_enabled(connected, toggle_button(label, on))
            .on_hover_text(tooltip)
            .clicked()
        {
            match api::post(cmd) {
                Ok(()) => self.flash(if on { off_msg } else { on_msg }),
                Err(e) => self.flash(format!("{label} failed: {e}")),
            }
        }
    }

    /// The bento: two columns split from the window rect — sticks and
    /// triggers on the left, drift graph and input lamps on the right.
    fn dashboard(&self, ui: &mut egui::Ui, main: Rect) {
        let Some(s) = &self.status else { return };
        let p = ui.painter();
        let gap = 10.0;
        let left_w = (main.width() - gap) * 0.55;
        let left = Rect::from_min_size(main.min, Vec2::new(left_w, main.height()));
        let right = Rect::from_min_size(
            Pos2::new(main.left() + left_w + gap, main.top()),
            Vec2::new(main.width() - left_w - gap, main.height()),
        );
        let v_split = |r: Rect, frac: f32| {
            let h = (r.height() - gap) * frac;
            (
                Rect::from_min_size(r.min, Vec2::new(r.width(), h)),
                Rect::from_min_size(
                    Pos2::new(r.left(), r.top() + h + gap),
                    Vec2::new(r.width(), r.height() - h - gap),
                ),
            )
        };
        let (sticks_r, trig_r) = v_split(left, 0.62);
        let show_buttons = s.buttons.is_some();
        let (graph_r, btn_r) = if show_buttons {
            v_split(right, 0.66)
        } else {
            (right, right)
        };

        // STICKS
        let dz = if (s.left.deadzone - s.right.deadzone).abs() > 1e-6 {
            format!("dz {:.2} / {:.2}", s.left.deadzone, s.right.deadzone)
        } else {
            format!("dz {:.2}", s.left.deadzone)
        };
        let content = card(p, sticks_r, "STICKS", Some((&dz, FAINT)));
        Self::draw_sticks(p, content, s);

        // TRIGGERS
        let content = card(p, trig_r, "TRIGGERS", None);
        Self::draw_triggers(p, content, s);

        // DRIFT
        let content = card(p, graph_r, "DRIFT · SOLID OUT / DASHED RAW", None);
        Self::draw_legend(p, content);
        self.draw_graph(p, content);

        // INPUTS
        if show_buttons {
            let bits = s.buttons.unwrap_or(0);
            let n = bits.count_ones();
            let (cnt, col) = if n > 0 {
                (format!("{n} DOWN"), GREEN)
            } else {
                ("IDLE".to_string(), FAINT)
            };
            let content = card(p, btn_r, "INPUTS", Some((&cnt, col)));
            Self::draw_buttons(p, content, bits);
        }
    }

    /// Two stick scopes: outer ring = range edge, dashed ring =
    /// deadzone, ghost dot = raw, solid dot = corrected output.
    fn draw_sticks(p: &egui::Painter, r: Rect, s: &Status) {
        let gutter = 14.0;
        let col_w = (r.width() - gutter) / 2.0;
        let cap_h = 40.0;
        let circle = col_w.min(r.height() - cap_h).clamp(72.0, 360.0);
        let block = circle + cap_h;
        let top = r.top() + ((r.height() - block) * 0.5).max(0.0);
        for (i, (label, stick)) in [("LEFT", &s.left), ("RIGHT", &s.right)]
            .into_iter()
            .enumerate()
        {
            let col_l = r.left() + i as f32 * (col_w + gutter);
            stick_circle(
                p,
                Pos2::new(col_l + col_w / 2.0, top + circle / 2.0),
                circle / 2.0 - 2.0,
                stick,
            );
            let cap = top + circle + 6.0;
            p.text(
                Pos2::new(col_l, cap),
                egui::Align2::LEFT_TOP,
                label,
                FontId::proportional(13.0),
                TEXT,
            );
            p.text(
                Pos2::new(col_l + col_w, cap),
                egui::Align2::RIGHT_TOP,
                format!("out ({:+.3}, {:+.3})", stick.out[0], stick.out[1]),
                FontId::monospace(11.5),
                GREEN,
            );
            p.text(
                Pos2::new(col_l, cap + 17.0),
                egui::Align2::LEFT_TOP,
                format!("raw ({:+.3}, {:+.3})", stick.raw[0], stick.raw[1]),
                FontId::monospace(11.0),
                FAINT,
            );
        }
    }
}

impl App {
    /// LT/RT gauges: ghost bar = raw pull, solid = corrected output,
    /// orange tick = learned rest position (where drift used to sit).
    fn draw_triggers(p: &egui::Painter, r: Rect, s: &Status) {
        let row_h = r.height() / 2.0;
        let block_h = 58.0;
        for i in 0..2 {
            let name = if i == 0 { "LT" } else { "RT" };
            let raw = s.triggers.raw[i].clamp(0.0, 1.0);
            let out = s.triggers.out[i].clamp(0.0, 1.0);
            let rest = s.triggers.rest[i];
            let top =
                r.top() + i as f32 * row_h + ((row_h - block_h) * 0.5).max(0.0);
            p.text(
                Pos2::new(r.left(), top),
                egui::Align2::LEFT_TOP,
                name,
                FontId::proportional(13.0),
                TEXT,
            );
            p.text(
                Pos2::new(r.right(), top),
                egui::Align2::RIGHT_TOP,
                format!("{out:.0}%"),
                FontId::monospace(13.0),
                GREEN,
            );
            let bar = Rect::from_min_size(
                Pos2::new(r.left(), top + 19.0),
                Vec2::new(r.width(), 22.0),
            );
            p.rect_filled(bar, 5.0, INSET);
            p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    Vec2::new(bar.width() * raw as f32, bar.height()),
                ),
                5.0,
                Color32::from_gray(64),
            );
            p.rect_filled(
                Rect::from_min_size(
                    bar.min,
                    Vec2::new(bar.width() * out as f32, bar.height()),
                ),
                5.0,
                GREEN,
            );
            // hairline track so an empty bar is still visible
            p.rect_stroke(bar, 5.0, (1.0, CARD_EDGE));
            if rest > 0.0 {
                let x = bar.left() + bar.width() * rest as f32;
                p.line_segment(
                    [Pos2::new(x, bar.top()), Pos2::new(x, bar.bottom())],
                    (1.2, ORANGE),
                );
            }
            p.text(
                Pos2::new(r.left(), top + 45.0),
                egui::Align2::LEFT_TOP,
                format!("raw {raw:.0}%   rest {rest:.0}%"),
                FontId::monospace(11.0),
                FAINT,
            );
        }
    }

    /// Legend swatches pinned to the right of the DRIFT card title.
    fn draw_legend(p: &egui::Painter, r: Rect) {
        let ty = r.top() - 19.0;
        let right = r.right();
        p.text(
            Pos2::new(right, ty),
            egui::Align2::RIGHT_TOP,
            "R",
            FontId::monospace(11.0),
            GREEN,
        );
        p.line_segment(
            [Pos2::new(right - 13.0, ty + 6.0), Pos2::new(right - 19.0, ty + 6.0)],
            (1.6, GREEN),
        );
        p.text(
            Pos2::new(right - 25.0, ty),
            egui::Align2::RIGHT_TOP,
            "L",
            FontId::monospace(11.0),
            BLUE,
        );
        p.line_segment(
            [Pos2::new(right - 38.0, ty + 6.0), Pos2::new(right - 44.0, ty + 6.0)],
            (1.6, BLUE),
        );
    }

    /// 60 s of corrected (solid) over raw (dashed), two lanes: top = X
    /// (left/right), bottom = Y (up/down). Flat solid lines = drift is
    /// being fixed; wobbling dashed = the raw sensor. Blue = left stick,
    /// green = right stick.
    fn draw_graph(&self, p: &egui::Painter, r: Rect) {
        p.rect_filled(r, 6.0, INSET);
        p.rect_stroke(r, 6.0, (1.0, CARD_EDGE));
        let inner = r.shrink(6.0);
        if self.history.is_empty() {
            p.text(
                inner.center(),
                egui::Align2::CENTER_CENTER,
                "waiting for data…",
                FontId::proportional(12.0),
                FAINT,
            );
            return;
        }
        let gap = 6.0;
        let lane_h = ((inner.height() - gap) * 0.5).max(10.0);
        let lanes = [
            (
                Rect::from_min_size(inner.min, Vec2::new(inner.width(), lane_h)),
                "X L/R",
                0usize,
            ),
            (
                Rect::from_min_size(
                    Pos2::new(inner.left(), inner.top() + lane_h + gap),
                    Vec2::new(inner.width(), (inner.height() - lane_h - gap).max(0.0)),
                ),
                "Y U/D",
                4usize,
            ),
        ];
        for (lane, label, base) in lanes {
            let mid = lane.center().y;
            let half = (lane.height() * 0.5 - 1.0).max(1.0);
            let plot = Rect::from_min_max(
                Pos2::new(lane.left() + 38.0, lane.top()),
                lane.max,
            );
            for frac in [-0.5f32, 0.0, 0.5] {
                let y = mid - frac * half;
                let line = [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)];
                if frac == 0.0 {
                    p.line_segment(line, (1.0, Color32::from_gray(70)));
                } else {
                    p.extend(Shape::dashed_line(
                        &line,
                        (1.0, Color32::from_gray(40)),
                        4.0,
                        5.0,
                    ));
                }
            }
            p.text(
                Pos2::new(lane.left() + 4.0, mid),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::monospace(10.0),
                DIM,
            );
            let x_at = |i: usize| {
                plot.left() + plot.width() * i as f32 / (HISTORY - 1) as f32
            };
            let y_at = |v: f32| mid - v * half;
            // pass 0 = raw (dashed, dimmed), pass 1 = corrected (solid)
            for pass in 0..2u32 {
                for series in 0..2usize {
                    let color = if series == 0 { BLUE } else { GREEN };
                    let idx = base + if pass == 0 { 2 + series } else { series };
                    let pts: Vec<Pos2> = self
                        .history
                        .iter()
                        .enumerate()
                        .map(|(i, s)| Pos2::new(x_at(i), y_at(s[idx] as f32)))
                        .collect();
                    if pts.len() < 2 {
                        continue;
                    }
                    if pass == 0 {
                        p.extend(Shape::dashed_line(
                            &pts,
                            (1.2, color.linear_multiply(0.5)),
                            5.0,
                            4.0,
                        ));
                    } else {
                        let last = pts[pts.len() - 1];
                        p.add(Shape::line(pts, (1.8, color)));
                        p.circle_filled(last, 3.0, color);
                    }
                }
            }
        }
        p.text(
            Pos2::new(inner.left() + 42.0, inner.bottom() - 1.0),
            egui::Align2::LEFT_BOTTOM,
            "60s",
            FontId::monospace(10.0),
            FAINT,
        );
        p.text(
            Pos2::new(inner.right() - 4.0, inner.bottom() - 1.0),
            egui::Align2::RIGHT_BOTTOM,
            "now",
            FontId::monospace(10.0),
            FAINT,
        );
    }

    /// 7 x 2 lamp grid, centered: lights the moment the engine sees a
    /// press (the engine latches taps ~250 ms so none can be missed).
    fn draw_buttons(p: &egui::Painter, r: Rect, bits: u32) {
        let gap = 5.0;
        let h = 26.0;
        let rows: [&[(&str, u32)]; 2] = [&BUTTONS[..7], &BUTTONS[7..]];
        let row_w = |row: &[(&str, u32)]| {
            row.iter().map(|(l, _)| lamp_w(l)).sum::<f32>()
                + gap * (row.len() as f32 - 1.0)
        };
        let grid_h = h * 2.0 + 6.0;
        let mut y = r.top() + ((r.height() - grid_h) * 0.5).max(0.0);
        for row in rows {
            let mut x = r.left() + ((r.width() - row_w(row)) * 0.5).max(0.0);
            for (label, mask) in row.iter().copied() {
                let on = bits & mask != 0;
                let rect =
                    Rect::from_min_size(Pos2::new(x, y), Vec2::new(lamp_w(label), h));
                p.rect_filled(rect, 5.0, if on { GREEN } else { LAMP_OFF });
                let fg = if on { Color32::BLACK } else { LAMP_OFF_TXT };
                if let Some(dir) = arrow_dir(label) {
                    // d-pad arrows are painted triangles — the arrow
                    // glyphs are missing from egui's bundled fonts.
                    paint_arrow(p, rect.center(), dir, fg);
                } else {
                    p.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(12.0),
                        fg,
                    );
                }
                x += lamp_w(label) + gap;
            }
            y += h + 6.0;
        }
    }
}

impl App {
    /// Frames/uptime left, flash message right (same row — no extra
    /// height is ever reserved for it).
    fn footer(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let left = match &self.status {
                Some(s) => format!("{} frames · up {}s", s.frames, s.uptime_sec),
                None => "polling 127.0.0.1:8477 …".to_string(),
            };
            ui.label(egui::RichText::new(left).monospace().color(FAINT));
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(restzero_core::provenance::credit())
                    .monospace()
                    .size(9.5)
                    .color(FAINT),
            )
            .on_hover_text(restzero_core::provenance::version("RestZero"));
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if let Some((msg, until)) = &self.notice {
                        if *until > Instant::now() {
                            let color = if msg.to_lowercase().contains("fail") {
                                ORANGE
                            } else {
                                GREEN
                            };
                            ui.colored_label(color, msg);
                        }
                    }
                },
            );
        });
    }

    /// Empty states, centered in the main rect. Two genuinely
    /// different conditions — never conflate them: the backend
    /// answered but has no controller, vs. no backend at all.
    fn disconnected(&self, ui: &egui::Ui, rect: Rect) {
        let p = ui.painter();
        // (text, kind): 0 = heading, 1 = body, 2 = hint, 3 = command
        let mut lines: Vec<(&str, u8)> = Vec::new();
        match &self.status {
            Some(_) => {
                lines.push(("Controller not detected", 0));
                lines.push(("The fix engine is running — the controller appears", 1));
                lines.push(("here within a second of it connecting.", 1));
                #[cfg(windows)]
                {
                    lines.push(("", 2));
                    lines.push(("Power it on: Settings → Bluetooth → Add device.", 2));
                    lines.push((
                        "If it's connected to your phone, disconnect it there first —",
                        2,
                    ));
                    lines.push((
                        "a Bluetooth controller talks to only one device at a time.",
                        2,
                    ));
                    lines.push(("Or just plug it in via USB.", 2));
                }
                #[cfg(not(windows))]
                {
                    lines.push(("", 2));
                    lines.push(("Power on the controller (or plug it in via USB).", 2));
                }
            }
            None => {
                lines.push(("Backend not reachable", 0));
                #[cfg(windows)]
                {
                    lines.push(("The fix engine isn't responding — click Show", 1));
                    lines.push(("console to check its log, or run restzero.exe again.", 1));
                    lines.push(("", 2));
                    lines.push(("Closing the console stops the engine — reopen", 2));
                    lines.push(("restzero.exe to bring everything back.", 2));
                }
                #[cfg(not(windows))]
                {
                    lines.push((
                        "Start the daemon, then this window reconnects by itself:",
                        1,
                    ));
                    lines.push(("", 2));
                    lines.push(("sudo ./scripts/start.sh", 3));
                }
            }
        }
        let line_h = |kind: u8| match kind {
            0 => 26.0,
            1 => 19.0,
            _ => 17.0,
        };
        let total: f32 = lines
            .iter()
            .map(|(t, k)| if t.is_empty() { 8.0 } else { line_h(*k) })
            .sum();
        let mut y = rect.center().y - total / 2.0;
        for (text, kind) in lines {
            if text.is_empty() {
                y += 8.0;
                continue;
            }
            let (font, color) = match kind {
                0 => (FontId::proportional(17.0), TEXT),
                1 => (FontId::proportional(13.0), Color32::from_gray(190)),
                2 => (FontId::proportional(12.0), Color32::from_gray(140)),
                _ => (FontId::monospace(12.0), DIM),
            };
            p.text(
                Pos2::new(rect.center().x, y),
                egui::Align2::CENTER_TOP,
                text,
                font,
                color,
            );
            y += line_h(kind);
        }
    }
}

/// Consistent-height toggle button; active toggles use the green state fill.
fn toggle_button(label: &str, on: bool) -> egui::Button<'static> {
    let text = egui::RichText::new(label).color(if on { Color32::BLACK } else { TEXT });
    egui::Button::new(text)
        .fill(if on { GREEN } else { LAMP_OFF })
        .stroke(egui::Stroke::new(1.0_f32, if on { GREEN } else { CARD_EDGE }))
        .min_size(Vec2::new(0.0, 26.0))
}

/// Consistent-height action button (keeps default hover/disabled visuals).
fn action_button(label: egui::RichText) -> egui::Button<'static> {
    egui::Button::new(label).min_size(Vec2::new(0.0, 26.0))
}

/// Paint a bento card (fill + hairline + monospace title) and return
/// the content rectangle below the title.
fn card(
    p: &egui::Painter,
    rect: Rect,
    title: &str,
    right: Option<(&str, Color32)>,
) -> Rect {
    p.rect_filled(rect, 10.0, CARD);
    p.rect_stroke(rect, 10.0, (1.0, CARD_EDGE));
    let inner = rect.shrink(12.0);
    p.text(
        Pos2::new(inner.left(), inner.top()),
        egui::Align2::LEFT_TOP,
        title,
        FontId::monospace(11.0),
        DIM,
    );
    if let Some((txt, color)) = right {
        p.text(
            Pos2::new(inner.right(), inner.top()),
            egui::Align2::RIGHT_TOP,
            txt,
            FontId::monospace(11.0),
            color,
        );
    }
    Rect::from_min_max(
        Pos2::new(inner.left(), inner.top() + 19.0),
        inner.max,
    )
}

/// One stick scope: dashed deadzone ring, crosshair, learned-center
/// marker (orange), ghost = raw input, solid = corrected output.
fn stick_circle(p: &egui::Painter, center: Pos2, radius: f32, s: &api::Stick) {
    let r = radius;
    p.circle_filled(center, r, INSET);
    p.circle_stroke(center, r, (1.2, Color32::from_gray(64)));
    // edge ticks N/E/S/W
    for d in [
        Vec2::new(0.0, -1.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-1.0, 0.0),
    ] {
        p.line_segment(
            [center + d * (r - 1.0), center + d * (r - 6.0)],
            (1.2, Color32::from_gray(88)),
        );
    }
    // deadzone ring (radius in the same [-1,1] space)
    let dzr = (s.deadzone as f32 * r).max(2.0);
    let mut ring: Vec<Pos2> = (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            center + Vec2::new(a.cos(), a.sin()) * dzr
        })
        .collect();
    ring.push(ring[0]);
    p.extend(Shape::dashed_line(
        &ring,
        (1.0, Color32::from_gray(100)),
        5.0,
        4.0,
    ));
    // crosshair
    let arm = 6.0;
    p.line_segment(
        [center - Vec2::new(arm, 0.0), center + Vec2::new(arm, 0.0)],
        (1.0, Color32::from_gray(150)),
    );
    p.line_segment(
        [center - Vec2::new(0.0, arm), center + Vec2::new(0.0, arm)],
        (1.0, Color32::from_gray(150)),
    );
    // learned center (auto-calibration's rest) — off the crosshair
    // means there was drift and it was corrected
    if s.center[0].abs() > 1e-4 || s.center[1].abs() > 1e-4 {
        p.circle_stroke(
            center + Vec2::new(s.center[0] as f32, -(s.center[1] as f32)) * r,
            3.0,
            (1.5, ORANGE),
        );
    }
    let to_px = |v: [f64; 2]| center + Vec2::new(v[0] as f32, -(v[1] as f32)) * r;
    p.circle_filled(to_px(s.raw), 5.0, Color32::from_white_alpha(70));
    p.circle_filled(to_px(s.out), 6.5, GREEN);
}

/// Direction for the four d-pad lamps (painted as triangles, not text).
fn arrow_dir(label: &str) -> Option<Vec2> {
    match label {
        "↑" => Some(Vec2::new(0.0, -1.0)),
        "↓" => Some(Vec2::new(0.0, 1.0)),
        "←" => Some(Vec2::new(-1.0, 0.0)),
        "→" => Some(Vec2::new(1.0, 0.0)),
        _ => None,
    }
}

/// Small filled triangle pointing along `dir`, centered on `c`.
fn paint_arrow(p: &egui::Painter, c: Pos2, dir: Vec2, color: Color32) {
    let tip = c + dir * 5.0;
    let base = c - dir * 3.5;
    let perp = Vec2::new(-dir.y, dir.x);
    p.add(Shape::convex_polygon(
        vec![tip, base + perp * 4.5, base - perp * 4.5],
        color,
        egui::Stroke::NONE,
    ));
}

/// Lamp widths: face/dpad single-glyph, Start/Back wide.
fn lamp_w(label: &str) -> f32 {
    match label {
        "Start" | "Back" => 46.0,
        "L3" | "R3" => 32.0,
        "LB" | "RB" => 34.0,
        _ => 26.0,
    }
}
