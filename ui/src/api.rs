// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-b4459c32e1272fd8

//! Shared snapshots in the desktop app. A bounded, asynchronous HTTP bridge
//! keeps the standalone development dashboard and recorded samples usable.

use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub use restzero_core::controller::Action;
use restzero_core::status::status_path;
pub use restzero_core::status::{
    Answer, Command, Output, Shared, Status, StickStatus as Stick, TriggerStatus as Triggers,
};

pub const BASE: &str = "http://127.0.0.1:8477";

/// Base URL for API calls. `RESTZERO_API` overrides the default so the
/// UI can be pointed at a mock server when testing its layout.
fn base() -> String {
    std::env::var("RESTZERO_API").unwrap_or_else(|_| BASE.to_owned())
}

fn get_status(id: &str) -> Result<Status, String> {
    let body = ureq::get(&format!("{}{}", base(), status_path(id)))
        .timeout(Duration::from_millis(500))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

fn acknowledged(body: &str) -> Answer {
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(reply) if reply["ok"] == true => Ok(()),
        _ => Err("No confirmation from the engine.".into()),
    }
}

fn post(command: &Command) -> Answer {
    let data = serde_json::to_vec(command).map_err(|e| e.to_string())?;
    match ureq::post(&format!("{}/api/command", base()))
        .timeout(Duration::from_millis(2400))
        .set("Content-Type", "application/json")
        .send_bytes(&data)
    {
        Ok(r) => acknowledged(&r.into_string().map_err(|e| e.to_string())?),
        Err(ureq::Error::Status(_, r)) => Err(r.into_string().unwrap_or_else(|e| e.to_string())),
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Default)]
struct Poll {
    id: String,
    latest: Option<(Instant, Result<Status, String>)>,
}

enum Source {
    Embedded(Arc<Shared>),
    Remote(Arc<Mutex<Poll>>),
}

pub struct Bridge(Source);

impl Bridge {
    pub fn embedded(shared: Arc<Shared>) -> Self {
        Self(Source::Embedded(shared))
    }

    pub fn is_embedded(&self) -> bool {
        matches!(self.0, Source::Embedded(_))
    }

    pub fn http() -> Self {
        let poll = Arc::new(Mutex::new(Poll::default()));
        let weak = Arc::downgrade(&poll);
        std::thread::spawn(move || {
            while let Some(p) = weak.upgrade() {
                let id = p.lock().unwrap().id.clone();
                let result = get_status(&id);
                let healthy = result.is_ok();
                let mut slot = p.lock().unwrap();
                if id == slot.id {
                    slot.latest = Some((Instant::now(), result));
                }
                drop(slot);
                std::thread::sleep(Duration::from_millis(if healthy { 33 } else { 1000 }));
            }
        });
        Self(Source::Remote(poll))
    }

    /// Never queue unbounded telemetry while the window is minimized.
    pub fn read(&self, id: &str) -> Option<Result<Status, String>> {
        match &self.0 {
            Source::Embedded(s) => Some(Ok(s.snapshot(id))),
            Source::Remote(p) => {
                let mut slot = p.lock().unwrap();
                if slot.id != id {
                    slot.id = id.into();
                    slot.latest = None;
                }
                let (at, sample) = slot.latest.take()?;
                Some(if at.elapsed() > Duration::from_millis(1500) {
                    Err("Waiting for fresh controller data…".into())
                } else {
                    sample
                })
            }
        }
    }

