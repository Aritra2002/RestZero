// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a3fc4dff19c96a55

use super::*;

fn status(id: &str, profile: &str) -> Status {
    Status {
        connected: true,
        id: id.into(),
        connection: 1,
        profile_name: profile.into(),
        profile: Some(restzero_core::Profile::new(id)),
        frames: 1,
        ..Default::default()
    }
}

#[test]
fn measurements_are_timestamped_and_cleared_on_profile_or_attachment_change() {
    let mut live = Live::default();
    let mut a = status("first", "Default");
    live.record(&a, 0.0);
    a.frames += 1;
    a.left.center[0] = 0.1;
    live.record(&a, 0.08);
    assert_eq!(live.history.len(), 2);
    assert_eq!(live.markers[0].at_time, live.history.back().unwrap().0);
    a.profile_name = "Racing".into();
    live.record(&a, 0.1);
    assert!(live.markers.is_empty());
    assert_eq!(live.history.len(), 1);
    a.connection += 1;
    live.record(&a, 0.2);
    assert_eq!(live.history.len(), 1);
    live.record(&status("second", "Racing"), 0.4);
    assert_eq!(live.history.len(), 1);
}

#[test]
fn no_success_or_undo_before_a_persistent_change_is_acknowledged() {
    let shared = restzero_core::status::Shared::new();
    let a = status("pad", "Default");
    shared.publish(a.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.0);
    app.send(&a, Action::Reset, 0.0);
    assert!(app.pending.is_some());
    assert!(app.notice.is_none());
    shared.take("pad").unwrap().finish(Err("disk full".into()));
    app.tick(0.1);
    assert!(app.pending.is_none());
    assert!(app.error.contains("disk full"));
    app.send(&a, Action::Reset, 0.2);
    shared.take("pad").unwrap().finish(Ok(()));
    app.tick(0.3);
    assert!(app.notice.as_ref().unwrap().message.contains("Saved"));
    assert!(app.error.is_empty());
}

#[test]
fn standby_does_not_announce_a_profile_from_an_inactive_feed() {
    let shared = api::Shared::new();
    let mut s = status("", "Default");
    s.connected = false;
    s.connection = 0;
    s.output = Output::Waiting;
    shared.publish(s);
    let mut app = App::new(api::Bridge::embedded(shared));
    app.tick(0.0);
    assert!(app.notice.is_none());
}

#[test]
fn selected_device_does_not_jump_to_the_next_pad_on_disconnect() {
    let shared = restzero_core::status::Shared::new();
    shared.publish(status("a", "Default"));
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.0);
    shared.publish(status("b", "Racing"));
    shared.remove("a");
    app.tick(0.1);
    assert_eq!(app.selected, "a");
    assert!(!app.status.connected);
    assert!(app.live.history.is_empty());
    assert_eq!(app.status.controllers[0].id, "b");
}

#[test]
fn a_late_reply_cannot_confirm_a_change_on_a_reused_slot() {
    let shared = api::Shared::new();
    let mut s = status("a", "Default");
    shared.publish(s.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.);
    app.send(&s, Action::QuickRecenter, 0.);
    let ticket = shared.take("a").unwrap();
    shared.remove("a");
    s.connection += 1;
    shared.publish(s);
    ticket.finish(Ok(()));
    app.tick(0.1);
    assert!(app.notice.is_none());
    assert!(app.pending.is_none());
}

#[test]
fn a_late_reply_cannot_announce_a_save_on_a_different_profile() {
    let shared = api::Shared::new();
    let mut s = status("a", "Default");
    shared.publish(s.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.);
    app.send(&s, Action::Reset, 0.);
    let ticket = shared.take("a").unwrap();
    s.profile_name = "Racing".into();
    s.revision += 2;
    shared.publish(s);
    ticket.finish(Ok(()));
    app.tick(0.1);
    assert!(app.notice.is_none());
    assert!(app.pending.is_none());
    assert!(!app.error.is_empty());
}

#[test]
fn a_requested_profile_switch_can_be_published_before_the_reply() {
    let shared = api::Shared::new();
    let mut s = status("a", "Default");
    shared.publish(s.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.);
    app.send(&s, Action::Switch("Racing".into()), 0.);
    let ticket = shared.take("a").unwrap();
    s.profile_name = "Racing".into();
    s.revision += 1;
    shared.publish(s);
    app.tick(0.1);
    assert!(app.pending.is_some());
    assert!(app.notice.is_none());
    ticket.finish(Ok(()));
    app.tick(0.2);
    assert_eq!(app.status.profile_name, "Racing");
    assert!(app.notice.as_ref().unwrap().message.contains("Saved"));
}

