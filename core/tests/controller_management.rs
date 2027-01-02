// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-9fef1c032edab718

use restzero_core::controller::{Action, Controller, Sample};
use restzero_core::profile::{self, Profile, Tuning};
use restzero_core::status::{Command, Output, Shared, Status};
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rz-management-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn resting() -> Sample {
    Sample {
        sticks: [[0.12, -0.04], [0.03, 0.01]],
        triggers: [0.01, 0.0],
        ..Default::default()
    }
}

fn settle(p: &mut Controller, start: u64, raw: Sample) {
    for t in (start..=start + 1200).step_by(10) {
        p.push(raw, t);
    }
}

#[test]
fn stick_jitter_does_not_block_trigger_or_stick_rest_learning() {
    let mut p = Controller::load(dir("combined-jitter"), "pad".into(), false).unwrap();
    for i in 0..1800 {
        let jitter = if i % 2 == 0 { 0.022 } else { -0.022 };
        let raw = Sample {
            sticks: [[0.28 + jitter, -0.16], [0., 0.]],
            triggers: [0.27, 0.],
            ..Default::default()
        };
        p.push(raw, i * 10);
    }
    assert!((p.status("").triggers.rest[0] - 0.27).abs() < 0.01);
    assert_eq!(p.output().sticks[0], [0., 0.]);
    assert!((p.profile().left.center.0 - 0.28).abs() < 0.025);
}

#[test]
fn sustained_stick_movement_protects_a_light_throttle_even_with_small_packet_deltas() {
    let mut p = Controller::load(dir("smooth-play"), "pad".into(), false).unwrap();
    settle(&mut p, 0, Sample::default());
    for i in 0..650 {
        let x = (i as f64 * 0.08).sin() * 0.32;
        p.push(
            Sample {
                sticks: [[0., 0.], [x, 0.]],
                triggers: [0.03, 0.],
                ..Default::default()
            },
            1210 + i * 10,
        );
    }
    assert_eq!(p.status("").triggers.rest[0], 0.);
    assert_eq!(p.output().triggers[0], 0.03);
}

#[test]
fn switching_profiles_while_holding_or_easing_a_throttle_preserves_the_pull() {
    let path = dir("switch-pull");
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    p.execute(&Action::Create {
        name: "Race".into(),
        duplicate: false,
    })
    .unwrap();
    settle(&mut p, 0, Sample::default());
    let mut raw = Sample {
        triggers: [0.06, 0.2],
        ..Default::default()
    };
    p.push(raw, 1210);
    raw.triggers[1] = 0.03;
    p.push(raw, 1220);
    p.push(raw, 1230);
    p.execute(&Action::Switch("Default".into())).unwrap();
    for ms in (1240..6900).step_by(10) {
        p.push(raw, ms);
    }
    assert_eq!(p.output().triggers, [0.06, 0.03]);
    assert_eq!(p.status("").triggers.rest, [0., 0.]);
    p.save().unwrap();
    assert_eq!(
        profile::load(&path, "pad").unwrap().unwrap().triggers,
        (0., 0.)
    );
    settle(&mut p, 6900, Sample::default());
    for ms in (8110..12_000).step_by(10) {
        p.push(raw, ms);
    }
    assert!(
        p.output().triggers[1] < 0.005,
        "release rearms drift tracking"
    );
}

#[test]
fn reconnecting_with_a_measured_zero_distinguishes_it_from_an_unknown_baseline() {
    let path = dir("zero-rest");
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    settle(&mut p, 0, Sample::default());
    p.save().unwrap();
    let mut re = Controller::load(path, "pad".into(), false).unwrap();
    let raw = Sample {
        triggers: [0.06, 0.08],
        ..Default::default()
    };
    settle(&mut re, 0, raw);
    assert_eq!(re.output().triggers, [0.06, 0.08]);
}

#[test]
fn a_bridged_trigger_spike_does_not_count_as_two_full_pull_samples() {
    let mut p = Controller::load(dir("spike"), "one".into(), false).unwrap();
    let mut s = Sample::default();
    p.push(s, 0);
    s.triggers = [0.98, 0.94];
    p.push(s, 10);
    s.triggers[0] = 0.;
    let out = p.push(s, 20);
    // The guard bridges a possible dropout for the game, but only the
    // right trigger was actually measured near its stop twice.
    assert!(out.triggers[0] > 0.95);
    assert_eq!(p.profile().trigger_full, (0., 0.94));
    settle(&mut p, 30, Sample::default());
    assert_eq!(p.profile().trigger_full, (0., 0.94));
}

