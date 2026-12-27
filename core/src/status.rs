// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-cea84b854867802f

//! Local status API for the RestZero UI: snapshot sharing + HTTP server.
//!
//! Binds 127.0.0.1 only. The fix never depends on this server — if binding
//! fails (port busy, no permission) the daemon logs once and continues.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const PORT: u16 = 8477;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub virtual_node: String,
    pub left: StickStatus,
    pub right: StickStatus,
    pub triggers: TriggerStatus,
    /// XInput `wButtons` bitmask of the displayed controller (bit 0x1000 =
    /// A …). `None` when the backend doesn't report buttons — the UI hides
    /// its button row then.
    #[serde(default)]
    pub buttons: Option<u32>,
    /// D-pad rescue state per stick axis. `None` when the backend doesn't
    /// support the rescue — the UI hides those toggles then. All four are
    /// independent and may be on at once.
    #[serde(default)]
    pub rescue_lx: Option<bool>,
    #[serde(default)]
    pub rescue_ly: Option<bool>,
    #[serde(default)]
    pub rescue_rx: Option<bool>,
    #[serde(default)]
    pub rescue_ry: Option<bool>,
    /// Whether the engine's console window is currently visible. `None`
    /// when the backend has no togglable console (Linux).
    #[serde(default)]
    pub console: Option<bool>,
    pub frames: u64,
    pub uptime_sec: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StickStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub center: [f64; 2],
    pub deadzone: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TriggerStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub rest: [f64; 2],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Commands {
    pub recalibrate: bool,
    pub reset: bool,
    pub rescue_lx_toggle: bool,
    pub rescue_ly_toggle: bool,
    pub rescue_rx_toggle: bool,
    pub rescue_ry_toggle: bool,
    pub console_toggle: bool,
}

pub struct Shared {
    status: Mutex<Status>,
    recalibrate: AtomicBool,
    reset: AtomicBool,
    rescue_lx_toggle: AtomicBool,
    rescue_ly_toggle: AtomicBool,
    rescue_rx_toggle: AtomicBool,
    rescue_ry_toggle: AtomicBool,
    console_toggle: AtomicBool,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            status: Mutex::new(Status::default()),
            recalibrate: AtomicBool::new(false),
            reset: AtomicBool::new(false),
            rescue_lx_toggle: AtomicBool::new(false),
            rescue_ly_toggle: AtomicBool::new(false),
            rescue_rx_toggle: AtomicBool::new(false),
            rescue_ry_toggle: AtomicBool::new(false),
            console_toggle: AtomicBool::new(false),
        })
    }

    /// Pump: publish a fresh snapshot (overwrites the previous one).
    pub fn publish(&self, status: Status) {
        *self.status.lock().unwrap() = status;
    }

    /// Pump: read-and-clear pending UI commands.
    pub fn take_commands(&self) -> Commands {
        Commands {
            recalibrate: self.recalibrate.swap(false, Ordering::SeqCst),
            reset: self.reset.swap(false, Ordering::SeqCst),
            rescue_lx_toggle: self.rescue_lx_toggle.swap(false, Ordering::SeqCst),
            rescue_ly_toggle: self.rescue_ly_toggle.swap(false, Ordering::SeqCst),
            rescue_rx_toggle: self.rescue_rx_toggle.swap(false, Ordering::SeqCst),
            rescue_ry_toggle: self.rescue_ry_toggle.swap(false, Ordering::SeqCst),
            console_toggle: self.console_toggle.swap(false, Ordering::SeqCst),
        }
    }

    fn snapshot_json(&self) -> String {
        serde_json::to_string(&*self.status.lock().unwrap())
            .unwrap_or_else(|_| "{}".to_string())
    }
}

