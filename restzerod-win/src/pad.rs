// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a9df551bfc5b5a57

//! ViGEmBus virtual Xbox 360 pad for games that select the corrected output.

#[cfg(windows)]
use {
    crate::{driver, pipeline::CorrectedPad, xinput},
    std::pin::Pin,
    std::sync::atomic::{AtomicBool, Ordering},
    std::time::{Duration, Instant},
    vigem_client::{Client, TargetId, XButtons, XGamepad, XRequestNotification, Xbox360Wired},
};

/// Connect to ViGEmBus — installing the bundled driver on first run.
///
/// The install itself (`driver::install`) raises the single UAC prompt;
/// afterwards we poll for up to 30 s while Windows finishes enumerating
/// the new device.
#[cfg(windows)]
pub(crate) fn connect_or_install(
    allow_install: bool,
    shutdown: &AtomicBool,
) -> Result<Client, String> {
    match Client::connect() {
        Ok(c) => Ok(c),
        Err(vigem_client::Error::BusNotFound) if !allow_install => {
            Err("ViGEmBus is missing. Restart RestZero to retry driver setup.".into())
        }
        Err(vigem_client::Error::BusNotFound) => {
            check_running(shutdown)?;
            eprintln!("RestZero: first run — installing the bundled ViGEmBus driver…");
            eprintln!("RestZero: Windows will ask for permission once; please approve it.");
            driver::install(shutdown)?;
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                check_running(shutdown)?;
                match Client::connect() {
                    Ok(c) => {
                        eprintln!("RestZero: ViGEmBus driver ready.");
                        return Ok(c);
                    }
                    Err(e) if Instant::now() >= deadline => {
                        return Err(format!(
                            "the ViGEmBus driver is still unavailable ({e:?}) — \
                             reboot Windows and run RestZero again"
                        ));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(500)),
                }
            }
        }
        Err(e) => Err(format!("ViGEmBus connection failed: {e:?}")),
    }
}

#[cfg(windows)]
fn check_running(shutdown: &AtomicBool) -> Result<(), String> {
    if shutdown.load(Ordering::Acquire) {
        Err("RestZero is shutting down".into())
    } else {
        Ok(())
    }
}

/// ViGEmBus 1.22 reports the zero-based XInput slot in each target's LED
/// notification. The separate get_user_index ioctl can return an unwritten
/// zero, even when the virtual controller is in another slot.
#[derive(Default)]
struct Feedback {
    slot: Option<u32>,
    motors: Option<(u8, u8)>,
    drained: bool,
}

impl Feedback {
    fn read(
        slot: Option<u32>,
        mut poll: impl FnMut() -> Result<Option<(u8, u8, u8)>, String>,
    ) -> Result<Self, String> {
        let mut next = Self {
            slot,
            ..Self::default()
        };
        // Read even while muted. Coalesce motor writes, but never hold up the
        // input thread waiting for a notification or an unlimited backlog.
        for _ in 0..16 {
            let Some((led, large, small)) = poll()? else {
                next.drained = true;
                break;
            };
            // The driver's boot event may precede slot assignment (-1).
            // Leave the new pad under the identification deadline.
            if led == u8::MAX && next.slot.is_none() {
                continue;
            }
            if led >= 4 {
                return Err("No XInput slot assigned to the virtual controller.".into());
            }
            next.slot = Some(u32::from(led));
            next.motors = Some((large, small));
        }
        Ok(next)
    }
}

/// Only the input thread writes motors. A route belongs to both XInput
/// slots, so moving either end invalidates all queued motor commands.
#[derive(Default)]
struct Rumble {
    route: Option<(u32, u32)>, // (virtual, physical)
    last: (u8, u8),
}

impl Rumble {
    fn stop(
        &mut self,
        own: Option<u32>,
        write: impl FnOnce(u32, u8, u8) -> Result<(), String>,
    ) -> Result<(), String> {
        self.last = (0, 0);
        match self.route.take() {
            Some((_, slot)) if Some(slot) != own => write(slot, 0, 0),
            _ => Ok(()),
        }
    }

