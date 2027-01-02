// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-3c9e938b3f3a1c1f

//! RestZero Windows backend: XInput → calibration core → ViGEmBus virtual pad.
//!
//! The correction pipeline ([`pipeline`]) is platform-neutral so it compiles
//! and its tests run on any OS; the XInput / ViGEm / driver-install glue is
//! `#[cfg(windows)]`-gated. Two binaries share this library:
//!
//! - `restzerod-win.exe` — headless engine (console, log output)
//! - `restzero.exe` — the one-file app: engine + embedded driver installer
//!   + in-process dashboard

#[cfg(windows)]
pub mod console;
#[cfg(windows)]
pub mod driver;
#[cfg(any(windows, test))]
pub mod pad;
#[cfg(windows)]
pub mod xinput;

// Platform-neutral correction pipeline: the Windows build runs it for real;
// any OS compiles it so `cargo test` exercises its unit tests here.
pub mod pipeline;

#[cfg(windows)]
mod engine;
#[cfg(windows)]
pub use engine::{run_embedded, run_engine};

/// An authorized installer is a separate Windows process. Stop waiting on
/// shutdown or timeout without interrupting a driver install in progress.
#[cfg(any(windows, test))]
fn wait_for_installer(
    shutdown: &std::sync::atomic::AtomicBool,
    timeout: std::time::Duration,
    mut wait: impl FnMut(u32) -> Result<Option<u32>, String>,
) -> Result<u32, String> {
    let start = std::time::Instant::now();
    while !shutdown.load(std::sync::atomic::Ordering::Acquire) {
        let left = timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return Err("Waiting for the ViGEmBus installer timed out.".into());
        }
        if let Some(code) = wait(left.as_millis().clamp(1, 250) as u32)? {
            return Ok(code);
        }
    }
    Err("RestZero is shutting down".into())
}

/// Either the permission prompt or the unplug of an unclaimed target can
/// block. Bound both after every live controller has been released and saved.
#[cfg(any(windows, test))]
fn finish_attachment(cleanup: impl FnOnce() + Send + 'static, timeout: std::time::Duration) {
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        cleanup();
        let _ = done.send(());
    });
    if finished.recv_timeout(timeout).is_err() {
        eprintln!("RestZero: stopped waiting for virtual controller setup.");
    }
}

// Physical devices and ViGEm targets share the four XInput user slots.
#[cfg(any(windows, test))]
fn can_attach(monitor: bool, physical: usize, outputs: usize) -> bool {
    !monitor && physical > outputs && physical + outputs < 4
}

/// Plugging can block inside the driver. Once handed off, all notification
/// requests (including the first) belong to the long-lived input thread.
#[cfg(any(windows, test))]
enum Attachment<T> {
    Plugging(std::thread::JoinHandle<Result<T, String>>),
    Identifying(T, std::time::Instant),
}

#[cfg(any(windows, test))]
impl<T> Attachment<T> {
    fn advance(
        self,
        now: std::time::Instant,
        ready: impl FnOnce(&mut T) -> Result<bool, String>,
    ) -> std::ops::ControlFlow<Result<T, String>, Self> {
        use std::ops::ControlFlow::{Break, Continue};
        let (mut pad, deadline) = match self {
            Self::Plugging(job) if !job.is_finished() => return Continue(Self::Plugging(job)),
            Self::Plugging(job) => match job.join() {
                Ok(Ok(pad)) => (pad, now + std::time::Duration::from_millis(500)),
                Ok(Err(reason)) => return Break(Err(reason)),
                Err(_) => return Break(Err("Virtual controller setup stopped.".into())),
            },
            Self::Identifying(pad, deadline) => (pad, deadline),
        };
        match ready(&mut pad) {
            Ok(true) => Break(Ok(pad)),
            Ok(false) if now < deadline => Continue(Self::Identifying(pad, deadline)),
            Ok(false) => Break(Err(
                "Cannot verify the virtual controller's XInput slot.".into()
            )),
            Err(reason) => Break(Err(reason)),
        }
    }
}

#[cfg(any(windows, test))]
fn safe_route(slot: Option<u32>, physical: &[u32], outputs: &[u32]) -> bool {
    slot.is_some_and(|i| i < 4 && !physical.contains(&i) && !outputs.contains(&i))
}

