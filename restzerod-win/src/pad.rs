// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a9df551bfc5b5a57

//! ViGEmBus virtual Xbox 360 pad — the corrected output all games see.

use std::time::{Duration, Instant};

use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};

use crate::driver;
use crate::pipeline::CorrectedPad;

/// Connect to ViGEmBus — installing the bundled driver on first run.
///
/// The install itself (`driver::install`) raises the single UAC prompt;
/// afterwards we poll for up to 30 s while Windows finishes enumerating
/// the new device.
fn connect_or_install() -> Result<Client, String> {
    match Client::connect() {
        Ok(c) => Ok(c),
        Err(vigem_client::Error::BusNotFound) => {
            eprintln!("RestZero: first run — installing the bundled ViGEmBus driver…");
            eprintln!("RestZero: Windows will ask for permission once; please approve it.");
            driver::install()?;
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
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

pub struct VirtualPad {
    target: Xbox360Wired<Client>,
    user_index: Option<u32>,
}

impl VirtualPad {
    /// Connect to the ViGEmBus driver (installing it on first run) and
    /// plug in a virtual pad.
    pub fn new() -> Result<VirtualPad, String> {
        let client = connect_or_install()?;
        // Xbox 360 controller vendor/product (wired appearance).
        let id = TargetId {
            vendor: 0x045e,
            product: 0x028a,
        };
        let mut target = Xbox360Wired::new(client, id);
        target
            .plugin()
            .map_err(|e| format!("plugging in the virtual pad failed: {e:?}"))?;
        target
            .wait_ready()
            .map_err(|e| format!("virtual pad not ready: {e:?}"))?;
        let user_index = target.get_user_index().ok();
        eprintln!("RestZero: virtual Xbox 360 pad plugged in (XInput slot {user_index:?})");
        Ok(VirtualPad {
            target,
            user_index,
        })
    }

    /// Our own XInput slot — excluded from physical-pad discovery.
    pub fn user_index(&self) -> Option<u32> {
        self.user_index
    }

    /// Re-query our XInput slot: user indices shift when devices connect
    /// or disconnect. Only updates on success — a failed query keeps the
    /// last known value (the target is still ours).
    pub fn refresh_index(&mut self) {
        if let Ok(i) = self.target.get_user_index() {
            self.user_index = Some(i);
        }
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
        match self.target.update(&g) {
            Ok(()) => Ok(()),
            Err(vigem_client::Error::TargetNotReady)
            | Err(vigem_client::Error::NotPluggedIn) => {
                // Transient: wait for the target to come back, retry once.
                let _ = self.target.wait_ready();
                self.target
                    .update(&g)
                    .map_err(|e| format!("virtual pad update failed: {e:?}"))
            }
            Err(e) => Err(format!("virtual pad update failed: {e:?}")),
        }
    }
}

impl Drop for VirtualPad {
    fn drop(&mut self) {
        // Never leave a ghost controller behind: games must see the pad
        // disappear exactly when its physical controller does.
        let _ = self.target.unplug();
    }
}