#[test]
fn input_interruption_preserves_a_pull_from_measured_zero() {
    let mut p = Controller::load(dir("interruption"), "one".into(), false).unwrap();
    p.push(Sample::default(), 0);
    let s = Sample {
        triggers: [0.18, 0.06],
        ..Sample::default()
    };
    p.push(s, 10);
    for ms in (610..=5610).step_by(10) {
        p.push(s, ms);
    }
    assert_eq!(p.status("pad").triggers.rest, [0., 0.]);
    assert_eq!(p.output().triggers, [0.18, 0.06]);
}

#[test]
fn a_rescue_edit_does_not_turn_a_held_trigger_into_rest() {
    let mut p = Controller::load(dir("edit-pull"), "one".into(), false).unwrap();
    p.push(Sample::default(), 0);
    let s = Sample {
        triggers: [0.18, 0.06],
        ..Sample::default()
    };
    p.push(s, 10);
    p.execute(&Action::Rescue { axis: 1, on: true }).unwrap();
    for ms in (20..=5020).step_by(10) {
        p.push(s, ms);
    }
    assert_eq!(p.output().triggers, [0.18, 0.06]);
}

#[test]
fn a_gap_restarts_the_timer_for_an_unconfirmed_trigger_baseline() {
    let mut p = Controller::load(dir("candidate-gap"), "one".into(), false).unwrap();
    let s = Sample {
        triggers: [0.18, 0.0],
        ..Sample::default()
    };
    settle(&mut p, 0, s);
    settle(&mut p, 1800, s);
    assert_eq!(p.status("pad").triggers.rest, [0., 0.]);
    for ms in (3010..=5000).step_by(10) {
        p.push(s, ms);
    }
    assert_eq!(p.status("pad").triggers.rest, [0.18, 0.]);
}

#[test]
fn invalid_sticks_break_a_pair_of_edge_readings_before_range_correction() {
    let mut p = Controller::load(dir("bad-analog"), "one".into(), false).unwrap();
    let s = Sample {
        sticks: [[1., 0.], [0., 1.]],
        ..Sample::default()
    };
    p.push(s, 0);
    let bad = Sample {
        sticks: [[1.5, 0.], [0., f64::NAN]],
        ..s
    };
    let out = p.push(bad, 10);
    assert!(out.sticks.iter().flatten().all(|v| v.is_finite()));
    p.push(s, 20);
    assert_eq!(p.profile().left.full_scale, [0.; 4]);
    assert_eq!(p.profile().right.full_scale, [0.; 4]);
    p.push(s, 30);
    assert_eq!(p.profile().left.full_scale, [1., 0., 0., 0.]);
    assert_eq!(p.profile().right.full_scale, [0., 0., 1., 0.]);
}

#[test]
fn a_long_gap_breaks_unconfirmed_guided_travel() {
    let mut p = Controller::load(dir("guide-gap"), "one".into(), false).unwrap();
    settle(&mut p, 0, Sample::default());
    p.execute(&Action::Begin).unwrap();
    let mut s = Sample {
        triggers: [0., 0.94],
        ..Sample::default()
    };
    p.push(s, 1210);
    s.triggers[0] = 0.98;
    s.sticks[0][0] = 0.86;
    p.push(s, 1220);
    p.push(s, 1850);
    let g = p.status("pad").guide.unwrap();
    assert_eq!(g.triggers, [0., 0.94]);
    assert_eq!(g.sticks[0][0], 0.);
    p.push(s, 1860);
    let g = p.status("pad").guide.unwrap();
    assert_eq!(g.triggers, [0.98, 0.94]);
    assert_eq!(g.sticks[0][0], 0.86);
}

#[test]
fn invalid_trigger_values_cannot_establish_a_stop_or_rest() {
    let mut p = Controller::load(dir("invalid-pull"), "one".into(), false).unwrap();
    let s = Sample {
        triggers: [1.2, -0.1],
        ..Sample::default()
    };
    settle(&mut p, 0, s);
    assert_eq!(p.profile().trigger_full, (0., 0.));
    assert_eq!(p.output().triggers, [0., 0.]);
    assert!(p.execute(&Action::Begin).is_err());
    settle(&mut p, 1300, Sample::default());
    p.execute(&Action::Begin).unwrap();
    settle(&mut p, 2600, s);
    assert_eq!(p.status("pad").guide.unwrap().triggers, [0., 0.]);
}

