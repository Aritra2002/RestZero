// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-b4459c32e1272fd8

//! HTTP contract between restzerod's status API and this UI.
//!
//! Field names here MUST match `daemon/src/status.rs` — the test below pins
//! them against a captured payload from the real daemon.

use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::Deserialize;

pub const BASE: &str = "http://127.0.0.1:8477";

/// Base URL for API calls. `RESTZERO_API` overrides the default so the
/// UI can be pointed at a mock server when testing its layout.
fn base() -> String {
    std::env::var("RESTZERO_API").unwrap_or_else(|_| BASE.to_owned())
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub virtual_node: String,
    pub left: Stick,
    pub right: Stick,
    pub triggers: Triggers,
    /// XInput `wButtons` bitmask (0x1000 = A …) of the displayed
    /// controller. `None` = backend doesn't report buttons (Linux).
    #[serde(default)]
    pub buttons: Option<u32>,
    /// D-pad rescue state per stick axis. `None` = backend doesn't
    /// support rescues — the UI hides those toggles.
    #[serde(default)]
    pub rescue_lx: Option<bool>,
    #[serde(default)]
    pub rescue_ly: Option<bool>,
    #[serde(default)]
    pub rescue_rx: Option<bool>,
    #[serde(default)]
    pub rescue_ry: Option<bool>,
    /// Engine console visible. `None` = backend has no togglable console.
    #[serde(default)]
    pub console: Option<bool>,
    pub frames: u64,
    pub uptime_sec: u64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Stick {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub center: [f64; 2],
    pub deadzone: f64,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Triggers {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub rest: [f64; 2],
}

pub fn get_status() -> Result<Status, String> {
    let body = ureq::get(&format!("{}/api/status", base()))
        .timeout(Duration::from_millis(500))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// POST `/api/{cmd}` — `cmd` is `recalibrate` or `reset`.
pub fn post(cmd: &str) -> Result<(), String> {
    ureq::post(&format!("{}/api/{cmd}", base()))
        .timeout(Duration::from_millis(500))
        .call()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Poll in a background thread; send `Err` on any failure so the UI can flip
/// to its disconnected state and slow the retry to 1 Hz.
pub fn spawn_poller(tx: Sender<Result<Status, String>>) {
    std::thread::spawn(move || loop {
        let r = get_status();
        let healthy = r.is_ok();
        if tx.send(r).is_err() {
            break; // UI gone
        }
        // 30 Hz while healthy: a tap between snapshots must never be lost.
        std::thread::sleep(Duration::from_millis(if healthy { 33 } else { 1000 }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
