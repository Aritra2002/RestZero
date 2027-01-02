// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-11a0f7af5575d0d8

//! Platform-agnostic correction pipeline: XInput-shaped raw state in,
//! corrected XInput-shaped state out. Shares the calibration core with the
//! Linux daemon; unit-tested on any OS.

use restzero_core::controller::{Controller, Sample};
use restzero_core::status::Status;
use restzero_core::DEFAULT_RANGE;
use std::io;
use std::path::PathBuf;

/// One XInput-shaped controller state (matches `XINPUT_GAMEPAD` fields).
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct RawPad {
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
    pub lt: u8,
    pub rt: u8,
    pub buttons: u16,
}

pub type CorrectedPad = RawPad;

pub struct Pipeline {
    pub controller: Controller,
}

impl Pipeline {
    pub fn new(config_dir: PathBuf, slot_key: String) -> io::Result<Self> {
        Ok(Self {
            controller: Controller::load(config_dir, slot_key, false)?,
        })
    }

    pub fn push(&mut self, raw: RawPad, now_ms: u64) -> CorrectedPad {
        let norm = |n: i16| DEFAULT_RANGE.to_norm(n as f64);
        let s = Sample {
            sticks: [
                [norm(raw.thumb_lx), norm(raw.thumb_ly)],
                [norm(raw.thumb_rx), norm(raw.thumb_ry)],
            ],
            triggers: [raw.lt as f64 / 255., raw.rt as f64 / 255.],
            buttons: raw.buttons as u32,
        };
        Self::encode(self.controller.push(s, now_ms))
    }

    pub fn encode(out: Sample) -> CorrectedPad {
        // Half up: the midpoint of the signed range is -0.5 and maps to 0.
        let thumb = |n: f64| (DEFAULT_RANGE.from_norm(n) + 0.5).floor() as i16;
        CorrectedPad {
            thumb_lx: thumb(out.sticks[0][0]),
            thumb_ly: thumb(out.sticks[0][1]),
            thumb_rx: thumb(out.sticks[1][0]),
            thumb_ry: thumb(out.sticks[1][1]),
            lt: (out.triggers[0] * 255.).round() as u8,
            rt: (out.triggers[1] * 255.).round() as u8,
            buttons: out.buttons as u16,
        }
    }

    pub fn slot_key(&self) -> &str {
        &self.controller.profile().key
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.controller.save()
    }