/// Keep a retiring target out of this tick's physical input poll, including
/// a newly attached one that Windows assigned to a just-disconnected pad.
#[cfg(any(windows, test))]
fn reserve_output(
    slot: Option<u32>,
    physical: &[u32],
    outputs: &mut Vec<u32>,
    visible: impl FnOnce(u32) -> bool,
) -> bool {
    let valid = safe_route(slot, physical, outputs);
    if let Some(i) = slot.filter(|i| *i < 4 && !outputs.contains(i)) {
        outputs.push(i);
    }
    valid && slot.is_some_and(visible)
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum InputRoute {
    Poll,
    Wait,
    Detach,
}

/// Even a previously physical slot can now contain an unassigned ViGEm
/// target. Never pass a report from it to the calibration pipeline.
#[cfg(any(windows, test))]
fn input_route(slot: u32, outputs: &[u32], plugging: bool) -> InputRoute {
    if outputs.contains(&slot) {
        InputRoute::Detach
    } else if plugging {
        InputRoute::Wait
    } else {
        InputRoute::Poll
    }
}

#[cfg(any(windows, test))]
fn has_motors(speeds: Option<(u16, u16)>) -> bool {
    speeds != Some((0, 0))
}

/// True when a poll must be pushed to the virtual pad: either the physical
/// input changed or the corrector produced a new output (e.g. auto-calibration
/// committed while the raw stick/trigger stayed still). Probe an idle target
/// once a second so a driver failure cannot leave a stale active status.
#[cfg(any(windows, test))]
fn output_needs_emit(
    last_raw: Option<pipeline::RawPad>,
    raw: pipeline::RawPad,
    last_corrected: Option<pipeline::CorrectedPad>,
    corrected: pipeline::CorrectedPad,
    quiet: std::time::Duration,
) -> bool {
    last_raw != Some(raw)
        || last_corrected != Some(corrected)
        || quiet >= std::time::Duration::from_secs(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipeline::{CorrectedPad, RawPad};
    use std::time::Duration;

    #[test]
    fn installer_wait_stops_on_shutdown_or_timeout_and_preserves_the_exit_code() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let shutdown = AtomicBool::new(false);
        let mut waits = 0;
        let result = wait_for_installer(&shutdown, Duration::from_secs(1), |ms| {
            assert!((1..=250).contains(&ms));
            waits += 1;
            shutdown.store(true, Ordering::Release);
            Ok(None)
        });
        assert!(result.unwrap_err().contains("shutting down"));
        assert_eq!(waits, 1);

        shutdown.store(false, Ordering::Release);
        let timeout = wait_for_installer(&shutdown, Duration::ZERO, |_| panic!("already expired"));
        assert!(timeout.unwrap_err().contains("timed out"));
        let completed = wait_for_installer(&shutdown, Duration::from_secs(1), |_| Ok(Some(3010)));
        assert_eq!(completed, Ok(3010));
        let failed = wait_for_installer(&shutdown, Duration::from_secs(1), |_| {
            Err("read failed".into())
        });
        assert_eq!(failed, Err("read failed".into()));
    }

    #[test]
    fn shutdown_does_not_wait_for_a_driver_prompt() {
        use std::sync::mpsc;
        let (answer, prompt) = mpsc::channel();
        let worker = std::thread::spawn(move || prompt.recv());
        let (done, finished) = mpsc::channel();
        let cleanup = std::thread::spawn(move || {
            finish_attachment(move || drop(worker.join()), Duration::from_millis(25));
            done.send(()).unwrap();
        });
        let exited = finished.recv_timeout(Duration::from_secs(1)).is_ok();
        answer.send(()).unwrap();
        cleanup.join().unwrap();
        assert!(exited, "an unanswered UAC prompt blocked shutdown");
    }

    #[test]
    fn shutdown_drops_an_unclaimed_virtual_target() {
        let (target, released) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || target);
        finish_attachment(move || drop(worker.join()), Duration::from_secs(1));
        assert_eq!(
            released.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn shutdown_deadline_includes_unplugging_an_unclaimed_target() {
        use std::sync::mpsc;

        struct Target(mpsc::Receiver<()>);
        impl Drop for Target {
            fn drop(&mut self) {
                let _ = self.0.recv();
            }
        }

        let (release, wait) = mpsc::channel();
        let worker = std::thread::spawn(move || Target(wait));
        let (done, finished) = mpsc::channel();
        let cleanup = std::thread::spawn(move || {
            finish_attachment(move || drop(worker.join()), Duration::from_millis(25));
            done.send(()).unwrap();
        });
        let exited = finished.recv_timeout(Duration::from_secs(1)).is_ok();
        release.send(()).unwrap();
        cleanup.join().unwrap();
        assert!(exited, "a blocked unplug kept the desktop running");
    }

    #[test]
    fn recovery_requires_a_spare_slot_and_never_runs_in_explicit_monitor_mode() {
        assert!(!can_attach(true, 1, 0));
        assert!(!can_attach(false, 0, 0), "no phantom controller on startup");
        assert!(!can_attach(false, 3, 1));
        assert!(!can_attach(false, 4, 0));
        assert!(can_attach(false, 2, 1));
    }

    #[test]
    fn even_a_conflicting_new_virtual_slot_is_excluded_from_the_input_poll() {
        let mut outputs = vec![3];
        let present = |_| true;
        assert!(!reserve_output(Some(1), &[0, 1], &mut outputs, present));
        assert!(outputs.contains(&1));
        assert!(!reserve_output(Some(3), &[0, 1], &mut outputs, present));
        assert!(!reserve_output(None, &[0, 1], &mut outputs, present));
        assert!(!reserve_output(Some(7), &[0, 1], &mut outputs, present));
        assert!(reserve_output(Some(2), &[0, 1], &mut outputs, present));
        assert_eq!(outputs, [3, 1, 2]);
    }

    #[test]
    fn an_idle_target_lost_to_xinput_is_retired_before_rescanning() {
        let physical = [0, 1];
        let mut outputs = vec![3];
        // A quiet ViGEm listener retains the last LED even when the XInput
        // device is no longer accessible. Keep it excluded during unplug.
        let visible = [0, 1, 3];
        assert!(
            !reserve_output(Some(2), &physical, &mut outputs, |i| visible.contains(&i)),
            "only {visible:?} remain visible to XInput"
        );
        assert_eq!(outputs, [3, 2]);
        assert_eq!(input_route(2, &outputs, false), InputRoute::Detach);
    }

    #[test]
    fn output_requires_a_valid_distinct_virtual_index() {
        assert!(!safe_route(None, &[0, 1], &[]));
        assert!(!safe_route(Some(4), &[0, 1], &[]));
        assert!(!safe_route(Some(0), &[0, 1], &[]));
        assert!(!safe_route(Some(3), &[0, 1], &[3]));
        assert!(safe_route(Some(2), &[0, 1], &[3]));
    }

    #[test]
    fn never_sample_a_slot_reused_by_a_target_while_its_worker_is_suspended() {
        // A's physical slot 0 disappears just after B's target plugs in. It
        // can now contain that target, even before its first LED report.
        let physical = [0, 1];
        let mut outputs = vec![2];
        let plugging = true;
        assert_eq!(input_route(0, &outputs, plugging), InputRoute::Wait);
        assert!(!reserve_output(Some(0), &physical, &mut outputs, |_| true));
        assert_eq!(input_route(0, &outputs, false), InputRoute::Detach);
        assert_eq!(input_route(1, &outputs, false), InputRoute::Poll);
    }

    #[test]
    fn notification_listener_starts_on_the_input_thread_and_waits_for_a_slot() {
        use std::ops::ControlFlow::{Break, Continue};
        use std::sync::mpsc;

        let (release, wait) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            wait.recv().unwrap();
            Ok(std::thread::current().id())
        });
        let now = std::time::Instant::now();
        let pending = Attachment::Plugging(worker);
        let Continue(mut pending) = pending.advance(now, |_| panic!("target still plugging"))
        else {
            panic!("worker has not handed off its target");
        };
        release.send(()).unwrap();
        let mut armed = false;
        while !armed {
            assert!(now.elapsed() < Duration::from_secs(1));
            let Continue(next) = pending.advance(now, |issuer| {
                assert_ne!(*issuer, std::thread::current().id());
                armed = true;
                Ok(false)
            }) else {
                panic!("no LED notification yet");
            };
            pending = next;
            std::thread::yield_now();
        }
        assert!(matches!(pending.advance(now, |_| Ok(true)), Break(Ok(_))));
        let expired = Attachment::Identifying((), now);
        assert!(matches!(expired.advance(now, |_| Ok(false)), Break(Err(_))));
    }

    #[test]
    fn rumble_requires_a_physical_motor_when_capabilities_are_known() {
        assert!(!has_motors(Some((0, 0))));
        assert!(has_motors(Some((65535, 0))));
        assert!(has_motors(Some((0, 65535))));
        assert!(has_motors(None), "old drivers can omit capabilities");
    }

    #[test]
    fn emits_when_either_raw_or_corrected_state_changes() {
        let raw = RawPad {
            thumb_lx: 100,
            ..Default::default()
        };
        let corrected = CorrectedPad {
            thumb_lx: 100,
            ..Default::default()
        };
        // First frame always emits.
        assert!(output_needs_emit(
            None,
            raw,
            None,
            corrected,
            Duration::ZERO
        ));
        // Same raw AND same corrected output: no redundant pad write.
        assert!(!output_needs_emit(
            Some(raw),
            raw,
            Some(corrected),
            corrected,
            Duration::from_millis(5)
        ));
        // An idle physical pad must still detect a missing virtual target.
        assert!(output_needs_emit(
            Some(raw),
            raw,
            Some(corrected),
            corrected,
            Duration::from_secs(1)
        ));
        // Raw unchanged, but auto-calibration changed the corrected state:
        // the new output must reach the pad instead of staying stale.
        let recentered = CorrectedPad {
            thumb_lx: 0,
            ..Default::default()
        };
        assert!(output_needs_emit(
            Some(raw),
            raw,
            Some(corrected),
            recentered,
            Duration::from_millis(5)
        ));
        // Raw changed (even if the corrected result happens to match old).
        let raw2 = RawPad {
            thumb_lx: 200,
            ..Default::default()
        };
        assert!(output_needs_emit(
            Some(raw),
            raw2,
            Some(corrected),
            corrected,
            Duration::from_millis(5)
        ));
    }
}
