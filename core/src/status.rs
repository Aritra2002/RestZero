// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-cea84b854867802f

//! In-process dashboard bridge. The standalone developer engines expose the
//! same snapshots and addressed operations over loopback HTTP.

use crate::{
    controller::{Action, GuideProgress},
    Profile,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = 8477;
const MAX_AGE: Duration = Duration::from_millis(1500);

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Unknown,
    Starting,
    Waiting,
    Active,
    Monitor,
    Unavailable,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControllerInfo {
    pub id: String,
    pub name: String,
    pub output: Output,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetInfo {
    pub name: String,
    pub game: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub virtual_node: String,
    pub left: StickStatus,
    pub right: StickStatus,
    pub triggers: TriggerStatus,
    /// Currently held buttons only. Recent taps have a separate mask.
    pub buttons: Option<u32>,
    /// XInput positions present on this device. Older sources omit capabilities.
    #[serde(default)]
    pub supported_buttons: Option<u32>,
    pub rescue_lx: Option<bool>,
    pub rescue_ly: Option<bool>,
    pub rescue_rx: Option<bool>,
    pub rescue_ry: Option<bool>,
    pub console: Option<bool>,
    pub frames: u64,
    pub uptime_sec: u64,
    #[serde(default)]
    pub id: String,
    /// Changes on every re-attachment, even when a slot or device key is reused.
    #[serde(default)]
    pub connection: u64,
    #[serde(default)]
    pub controllers: Vec<ControllerInfo>,
    #[serde(default)]
    pub output: Output,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub recent_buttons: u32,
    #[serde(default)]
    pub battery: Option<String>,
    #[serde(default)]
    pub double_input: bool,
    #[serde(default)]
    pub rumble_supported: bool,
    #[serde(default)]
    pub profile_name: String,
    #[serde(default)]
    pub return_profile: Option<String>,
    #[serde(default)]
    pub deleted_profile: Option<String>,
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub profiles: Vec<PresetInfo>,
    #[serde(default)]
    pub history: Vec<(u64, String)>,
    #[serde(default)]
    pub profile_error: String,
    #[serde(default)]
    pub sampling: bool,
    #[serde(default)]
    pub rest_progress: f32,
    /// Stable rest candidate outside the current trigger release band.
    #[serde(default)]
    pub trigger_recovery: bool,
    #[serde(default)]
    pub guide: Option<GuideProgress>,
    /// Revision of the settings; automatic learning leaves this unchanged.
    #[serde(default)]
    pub revision: u64,
}

impl Status {
    /// The fourteen standard XInput positions, excluding reserved bits and
    /// extra physical keys which only participate in the rest detector.
    pub fn button_mask(&self) -> u32 {
        const STANDARD: u32 = 0xf3ff;
        if self.buttons.is_some() {
            self.supported_buttons.unwrap_or(STANDARD) & STANDARD
        } else {
            0
        }
    }

    /// A source may advertise Rescue before reporting the actual button map.
    pub fn rescue_axes(&self) -> [Option<bool>; 4] {
        filter_rescue(
            self.button_mask(),
            [
                self.rescue_lx,
                self.rescue_ly,
                self.rescue_rx,
                self.rescue_ry,
            ],
        )
    }
}

/// A replacement axis needs both opposing directions. Leave the stored
/// assignment intact for portable profiles and subsequent connections.
pub(crate) fn filter_rescue(mask: u32, mut axes: [Option<bool>; 4]) -> [Option<bool>; 4] {
    if mask & 0x0c != 0x0c {
        axes[0] = None;
        axes[2] = None;
    }
    if mask & 0x03 != 0x03 {
        axes[1] = None;
        axes[3] = None;
    }
    axes
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StickStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub center: [f64; 2],
    pub deadzone: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TriggerStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub rest: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub target: String,
    connection: u64,
    profile: String,
    revision: u64,
    pub action: Action,
}

impl Command {
    pub fn for_status(s: &Status, action: Action) -> Self {
        Self {
            target: if matches!(action, Action::Console) {
                String::new()
            } else {
                s.id.clone()
            },
            connection: s.connection,
            profile: s.profile_name.clone(),
            revision: s.revision,
            action,
        }
    }

    pub fn matches(&self, s: &Status) -> bool {
        s.connected
            && !s.id.is_empty()
            && self.target == s.id
            && self.connection == s.connection
            && self.profile == s.profile_name
            && self.revision == s.revision
    }
}

pub type Answer = Result<(), String>;
pub struct Ticket {
    pub command: Command,
    issued: Instant,
    reply: mpsc::Sender<Answer>,
}

impl Ticket {
    pub fn finish(self, result: Answer) {
        let _ = self.reply.send(result);
    }
}

struct State {
    pads: BTreeMap<String, (Status, Instant)>,
    standby: Status,
    pending: BTreeMap<String, Ticket>,
}

pub struct Shared {
    state: Mutex<State>,
    start: Instant,
}

impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                pads: BTreeMap::new(),
                pending: BTreeMap::new(),
                standby: Status {
                    output: Output::Starting,
                    ..Default::default()
                },
            }),
            start: Instant::now(),
        })
    }

    pub fn publish(&self, mut status: Status) {
        let mut state = self.state.lock().unwrap();
        status.controllers.clear();
        if status.connected {
            if let Some(ticket) = state.pending.get(&status.id) {
                if !ticket.command.matches(&status) {
                    state
                        .pending
                        .remove(&status.id)
                        .unwrap()
                        .finish(Err("The controller or profile changed. Try again.".into()));
                }
            }
            state
                .pads
                .insert(status.id.clone(), (status, Instant::now()));
        } else {
            if status.output == Output::Stopped {
                state.pads.clear();
                for (_, ticket) in std::mem::take(&mut state.pending) {
                    ticket.finish(Err("Engine stopped".into()));
                }
            }
            state.standby = status;
        }
    }

    pub fn stop(&self, reason: impl Into<String>) {
        self.publish(Status {
            output: Output::Stopped,
            detail: reason.into(),
            ..Default::default()
        });
    }

    pub fn remove(&self, id: &str) {
        let mut state = self.state.lock().unwrap();
        state.pads.remove(id);
        if let Some(ticket) = state.pending.remove(id) {
            ticket.finish(Err(
                "Controller disconnected before the change was applied".into()
            ));
        }
    }

    /// A pinned selection never falls through to another device on disconnect.
    pub fn snapshot(&self, id: &str) -> Status {
        let state = self.state.lock().unwrap();
        let selected = if id.is_empty() {
            state
                .pads
                .values()
                .find(|(_, at)| at.elapsed() < MAX_AGE)
                .or_else(|| state.pads.values().next())
        } else {
            state.pads.get(id)
        };
        let mut result = match selected {
            Some((s, at)) if at.elapsed() < MAX_AGE => s.clone(),
            Some((s, _)) => Status {
                device: s.device.clone(),
                id: s.id.clone(),
                output: Output::Unavailable,
                detail: "Controller stopped responding. Reconnecting…".into(),
                ..Default::default()
            },
            None => state.standby.clone(),
        };
        result.console = result.console.or(state.standby.console);
        result.uptime_sec = self.start.elapsed().as_secs();
        result.controllers = state
            .pads
            .values()
            .map(|(s, at)| ControllerInfo {
                id: s.id.clone(),
                name: s.device.clone(),
                output: if at.elapsed() < MAX_AGE {
                    s.output
                } else {
                    Output::Unavailable
                },
            })
            .collect();
        result
    }

    pub fn submit(&self, command: Command) -> Result<mpsc::Receiver<Answer>, String> {
        let mut state = self.state.lock().unwrap();
        if matches!(command.action, Action::Console) {
            if !command.target.is_empty() || state.standby.console.is_none() {
                return Err("Console unavailable".into());
            }
        } else if !state
            .pads
            .get(&command.target)
            .is_some_and(|(s, t)| command.matches(s) && t.elapsed() < MAX_AGE)
        {
            return Err("The selected controller or profile is no longer available".into());
        }
        if state.pending.contains_key(&command.target) {
            return Err("A change is already pending".into());
        }
        let (reply, rx) = mpsc::channel();
        state.pending.insert(
            command.target.clone(),
            Ticket {
                command,
                issued: Instant::now(),
                reply,
            },
        );
        Ok(rx)
    }

    pub fn take(&self, id: &str) -> Option<Ticket> {
        let mut state = self.state.lock().unwrap();
        let ticket = state.pending.remove(id)?;
        if ticket.issued.elapsed() > MAX_AGE {
            ticket.finish(Err("Change expired. Try again.".into()));
            return None;
        }
        Some(ticket)
    }
}