#[test]
fn disconnect_during_a_change_gives_feedback_and_dismisses_the_draft() {
    let shared = api::Shared::new();
    let mut s = status("pad", "Default");
    s.guide = Some(Default::default());
    shared.publish(s.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.);
    app.send(&s, Action::Finish, 0.);
    shared.remove("pad");
    app.tick(0.1);
    assert!(!app.guiding);
    assert!(app.notice.is_none());
    assert!(app.error.contains("disconnected"), "{}", app.error);
}

#[test]
fn changing_profile_invalidates_a_reset_review_without_submitting_it() {
    let shared = api::Shared::new();
    let mut s = status("pad", "Default");
    shared.publish(s.clone());
    let mut app = App::new(api::Bridge::embedded(shared.clone()));
    app.tick(0.);
    app.confirm = Some(Confirmation::new(&s, Action::Reset));
    s.revision += 1;
    shared.publish(s);
    app.tick(0.1);
    assert!(app.confirm.is_none());
    assert!(shared.take("pad").is_none());
    assert!(!app.error.is_empty());
}

fn dashboard() -> (App, egui::Context, std::sync::Arc<api::Shared>) {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let shared = api::Shared::new();
    let mut s = status("pad", "Default");
    s.device = "Xbox Wireless Controller · event11".into();
    s.output = Output::Active;
    s.rest_progress = 1.;
    s.battery = Some("Medium".into());
    s.profiles = vec![restzero_core::status::PresetInfo {
        name: "Default".into(),
        game: String::new(),
    }];
    s.buttons = Some(0x1000);
    s.recent_buttons = 0x2000;
    s.rescue_lx = Some(false);
    s.rescue_ry = Some(true);
    s.left.deadzone = 0.08;
    s.right.deadzone = 0.12;
    shared.publish(s);
    (App::new(api::Bridge::embedded(shared.clone())), ctx, shared)
}