/// Pure request router — all socket IO lives in `serve_connection` (Task 2).
fn route(method: &str, path: &str, shared: &Shared) -> (u16, &'static str, String) {
    match (method, path) {
        ("GET", "/api/status") => (200, "application/json", shared.snapshot_json()),
        ("POST", "/api/recalibrate") => {
            shared.recalibrate.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/reset") => {
            shared.reset.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/rescue-lx") => {
            shared.rescue_lx_toggle.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/rescue-ly") => {
            shared.rescue_ly_toggle.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/rescue-rx") => {
            shared.rescue_rx_toggle.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/rescue-ry") => {
            shared.rescue_ry_toggle.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("POST", "/api/console") => {
            shared.console_toggle.store(true, Ordering::SeqCst);
            (200, "application/json", "{\"ok\":true}".to_string())
        }
        ("GET" | "POST", _) => (404, "text/plain", "not found".to_string()),
        _ => (405, "text/plain", "method not allowed".to_string()),
    }
}

fn serve_connection(stream: &mut TcpStream, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    if request_line.is_empty() {
        return Ok(()); // client vanished before saying anything
    }

    // Headers: we only need Content-Length (we drain the body so the socket
    // is in a sane state even though we close after every response).
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let line = line.trim();
        if line.is_empty() {
            break; // end of headers
        }
        if let Some(v) = line
            .to_ascii_lowercase()
            .strip_prefix("content-length:")
        {
            content_length = v.trim().parse().unwrap_or(0).min(64 * 1024);
        }
    }
    if content_length > 0 {
        let mut body = vec![0u8; content_length];
        reader.read_exact(&mut body)?;
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    let path = path.split('?').next().unwrap_or(path); // strip query string

    let (code, ctype, response) = route(method, path, shared);
    let reason = match code {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {ctype}\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        response.len()
    );
    let mut out = head.into_bytes();
    out.extend_from_slice(response.as_bytes());
    stream.write_all(&out)?;
    stream.flush()?;
    Ok(())
}

/// Start the status server on a background thread. Never panics: if the port
/// is taken (stale instance) or binding fails, the fix continues without it.
pub fn spawn(shared: Arc<Shared>) {
    let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("RestZero: status API disabled (port {PORT}): {e}");
            return;
        }
    };
    eprintln!("RestZero: status API on http://127.0.0.1:{PORT}/api/status");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if let Ok(mut s) = stream {
                // A UI error must never take down the accept loop.
                let _ = serve_connection(&mut s, &shared);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shared() -> Arc<Shared> {
        Shared::new()
    }

    #[test]
    fn get_status_returns_full_json_contract() {
        let s = shared();
        s.publish(Status {
            connected: true,
            device: "Xbox Wireless Controller".into(),
            ..Default::default()
        });
        let (code, ctype, body) = route("GET", "/api/status", &s);
        assert_eq!(code, 200);
        assert_eq!(ctype, "application/json");
        // every field the UI reads must be present
        for key in [
            "connected",
            "device",
            "virtual_node",
            "left",
            "right",
            "triggers",
            "buttons",
            "rescue_lx",
            "rescue_ly",
            "rescue_rx",
            "rescue_ry",
            "console",
            "frames",
            "uptime_sec",
        ] {
            assert!(body.contains(&format!("\"{key}\"")), "missing {key} in {body}");
        }
        for key in ["raw", "out", "center", "deadzone"] {
            assert!(body.contains(&format!("\"{key}\"")), "missing {key} in {body}");
        }
        assert!(body.contains("\"rest\""), "missing rest in {body}");
        assert!(body.contains("\"connected\":true"));
        assert!(body.contains("Xbox Wireless Controller"));
        // must parse back into the type the UI mirrors
        let parsed: Status = serde_json::from_str(&body).expect("round-trips");
        assert!(parsed.connected);
    }

    #[test]
    fn recalibrate_latches_until_pump_takes_it() {
        let s = shared();
        let (code, _, body) = route("POST", "/api/recalibrate", &s);
        assert_eq!(code, 200);
        assert_eq!(body, "{\"ok\":true}");
        let c = s.take_commands();
        assert!(c.recalibrate, "command must latch");
        assert!(!c.reset);
        // taken exactly once
        assert!(!s.take_commands().recalibrate, "must clear after take");
    }

    #[test]
    fn reset_latches_until_pump_takes_it() {
        let s = shared();
        let (code, _, _) = route("POST", "/api/reset", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.reset && !c.recalibrate);
        assert!(!s.take_commands().reset);
    }

    #[test]
    fn each_rescue_axis_latches_independently() {
        let s = shared();
        let (code, _, _) = route("POST", "/api/rescue-lx", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.rescue_lx_toggle);
        assert!(!c.rescue_ly_toggle && !c.rescue_rx_toggle && !c.rescue_ry_toggle);
        assert!(!c.recalibrate && !c.reset && !c.console_toggle);
        assert!(!s.take_commands().rescue_lx_toggle);

        let (code, _, _) = route("POST", "/api/rescue-ly", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.rescue_ly_toggle && !c.rescue_lx_toggle);
        assert!(!s.take_commands().rescue_ly_toggle);

        let (code, _, _) = route("POST", "/api/rescue-rx", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.rescue_rx_toggle && !c.rescue_ry_toggle);
        assert!(!s.take_commands().rescue_rx_toggle);

        let (code, _, _) = route("POST", "/api/rescue-ry", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.rescue_ry_toggle && !c.rescue_rx_toggle);
        assert!(!s.take_commands().rescue_ry_toggle);
    }

    #[test]
    fn console_toggle_latches_until_pump_takes_it() {
        let s = shared();
        let (code, _, _) = route("POST", "/api/console", &s);
        assert_eq!(code, 200);
        let c = s.take_commands();
        assert!(c.console_toggle && !c.recalibrate && !c.reset);
        assert!(!s.take_commands().console_toggle);
    }

    #[test]
    fn unknown_path_is_404_without_side_effects() {
        let s = shared();
        let (code, _, _) = route("GET", "/api/nope", &s);
        assert_eq!(code, 404);
        assert_eq!(s.take_commands(), Commands::default());
    }

    #[test]
    fn wrong_method_is_405() {
        let s = shared();
        let (code, _, _) = route("DELETE", "/api/status", &s);
        assert_eq!(code, 405);
        assert_eq!(s.take_commands(), Commands::default());
    }

    #[test]
    fn rescue_and_console_flags_roundtrip() {
        let st = Status {
            rescue_lx: Some(true),
            rescue_ly: Some(false),
            rescue_rx: Some(true),
            rescue_ry: Some(true),
            console: Some(false),
            ..Default::default()
        };
        let parsed: Status = serde_json::from_str(&serde_json::to_string(&st).unwrap()).unwrap();
        assert_eq!(parsed.rescue_lx, Some(true));
        assert_eq!(parsed.rescue_ly, Some(false));
        assert_eq!(parsed.rescue_rx, Some(true));
        assert_eq!(parsed.rescue_ry, Some(true));
        assert_eq!(parsed.console, Some(false));
    }

    #[test]
    fn default_status_serializes_disconnected() {
        let json = serde_json::to_string(&Status::default()).unwrap();
        assert!(json.contains("\"connected\":false"));
        let parsed: Status = serde_json::from_str(&json).unwrap();
        assert!(!parsed.connected);
        assert_eq!(parsed.frames, 0);
    }

    /// End-to-end: real TCP socket, raw HTTP bytes in, response bytes out.
    #[test]
    fn server_answers_over_a_real_socket() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let s = shared();
        s.publish(Status {
            connected: true,
            device: "Pad".into(),
            ..Default::default()
        });
        // ephemeral port so tests never collide with a running daemon
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let h = {
            let s = s.clone();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = serve_connection(&mut stream, &s);
            })
        };

        let mut client = std::net::TcpStream::connect(addr).unwrap();
        client
            .write_all(b"GET /api/status HTTP/1.1\r\nHost: x\r\n\r\n")
            .unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        h.join().unwrap();

        assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp: {resp}");
        assert!(resp.contains("Content-Type: application/json"));
        assert!(resp.contains("\"connected\":true"));
        // body must be after the blank line
        let body = resp.split("\r\n\r\n").nth(1).expect("body section");
        let parsed: Status = serde_json::from_str(body).expect("valid JSON body");
        assert!(parsed.connected);
    }

    #[test]
    fn server_consumes_post_body_and_latches_command() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let s = shared();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let h = {
            let s = s.clone();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = serve_connection(&mut stream, &s);
            })
        };

        let mut client = std::net::TcpStream::connect(addr).unwrap();
        let req = "POST /api/recalibrate HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n";
        client.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        client.read_to_string(&mut resp).unwrap();
        h.join().unwrap();

        assert!(resp.starts_with("HTTP/1.1 200 OK"), "resp: {resp}");
        assert!(s.take_commands().recalibrate);
    }

    #[test]
    fn garbage_request_does_not_panic() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let s = shared();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let h = {
            let s = s.clone();
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                // must return Ok/Err, never panic — a broken UI can't kill the fix
                let _ = serve_connection(&mut stream, &s);
            })
        };

        let mut client = std::net::TcpStream::connect(addr).unwrap();
        client.write_all(b"\x00\x01\x02 nonsense\r\n\r\n").unwrap();
        let mut resp = String::new();
        let _ = client.read_to_string(&mut resp);
        h.join().unwrap(); // reaching here = no panic
        assert_eq!(s.take_commands(), Commands::default());
    }
}