    fn pump(
        &mut self,
        feedback: &Feedback,
        physical: u32,
        enabled: bool,
        mut write: impl FnMut(u32, u8, u8) -> Result<(), String>,
    ) -> Result<(), String> {
        let own = feedback.slot;
        let route = own
            .filter(|&i| enabled && i != physical && physical < 4)
            .map(|i| (i, physical));
        if route != self.route {
            self.stop(own, &mut write)?;
            // Discard anything queued for the previous route before binding.
            if feedback.drained {
                self.route = route;
            }
            return Ok(());
        }
        if let Some((large, small)) = feedback
            .motors
            .filter(|&m| route.is_some() && m != self.last)
        {
            if let Err(e) = write(physical, large, small) {
                let _ = self.stop(own, write);
                return Err(e);
            }
            self.last = (large, small);
        }
        Ok(())
    }
}

#[cfg(windows)]
pub struct VirtualPad {
    target: Xbox360Wired<Client>,
    feedback: Feedback,
    notification: Option<Pin<Box<XRequestNotification>>>,
    rumble: Rumble,
}

#[cfg(windows)]
impl VirtualPad {
    /// A delayed installer must never start a new attachment after shutdown.
    pub fn connect(client: Client, shutdown: &AtomicBool) -> Result<Self, String> {
        check_running(shutdown)?;
        // Xbox 360 controller vendor/product (wired appearance).
        let id = TargetId {
            vendor: 0x045e,
            product: 0x028a,
        };
        let mut target = Xbox360Wired::new(client, id);
        target
            .plugin()
            .map_err(|e| format!("plugging in the virtual pad failed: {e:?}"))?;
        check_running(shutdown)?;
        target
            .wait_ready()
            .map_err(|e| format!("virtual pad not ready: {e:?}"))?;
        Ok(Self {
            target,
            feedback: Feedback::default(),
            notification: None,
            rumble: Rumble::default(),
        })
    }

    /// Our own XInput slot — excluded from physical-pad discovery.
    pub fn user_index(&self) -> Option<u32> {
        self.feedback.slot
    }

    /// Only call after handoff to the long-lived input thread. Windows may
    /// cancel pending overlapped I/O when the issuing thread exits.
    pub fn refresh_index(&mut self) -> Result<Option<u32>, String> {
        if self.notification.is_none() {
            let request = self
                .target
                .request_notification()
                .map_err(|e| format!("Cannot identify the virtual controller: {e}"))?;
            // The OS owns this buffer while a request is pending. Keep it
            // pinned even when moving the pad into the active device list.
            let mut request = Box::pin(request);
            request.as_mut().request();
            self.notification = Some(request);
        }
        let request = self.notification.as_mut().unwrap();
        self.feedback = Feedback::read(self.feedback.slot, || {
            let packet = request
                .as_mut()
                .poll(false)
                .map_err(|e| format!("Virtual controller notification failed: {e}"))?;
            Ok(packet.map(|n| {
                request.as_mut().request();
                (n.led_number, n.large_motor, n.small_motor)
            }))
        })?;
        Ok(self.feedback.slot)
    }

    pub fn rumble_supported(&self) -> bool {
        self.feedback.slot.is_some() && self.notification.is_some()
    }

    /// Call on every input tick, including unchanged frames, to process
    /// vibration and silence both motors when forwarding is disabled.
    pub fn pump_rumble(&mut self, physical: u32, enabled: bool) -> Result<(), String> {
        let enabled = enabled && self.rumble_supported();
        self.rumble
            .pump(&self.feedback, physical, enabled, xinput::set_rumble)
    }