#[test]
fn quick_recenter_requires_rest_and_preserves_throw_and_rescue() {
    let path = dir("quick");
    let mut saved = Profile::new("one");
    saved.left.full_scale = [0.88; 4];
    saved.trigger_full = (0.97, 0.95);
    saved.rescue_ry = true;
    profile::save(&path, &saved).unwrap();
    let mut p = Controller::load(path.clone(), "one".into(), false).unwrap();
    assert!(p.execute(&Action::QuickRecenter).is_err());
    settle(
        &mut p,
        0,
        Sample {
            buttons: 1,
            ..resting()
        },
    );
    assert!(p.execute(&Action::QuickRecenter).is_err());
    settle(&mut p, 1300, resting());
    p.execute(&Action::QuickRecenter).unwrap();
    let st = p.status("one");
    assert_eq!(st.left.out, [0.0, 0.0]);
    assert!((st.left.center[0] - 0.12).abs() < 1e-6);
    let re = Controller::load(path, "one".into(), false).unwrap();
    assert_eq!(re.profile().left.full_scale, [0.88; 4]);
    assert_eq!(re.profile().trigger_full, (0.97, 0.95));
    assert!(re.profile().rescue_ry);
}

#[test]
fn a_stale_trigger_rest_can_only_be_replaced_after_an_explicit_verified_release() {
    let path = dir("recover-trigger");
    let mut saved = Profile::new("one");
    saved.triggers = (0.01, 0.02);
    profile::save(&path, &saved).unwrap();
    let mut p = Controller::load(path.clone(), "one".into(), false).unwrap();
    let released = Sample {
        triggers: [0.10, 0.02],
        ..Default::default()
    };
    settle(&mut p, 0, released);
    let s = p.status("pad");
    assert_eq!(s.rest_progress, 0.);
    assert!(p.execute(&Action::QuickRecenter).is_err());
    assert!(p.execute(&Action::Begin).is_err());
    assert_eq!(serde_json::to_value(s).unwrap()["trigger_recovery"], true);
    let recover: Action = serde_json::from_str(r#""RecoverTriggers""#).unwrap();
    assert!(!recover.saves());
    p.execute(&recover).unwrap();
    assert!(p.execute(&Action::Finish).is_err());
    assert!(p.output().triggers[0] > 0.08);
    p.execute(&Action::Cancel).unwrap();
    assert_eq!(
        profile::load(&path, "one").unwrap().unwrap().triggers,
        (0.01, 0.02)
    );
    p.execute(&recover).unwrap();
    for (i, axis) in [[1., 0.], [-1., 0.], [0., 1.], [0., -1.]]
        .into_iter()
        .enumerate()
    {
        let raw = Sample {
            sticks: [axis; 2],
            triggers: [1.; 2],
            ..Default::default()
        };
        for j in 0..3 {
            p.push(raw, 1210 + (i as u64 * 3 + j) * 10);
        }
    }
    assert!(p.status("").guide.unwrap().complete());
    settle(
        &mut p,
        1340,
        Sample {
            triggers: [0.064, 0.02],
            ..released
        },
    );
    assert!(
        p.execute(&Action::Finish).is_err(),
        "release must match the proposed new rest"
    );
    settle(&mut p, 2550, released);
    p.execute(&Action::Finish).unwrap();
    assert_eq!(p.output().triggers, [0.; 2]);
    assert_eq!(
        profile::load(&path, "one").unwrap().unwrap().triggers,
        (0.10, 0.02)
    );
    p.execute(&Action::Restore(0)).unwrap();
    assert_eq!(p.profile().triggers, (0.01, 0.02));
    settle(
        &mut p,
        3760,
        Sample {
            triggers: [0.31, 0.02],
            ..released
        },
    );
    assert!(p.execute(&recover).is_err());
}

#[test]
fn full_calibration_is_a_draft_until_all_measurements_and_rest_are_verified() {
    let path = dir("guide");
    let mut p = Controller::load(path.clone(), "a".into(), false).unwrap();
    settle(&mut p, 0, Sample::default());
    p.execute(&Action::Begin).unwrap();
    assert!(p.execute(&Action::Finish).is_err());
    assert!(p.execute(&Action::Reset).is_err());
    for i in 0..4 {
        let mut s = Sample::default();
        s.sticks[0][i / 2] = if i % 2 == 0 { 0.93 } else { -0.91 };
        s.sticks[1] = s.sticks[0];
        s.triggers = [1.0; 2];
        for j in 0..4 {
            p.push(s, 1210 + (i * 4 + j) as u64 * 10);
        }
    }
    assert!(p.status("one").guide.unwrap().complete());
    assert!(p.execute(&Action::Finish).is_err());
    assert_eq!(p.profile().left.full_scale, [0.0; 4]);
    settle(&mut p, 1500, Sample::default());
    p.execute(&Action::Finish).unwrap();
    p.push(
        Sample {
            triggers: [0.06; 2],
            ..Default::default()
        },
        2710,
    );
    assert_eq!(
        p.output().triggers,
        [0.06; 2],
        "a verified zero is a known rest"
    );
    let mut re = Controller::load(path, "a".into(), false).unwrap();
    assert_eq!(re.profile().left.full_scale, [0.93, 0.91, 0.93, 0.91]);
    assert_eq!(re.profile().trigger_full, (1.0, 1.0));
    re.execute(&Action::Restore(0)).unwrap();
    assert_eq!(re.profile().left.full_scale, [0.0; 4]);
    settle(&mut re, 0, resting());
    re.execute(&Action::Begin).unwrap();
    re.execute(&Action::Cancel).unwrap();
    assert_eq!(re.profile().left.center, (0.0, 0.0));
}

#[test]
fn lock_suspends_all_learning_and_preserves_correction_across_reloads() {
    let path = dir("lock");
    let mut p = Controller::load(path.clone(), "one".into(), false).unwrap();
    p.execute(&Action::Configure {
        deadzones: [0.02, 0.12],
        tuning: Tuning {
            locked: true,
            ..Default::default()
        },
    })
    .unwrap();
    let mut q = Controller::load(path, "one".into(), false).unwrap();
    for t in (0..20000).step_by(10) {
        q.push(resting(), t);
    }
    assert_eq!(q.profile().left.center, (0., 0.));
    assert_eq!(q.status("pad").triggers.rest, [0., 0.]);
    assert!(q.status("pad").left.out[0] > 0.0);
    let full = Sample {
        sticks: [[0.92, 0.0]; 2],
        triggers: [1.0; 2],
        ..Default::default()
    };
    settle(&mut q, 20100, full);
    assert_eq!(q.profile().left.full_scale, [0.0; 4]);
    assert_eq!(q.profile().trigger_full, (0.0, 0.0));
}

#[test]
fn presets_switch_atomically_keep_history_and_reject_invalid_imports() {
    let path = dir("presets");
    let mut p = Controller::load(path.clone(), "one".into(), false).unwrap();
    p.execute(&Action::Rescue { axis: 2, on: true }).unwrap();
    p.execute(&Action::Create {
        name: "Racing".into(),
        duplicate: true,
    })
    .unwrap();
    assert!(p.profile().rescue_rx);
    p.execute(&Action::Reset).unwrap();
    assert!(!p.profile().rescue_rx);
    assert!(p.execute(&Action::Rename("Default".into())).is_err());
    let mut re = Controller::load(path, "one".into(), false).unwrap();
    assert_eq!(re.status("pad").profile_name, "Racing");
    re.execute(&Action::Restore(0)).unwrap();
    assert!(re.profile().rescue_rx);
    re.execute(&Action::Rename("Flying".into())).unwrap();
    re.execute(&Action::Switch("Default".into())).unwrap();
    let mut bad = Profile::new("foreign/key");
    bad.left.deadzone = 4.0;
    assert!(re.execute(&Action::Import(Box::new(bad.clone()))).is_err());
    bad.left.deadzone = 0.12;
    re.execute(&Action::Import(Box::new(bad))).unwrap();
    assert_eq!(re.profile().key, "one");
    assert_eq!(re.profile().left.deadzone, 0.12);
    re.execute(&Action::Switch("Flying".into())).unwrap();
    assert_eq!(re.profile().left.deadzone, 0.08);
}

#[test]
fn save_failure_rolls_back_manual_changes_and_is_visible() {
    let path = dir("failure");
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    std::fs::remove_dir_all(&path).unwrap();
    std::fs::write(path, "not a directory").unwrap();
    assert!(p.execute(&Action::Rescue { axis: 1, on: true }).is_err());
    assert!(!p.profile().rescue_ly);
    assert!(!p.status("pad").profile_error.is_empty());
}

#[test]
fn corrupt_profile_is_preserved_and_does_not_block_controller_startup() {
    let path = dir("corrupt");
    std::fs::write(path.join("pad.json"), "a broken file").unwrap();
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    assert!(!p.status("pad").profile_error.is_empty());
    p.save().unwrap();
    assert!(std::fs::read_dir(path)
        .unwrap()
        .flatten()
        .any(|e| std::fs::read_to_string(e.path()).unwrap() == "a broken file"));
}

#[test]
fn truncated_legacy_profile_does_not_block_reconnection() {
    let path = dir("truncated");
    std::fs::write(path.join("xinput_slot0.json"), "{").unwrap();
    let mut p = Controller::load(path.clone(), "xinput:slot0".into(), false).unwrap();
    assert!(!p.status("").profile_error.is_empty());
    p.save().unwrap();
    assert!(std::fs::read_dir(path)
        .unwrap()
        .flatten()
        .any(|e| std::fs::read(e.path()).unwrap() == b"{"));
}

#[test]
fn rescue_and_imported_assignments_respect_physical_dpad_capabilities() {
    let mut controller = Controller::load(dir("rescue-mask"), "pad".into(), false).unwrap();
    controller.set_supported_buttons(Some(0x300b));
    let mut imported = Profile::new("another pad");
    imported.rescue_lx = true;
    imported.rescue_ry = true;
    controller
        .execute(&Action::Import(Box::new(imported)))
        .unwrap();
    let out = controller.push(
        Sample {
            buttons: 0x09,
            ..Default::default()
        },
        0,
    );
    assert_eq!(out.sticks, [[0., 0.], [0., 1.]]);
    let s = controller.status("test");
    assert_eq!(s.supported_buttons, Some(0x300b));
    assert_eq!(
        [s.rescue_lx, s.rescue_ly, s.rescue_rx, s.rescue_ry],
        [None, Some(false), None, Some(true)]
    );
    assert!(controller
        .execute(&Action::Rescue { axis: 2, on: true })
        .is_err());
    assert_eq!(controller.status("test").revision, s.revision);
    assert!(
        controller.profile().rescue_lx,
        "keep the portable assignment intact"
    );
    controller
        .execute(&Action::Rescue { axis: 1, on: true })
        .unwrap();
    assert_eq!(controller.output().sticks[0], [0., 1.]);
}

#[test]
fn released_button_can_glow_without_counting_as_down_and_up_is_consistent() {
    for down in [true, false] {
        let mut p = Controller::load(dir(&format!("y-{down}")), "pad".into(), down).unwrap();
        p.execute(&Action::Rescue { axis: 1, on: true }).unwrap();
        let y = p
            .push(
                Sample {
                    buttons: 1,
                    ..Default::default()
                },
                0,
            )
            .sticks[0][1];
        assert_eq!(y, if down { -1. } else { 1. });
        assert_eq!(p.status("pad").left.out[1], 1.0);
        p.push(
            Sample {
                buttons: 0x1000,
                ..Default::default()
            },
            5,
        );
        p.push(Sample::default(), 10);
        let s = p.status("pad");
        assert_eq!(s.buttons, Some(0));
        assert_eq!(s.recent_buttons, 0x1001);
        p.push(Sample::default(), 300);
        assert_eq!(p.status("pad").recent_buttons, 0);
    }
}

#[test]
fn commands_are_bound_to_one_attachment_and_profile_and_require_acknowledgement() {
    let shared = Shared::new();
    let mut a = Status {
        connected: true,
        id: "a".into(),
        connection: 1,
        profile_name: "Default".into(),
        output: Output::Monitor,
        ..Default::default()
    };
    let mut b = a.clone();
    b.id = "b".into();
    b.output = Output::Active;
    shared.publish(a.clone());
    shared.publish(b);
    assert_eq!(shared.snapshot("a").output, Output::Monitor);
    assert_eq!(shared.snapshot("b").controllers.len(), 2);
    let cmd = Command::for_status(&a, Action::Reset);
    let answer = shared.submit(cmd.clone()).unwrap();
    assert!(shared.take("b").is_none());
    assert!(answer.try_recv().is_err());
    shared.take("a").unwrap().finish(Err("disk full".into()));
    assert_eq!(answer.recv().unwrap(), Err("disk full".into()));
    let wait = shared.submit(cmd.clone()).unwrap();
    shared.remove("a");
    assert!(wait.recv().unwrap().is_err());
    assert!(!shared.snapshot("a").connected);
    a.connection = 2;
    shared.publish(a.clone());
    assert!(shared.submit(cmd).is_err());
    let stale = Command::for_status(&a, Action::Reset);
    a.profile_name = "Flight".into();
    shared.publish(a);
    assert!(shared.submit(stale).is_err());
}

#[test]
fn a_change_cannot_cross_to_a_new_attachment_between_dequeue_and_execution() {
    let mut first = Controller::load(dir("old"), "slot".into(), false).unwrap();
    let cmd = Command::for_status(&first.status("pad"), Action::Rescue { axis: 3, on: true });
    let mut next = Controller::load(dir("new"), "slot".into(), false).unwrap();
    assert!(next.apply(&cmd).is_err());
    assert!(!next.profile().rescue_ry);
    first.apply(&cmd).unwrap();
    assert!(
        first.apply(&cmd).is_err(),
        "cannot replay a command after a profile edit"
    );
}

#[test]
fn engine_shutdown_clears_the_last_connected_snapshot_and_replies_to_waiters() {
    let shared = Shared::new();
    let p = Controller::load(dir("stopped"), "pad".into(), false).unwrap();
    let status = p.status("pad");
    shared.publish(status.clone());
    let waiting = shared
        .submit(Command::for_status(&status, Action::QuickRecenter))
        .unwrap();
    shared.stop("Engine ended");
    assert!(waiting.recv().unwrap().is_err());
    let s = shared.snapshot("pad");
    assert_eq!(s.output, Output::Stopped);
    assert_eq!(s.detail, "Engine ended");
    assert!(!s.connected);
    assert!(s.controllers.is_empty());
}

#[test]
fn profile_removal_is_reversible_across_restarts_and_cannot_remove_the_last_profile() {
    let path = dir("delete");
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    assert!(p.execute(&Action::Delete).is_err());
    p.execute(&Action::Create {
        name: "Space".into(),
        duplicate: false,
    })
    .unwrap();
    p.execute(&Action::Game("space.exe".into())).unwrap();
    p.execute(&Action::Rescue { axis: 3, on: true }).unwrap();
    p.execute(&Action::Delete).unwrap();
    assert_eq!(p.status("").profile_name, "Default");
    let mut p = Controller::load(path, "pad".into(), false).unwrap();
    assert_eq!(p.status("").deleted_profile.as_deref(), Some("Space"));
    p.execute(&Action::Undelete).unwrap();
    assert_eq!(p.status("").profiles[0].game, "space.exe");
    assert!(p.profile().rescue_ry);
    p.execute(&Action::Restore(0)).unwrap();
    assert!(!p.profile().rescue_ry);
}

#[test]
fn restoring_at_capacity_swaps_the_active_and_deleted_profiles_with_their_history() {
    let path = dir("capacity");
    let mut p = Controller::load(path.clone(), "pad".into(), false).unwrap();
    for i in 1..32 {
        p.execute(&Action::Create {
            name: format!("Pad {i}"),
            duplicate: false,
        })
        .unwrap();
    }
    p.execute(&Action::Rescue { axis: 3, on: true }).unwrap();
    p.execute(&Action::Delete).unwrap();
    p.execute(&Action::Create {
        name: "Replacement".into(),
        duplicate: false,
    })
    .unwrap();
    p.execute(&Action::Undelete).unwrap();
    assert_eq!(p.status("").profile_name, "Pad 31");
    assert!(p.profile().rescue_ry);
    assert_eq!(p.status("").profiles.len(), 32);
    assert_eq!(p.status("").deleted_profile.as_deref(), Some("Replacement"));
    let mut re = Controller::load(path, "pad".into(), false).unwrap();
    re.execute(&Action::Restore(0)).unwrap();
    assert!(!re.profile().rescue_ry);
    re.execute(&Action::Undelete).unwrap();
    assert_eq!(re.status("").profile_name, "Replacement");
    assert_eq!(re.status("").deleted_profile.as_deref(), Some("Pad 31"));
}