pub fn status_path(id: &str) -> String {
    if id.is_empty() {
        return "/api/status".into();
    }
    let mut path = String::from("/api/status/");
    for b in id.bytes() {
        use std::fmt::Write;
        let _ = write!(path, "{b:02x}");
    }
    path
}

fn route(method: &str, path: &str, body: &[u8], shared: &Shared) -> (u16, String) {
    if method == "GET" && (path == "/api/status" || path.starts_with("/api/status/")) {
        let id = if path == "/api/status" {
            String::new()
        } else {
            let encoded = &path[12..];
            if !encoded.is_ascii() || !encoded.len().is_multiple_of(2) {
                return (400, "Invalid controller ID".into());
            }
            let Some(id) = (0..encoded.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok())
                .collect::<Option<Vec<_>>>()
                .and_then(|v| String::from_utf8(v).ok())
            else {
                return (400, "Invalid controller ID".into());
            };
            id
        };
        return (200, serde_json::to_string(&shared.snapshot(&id)).unwrap());
    }
    if method == "POST" && path == "/api/command" {
        let Ok(command) = serde_json::from_slice::<Command>(body) else {
            return (400, "Invalid command".into());
        };
        let result = shared.submit(command).and_then(|rx| {
            rx.recv_timeout(Duration::from_secs(2))
                .map_err(|_| "No confirmation from the engine".to_owned())?
        });
        return match result {
            Ok(()) => (200, "{\"ok\":true}".into()),
            Err(message) => (409, message),
        };
    }
    if method == "POST" || method == "GET" {
        (404, "Not found".into())
    } else {
        (405, "Method not allowed".into())
    }
}