    /// Push one corrected state to the virtual pad.
    pub fn update(&mut self, pad: &CorrectedPad) -> Result<(), String> {
        let g = XGamepad {
            buttons: XButtons(pad.buttons),
            left_trigger: pad.lt,
            right_trigger: pad.rt,
            thumb_lx: pad.thumb_lx,
            thumb_ly: pad.thumb_ly,
            thumb_rx: pad.thumb_rx,
            thumb_ry: pad.thumb_ry,
        };
        if let Err(e) = self.target.update(&g) {
            // Let the engine reconnect outside this tick. Waiting for a
            // broken target here would stall every other controller too.
            self.disconnect();
            return Err(format!("virtual pad update failed: {e:?}"));
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        let _ = self.rumble.stop(self.feedback.slot, xinput::set_rumble);
        self.feedback.slot = None;
        if self.target.is_attached() {
            // Release held controls even if the subsequent unplug fails.
            let _ = self.target.update(&XGamepad::default());
            let _ = self.target.unplug();
        }
    }
}

#[cfg(windows)]
impl Drop for VirtualPad {
    fn drop(&mut self) {
        // Unplug aborts the outstanding notification before its buffer drops.
        self.disconnect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_target_notification_corrects_a_false_zero_without_disconnecting_slot_zero() {
        for (physical, led) in [(vec![0], 1), (vec![0, 1], 2)] {
            let mut packet = Some((led, 0, 0));
            let feedback = Feedback::read(Some(0), || Ok(packet.take())).unwrap();
            let mut outputs = Vec::new();
            assert!(crate::reserve_output(
                feedback.slot,
                &physical,
                &mut outputs,
                |_| true
            ));
            assert_eq!(outputs, [u32::from(led)]);
        }
    }

    #[test]
    fn a_quiet_listener_waits_for_the_first_led_then_retains_and_updates_the_route() {
        let quiet = Feedback::read(None, || Ok(None)).unwrap();
        assert_eq!(quiet.slot, None);
        let mut packet = Some((2, 0, 0));
        let first = Feedback::read(quiet.slot, || Ok(packet.take())).unwrap();
        assert_eq!(first.slot, Some(2));
        let idle = Feedback::read(first.slot, || Ok(None)).unwrap();
        assert_eq!(idle.slot, Some(2));
        let mut packet = Some((0, 20, 10));
        let next = Feedback::read(idle.slot, || Ok(packet.take())).unwrap();
        assert_eq!(next.slot, Some(0));
        assert!(Feedback::read(next.slot, || Ok(Some((255, 0, 0)))).is_err());
        assert!(Feedback::read(next.slot, || Err("unplugged".into())).is_err());
    }

    #[test]
    fn an_initial_unassigned_led_waits_for_identification_without_forwarding_motors() {
        // ViGEmBus initializes LedNumber to -1. The first LED write can
        // signal device readiness before Windows has assigned a slot.
        let mut boot = Some((u8::MAX, 9, 10));
        let waiting = Feedback::read(None, || Ok(boot.take())).unwrap();
        assert_eq!(waiting.slot, None);
        assert_eq!(waiting.motors, None);
        let mut packets = [(u8::MAX, 9, 10), (2, 0, 0)].into_iter();
        let ready = Feedback::read(waiting.slot, || Ok(packets.next())).unwrap();
        assert_eq!(ready.slot, Some(2));
        assert_eq!(ready.motors, Some((0, 0)));
        assert!(Feedback::read(None, || Ok(Some((4, 0, 0)))).is_err());
        assert!(Feedback::read(ready.slot, || Ok(Some((u8::MAX, 0, 0)))).is_err());
    }

    fn tick(
        rumble: &mut Rumble,
        own: Option<u32>,
        physical: u32,
        enabled: bool,
        packets: &[(u8, u8)],
    ) -> Vec<(u32, u8, u8)> {
        let mut packets = packets.iter().copied();
        let feedback = Feedback::read(own, || {
            Ok(own.zip(packets.next()).map(|(i, (l, r))| (i as u8, l, r)))
        })
        .unwrap();
        let mut writes = Vec::new();
        rumble
            .pump(&feedback, physical, enabled, |i, l, r| {
                writes.push((i, l, r));
                Ok(())
            })
            .unwrap();
        writes
    }

    #[test]
    fn only_fresh_motor_changes_reach_an_enabled_pad() {
        let mut r = Rumble::default();
        let mut pump = |on, packets: &[(u8, u8)]| tick(&mut r, Some(0), 1, on, packets);
        assert!(pump(true, &[(99, 99)]).is_empty()); // queued on the spare
        assert_eq!(pump(true, &[(8, 1), (4, 2)]), [(1, 4, 2)]);
        assert!(pump(true, &[(4, 2)]).is_empty());
        assert_eq!(pump(true, &[(0, 0)]), [(1, 0, 0)]);
        assert_eq!(pump(true, &[(8, 1)]), [(1, 8, 1)]);
        assert_eq!(pump(false, &[(6, 4)]), [(1, 0, 0)]);
        assert!(pump(false, &[(7, 3)]).is_empty());
        assert!(pump(true, &[(7, 3)]).is_empty());
        assert!(pump(true, &[]).is_empty());
    }

    #[test]
    fn first_vibration_after_a_quiet_attachment_reaches_the_physical_pad() {
        let mut r = Rumble::default();
        assert!(tick(&mut r, None, 0, true, &[]).is_empty());
        assert!(tick(&mut r, Some(1), 0, true, &[(0, 0)]).is_empty());
        assert!(tick(&mut r, Some(1), 0, true, &[]).is_empty());
        assert_eq!(tick(&mut r, Some(1), 0, true, &[(12, 7)]), [(0, 12, 7)]);
    }

    #[test]
    fn slot_changes_stop_the_old_pad_without_feeding_the_virtual_one() {
        let mut r = Rumble::default();
        let mut pump = |own, physical| tick(&mut r, own, physical, true, &[(50, 5)]);
        assert!(pump(Some(0), 1).is_empty());
        assert_eq!(pump(Some(0), 1), [(1, 50, 5)]);
        assert_eq!(pump(Some(0), 2), [(1, 0, 0)]);
        assert_eq!(pump(Some(0), 2), [(2, 50, 5)]);
        assert_eq!(pump(Some(3), 2), [(2, 0, 0)]);
        assert_eq!(pump(Some(3), 2), [(2, 50, 5)]);
        assert!(pump(Some(2), 2).is_empty()); // even a stop would loop back
        assert!(pump(Some(2), 2).is_empty());
        assert!(pump(None, 1).is_empty());
        assert!(pump(None, 1).is_empty());
        assert!(pump(Some(0), 4).is_empty());
        assert!(pump(Some(0), 4).is_empty());
    }

    #[test]
    fn backlog_is_bounded_and_discarded_before_binding() {
        let mut r = Rumble::default();
        let mut pump = |packets: &[(u8, u8)]| tick(&mut r, Some(0), 1, true, packets);
        assert!(pump(&[(1, 2); 1024]).is_empty());
        assert!(pump(&[(3, 4)]).is_empty()); // still draining the old route
        assert_eq!(pump(&[(5, 6)]), [(1, 5, 6)]);
    }

    #[test]
    fn notification_or_motor_error_stops_active_rumble() {
        for poll_fails in [true, false] {
            let mut r = Rumble::default();
            tick(&mut r, Some(0), 1, true, &[]);
            tick(&mut r, Some(0), 1, true, &[(20, 10)]);
            let mut writes = Vec::new();
            let mut next = Some((0, 5, 5));
            let feedback = Feedback::read(Some(0), || {
                if poll_fails {
                    Err("notification".into())
                } else {
                    Ok(next.take())
                }
            });
            let write = |i, l, r| {
                writes.push((i, l, r));
                if (l, r) == (0, 0) {
                    Ok(())
                } else {
                    Err("motors".into())
                }
            };
            let result = match feedback {
                Ok(feedback) => r.pump(&feedback, 1, true, write),
                Err(reason) => {
                    r.stop(Some(0), write).unwrap();
                    Err(reason)
                }
            };
            assert!(result.is_err());
            assert_eq!(writes.last(), Some(&(1, 0, 0)));
            assert!(tick(&mut r, Some(0), 1, true, &[(7, 8)]).is_empty());
        }
    }
}