    pub fn submit(&self, command: Command) -> Result<mpsc::Receiver<Answer>, String> {
        match &self.0 {
            Source::Embedded(s) => s.submit(command),
            Source::Remote(_) => {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(post(&command));
                });
                Ok(rx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_requests_need_an_engine_reply_and_never_fall_back_to_another_pad() {
        let shared = Shared::new();
        let bridge = Bridge::embedded(shared.clone());
        for id in ["one", "two"] {
            shared.publish(Status {
                connected: true,
                id: id.into(),
                ..Default::default()
            });
        }
        let status = bridge.read("two").unwrap().unwrap();
        let rx = bridge
            .submit(Command::for_status(&status, Action::Reset))
            .unwrap();
        assert!(shared.take("one").is_none());
        assert!(rx.try_recv().is_err());
        shared.take("two").unwrap().finish(Err("read-only".into()));
        assert_eq!(rx.recv().unwrap(), Err("read-only".into()));
        shared.remove("two");
        assert!(!bridge.read("two").unwrap().unwrap().connected);
    }

    #[test]
    fn a_successful_http_status_code_alone_is_not_an_acknowledgement() {
        assert!(acknowledged("{}").is_err());
        assert!(acknowledged(r#"{"ok":false}"#).is_err());
        assert!(acknowledged(r#"{"ok":true}"#).is_ok());
    }

    /// Captured from `GET /api/status` on the real daemon (formatted by
    /// serde_json). Pins the wire contract between daemon and UI.
    const CAPTURED: &str = r#"{
      "connected": true,
      "device": "Xbox Wireless Controller",
      "virtual_node": "/dev/input/event6",
      "left":  {"raw": [0.001, -0.002], "out": [0.0, 0.0], "center": [0.000015, -0.000015], "deadzone": 0.08},
      "right": {"raw": [0.003, 0.004],  "out": [0.0, 0.0], "center": [0.001, 0.002],       "deadzone": 0.08},
      "triggers": {"raw": [0.0, 0.0244], "out": [0.0, 0.0], "rest": [0.0, 0.0244]},
      "frames": 12345,
      "uptime_sec": 60
    }"#;

    #[test]
    fn captured_daemon_payload_parses() {
        let s: Status = serde_json::from_str(CAPTURED).expect("parses");
        assert!(s.connected);
        assert_eq!(s.device, "Xbox Wireless Controller");
        assert_eq!(s.virtual_node, "/dev/input/event6");
        assert_eq!(s.left.deadzone, 0.08);
        assert_eq!(s.triggers.rest[1], 0.0244);
        assert_eq!(s.frames, 12345);
        // old payloads carry no buttons — None, and the UI hides the row
        assert_eq!(s.buttons, None);
        assert_eq!(s.rescue_lx, None);
        assert_eq!(s.rescue_ly, None);
        assert_eq!(s.rescue_rx, None);
        assert_eq!(s.rescue_ry, None);
        assert_eq!(s.console, None);
    }

    #[test]
    fn windows_payload_with_buttons_parses() {
        let with = CAPTURED.replace("\"frames\"", "\"buttons\": 4096, \"frames\"");
        let s: Status = serde_json::from_str(&with).expect("parses");
        assert_eq!(s.buttons, Some(4096));
        assert_eq!(s.rescue_lx, None, "Linux payload has no rescue toggle");
        assert_eq!(s.rescue_ly, None);
        assert_eq!(s.rescue_rx, None);
        assert_eq!(s.rescue_ry, None);
        assert_eq!(s.console, None);
    }

    #[test]
    fn rescue_and_console_flags_parse_when_present() {
        let with = CAPTURED.replace(
            "\"frames\"",
            "\"rescue_lx\": true, \"rescue_ly\": false, \"rescue_rx\": true, \
             \"rescue_ry\": true, \"console\": false, \"frames\"",
        );
        let s: Status = serde_json::from_str(&with).expect("parses");
        assert_eq!(s.rescue_lx, Some(true));
        assert_eq!(s.rescue_ly, Some(false));
        assert_eq!(s.rescue_rx, Some(true));
        assert_eq!(s.rescue_ry, Some(true));
        assert_eq!(s.console, Some(false));
    }

    #[test]
    fn unknown_fields_are_ignored_forward_compat() {
        // a future daemon adding fields must not break an older UI
        let with_extra = CAPTURED.replace("\"frames\"", "\"future_field\": [1,2], \"frames\"");
        let s: Status = serde_json::from_str(&with_extra).expect("parses");
        assert!(s.connected);
    }

    #[test]
    fn missing_optional_looking_field_fails_loudly() {
        // contract mismatch should surface as Err, not a panic
        let broken = r#"{"connected": true}"#;
        assert!(serde_json::from_str::<Status>(broken).is_err());
    }
}