fn serve_connection(stream: &mut TcpStream, shared: &Shared) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let mut r = BufReader::new(stream.take(72 * 1024));
    let mut line = String::new();
    if r.read_line(&mut line)? == 0 {
        return Ok(());
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    let mut length = 0;
    let mut json = false;
    let mut browser = false;
    loop {
        let mut header = String::new();
        if r.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse::<usize>().unwrap_or(usize::MAX),
                "content-type" => json = value.trim().eq_ignore_ascii_case("application/json"),
                "origin" => browser = true,
                _ => {}
            }
        }
    }
    let (code, body) = if browser || length > 65536 || (method == "POST" && !json) {
        (400, "Invalid request".to_owned())
    } else {
        let mut body = vec![0; length];
        r.read_exact(&mut body)?;
        route(method, path, &body, shared)
    };
    let reason = match code {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        _ => "Bad Request",
    };
    let ty = if code == 200 {
        "application/json"
    } else {
        "text/plain"
    };
    write!(
        stream,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ty}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn serve_connections(connections: impl Iterator<Item = TcpStream> + Send, shared: &Shared) {
    // A POST may wait for a profile write. Bound the number of handlers and
    // serialize only accept(), keeping the dashboard's status poll responsive.
    let incoming = Mutex::new(connections);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let next = incoming.lock().unwrap().next();
                let Some(mut stream) = next else { break };
                let _ = serve_connection(&mut stream, shared);
            });
        }
    });
}