    pub fn status(&self, device: &str, uptime_sec: u64) -> Status {
        Status {
            uptime_sec,
            ..self.controller.status(device)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use restzero_core::{controller::Action, profile, Profile};

    fn seed_center(dir: &std::path::Path) {
        let mut old = Profile::new("xinput:slot0");
        old.right.center = (0.13, -0.03);
        profile::save(dir, &old).unwrap();
    }

    fn recenter(p: &mut Pipeline, raw: RawPad) {
        for t in (5..=900).step_by(5) {
            p.push(raw, t);
        }
        p.controller.execute(&Action::QuickRecenter).unwrap();
    }

    fn tmpdir(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("restzero-pipetest-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// Rest position that carries drift on the right stick.
    fn drifted() -> RawPad {
        RawPad {
            thumb_rx: 4260, // ≈ +0.13 normalized — the real drift seen on hardware
            thumb_ry: -1000,
            ..Default::default()
        }
    }

    #[test]
    fn profile_center_zeroes_drift() {
        // A previous session learned the center and saved it; a fresh load
        // must apply it so the same physical drift reads as exact rest.
        let dir = tmpdir("center");
        seed_center(&dir);

        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(drifted(), 0);
        assert_eq!(out.thumb_rx, 0, "known drift must be fully corrected");
        assert_eq!(out.thumb_ry, 0);
    }

    #[test]
    fn force_recenter_zeroes_current_rest() {
        let dir = tmpdir("recenter");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = drifted();
        let before = p.push(raw, 0);
        assert_ne!(
            before.thumb_rx, 0,
            "drift must be visible before recalibrating"
        );
        recenter(&mut p, raw);
        let after = p.push(raw, 910);
        assert_eq!(after.thumb_rx, 0);
        assert_eq!(after.thumb_ry, 0);
    }

    #[test]
    fn deadzone_swallows_small_deflection() {
        let dir = tmpdir("deadzone");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // ~0.03 normalized — inside the 0.08 radius
        let out = p.push(
            RawPad {
                thumb_lx: 983,
                thumb_ly: 0,
                ..Default::default()
            },
            0,
        );
        assert_eq!((out.thumb_lx, out.thumb_ly), (0, 0), "inside deadzone → 0");
        // ~0.5 normalized — well outside
        let out = p.push(
            RawPad {
                thumb_lx: 16384,
                thumb_ly: 0,
                ..Default::default()
            },
            10,
        );
        assert!(
            out.thumb_lx > 14000,
            "outside deadzone → passes, got {}",
            out.thumb_lx
        );
        assert!(
            out.thumb_lx < 16400,
            "and is not over-amplified, got {}",
            out.thumb_lx
        );
    }

    #[test]
    fn trigger_rest_learned_and_zeroed_pull_full() {
        let dir = tmpdir("triggers");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // rest sits at 6/255 (≈2.4% phantom press, same as the real RT)
        for i in 0..40 {
            let out = p.push(
                RawPad {
                    lt: 6,
                    rt: 6,
                    ..Default::default()
                },
                i * 5,
            );
            if i < 5 {
                // learning: EMA has not converged yet, but must stay small
                assert!(out.lt <= 6, "never amplify the phantom press");
            }
        }
        let out = p.push(
            RawPad {
                lt: 6,
                rt: 6,
                ..Default::default()
            },
            999,
        );
        assert_eq!(out.lt, 0, "rest must read exactly 0 after learning");
        assert_eq!(out.rt, 0);
        // a full pull still reaches 100% on its very first frame
        // (upward moves bypass the glitch guard's smoothing)
        let out = p.push(
            RawPad {
                lt: 255,
                rt: 255,
                ..Default::default()
            },
            1004,
        );
        assert_eq!(out.lt, 255);
        assert_eq!(out.rt, 255);
        // A fast release from a firm pull is indistinguishable from a
        // dropout for ~100 ms (the hold), then the low reading is
        // believed — and it must land back on the learned baseline.
        let _ = p.push(
            RawPad {
                lt: 6,
                rt: 6,
                ..Default::default()
            },
            1009,
        );
        let _ = p.push(
            RawPad {
                lt: 6,
                rt: 6,
                ..Default::default()
            },
            1059,
        );
        let out = p.push(
            RawPad {
                lt: 6,
                rt: 6,
                ..Default::default()
            },
            1120,
        );
        assert_eq!(out.lt, 0, "baseline must survive pulls");
        assert_eq!(out.rt, 0);
    }

    #[test]
    fn buttons_pass_through_untouched() {
        let dir = tmpdir("buttons");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                buttons: 0x1231, // A|START|LB|DPAD_UP-ish mix
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.buttons, 0x1231);
        let out = p.push(RawPad::default(), 5);
        assert_eq!(out.buttons, 0);
    }

    #[test]
    fn reset_restores_defaults_and_persists() {
        let dir = tmpdir("reset");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(drifted(), 0); // current rest carries the drift
        recenter(&mut p, drifted()); // writes a non-default center
        let out = p.push(drifted(), 905);
        assert_eq!(out.thumb_rx, 0, "precondition: drift corrected");
        p.controller.execute(&Action::Reset).unwrap();
        // defaults applied live: raw drift is visible again (center 0)
        let out = p.push(drifted(), 910);
        assert_ne!(out.thumb_rx, 0, "reset must undo the correction");
        // and persisted: a fresh load sees the defaults
        let re = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let profile = re.controller.profile();
        assert_eq!(profile.left.center, (0.0, 0.0));
        assert_eq!(profile.right.center, (0.0, 0.0));
        assert_eq!(profile.triggers, (0.0, 0.0));
        assert!((profile.left.deadzone - 0.08).abs() < 1e-12);
    }

    #[test]
    fn status_snapshot_shape() {
        let dir = tmpdir("status");
        let mut p = Pipeline::new(dir, "xinput:slot1".into()).unwrap();
        assert_eq!(p.slot_key(), "xinput:slot1");
        p.push(
            RawPad {
                lt: 6,
                ..Default::default()
            },
            0,
        );
        let s = p.status("Xbox controller (XInput slot 1)", 42);
        assert!(s.connected);
        assert!(s.device.contains("slot 1"));
        assert!(
            s.virtual_node.is_empty(),
            "a pipeline alone cannot claim virtual output"
        );
        assert_eq!(s.uptime_sec, 42);
        assert_eq!(s.frames, 1);
        assert_eq!(s.buttons, Some(0), "no buttons pressed yet");
        // must serialize into the exact contract the UI parses
        let json = serde_json::to_string(&s).unwrap();
        for key in [
            "connected",
            "device",
            "left",
            "right",
            "triggers",
            "buttons",
            "frames",
        ] {
            assert!(
                json.contains(&format!("\"{key}\"")),
                "missing {key}: {json}"
            );
        }
        let back: Status = serde_json::from_str(&json).unwrap();
        assert!(back.connected);
    }

    #[test]
    fn short_throw_still_reaches_full_output() {
        // This pad's physical stop reports ~0.90 of the i16 range — the
        // exact hardware behaviour behind "sliding right doesn't fully go
        // right". Two agreeing edge frames learn the throw; from then on
        // a full push must read as full.
        let dir = tmpdir("throw");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let full = (0.90 * 32767.0) as i16;
        let _ = p.push(
            RawPad {
                thumb_rx: full,
                ..Default::default()
            },
            0,
        );
        let out = p.push(
            RawPad {
                thumb_rx: full,
                ..Default::default()
            },
            5,
        );
        assert_eq!(
            out.thumb_rx,
            i16::MAX,
            "second edge frame commits the range"
        );
        // and the learned range persists across restarts
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                thumb_rx: full,
                ..Default::default()
            },
            5,
        );
        assert_eq!(
            out.thumb_rx,
            i16::MAX,
            "learned full_scale must survive reload"
        );
        // a half push stays proportional: 0.45/0.90 = 0.50, then the
        // deadzone rescales it to (0.50-0.08)/0.92 ≈ 0.4565
        let out = p.push(
            RawPad {
                thumb_rx: (0.45 * 32767.0) as i16,
                ..Default::default()
            },
            10,
        );
        let expect = (((0.45f64 / 0.90) - 0.08) / (1.0 - 0.08) * 32767.5).round() as i16;
        assert!(
            (out.thumb_rx - expect).abs() <= 2,
            "half push stays proportional, got {} want {expect}",
            out.thumb_rx
        );
    }

    #[test]
    fn learning_uses_recentered_values_so_drift_reaches_full() {
        // The pad rests at (0.13, −0.03) — drift. Its physical +X stop
        // reads only 0.95 raw, which after recentering is 0.9425 (gain
        // 1.149). Learning the RAW value (the old behaviour) would scale
        // 0.9425 by 0.95 and fall ~1 % short of full — permanently, no
        // matter how hard you push. Learning the recentered value must
        // read exactly full. (Y sits at its learned center so the vector
        // is pure +X — a nonzero Y component would legally trip the
        // radial unit-magnitude cap on X.)
        let dir = tmpdir("driftrange");
        seed_center(&dir);
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let stop = (0.95 * 32767.0) as i16;
        let y_at_center = (-0.03 * 32767.0) as i16;
        let frame = RawPad {
            thumb_rx: stop,
            thumb_ry: y_at_center,
            ..Default::default()
        };
        let _ = p.push(frame, 0);
        let out = p.push(frame, 5);
        assert_eq!(
            out.thumb_rx,
            i16::MAX,
            "a drifted pad's full push must still read full"
        );
    }

    #[test]
    fn every_direction_learns_independently() {
        // Asymmetric throw: right stops at 0.90, left reaches the full
        // -32768, up stops at 0.85. Each direction must reach full output
        // on its own — learning one direction never distorts another.
        let dir = tmpdir("dirs");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let r = (0.90 * 32767.0) as i16;
        let u = (0.85 * 32767.0) as i16;
        // two agreeing frames per direction (confirmation), one direction
        // at a time (a diagonal caps each component at 1/√2 by design —
        // that's the radial deadzone, not a bug)
        let _ = p.push(
            RawPad {
                thumb_rx: r,
                ..Default::default()
            },
            0,
        );
        let out = p.push(
            RawPad {
                thumb_rx: r,
                ..Default::default()
            },
            5,
        );
        assert_eq!(out.thumb_rx, i16::MAX, "+X must reach full");
        let _ = p.push(
            RawPad {
                thumb_ry: u,
                ..Default::default()
            },
            10,
        );
        let out = p.push(
            RawPad {
                thumb_ry: u,
                ..Default::default()
            },
            15,
        );
        assert_eq!(out.thumb_ry, i16::MAX, "+Y must reach full");
        let _ = p.push(
            RawPad {
                thumb_rx: i16::MIN,
                ..Default::default()
            },
            20,
        );
        let out = p.push(
            RawPad {
                thumb_rx: i16::MIN,
                ..Default::default()
            },
            25,
        );
        assert_eq!(out.thumb_rx, i16::MIN, "-X (full throw) stays full");
        // reload: all learned directions survive (scaling comes from the
        // profile, so a single frame already reads full)
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                thumb_rx: r,
                ..Default::default()
            },
            30,
        );
        assert_eq!(out.thumb_rx, i16::MAX, "+X survives reload");
        let out = p.push(
            RawPad {
                thumb_ry: u,
                ..Default::default()
            },
            35,
        );
        assert_eq!(out.thumb_ry, i16::MAX, "+Y survives reload");
        let out = p.push(
            RawPad {
                thumb_rx: i16::MIN,
                ..Default::default()
            },
            40,
        );
        assert_eq!(out.thumb_rx, i16::MIN, "-X survives reload");
        // -Y was never pushed fully → unlearned → passthrough, not amplified
        let out = p.push(
            RawPad {
                thumb_ry: -(0.40 * 32767.0) as i16,
                ..Default::default()
            },
            45,
        );
        // deadzone rescale of an untouched 0.40: (0.40-0.08)/0.92 ≈ 0.348
        let mag = (((0.40f64 - 0.08) / (1.0 - 0.08)) * 32767.5).round() as i16;
        assert!(
            (out.thumb_ry + mag).abs() < 50,
            "unlearned -Y must stay proportional, got {} want -{mag}",
            out.thumb_ry
        );
    }

    #[test]
    fn full_rotation_reaches_every_direction_and_the_corner() {
        // The stick travels a circle, not four lines: sweep the gate like
        // one full 360° rotation (cardinals AND diagonals — a circular
        // gate tops out at ~0.707 per axis at 45°) and verify every
        // direction then reads full.
        let dir = tmpdir("rot");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let v = |n: f64| (n * 32767.0) as i16;
        let sweep = [
            (v(0.92), 0i16),      // +X edge
            (v(0.65), v(0.65)),   // 45° — diagonal edge
            (0i16, v(0.88)),      // +Y edge
            (v(-0.65), v(0.65)),  // 135°
            (v(-0.95), 0i16),     // −X edge
            (v(-0.65), v(-0.65)), // 225°
            (0i16, v(-0.90)),     // −Y edge
            (v(0.65), v(-0.65)),  // 315°
        ];
        let mut t = 0;
        for (x, y) in sweep {
            for _ in 0..2 {
                p.push(
                    RawPad {
                        thumb_rx: x,
                        thumb_ry: y,
                        ..Default::default()
                    },
                    t,
                );
                t += 5;
            }
        }
        // every cardinal direction now reads full on its own
        let cases = [
            (v(0.92), 0i16, true, i16::MAX, "+X"),
            (0i16, v(0.88), false, i16::MAX, "+Y"),
            (v(-0.95), 0i16, true, i16::MIN, "−X"),
            (0i16, v(-0.90), false, i16::MIN, "−Y"),
        ];
        for (x, y, is_x, want, what) in cases {
            let out = p.push(
                RawPad {
                    thumb_rx: x,
                    thumb_ry: y,
                    ..Default::default()
                },
                t,
            );
            t += 5;
            let got = if is_x { out.thumb_rx } else { out.thumb_ry };
            assert_eq!(got, want, "{what} after a full rotation");
        }
        // the corner: both axes at the diagonal edge must come out as a
        // FULL-MAGNITUDE vector (like real hardware's 45° reading of
        // ~0.707 per axis — magnitude 1.0, direction preserved)
        let out = p.push(
            RawPad {
                thumb_rx: v(0.65),
                thumb_ry: v(0.65),
                ..Default::default()
            },
            t,
        );
        let mag = ((out.thumb_rx as f64).powi(2) + (out.thumb_ry as f64).powi(2)).sqrt();
        assert!(
            mag > 0.98 * 32767.5,
            "corner must read full magnitude, got {mag}"
        );
        // direction stays within a few percent (per-axis normalization of a
        // slightly elliptical gate skews 45° a little — by design)
        let skew = (out.thumb_rx - out.thumb_ry).abs() as f64 / 32767.5;
        assert!(skew < 0.05, "corner direction skewed by {skew:.3}");
    }

    #[test]
    fn one_glitch_frame_never_rescales_a_direction() {
        // A single stray full-deflection frame (BT glitch) must not be
        // trusted as the pad's physical stop — otherwise that direction
        // would be capped at the glitch value forever.
        let dir = tmpdir("glitch");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let _ = p.push(
            RawPad {
                thumb_rx: i16::MAX,
                ..Default::default()
            },
            0,
        ); // glitch
        let _ = p.push(
            RawPad {
                thumb_rx: (0.90 * 32767.0) as i16,
                ..Default::default()
            },
            5,
        );
        let out = p.push(
            RawPad {
                thumb_rx: (0.90 * 32767.0) as i16,
                ..Default::default()
            },
            10,
        );
        assert_eq!(
            out.thumb_rx,
            i16::MAX,
            "the real 0.90 push must reach full — the glitch must not have \
             poisoned the range (poisoned → {})",
            out.thumb_rx
        );
    }

    #[test]
    fn trigger_short_throw_reaches_full_pull() {
        // This trigger's stop reports only 90 % (230/255). Two agreeing
        // frames commit the range (a single glitch frame must not define
        // it), then the output must hit 100 % — and partial pulls stay
        // honest.
        let dir = tmpdir("trigfull");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(
            RawPad {
                lt: 230,
                ..Default::default()
            },
            0,
        );
        let out = p.push(
            RawPad {
                lt: 230,
                ..Default::default()
            },
            5,
        );
        assert_eq!(out.lt, 255, "confirming frame commits the range");
        // persists across restart
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                lt: 230,
                ..Default::default()
            },
            5,
        );
        assert_eq!(out.lt, 255, "learned trigger full must survive reload");
        // Partial pulls stay proportional: 114/230 of the learned throw.
        // A direct full→half step is exactly what the dropout guard can't
        // distinguish from a glitch, so it bridges briefly first — after
        // the hold expires the true position is believed and scaled.
        let _ = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            10,
        );
        let _ = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            60,
        );
        let out = p.push(
            RawPad {
                lt: 114,
                ..Default::default()
            },
            120,
        );
        let expected = (114.0f64 / 230.0 * 255.0).round() as u8; // ≈ 126
        assert!(
            (out.lt as i32 - expected as i32).abs() <= 1,
            "partial pull stays proportional, got {} want {expected}",
            out.lt
        );
        // a pull below the trust threshold never becomes "full"
        let mut p = Pipeline::new(tmpdir("trigpart"), "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                lt: 200,
                ..Default::default()
            },
            0,
        ); // 0.78 < 0.9
        assert_eq!(out.lt, 200, "partial pull must not rescale anything");
    }

    #[test]
    fn ordinary_pushes_never_rescale_the_range() {
        // Values below FULL_MIN are movement, not full throws: a session
        // that never pushes fully must keep gain 1.0 (no distortion).
        let dir = tmpdir("norescale");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                thumb_rx: 20000,
                ..Default::default()
            },
            0,
        ); // ≈0.61
           // 0.61 with deadzone 0.08 → (0.61-0.08)/0.92 ≈ 0.576
        assert!(
            out.thumb_rx > 17000 && out.thumb_rx < 20500,
            "unlearned range must pass through, got {}",
            out.thumb_rx
        );
    }

    #[test]
    fn buttons_surface_in_status() {
        let dir = tmpdir("btnstatus");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        p.push(
            RawPad {
                buttons: 0x1000,
                ..Default::default()
            },
            0,
        );
        assert_eq!(p.status("pad", 0).buttons, Some(0x1000));
        p.push(RawPad::default(), 5);
        assert_eq!(p.status("pad", 0).buttons, Some(0));
    }

    #[test]
    fn reset_clears_learned_full_scale() {
        let dir = tmpdir("resetfull");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let _ = p.push(
            RawPad {
                thumb_rx: 29490,
                lt: 230,
                ..Default::default()
            },
            0,
        ); // learns ~0.9 throw + trigger full
        p.controller.execute(&Action::Reset).unwrap();
        let re = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        assert_eq!(re.controller.profile().right.full_scale, [0.0; 4]);
        assert_eq!(re.controller.profile().trigger_full, (0.0, 0.0));
    }

    #[test]
    fn trigger_pull_blocks_sampler_but_still_corrects() {
        // A held trigger must not be mistaken for stick rest — exercised by
        // core's AutoSampler via the `held` flag; here we only assert the
        // pipeline forwards `held` semantics without corrupting output.
        let dir = tmpdir("held");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                rt: 200, // > 25% → held
                thumb_lx: 20000,
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.rt, 200, "held trigger passes through");
        assert!(out.thumb_lx > 18000, "stick still corrected but moving");
    }

    /// Feed a fixed raw state for `ms` at 200 Hz, returning the last output.
    fn drive(p: &mut Pipeline, raw: RawPad, ms: u64) -> CorrectedPad {
        let mut out = CorrectedPad::default();
        for t in (0..ms).step_by(5) {
            out = p.push(raw, t);
        }
        out
    }

    #[test]
    fn large_vertical_drift_is_fixed_automatically() {
        // Vertical-only (~0.32 up) drift, well past the old 0.25 rest gate
        // and 0.15 auto-center cap: no button press, no manual recalibrate —
        // simply leaving the pad alone must learn and zero it.
        let dir = tmpdir("bigydrift");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 0,
            thumb_ry: 10486, // ≈ +0.32 normalized
            ..Default::default()
        };
        let first = p.push(raw, 0);
        assert!(
            first.thumb_ry > 6000,
            "drift visible before learning, got {}",
            first.thumb_ry
        );
        // 5 s rest hold + 3 s window (jump reject) + 3 s window (commit)
        let out = drive(&mut p, raw, 14_000);
        assert_eq!(out.thumb_ry, 0, "large +Y drift must be auto-zeroed");
        assert_eq!(out.thumb_rx, 0);
        let st = p.status("pad", 0);
        assert!(
            (st.right.center[1] - 0.32).abs() < 0.01,
            "center should learn ≈0.32, got {:?}",
            st.right.center
        );
        // persists so a restart is immediately fixed
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(raw, 0);
        assert_eq!(out.thumb_ry, 0, "auto-learned vertical center must persist");
    }

    #[test]
    fn large_drift_is_fixed_on_both_sticks_and_all_directions() {
        // Horizontal, vertical-only (up and down), diagonal — any direction
        // on either stick, past the old 0.25 gate and 0.15 cap.
        let cases = [
            (10000i16, 0i16, 0i16, 10000i16, "right-up"),
            (0, 0, -11000, 0, "right-left"),
            (0, -10500, 0, 0, "left-down"),
            (0, 0, 9000, -9000, "right-diagonal"),
        ];
        for (lx, ly, rx, ry, name) in cases {
            let dir = tmpdir(name);
            let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
            let raw = RawPad {
                thumb_lx: lx,
                thumb_ly: ly,
                thumb_rx: rx,
                thumb_ry: ry,
                ..Default::default()
            };
            let out = drive(&mut p, raw, 14_000);
            assert_eq!(
                (out.thumb_lx, out.thumb_ly),
                (0, 0),
                "{name}: left stick drift not fixed"
            );
            assert_eq!(
                (out.thumb_rx, out.thumb_ry),
                (0, 0),
                "{name}: right stick drift not fixed"
            );
        }
    }

    #[test]
    fn manual_recalibrate_is_not_undone_by_auto_sampler() {
        // A 0.32 drift: force_recenter must stay authoritative even after
        // the auto-sampler's rest hold + windows elapse (the sampler used to
        // clamp its own center to 0.15 and overwrite the manual one after ~8 s).
        let dir = tmpdir("manualsticky");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 0,
            thumb_ry: 10486,
            ..Default::default()
        };
        let _ = p.push(raw, 0);
        recenter(&mut p, raw);
        for t in (905..25_000u64).step_by(5) {
            let out = p.push(raw, t);
            assert_eq!(
                (out.thumb_rx, out.thumb_ry),
                (0, 0),
                "manual recenter was undone at {t} ms"
            );
        }
        let st = p.status("pad", 0);
        assert!(
            (st.right.center[1] - 0.32).abs() < 0.01,
            "center drifted back to {:?}",
            st.right.center
        );
    }

    #[test]
    fn short_x_throw_is_normalized_to_full_after_repeated_pushes() {
        // A worn right X axis that tops out at ~62 % of nominal range:
        // pushing fully right/left used to read only ~59 % (the old throw
        // learner ignored anything below 0.75). Repeated full pushes must
        // learn the short stop and bring full deflection back to 100 % on
        // both sides — while up/down keep working untouched.
        let dir = tmpdir("shortx");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let right = (0.62_f64 * 32767.5).round() as i16; // ≈ +0.62
        let left = -(0.58_f64 * 32767.5).round() as i16; // ≈ −0.58
        let mut t = 0u64;
        let press = |p: &mut Pipeline, x: i16, t: &mut u64| {
            for _ in 0..2 {
                let _ = p.push(
                    RawPad {
                        thumb_rx: x,
                        ..Default::default()
                    },
                    *t,
                );
                *t += 5;
            }
            let _ = p.push(RawPad::default(), *t);
            *t += 200;
        };
        // Before learning, the full right push reads visibly short.
        let before = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        assert!(
            before.thumb_rx > 16000 && before.thumb_rx < 22000,
            "short X should read ~59 % before learning, got {}",
            before.thumb_rx
        );
        let _ = p.push(RawPad::default(), t);
        t += 200; // release

        // Two more full-right pushes (the first push above was attempt #1
        // but its peak was not confirmed before the release).
        press(&mut p, right, &mut t);
        press(&mut p, right, &mut t);
        let _ = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        let at_right = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            t,
        );
        t += 5;
        assert_eq!(at_right.thumb_rx, i16::MAX, "short +X must read 100 %");

        // Same for full-left (independent direction).
        for _ in 0..3 {
            press(&mut p, left, &mut t);
        }
        let at_left = p.push(
            RawPad {
                thumb_rx: left,
                ..Default::default()
            },
            t,
        );
        assert_eq!(at_left.thumb_rx, i16::MIN, "short −X must read 100 %");

        // Learned short range persists across restarts.
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let out = p.push(
            RawPad {
                thumb_rx: right,
                ..Default::default()
            },
            0,
        );
        assert_eq!(out.thumb_rx, i16::MAX, "+X short range must survive reload");

        // Y axis was never affected and still reaches full naturally.
        let out = p.push(
            RawPad {
                thumb_ry: i16::MAX,
                ..Default::default()
            },
            5,
        );
        assert_eq!(out.thumb_ry, i16::MAX, "Y stays full");
    }

    #[test]
    fn dpad_rescue_drives_right_x_when_sensor_is_dead() {
        // Right stick X reports nothing (raw 0 even while pushing), but
        // the right stick Y and D-pad work. Rescue lets D-pad left/right
        // produce full right-stick horizontal output.
        let dir = tmpdir("rescue");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let right = RawPad {
            buttons: 0x0008, // D-pad right
            ..Default::default()
        };
        let left = RawPad {
            buttons: 0x0004, // D-pad left
            ..Default::default()
        };
        let up = RawPad {
            buttons: 0x0001, // D-pad up
            ..Default::default()
        };
        let dead_x = RawPad {
            thumb_rx: 0,
            thumb_ry: i16::MAX / 2,
            ..Default::default()
        };
        // Off by default: D-pad leaves the dead X at 0.
        assert_eq!(p.push(right, 0).thumb_rx, 0);
        let st = p.status("pad", 0);
        assert_eq!(st.rescue_lx, Some(false));
        assert_eq!(st.rescue_ly, Some(false));
        assert_eq!(st.rescue_rx, Some(false));
        assert_eq!(st.rescue_ry, Some(false));

        p.controller
            .execute(&Action::Rescue { axis: 2, on: true })
            .unwrap();
        let out = p.push(right, 10);
        assert_eq!(out.thumb_rx, i16::MAX, "D-pad right → full +X");
        assert_eq!(out.buttons, 0x0008, "D-pad button still passes through");
        assert_eq!(p.status("pad", 10).right.out, [1.0, 0.0]);
        assert_eq!(p.status("pad", 10).rescue_rx, Some(true));
        assert_eq!(p.push(right, 12).thumb_lx, 0, "left stick not affected");

        assert_eq!(p.push(left, 20).thumb_rx, i16::MIN, "D-pad left → full −X");
        // Both D-pad directions: no horizontal override.
        let both = RawPad {
            buttons: 0x0004 | 0x0008,
            ..Default::default()
        };
        assert_eq!(p.push(both, 30).thumb_rx, 0);
        // X rescue alone must not map D-pad up/down onto Y.
        assert_eq!(p.push(up, 35).thumb_ry, 0);
        // Release: back to the (dead) stick X, Y unaffected.
        let out = p.push(dead_x, 40);
        assert_eq!(out.thumb_rx, 0);
        assert!(
            (out.thumb_ry - 14958).abs() <= 1,
            "Y unaffected by rescue, got {}",
            out.thumb_ry
        );

        // Rescue state survives a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        assert_eq!(p.status("pad", 0).rescue_rx, Some(true));
        assert_eq!(p.push(right, 0).thumb_rx, i16::MAX);

        // Reset profile turns rescue off and persists that.
        p.controller.execute(&Action::Reset).unwrap();
        assert_eq!(p.push(right, 5).thumb_rx, 0);
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        assert_eq!(p.status("pad", 0).rescue_rx, Some(false));
    }

    #[test]
    fn dpad_y_rescue_combines_with_x_rescue_simultaneously() {
        let dir = tmpdir("rescue-y");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let up = RawPad {
            buttons: 0x0001,
            ..Default::default()
        };
        let down = RawPad {
            buttons: 0x0002,
            ..Default::default()
        };
        // Off by default: D-pad up/down leaves dead Y at 0.
        assert_eq!(p.push(up, 0).thumb_ry, 0);
        assert_eq!(p.status("pad", 0).rescue_ry, Some(false));

        p.controller
            .execute(&Action::Rescue { axis: 3, on: true })
            .unwrap();
        let out = p.push(up, 10);
        assert_eq!(out.thumb_ry, i16::MAX, "D-pad up → full +Y");
        assert_eq!(out.thumb_rx, 0);
        assert_eq!(p.status("pad", 10).right.out, [0.0, 1.0]);
        assert_eq!(p.status("pad", 10).rescue_ry, Some(true));
        assert_eq!(p.status("pad", 10).rescue_rx, Some(false));

        assert_eq!(p.push(down, 20).thumb_ry, i16::MIN, "D-pad down → full −Y");
        // Opposites on the same axis cancel.
        assert_eq!(
            p.push(
                RawPad {
                    buttons: 0x0001 | 0x0002,
                    ..Default::default()
                },
                25
            )
            .thumb_ry,
            0
        );

        // Enable X too: both rescues work at the same time.
        p.controller
            .execute(&Action::Rescue { axis: 2, on: true })
            .unwrap();
        let diag_pos = RawPad {
            buttons: 0x0008 | 0x0001, // right + up
            ..Default::default()
        };
        let out = p.push(diag_pos, 30);
        assert_eq!(out.thumb_rx, i16::MAX, "right → +X while Y rescue is on");
        assert_eq!(out.thumb_ry, i16::MAX, "up → +Y while X rescue is on");
        assert_eq!(out.thumb_lx, 0);
        assert_eq!(p.status("pad", 30).right.out, [1.0, 1.0]);
        assert_eq!(p.status("pad", 30).rescue_rx, Some(true));
        assert_eq!(p.status("pad", 30).rescue_ry, Some(true));

        let diag_neg = RawPad {
            buttons: 0x0004 | 0x0002, // left + down
            ..Default::default()
        };
        let out = p.push(diag_neg, 40);
        assert_eq!(out.thumb_rx, i16::MIN);
        assert_eq!(out.thumb_ry, i16::MIN);
        assert_eq!(p.status("pad", 40).right.out, [-1.0, -1.0]);

        // Conflict cancels only the conflicted axis; the other still works.
        let conflict = RawPad {
            buttons: 0x0004 | 0x0008 | 0x0001, // left+right cancel, up live
            ..Default::default()
        };
        let out = p.push(conflict, 50);
        assert_eq!(out.thumb_rx, 0, "left+right cancel on X only");
        assert_eq!(out.thumb_ry, i16::MAX, "up still drives Y");
        let raw = p.status("pad", 50).right.raw;
        assert!(
            raw[0].abs() < 1e-4 && raw[1].abs() < 1e-4,
            "raw stays sensor-only: {raw:?}"
        );

        // Both rescue states survive a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!((st.rescue_rx, st.rescue_ry), (Some(true), Some(true)));
        let out = p.push(diag_pos, 0);
        assert_eq!((out.thumb_rx, out.thumb_ry), (i16::MAX, i16::MAX));

        // Reset turns both off and persists that.
        p.controller.execute(&Action::Reset).unwrap();
        let out = p.push(diag_pos, 5);
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!((st.rescue_rx, st.rescue_ry), (Some(false), Some(false)));
    }

    #[test]
    fn dpad_left_rescue_drives_left_stick_and_all_four_axes_combine() {
        let dir = tmpdir("rescue-left");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let diag_pos = RawPad {
            buttons: 0x0008 | 0x0001, // right + up
            ..Default::default()
        };
        let diag_neg = RawPad {
            buttons: 0x0004 | 0x0002, // left + down
            ..Default::default()
        };
        // Off by default: no rescue affects either stick.
        let out = p.push(diag_pos, 0);
        assert_eq!((out.thumb_lx, out.thumb_ly), (0, 0));
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));

        // L-X rescue alone: D-pad right drives only left-stick X.
        p.controller
            .execute(&Action::Rescue { axis: 0, on: true })
            .unwrap();
        let out = p.push(diag_pos, 10);
        assert_eq!(out.thumb_lx, i16::MAX, "D-pad right → full +L-X");
        assert_eq!(out.thumb_ly, 0, "L-Y rescue still off");
        assert_eq!(
            (out.thumb_rx, out.thumb_ry),
            (0, 0),
            "right stick untouched"
        );
        let st = p.status("pad", 10);
        assert_eq!(st.left.out, [1.0, 0.0]);
        assert_eq!(st.right.out, [0.0, 0.0]);
        assert_eq!(st.rescue_lx, Some(true));
        assert_eq!(st.rescue_ly, Some(false));
        assert_eq!(st.rescue_rx, Some(false));
        assert_eq!(st.rescue_ry, Some(false));

        // L-Y rescue too: up/down drives left-stick Y, X rescue stays live.
        p.controller
            .execute(&Action::Rescue { axis: 1, on: true })
            .unwrap();
        let out = p.push(diag_pos, 20);
        assert_eq!((out.thumb_lx, out.thumb_ly), (i16::MAX, i16::MAX));
        assert_eq!((out.thumb_rx, out.thumb_ry), (0, 0));
        let st = p.status("pad", 20);
        assert_eq!(st.left.out, [1.0, 1.0]);
        assert_eq!(st.right.out, [0.0, 0.0]);

        // A working left-stick X still passes through when its rescue is
        // off, while L-Y rescue keeps using the D-pad.
        p.controller
            .execute(&Action::Rescue { axis: 0, on: false })
            .unwrap();
        let working = RawPad {
            thumb_lx: i16::MAX,
            buttons: 0x0001,
            ..Default::default()
        };
        let out = p.push(working, 30);
        assert_eq!(out.thumb_lx, i16::MAX, "working L-X passes through");
        assert_eq!(out.thumb_ly, i16::MAX, "D-pad up drives rescued L-Y");

        // Enable all four axes: one diagonal drives both sticks in full.
        for axis in [0, 2, 3] {
            p.controller
                .execute(&Action::Rescue { axis, on: true })
                .unwrap();
        }
        let out = p.push(diag_neg, 40);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (i16::MIN, i16::MIN, i16::MIN, i16::MIN)
        );
        let st = p.status("pad", 40);
        assert_eq!(st.left.out, [-1.0, -1.0]);
        assert_eq!(st.right.out, [-1.0, -1.0]);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(true), Some(true), Some(true), Some(true))
        );

        // All four states survive a restart.
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(true), Some(true), Some(true), Some(true))
        );
        let out = p.push(diag_pos, 0);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (i16::MAX, i16::MAX, i16::MAX, i16::MAX)
        );

        // Reset turns all four off and persists that.
        p.controller.execute(&Action::Reset).unwrap();
        let out = p.push(diag_pos, 5);
        assert_eq!(
            (out.thumb_lx, out.thumb_ly, out.thumb_rx, out.thumb_ry),
            (0, 0, 0, 0)
        );
        let p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let st = p.status("pad", 0);
        assert_eq!(
            (st.rescue_lx, st.rescue_ly, st.rescue_rx, st.rescue_ry),
            (Some(false), Some(false), Some(false), Some(false))
        );
    }

    /// Feed a fixed raw state starting at `start_ms` for `ms` at 200 Hz.
    fn drive_from(p: &mut Pipeline, raw: RawPad, start_ms: u64, ms: u64) -> CorrectedPad {
        let mut out = CorrectedPad::default();
        for t in (start_ms..start_ms + ms).step_by(5) {
            out = p.push(raw, t);
        }
        out
    }

    #[test]
    fn large_trigger_drift_is_auto_corrected_and_clears() {
        let dir = tmpdir("trigdrift");
        let mut p = Pipeline::new(dir.clone(), "xinput:slot0".into()).unwrap();
        // 70/255 ≈ 27.5% — above the old global "held" gate (25%), which
        // used to prevent trigger rest learning entirely on Windows.
        let drifted = RawPad {
            lt: 70,
            ..Default::default()
        };
        let first = p.push(drifted, 0);
        assert!(
            first.lt > 50,
            "drift must be visible before learning, got {}",
            first.lt
        );
        // Same raw every 5 ms: after the stable rest hold the drift commits
        // and the corrected output changes to zero even though raw is fixed.
        let out = drive_from(&mut p, drifted, 5, 5_000);
        assert_eq!(out.lt, 0, "large trigger drift must be auto-corrected");
        let st = p.status("pad", 0);
        assert!(
            (st.triggers.rest[0] - 70.0 / 255.0).abs() < 0.01,
            "learned trigger rest = {:?}",
            st.triggers.rest
        );

        // Drift clears back to true zero: the baseline must follow it down.
        let out = drive_from(&mut p, RawPad::default(), 5_100, 4_000);
        assert_eq!(out.lt, 0);
        let st = p.status("pad", 0);
        assert!(
            st.triggers.rest[0] < 0.01,
            "clearing drift must recenter trigger rest, got {:?}",
            st.triggers.rest
        );

        // Full pull still reaches full and never becomes the rest baseline.
        let out = p.push(
            RawPad {
                lt: 255,
                ..Default::default()
            },
            9_500,
        );
        assert_eq!(out.lt, 255, "full pull passes through at 100%");

        // Drift can reappear later and must be learned again continuously.
        let out = drive_from(&mut p, drifted, 9_600, 5_000);
        assert_eq!(out.lt, 0, "reappearing trigger drift must be learned again");
    }

    #[test]
    fn trigger_pull_above_rest_cap_is_never_learned_as_rest() {
        let dir = tmpdir("trigpull");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // 128/255 ≈ 50% is a held trigger, not drift: above REST_CAP it
        // must pass through and leave the baseline at zero.
        let pulled = RawPad {
            lt: 128,
            ..Default::default()
        };
        let out = drive_from(&mut p, pulled, 0, 5_000);
        assert!(
            (out.lt as i32 - 128).abs() <= 1,
            "held pull must pass through, got {}",
            out.lt
        );
        let st = p.status("pad", 0);
        assert!(
            st.triggers.rest[0] < 0.01,
            "held pull must not become rest: {:?}",
            st.triggers.rest
        );
    }

    #[test]
    fn corrected_output_changes_while_raw_is_unchanged() {
        // Regression for the live stale-output bug: the backend must push a
        // corrected frame after auto-calibration commits even though the raw
        // XInput state (and therefore the raw-change check) stayed identical.
        let dir = tmpdir("staleout");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            thumb_rx: 4260, // ≈ +0.13 drift
            thumb_ry: -1000,
            ..Default::default()
        };
        let before = p.push(raw, 0);
        assert_ne!(before.thumb_rx, 0);
        let after = drive_from(&mut p, raw, 5, 16_000);
        assert_eq!(
            after.thumb_rx, 0,
            "drift correction must appear in push output"
        );
        assert_eq!(after.thumb_ry, 0);
        // And after a direction change / clearing, push still reports it.
        let cleared = drive_from(&mut p, RawPad::default(), 16_100, 14_000);
        assert_eq!(cleared.thumb_rx, 0);
        assert_eq!(cleared.thumb_ry, 0);
        let st = p.status("pad", 0);
        assert!(
            st.right.center[0].abs() < 0.01 && st.right.center[1].abs() < 0.01,
            "cleared drift must recenter, got {:?}",
            st.right.center
        );
    }

    #[test]
    fn sampler_sees_current_frame_not_previous_packet() {
        let dir = tmpdir("freshsampler");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        // Single drifting frame: status raw must reflect it immediately
        // (the sampler used to be fed the previous packet's zeros).
        let raw = RawPad {
            thumb_lx: 9830, // ≈ +0.30
            ..Default::default()
        };
        let _ = p.push(raw, 0);
        let st = p.status("pad", 0);
        assert!(
            (st.left.raw[0] - 0.30).abs() < 0.01,
            "raw = {:?}",
            st.left.raw
        );
        // And a stream of drifting frames auto-recenters from the first one.
        for t in (5..16_000u64).step_by(5) {
            let _ = p.push(raw, t);
        }
        let st = p.status("pad", 16);
        assert!(
            (st.left.center[0] - 0.30).abs() < 0.02,
            "center = {:?}",
            st.left.center
        );
    }

    #[test]
    fn noisy_trigger_drift_does_not_block_stick_auto_recalibration() {
        // Real RT drift sits near 27.5 % with sensor jitter. The trigger
        // baseline must still be learned despite the noise, otherwise the
        // debounced held gate stays permanently asserted and stick drift
        // never auto-recenters.
        let dir = tmpdir("noisytrigstick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let noise = [-8i16, 5, -5, 8, 0, -6, 6, 3, -3, 8];
        let mut out = CorrectedPad::default();
        for (i, t) in (0..20_000u64).step_by(5).enumerate() {
            let lt = (70 + noise[i % noise.len()]) as u8;
            let raw = RawPad {
                thumb_lx: 9840,  // ≈ +0.30
                thumb_ly: -7200, // ≈ -0.22
                lt,
                ..Default::default()
            };
            out = p.push(raw, t);
        }
        assert!(
            out.lt <= 12,
            "noisy trigger drift must be corrected, got {}",
            out.lt
        );
        assert_eq!(
            (out.thumb_lx, out.thumb_ly),
            (0, 0),
            "stick drift must be auto-corrected despite noisy trigger drift"
        );
        let st = p.status("pad", 0);
        assert!(
            (st.left.center[0] - 0.30).abs() < 0.02 && (st.left.center[1] + 0.22).abs() < 0.02,
            "left center = {:?}",
            st.left.center
        );
    }

    #[test]
    fn single_frame_trigger_spikes_do_not_starve_stick_recall() {
        let dir = tmpdir("spikestick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let mut out = CorrectedPad::default();
        for (i, t) in (0..18_000u64).step_by(5).enumerate() {
            // One 5 ms trigger spike every second while the stick drifts.
            let spike = (i % 200) == 37;
            let raw = RawPad {
                thumb_rx: 4260,
                thumb_ry: -1000,
                lt: if spike { 200 } else { 0 },
                ..Default::default()
            };
            out = p.push(raw, t);
        }
        assert_eq!(
            (out.thumb_rx, out.thumb_ry),
            (0, 0),
            "isolated trigger spikes must not reset the rest hold forever"
        );
    }

    #[test]
    fn trigger_drift_does_not_block_stick_auto_recalibration() {
        // A trigger reading 27.5% (formerly "held") must not prevent the
        // stick sampler from fixing an unrelated diagonal stick drift.
        let dir = tmpdir("trigstick");
        let mut p = Pipeline::new(dir, "xinput:slot0".into()).unwrap();
        let raw = RawPad {
            lt: 70,
            thumb_lx: 4260,
            thumb_ly: -3600,
            ..Default::default()
        };
        let out = drive_from(&mut p, raw, 0, 16_000);
        assert_eq!(out.lt, 0, "trigger drift corrected");
        assert_eq!(
            (out.thumb_lx, out.thumb_ly),
            (0, 0),
            "stick drift corrected despite trigger drift"
        );
        let st = p.status("pad", 0);
        assert!(
            (st.left.center[0] - 4260.0 / 32767.5).abs() < 0.01
                && (st.left.center[1] + 3600.0 / 32768.0).abs() < 0.01,
            "learned diagonal center = {:?}",
            st.left.center
        );
    }
}