#[test]
fn selected_and_focused_native_controls_keep_text_readable() {
    let ctx = egui::Context::default();
    theme::install(&ctx);
    let v = &ctx.style().visuals;
    let luma = |color: Color32| {
        let c = egui::Rgba::from(color);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    for (fill, fg) in [
        (v.selection.bg_fill, v.selection.stroke.color),
        (
            v.widgets.active.weak_bg_fill,
            v.widgets.active.fg_stroke.color,
        ),
        (
            v.widgets.inactive.weak_bg_fill,
            v.widgets.inactive.fg_stroke.color,
        ),
    ] {
        let a = luma(v.override_text_color.unwrap_or(fg));
        let b = luma(fill);
        assert!(
            (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
            "poor contrast on {fill:?}"
        );
    }
}

fn draw(
    app: &mut App,
    ctx: &egui::Context,
    size: [f32; 2],
    events: Vec<egui::Event>,
) -> Vec<(String, Rect)> {
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            time: Some(ctx.input(|i| i.time) + 0.3),
            events,
            ..Default::default()
        },
        |ctx| app.frame(ctx),
    );
    output
        .shapes
        .iter()
        .filter_map(|item| {
            if let egui::Shape::Text(t) = &item.shape {
                Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn dashboard_renders_all_four_instruments_and_unobstructed_controls() {
    for size in [
        MIN_WINDOW,
        WINDOW,
        [1520., 890.],
        [640., 430.],
        [480., 320.],
    ] {
        let (mut app, ctx, _shared) = dashboard();
        draw(&mut app, &ctx, size, vec![]);
        let items = draw(&mut app, &ctx, size, vec![]);
        let screenspace = Rect::from_min_size(egui::Pos2::ZERO, size.into());
        let mut controls: Vec<(&str, Rect)> = vec![];
        for label in [
            "Live",
            "Health Check",
            "Profiles",
            "Settings",
            "Output active",
            "Auto learning",
            "Undo",
            "Rescue · 1",
            "Quick Recenter",
            "Guided calibration",
            "REDUCED MOTION",
        ] {
            let rect = items
                .iter()
                .find(|(s, _)| s == label)
                .unwrap_or_else(|| panic!("{label} missing in {size:?}: {items:?}"))
                .1;
            assert!(
                screenspace.contains_rect(rect),
                "{label} outside {size:?}: {rect:?}"
            );
            for (name, previous) in &controls {
                assert!(
                    !rect.intersects(*previous),
                    "{label} intersects {name} at {size:?}"
                );
            }
            controls.push((label, rect));
        }
        if size[0] >= MIN_WINDOW[0] {
            let toolbar = |name: &str| items.iter().find(|(s, _)| s == name).unwrap().1.center().y;
            assert!(
                (toolbar("Auto learning") - toolbar("Guided calibration")).abs() < 2.,
                "Live controls should fit on one row at {size:?}"
            );
            for label in ["STICK STAGE", "TRIGGERS", "DRIFT HISTORY", "INPUTS"] {
                let r = items.iter().find(|(s, _)| s == label).unwrap().1;
                assert!(
                    screenspace.contains_rect(r),
                    "{label} outside {size:?}: {r:?}"
                );
            }
        }
        assert!(items
            .iter()
            .any(|(s, _)| s.contains(provenance::GITHUB_USER)));
        assert!(items
            .iter()
            .all(|(s, _)| !s.contains(provenance::AUTHOR) && !s.contains("frames")));
    }
}

#[test]
fn a_pad_without_mapped_buttons_uses_the_space_for_history() {
    let (mut app, ctx, shared) = dashboard();
    let mut s = shared.snapshot("pad");
    s.supported_buttons = Some(0);
    s.buttons = Some(0);
    shared.publish(s);
    draw(&mut app, &ctx, WINDOW, vec![]);
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    assert!(items.iter().any(|(label, _)| label == "DRIFT HISTORY"));
    assert!(!items.iter().any(|(label, _)| label == "INPUTS"));
    assert!(!items.iter().any(|(label, _)| label.starts_with("Rescue")));
}

#[test]
fn live_layout_only_shows_buttons_the_controller_can_send() {
    let (mut app, ctx, shared) = dashboard();
    let mut s = shared.snapshot("pad");
    s.supported_buttons = Some(0x3010); // A, B, Start
    shared.publish(s);
    draw(&mut app, &ctx, WINDOW, vec![]);
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    let visible = |label: &str| items.iter().any(|(text, _)| text == label);
    assert!(visible("A") && visible("B") && visible("START"));
    assert!(visible("1 DOWN") && visible("1 RECENT"));
    assert!(!visible("LB") && !visible("BACK") && !visible("L3"));
    assert!(!items.iter().any(|(label, _)| label.starts_with("Rescue")));
}

#[test]
fn rescue_requires_both_directions_of_each_dpad_axis() {
    let (mut app, ctx, shared) = dashboard();
    let mut s = shared.snapshot("pad");
    s.supported_buttons = Some(0x300b); // Up, Down, Right, A, B
    s.rescue_lx = Some(true);
    s.rescue_ly = Some(false);
    s.rescue_rx = Some(true);
    shared.publish(s);
    app.live.rescue_open = true;
    draw(&mut app, &ctx, WINDOW, vec![]);
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    let visible = |label: &str| items.iter().any(|(text, _)| text == label);
    assert!(visible("Rescue · 1"));
    assert!(visible("Left Y") && visible("Right Y"));
    assert!(!visible("Left X") && !visible("Right X"));
}

#[test]
fn guided_calibration_offers_an_explicit_recovery_for_a_stale_trigger_rest() {
    let (mut app, ctx, shared) = dashboard();
    let mut s = serde_json::to_value(shared.snapshot("pad")).unwrap();
    s["rest_progress"] = 0.0.into();
    s["trigger_recovery"] = true.into();
    shared.publish(serde_json::from_value(s).unwrap());
    draw(&mut app, &ctx, WINDOW, vec![]);
    app.guiding = true;
    draw(&mut app, &ctx, WINDOW, vec![]);
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    let pos = items
        .iter()
        .find(|(text, _)| text == "Capture new rest")
        .unwrap()
        .1
        .center();
    for pressed in [true, false] {
        draw(
            &mut app,
            &ctx,
            WINDOW,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let command = shared.take("pad").unwrap().command;
    assert_eq!(
        serde_json::to_value(command.action).unwrap(),
        "RecoverTriggers"
    );
}

#[test]
fn restoring_a_deleted_profile_at_capacity_requires_review() {
    let (mut app, ctx, shared) = dashboard();
    app.page = Page::Profiles;
    let mut s = shared.snapshot("pad");
    s.deleted_profile = Some("Racing".into());
    s.profiles
        .extend((1..32).map(|i| restzero_core::status::PresetInfo {
            name: format!("Pad {i}"),
            game: String::new(),
        }));
    shared.publish(s);
    draw(&mut app, &ctx, WINDOW, vec![]);
    let pos = draw(&mut app, &ctx, WINDOW, vec![])
        .into_iter()
        .find(|(label, _)| label.contains("Racing"))
        .unwrap()
        .1
        .center();
    for pressed in [true, false] {
        draw(
            &mut app,
            &ctx,
            WINDOW,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(shared.take("pad").is_none());
    let review = app.confirm.unwrap();
    assert!(matches!(review.command.action, Action::Undelete));
    assert!(review.text.contains("Default") && review.text.contains("Racing"));
}

#[test]
fn a_failed_action_stays_visible_above_scrolled_profiles() {
    let (mut app, ctx, shared) = dashboard();
    app.page = Page::Profiles;
    let size = [480., 320.];
    draw(&mut app, &ctx, size, vec![]);
    draw(&mut app, &ctx, size, vec![]);
    draw(
        &mut app,
        &ctx,
        size,
        vec![
            egui::Event::PointerMoved(pos2(200., 165.)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -1800.),
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let items = draw(&mut app, &ctx, size, vec![]);
    assert!(items
        .iter()
        .any(|(label, r)| label == "Reset active profile" && r.top() < 280.));
    app.send(
        &shared.snapshot("pad"),
        Action::Reset,
        ctx.input(|i| i.time),
    );
    shared.take("pad").unwrap().finish(Err("disk full".into()));
    let items = draw(&mut app, &ctx, size, vec![]);
    for text in ["disk full", "Dismiss"] {
        assert!(
            items
                .iter()
                .any(|(s, r)| s.contains(text) && r.top() >= 94. && r.bottom() < 170.),
            "{text} hidden after scrolling: {items:?}"
        );
    }
}

#[test]
fn health_check_does_not_measure_background_usage() {
    let (mut app, ctx, shared) = dashboard();
    app.page = Page::Health;
    draw(&mut app, &ctx, WINDOW, vec![]);
    let start = draw(&mut app, &ctx, WINDOW, vec![])
        .into_iter()
        .find(|(s, _)| s == "Start check")
        .unwrap()
        .1
        .center();
    for pressed in [true, false] {
        draw(
            &mut app,
            &ctx,
            WINDOW,
            vec![
                egui::Event::PointerMoved(start),
                egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let mut s = shared.snapshot("pad");
    s.buttons = Some(0);
    s.recent_buttons = 0;
    app.page = Page::Live;
    for i in 0..65 {
        s.frames += 1;
        app.receive(s.clone(), 2.0 + i as f64 * 0.08);
    }
    app.page = Page::Health;
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    assert!(
        items.iter().any(|(label, _)| label == "Skip rest"),
        "rest measurement advanced while hidden"
    );
    for _ in 0..48 {
        s.frames += 1;
        shared.publish(s.clone());
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, WINDOW.into())),
            time: Some(ctx.input(|i| i.time) + 0.1),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .minimized = Some(true);
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    }
    let items = draw(&mut app, &ctx, WINDOW, vec![]);
    assert!(
        items.iter().any(|(label, _)| label == "Skip rest"),
        "rest measurement advanced while minimized"
    );
}

#[test]
fn tab_shortcuts_work_and_escape_cancels_a_review_or_guide() {
    let (mut app, ctx, shared) = dashboard();
    let key = |key, modifiers| egui::Event::Key {
        key,
        modifiers,
        pressed: true,
        repeat: false,
        physical_key: None,
    };
    draw(&mut app, &ctx, WINDOW, vec![]);
    for (number, page) in [
        (egui::Key::Num2, Page::Health),
        (egui::Key::Num3, Page::Profiles),
        (egui::Key::Num4, Page::Settings),
        (egui::Key::Num1, Page::Live),
    ] {
        draw(
            &mut app,
            &ctx,
            WINDOW,
            vec![key(number, egui::Modifiers::COMMAND)],
        );
        assert_eq!(app.page, page);
        draw(&mut app, &ctx, WINDOW, vec![]);
    }
    app.confirm = Some(Confirmation::new(&app.status, Action::Reset));
    let escape = key(egui::Key::Escape, egui::Modifiers::NONE);
    draw(&mut app, &ctx, WINDOW, vec![escape.clone()]);
    assert!(app.confirm.is_none());
    app.guiding = true;
    draw(&mut app, &ctx, WINDOW, vec![escape]);
    assert!(!app.guiding);
    assert!(shared.take("pad").is_none());
}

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