pub fn spawn(shared: Arc<Shared>) {
    match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(listener) => {
            std::thread::spawn(move || {
                serve_connections(listener.incoming().flatten(), &shared);
            });
        }
        Err(e) => eprintln!("RestZero: local status API disabled: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_selection_skips_an_unresponsive_pad_but_pinning_does_not() {
        let s = Shared::new();
        for id in ["a", "b"] {
            s.publish(Status {
                connected: true,
                id: id.into(),
                output: Output::Active,
                ..Default::default()
            });
        }
        s.state.lock().unwrap().pads.get_mut("a").unwrap().1 -= MAX_AGE;
        assert!(!s.snapshot("a").connected);
        assert_eq!(s.snapshot("").id, "b");
        assert_eq!(s.snapshot("").controllers[0].output, Output::Unavailable);
    }

    #[test]
    fn status_round_trips_the_old_contract_and_selected_device() {
        let s = Shared::new();
        assert!(!s.snapshot("").connected);
        let id = "device:2/é";
        s.publish(Status {
            id: id.into(),
            device: "Controller".into(),
            connected: true,
            buttons: Some(7),
            rescue_ry: Some(true),
            console: Some(false),
            ..Default::default()
        });
        let (code, body) = route("GET", &status_path(id), &[], &s);
        assert_eq!(code, 200);
        for key in [
            "connected",
            "device",
            "virtual_node",
            "left",
            "right",
            "triggers",
            "raw",
            "out",
            "center",
            "deadzone",
            "rest",
            "rescue_lx",
            "rescue_ly",
            "rescue_rx",
            "rescue_ry",
            "console",
            "frames",
            "uptime_sec",
        ] {
            assert!(body.contains(&format!("\"{key}\"")));
        }
        let parsed: Status = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed.id, id);
        assert_eq!(parsed.buttons, Some(7));
        assert_eq!(parsed.rescue_ry, Some(true));
        assert_eq!(parsed.console, Some(false));
    }

    #[test]
    fn old_unaddressed_routes_cannot_mutate_profiles() {
        let s = Shared::new();
        for endpoint in [
            "reset",
            "recalibrate",
            "rescue-rx",
            "rescue-ly",
            "console",
            "unknown",
        ] {
            assert_eq!(route("POST", &format!("/api/{endpoint}"), &[], &s).0, 404);
        }
        assert_eq!(route("DELETE", "/api/status", &[], &s).0, 405);
        assert_eq!(route("POST", "/api/command", b"bad", &s).0, 400);
        assert!(s.take("").is_none());
    }

    fn request(s: Arc<Shared>, bytes: &[u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = serve_connection(&mut stream, &s);
        });
        let mut client = TcpStream::connect(addr).unwrap();
        client.write_all(bytes).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut resp = String::new();
        let _ = client.read_to_string(&mut resp);
        handle.join().unwrap();
        resp
    }

    #[test]
    fn socket_handles_status_and_bad_requests() {
        let s = Shared::new();
        let resp = request(s.clone(), b"GET /api/status HTTP/1.1\r\nHost: x\r\n\r\n");
        assert!(resp.starts_with("HTTP/1.1 200 OK"));
        assert!(resp.contains("Content-Type: application/json"));
        assert!(resp.contains("\"connected\":false"));
        assert!(request(
            s.clone(),
            b"POST /api/command HTTP/1.1\r\nContent-Length: 0\r\n\r\n"
        )
        .contains("400"));
        request(s, b"\0\x01 garbage\r\n\r\n");
    }

    #[test]
    fn status_remains_available_while_a_change_awaits_confirmation() {
        let shared = Shared::new();
        let pad = Status {
            id: "one".into(),
            connected: true,
            ..Default::default()
        };
        let command = Command::for_status(&pad, Action::Reset);
        shared.publish(pad);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                serve_connections(listener.incoming().flatten().take(2), &shared)
            })
        };
        let mut post = TcpStream::connect(addr).unwrap();
        let json = serde_json::to_string(&command).unwrap();
        write!(post, "POST /api/command HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}", json.len()).unwrap();
        let start = Instant::now();
        let ticket = loop {
            if let Some(ticket) = shared.take("one") {
                break ticket;
            }
            assert!(start.elapsed() < Duration::from_secs(1));
            std::thread::yield_now();
        };
        let mut get = TcpStream::connect(addr).unwrap();
        get.set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        get.write_all(b"GET /api/status HTTP/1.1\r\n\r\n").unwrap();
        let mut snapshot = String::new();
        let read = get.read_to_string(&mut snapshot);
        ticket.finish(Ok(()));
        let mut reply = String::new();
        post.read_to_string(&mut reply).unwrap();
        server.join().unwrap();
        read.expect("the status request must finish independently of the command");
        assert!(snapshot.contains("\"connected\":true"));
        assert!(reply.ends_with(r#"{"ok":true}"#));
    }
}
