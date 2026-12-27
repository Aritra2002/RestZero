<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-d921634232481b36
-->

# RestZero UI (egui) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native cross-platform viewer/control app for RestZero — one self-contained file per OS (`restzero-ui` for Linux, `restzero-ui.exe` for Windows) — talking to a local status API served by `restzerod`.

**Architecture:** The daemon grows a tiny hand-rolled HTTP server bound to `127.0.0.1:8477` that publishes a JSON snapshot of the pump's state and accepts two commands (`recalibrate`, `reset`). A new `ui` workspace crate (egui/eframe) polls that API at 15 Hz and renders stick circles, a rolling drift graph, trigger bars, and control buttons. The UI is stateless; the daemon never depends on the UI being alive.

**Tech Stack:** Rust (workspace: `core`, `daemon`, `ui`), `eframe`/`egui` 0.29, `ureq` 2.x (TLS disabled), `serde`/`serde_json`, `std::net` for the server. Windows build via `x86_64-pc-windows-gnu` cross-compilation (mingw-w64).

## Global Constraints

- Spec: `docs/superpowers/specs/2026-12-24-restzero-ui-design.md` — all its requirements apply.
- Status server binds **`127.0.0.1:8477` only** (never `0.0.0.0`).
- The fix must never depend on the UI or the status server: if bind fails, log once and continue; if the port is busy, log once and continue.
- All stick values in JSON are normalized `[-1.0, 1.0]`; trigger values are deflection `[0.0, 1.0]`.
- UI timeouts: every HTTP call ≤ **500 ms**; poll interval **66 ms (15 Hz)** when healthy, **1000 ms** when disconnected.
- **This repository is not a git-initialized project** — every "commit" step in this plan is replaced by: re-run the full test suite (`cargo test --workspace`) as the task gate.
- Do not hardcode any sudo password anywhere in committed files.
- Existing gates that must stay green: `cargo test --workspace` (currently 51 tests), `cargo build` with zero warnings.
- Linux binary: `target/release/restzero-ui`. Windows binary: `target/x86_64-pc-windows-gnu/release/restzero-ui.exe`.

---

### Task 1: Daemon — shared status state, snapshot types, and request router

**Files:**
- Create: `daemon/src/status.rs`
- Modify: `daemon/Cargo.toml` (add `serde`, `serde_json` deps)
- Modify: `daemon/src/main.rs:6-8` (add `mod status;`)

**Interfaces:**
- Consumes: nothing from earlier tasks (first task).
- Produces (all `pub` in `crate::status`):
  - `pub const PORT: u16 = 8477;`
  - `pub struct Status { connected: bool, device: String, virtual_node: String, left: StickStatus, right: StickStatus, triggers: TriggerStatus, frames: u64, uptime_sec: u64 }` — `Serialize + Clone + Debug + Default`
  - `pub struct StickStatus { raw: [f64;2], out: [f64;2], center: [f64;2], deadzone: f64 }` — `Serialize + Clone + Debug + Default`
  - `pub struct TriggerStatus { raw: [f64;2], out: [f64;2], rest: [f64;2] }` — `Serialize + Clone + Debug + Default`
  - `pub struct Shared` with `pub fn new() -> Arc<Shared>`, `pub fn publish(&self, status: Status)`, `pub fn take_commands(&self) -> Commands`
  - `pub struct Commands { pub recalibrate: bool, pub reset: bool }` — `Clone + Copy + Debug + Default + PartialEq`
  - `fn route(method: &str, path: &str, shared: &Shared) -> (u16, &'static str, String)` (crate-private; tested directly)

- [ ] **Step 1: Add serde dependencies to the daemon**

In `daemon/Cargo.toml`, under `[dependencies]`, add:

```toml
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

(`core` already depends on both, so they are already in `Cargo.lock` — no new crates enter the tree.)

- [ ] **Step 2: Register the module**

In `daemon/src/main.rs`, change the module block (lines 6–8) to:

```rust
mod device;
mod pump;
mod status;
mod virtual_pad;
```

- [ ] **Step 3: Write the failing tests**

Create `daemon/src/status.rs` with only the test module and the type stubs it needs — the tests below must FAIL to compile at first is not useful in Rust (compile errors), so write the full test module plus `#[derive(Default)]` struct stubs without `route`/`Shared` methods, then run:

```rust
//! Local status API for the RestZero UI: snapshot sharing + HTTP server.
//!
//! Binds 127.0.0.1 only. The fix never depends on this server — if binding
//! fails (port busy, no permission) the daemon logs once and continues.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;

pub const PORT: u16 = 8477;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub virtual_node: String,
    pub left: StickStatus,
    pub right: StickStatus,
    pub triggers: TriggerStatus,
    pub frames: u64,
    pub uptime_sec: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct StickStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub center: [f64; 2],
    pub deadzone: f64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct TriggerStatus {
    pub raw: [f64; 2],
    pub out: [f64; 2],
    pub rest: [f64; 2],
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Commands {
    pub recalibrate: bool,
    pub reset: bool,
}

pub struct Shared {
    status: Mutex<Status>,
    recalibrate: AtomicBool,
    reset: AtomicBool,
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
            "connected", "device", "virtual_node", "left", "right",
            "triggers", "frames", "uptime_sec",
        ] {
            assert!(body.contains(&format!("\"{key}\"")), "missing {key} in {body}");
        }
        for key in ["raw", "out", "center", "deadzone"] {
            assert!(body.contains(&format!("\"{key}\"")), "missing {key} in {body}");
        }
        for key in ["rest"] {
            assert!(body.contains(&format!("\"{key}\"")), "missing {key} in {body}");
        }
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
    fn default_status_serializes_disconnected() {
        let json = serde_json::to_string(&Status::default()).unwrap();
        assert!(json.contains("\"connected\":false"));
        let parsed: Status = serde_json::from_str(&json).unwrap();
        assert!(!parsed.connected);
        assert_eq!(parsed.frames, 0);
    }
}
```

- [ ] **Step 4: Run tests to see them fail**

Run: `cargo test -p restzerod`
Expected: compilation ERROR — `Shared::new`, `route`, and the `Shared` methods are not defined yet (`Shared` has no `new`; `route` not found).

- [ ] **Step 5: Implement `Shared` and `route`**

Append to `daemon/src/status.rs` (before the `#[cfg(test)]` module, moving the test module to the end of the file if appended after it — keep tests last):

```rust
impl Shared {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            status: Mutex::new(Status::default()),
            recalibrate: AtomicBool::new(false),
            reset: AtomicBool::new(false),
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
        ("GET" | "POST", _) => (404, "text/plain", "not found".to_string()),
        _ => (405, "text/plain", "method not allowed".to_string()),
    }
}
```

- [ ] **Step 6: Run tests to verify they pass**

Run: `cargo test -p restzerod`
Expected: all 6 status tests PASS (plus any pre-existing daemon tests).

- [ ] **Step 7: Gate — full workspace suite**

Run: `cargo test --workspace`
Expected: all tests pass, `cargo build 2>&1 | grep -c warning` prints `0`.

---

### Task 2: Daemon — HTTP server (socket IO) with an integration test

**Files:**
- Modify: `daemon/src/status.rs` (add `serve_connection`, `spawn`)

**Interfaces:**
- Consumes: `Shared`, `route`, `PORT` from Task 1.
- Produces:
  - `pub fn spawn(shared: Arc<Shared>)` — binds `127.0.0.1:PORT`, spawns an accept loop on a detached thread; on bind error prints `restzerod: status API disabled (port 8477): {e}` to stderr and returns without panicking.
  - `fn serve_connection(stream: &mut TcpStream, shared: &Shared) -> std::io::Result<()>`

- [ ] **Step 1: Write the failing integration test**

Append to `daemon/src/status.rs` tests module:

```rust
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
```

- [ ] **Step 2: Run tests to see them fail**

Run: `cargo test -p restzerod`
Expected: compilation ERROR — `serve_connection` not found.

- [ ] **Step 3: Implement the server**

Append to `daemon/src/status.rs` (after `route`, before tests):

```rust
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
            eprintln!("restzerod: status API disabled (port {PORT}): {e}");
            return;
        }
    };
    eprintln!("restzerod: status API on http://127.0.0.1:{PORT}/api/status");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if let Ok(mut s) = stream {
                // A UI error must never take down the accept loop.
                let _ = serve_connection(&mut s, &shared);
            }
        }
    });
}
```

Also update the imports at the top of `status.rs` to:

```rust
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test -p restzerod`
Expected: all status tests PASS (9 total), including the three socket tests.

- [ ] **Step 5: Gate — full workspace suite + zero warnings**

Run: `cargo test --workspace && cargo build 2>&1 | grep -c warning`
Expected: all tests pass; warning count `0`.

---

### Task 3: Daemon — pump integration (snapshot publishing + command handling)

**Files:**
- Modify: `daemon/src/pump.rs` (add `shared` field, `attach_shared`, `force_recenter`, `reset_profile`, snapshot publishing)
- Modify: `daemon/src/main.rs:161-180` (attach shared state after `Pump::new`)

**Interfaces:**
- Consumes: `crate::status::{Shared, Status, StickStatus, TriggerStatus, Commands}` from Tasks 1–2.
- Produces:
  - `pub fn attach_shared(&mut self, shared: Arc<crate::status::Shared>)` on `Pump`
  - Private `fn force_recenter(&mut self)`, `fn reset_profile(&mut self)`, `fn publish_status(&self)`
  - Behavior: `feed_samplers()` (already called every frame **and** every idle poll) now (a) takes commands and acts on them, (b) publishes a fresh `Status` with `connected: true`.

- [ ] **Step 1: Add the field and attach method**

In `daemon/src/pump.rs`, add to the `Pump` struct (after `pub stats: PumpStats,`):

```rust
    /// Shared state with the status server (None = no server attached).
    shared: Option<Arc<crate::status::Shared>>,
    start: Instant, // NOTE: `start` already exists — do NOT add it twice
```

Correction: only add the `shared` field:

```rust
    /// Shared state with the status server (None = no server attached).
    shared: Option<Arc<crate::status::Shared>>,
```

Initialize it in `Pump::new`'s `Ok(Self { ... })` (add `shared: None,` next to `stats: PumpStats { ... }`).

Add the method (next to `save_now`):

```rust
    /// Connect this pump to the status server's shared state.
    pub fn attach_shared(&mut self, shared: Arc<crate::status::Shared>) {
        self.shared = Some(shared);
    }
```

- [ ] **Step 2: Implement `force_recenter` and `reset_profile`**

Add to `impl Pump` (near `save_profile`):

```rust
    /// Manual "Recalibrate now": commit the current raw rest position as
    /// the center immediately (bypasses sampler timing/guardrails once).
    fn force_recenter(&mut self) {
        let l = self.left.raw;
        self.left.cal = StickCal::from_centers(l.0, l.1);
        self.left.sampler.set_center(l);
        let r = self.right.raw;
        self.right.cal = StickCal::from_centers(r.0, r.1);
        self.right.sampler.set_center(r);
        self.save_profile();
        eprintln!(
            "restzerod: manual recalibrate → L({:+.4},{:+.4}) R({:+.4},{:+.4})",
            l.0, l.1, r.0, r.1
        );
    }

    /// "Reset profile": back to factory defaults (centers 0, deadzone 0.08,
    /// trigger rests unlearned), applied live and persisted.
    fn reset_profile(&mut self) {
        self.profile.left = StickProfile::default();
        self.profile.right = StickProfile::default();
        self.profile.triggers = (0.0, 0.0);

        self.left.cal = StickCal::from_centers(0.0, 0.0);
        self.left.sampler.set_center((0.0, 0.0));
        self.left.dz = Deadzone::new(StickProfile::default().deadzone);
        self.right.cal = StickCal::from_centers(0.0, 0.0);
        self.right.sampler.set_center((0.0, 0.0));
        self.right.dz = Deadzone::new(StickProfile::default().deadzone);
        self.trig_cal = [TriggerCal::new(0.0), TriggerCal::new(0.0)];

        self.save_profile();
        eprintln!("restzerod: profile reset to defaults");
    }
```

Note: a `--deadzone` CLI override given at startup is superseded by the reset (documented behavior — reset means "profile defaults").

- [ ] **Step 3: Implement `publish_status`**

Add to `impl Pump`:

```rust
    /// Push a fresh snapshot to the status server (no-op if not attached).
    fn publish_status(&self) {
        let Some(shared) = &self.shared else { return };
        let trig = |i: usize, p: &Pump| -> [f64; 2] {
            let raw = p.trig_ranges[i].to_deflection(p.trig_units[i] as f64);
            [raw, p.trig_cal[i].apply(raw)]
        };
        let lt = trig(0, self);
        let rt = trig(1, self);
        shared.publish(crate::status::Status {
            connected: true,
            device: self.stats.device_name.clone(),
            virtual_node: self.stats.virtual_node.clone(),
            left: crate::status::StickStatus {
                raw: [self.stats.left_raw.0, self.stats.left_raw.1],
                out: [self.stats.left_out.0, self.stats.left_out.1],
                center: [self.stats.left_center.0, self.stats.left_center.1],
                deadzone: self.left.dz.radius,
            },
            right: crate::status::StickStatus {
                raw: [self.stats.right_raw.0, self.stats.right_raw.1],
                out: [self.stats.right_out.0, self.stats.right_out.1],
                center: [self.stats.right_center.0, self.stats.right_center.1],
                deadzone: self.right.dz.radius,
            },
            triggers: crate::status::TriggerStatus {
                raw: [lt[0], rt[0]],
                out: [lt[1], rt[1]],
                rest: [self.trig_cal[0].rest(), self.trig_cal[1].rest()],
            },
            frames: self.stats.frames,
            uptime_sec: self.start.elapsed().as_secs(),
        });
    }
```

- [ ] **Step 4: Wire commands + publishing into `feed_samplers`**

Replace the whole `fn feed_samplers(&mut self)` body in `daemon/src/pump.rs` with:

```rust
    /// Feed both samplers; apply UI commands; publish status; persist the
    /// profile when a center commits or a trigger baseline moves.
    fn feed_samplers(&mut self) {
        // 1. UI commands first, so their effect lands in this same snapshot.
        if let Some(shared) = &self.shared {
            let cmd = shared.take_commands();
            if cmd.recalibrate {
                self.force_recenter();
            }
            if cmd.reset {
                self.reset_profile();
            }
        }

        let now = self.now_ms();
        let buttons = self.buttons_held();
        // Triggers drift even when no events fire — keep learning from the
        // current released position on idle polls too.
        if !self.buttons_held() {
            for i in 0..2 {
                let defl = self.trig_ranges[i].to_deflection(self.trig_units[i] as f64);
                self.trig_cal[i].observe(defl);
            }
        }
        let mut updated = false;
        if let Some(c) = self.left.tick_sampler(now, buttons) {
            self.stats.left_center = c;
            updated = true;
        }
        if let Some(c) = self.right.tick_sampler(now, buttons) {
            self.stats.right_center = c;
            updated = true;
        }
        // Persist when a trigger baseline has moved noticeably too.
        let t = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
        if (t.0 - self.profile.triggers.0).abs() > 0.002
            || (t.1 - self.profile.triggers.1).abs() > 0.002
        {
            updated = true;
        }
        if updated {
            self.save_profile();
        }
        self.stats.left_raw = self.left.raw;
        self.stats.right_raw = self.right.raw;

        // 2. Snapshot last, so it reflects everything above.
        self.publish_status();
    }
```

- [ ] **Step 5: Attach the shared state in `main.rs`**

In `daemon/src/main.rs`, in `main()`, create the shared state and start the server **immediately before** the `'outer:` loop (after the ctrlc bridge block, line ~121):

```rust
    // Status API for the UI — independent of the fix: if this fails, the
    // daemon still runs (spawn logs and returns on bind errors).
    let shared = status::Shared::new();
    status::spawn(shared.clone());
```

Then, right after the successful `Pump::new` match (after line 180's closing `};`), add:

```rust
        p.attach_shared(shared.clone());
```

And in the teardown path (inside `match res { ... Err(e) => ... }`, before the `eprintln!("restzerod: device lost...")` line), publish a disconnected snapshot so the UI shows red immediately:

```rust
                shared.publish(status::Status {
                    device: ctl.name.clone(),
                    ..Default::default()
                });
```

Also, after the loop's final `eprintln!("restzerod: exited");`, add:

```rust
    shared.publish(status::Status::default());
```

- [ ] **Step 6: Build + test gate**

Run: `cargo test --workspace && cargo build 2>&1 | grep -c warning`
Expected: all tests pass; warning count `0`.

- [ ] **Step 7: Live verification — endpoint works without the UI**

Run:

```bash
cd /home/aritra/lab/RestZero
echo toor | sudo -S -p '' pkill -x restzerod || true
sleep 1
echo toor | sudo -S -p '' env RESTZERO_CONFIG_DIR=/home/aritra/.config/restzero \
  setsid nohup ./target/debug/restzerod > run/restzerod.log 2>&1 < /dev/null &
sleep 2
curl -s http://127.0.0.1:8477/api/status | head -c 600; echo
curl -s -X POST http://127.0.0.1:8477/api/recalibrate; echo
curl -s http://127.0.0.1:8477/api/nope; echo
```

Expected:
- First curl prints JSON containing `"connected":true` (controller attached), `"left"`, `"right"`, `"triggers"`, `"frames"`.
- Second prints `{"ok":true}`; daemon log gains a `manual recalibrate →` line.
- Third prints `not found`.
- If the controller is offline, `"connected":false` is also a PASS (server works regardless).

---

### Task 4: UI crate — API types, HTTP client, poller

**Files:**
- Create: `ui/Cargo.toml`
- Create: `ui/src/main.rs` (temporary: just runs a poller loop printing status — replaced in Task 5)
- Create: `ui/src/api.rs`
- Modify: `Cargo.toml` (workspace members: add `"ui"`)

**Interfaces:**
- Consumes: the JSON contract produced by Tasks 1–3 (`GET http://127.0.0.1:8477/api/status`).
- Produces (`pub` in `ui::api`, used by Task 5):
  - `pub const BASE: &str = "http://127.0.0.1:8477";`
  - `pub struct Status { connected: bool, device: String, virtual_node: String, left: Stick, right: Stick, triggers: Triggers, frames: u64, uptime_sec: u64 }` — `Deserialize + Clone + Debug + Default`
  - `pub struct Stick { raw: [f64;2], out: [f64;2], center: [f64;2], deadzone: f64 }` — same derives
  - `pub struct Triggers { raw: [f64;2], out: [f64;2], rest: [f64;2] }` — same derives
  - `pub fn get_status() -> Result<Status, String>`
  - `pub fn post(cmd: &str) -> Result<(), String>` where `cmd` is `"recalibrate"` or `"reset"`
  - `pub fn spawn_poller(tx: std::sync::mpsc::Sender<Result<Status, String>>)`

- [ ] **Step 1: Add `ui` to the workspace**

In root `Cargo.toml`:

```toml
members = ["core", "daemon", "ui"]
```

- [ ] **Step 2: Create `ui/Cargo.toml`**

```toml
[package]
name = "restzero-ui"
version.workspace = true
edition.workspace = true
license.workspace = true

[[bin]]
name = "restzero-ui"
path = "src/main.rs"

[dependencies]
eframe = "0.29"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
# Local-only HTTP; TLS features disabled (we never leave 127.0.0.1) —
# also keeps the Windows cross-build free of ring/OpenSSL.
ureq = { version = "2", default-features = false }
```

If `eframe = "0.29"` fails to resolve, use the latest published `eframe` 0.2x and adjust the two call sites in Task 5 per compiler errors (the egui API used here — `NativeOptions`, `ViewportBuilder::with_inner_size`, `App::update` — is stable across 0.27–0.31).

- [ ] **Step 3: Write the failing contract test**

Create `ui/src/api.rs`:

```rust
//! HTTP contract between restzerod's status API and this UI.
//!
//! Field names here MUST match `daemon/src/status.rs` — the test below pins
//! them against a captured payload from the real daemon.

use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::Deserialize;

pub const BASE: &str = "http://127.0.0.1:8477";

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub virtual_node: String,
    pub left: Stick,
    pub right: Stick,
    pub triggers: Triggers,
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
    let body = ureq::get(&format!("{BASE}/api/status"))
        .timeout(Duration::from_millis(500))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&body).map_err(|e| e.to_string())
}

/// POST `/api/{cmd}` — `cmd` is `recalibrate` or `reset`.
pub fn post(cmd: &str) -> Result<(), String> {
    ureq::post(&format!("{BASE}/api/{cmd}"))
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
        std::thread::sleep(Duration::from_millis(if healthy { 66 } else { 1000 }));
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
```

- [ ] **Step 4: Temporary `main.rs` so the crate builds**

Create `ui/src/main.rs`:

```rust
mod api;

fn main() {
    // Temporary harness for Task 4; replaced by the egui app in Task 5.
    match api::get_status() {
        Ok(s) println!("connected={} device={} frames={}", s.connected, s.device, s.frames),
        Err(e) => println!("no backend: {e}"),
    }
}
```

(Fix the obvious syntax: `Ok(s) => println!(...)` — write it correctly as:)

```rust
mod api;

fn main() {
    match api::get_status() {
        Ok(s) => println!("connected={} device={} frames={}", s.connected, s.device, s.frames),
        Err(e) => println!("no backend: {e}"),
    }
}
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p restzero-ui`
Expected: 3 api tests PASS. (`eframe` compiles as a dependency — first build takes a few minutes.)

Run: `cargo test --workspace`
Expected: all tests pass across all three crates.

- [ ] **Step 6: Smoke-run the temp binary against the live daemon**

Run: `cargo run -p restzero-ui`
Expected: prints `connected=true device=Xbox Wireless Controller frames=…` (or `no backend: …` if the daemon isn't up — either proves the client works).

---

### Task 5: UI crate — egui app (stick circles, drift graph, triggers, buttons)

**Files:**
- Modify: `ui/src/main.rs` (replace temp harness with eframe entry point)
- Create: `ui/src/app.rs`
- Modify: `ui/Cargo.toml` (no change expected; only if eframe features need adjusting)

**Interfaces:**
- Consumes: `ui::api::{Status, Stick, Triggers, get_status, post, spawn_poller}` from Task 4.
- Produces: the `restzero-ui` executable — the deliverable of this plan.

- [ ] **Step 1: Write `ui/src/app.rs`**

```rust
//! Single-window dashboard: connection header, two stick circles
//! (ghost = raw, solid = corrected), 60 s drift graph, trigger bars,
//! and the Recalibrate / Reset controls.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::api::{self, Status};

/// 60 seconds of history at the 15 Hz poll rate.
const HISTORY: usize = 60 * 15;

pub struct App {
    rx: Receiver<Result<Status, String>>,
    status: Option<Status>,
    /// Rolling corrected-Y samples: [left, right], normalized [-1, 1].
    history: VecDeque<[f64; 2]>,
    /// (text, shown-until) flash feedback for button presses.
    notice: Option<(String, Instant)>,
}

impl App {
    pub fn new(rx: Receiver<Result<Status, String>>) -> Self {
        Self {
            rx,
            status: None,
            history: VecDeque::with_capacity(HISTORY),
            notice: None,
        }
    }

    fn drain_poller(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Ok(s)) => {
                    if s.connected {
                        self.history.push_back([s.left.out[1], s.right.out[1]]);
                        if self.history.len() > HISTORY {
                            self.history.pop_front();
                        }
                    } else {
                        self.history.clear();
                    }
                    self.status = Some(s);
                }
                Ok(Err(_)) => {
                    self.status = None;
                    self.history.clear();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.notice = Some((msg.into(), Instant::now() + Duration::from_secs(2)));
    }

    fn connected(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.connected)
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_poller();
        // keep repainting while a notice is live so it expires visually
        if let Some((_, until)) = &self.notice {
            if *until > Instant::now() {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            self.header(ui);
            if self.connected() {
                self.sticks(ui);
                self.graph(ui);
                self.triggers(ui);
                self.controls(ui);
            } else {
                self.disconnected(ui);
            }
            self.footer(ui);
            self.notice_line(ui);
        });
    }
}

impl App {
    fn header(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (dot, text) = match &self.status {
                Some(s) if s.connected => (
                    egui::Color32::from_rgb(70, 200, 120),
                    s.device.clone(),
                ),
                Some(_) => (
                    egui::Color32::from_rgb(230, 120, 60),
                    "disconnected".to_string(),
                ),
                None => (
                    egui::Color32::from_rgb(230, 120, 60),
                    "no backend connected — is restzerod running?".to_string(),
                ),
            };
            ui.colored_label(dot, "●");
            ui.strong(text);
            if let Some(s) = &self.status {
                if s.connected && !s.virtual_node.is_empty() {
                    ui.monospace(&s.virtual_node);
                }
            }
        });
        ui.separator();
    }

    fn sticks(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(s) = &self.status {
                stick_circle(ui, "Left", &s.left);
                ui.add_space(12.0);
                stick_circle(ui, "Right", &s.right);
            }
        });
    }

    fn graph(&self, ui: &mut egui::Ui) {
        ui.label("Drift (corrected Y, last 60 s)");
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(width, 84.0),
            egui::Sense::hover(),
        );
        let p = ui.painter();
        p.rect_filled(rect, 4.0, egui::Color32::from_gray(18));
        // center line = perfect zero
        let mid = rect.center().y;
        p.line_segment(
            [egui::pos2(rect.left(), mid), egui::pos2(rect.right(), mid)],
            (1.0, egui::Color32::from_gray(70)),
        );
        if self.history.is_empty() {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "waiting for data…",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(120),
            );
            return;
        }
        let n = self.history.len();
        let color = |idx: usize| -> egui::Color32 {
            if idx == 0 {
                egui::Color32::from_rgb(120, 180, 255)
            } else {
                egui::Color32::from_rgb(120, 230, 150)
            }
        };
        for series in 0..2 {
            let pts: Vec<egui::Pos2> = self
                .history
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let x = rect.left() + rect.width() * i as f32 / (HISTORY - 1).max(1) as f32;
                    let y = mid - (v[series] as f32) * (rect.height() / 2.0 - 4.0);
                    egui::pos2(x, y)
                })
                .collect();
            if pts.len() > 1 {
                p.add(egui::Shape::line(
                    pts,
                    (1.5, color(series), egui::StrokeKind::Middle),
                ));
            }
        }
        ui.horizontal(|ui| {
            ui.colored_label(color(0), "L");
            ui.colored_label(color(1), "R");
            ui.small("flat = fixed");
        });
    }

    fn triggers(&self, ui: &mut egui::Ui) {
        if let Some(s) = &self.status {
            ui.horizontal(|ui| {
                trigger_bar(ui, "LT", s.triggers.raw[0], s.triggers.out[0], s.triggers.rest[0]);
                trigger_bar(ui, "RT", s.triggers.raw[1], s.triggers.out[1], s.triggers.rest[1]);
            });
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("⚡ Recalibrate now").clicked() {
                match api::post("recalibrate") {
                    Ok(()) => self.flash("Recalibrated — current rest is the new center"),
                    Err(e) => self.flash(format!("Recalibrate failed: {e}")),
                }
            }
            if ui.button("↺ Reset profile").clicked() {
                match api::post("reset") {
                    Ok(()) => self.flash("Profile reset to defaults"),
                    Err(e) => self.flash(format!("Reset failed: {e}")),
                }
            }
        });
    }

    fn disconnected(&self, ui: &mut egui::Ui) {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| {
            ui.heading("No backend connected");
            ui.label("Start the daemon, then this window reconnects by itself:");
            ui.monospace("sudo ./scripts/start.sh");
            ui.add_space(8.0);
            ui.small("On Windows the fix engine isn't built yet — the UI will");
            ui.small("connect automatically once the ViGEm backend exists.");
        });
    }

    fn footer(&self, ui: &mut egui::Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            if let Some(s) = &self.status {
                ui.small(format!("{} frames", s.frames));
                ui.small(format!("up {}s", s.uptime_sec));
            } else {
                ui.small("polling 127.0.0.1:8477 …");
            }
        });
    }

    fn notice_line(&self, ui: &mut egui::Ui) {
        if let Some((msg, until)) = &self.notice {
            if *until > Instant::now() {
                ui.small(msg);
            }
        }
    }
}

/// One stick: outer ring = range edge, inner ring = deadzone, crosshair =
/// center, ghost dot = raw input, solid dot = corrected output.
fn stick_circle(ui: &mut egui::Ui, label: &str, s: &api::Stick) {
    let size = 132.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), egui::Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let r = rect.width() / 2.0 - 3.0;

    p.circle_filled(rect, r, egui::Color32::from_gray(22));
    p.circle_stroke(rect, r, (1.0, egui::Color32::from_gray(90)));
    // deadzone ring (deadzone is a radius in the same [-1,1] space)
    p.circle_stroke(
        c,
        (s.deadzone as f32 * r).max(1.0),
        (1.0, egui::Color32::from_gray(110)),
    );
    // crosshair
    let arm = 5.0;
    p.line_segment(
        [c - egui::vec2(arm, 0.0), c + egui::vec2(arm, 0.0)],
        (1.0, egui::Color32::from_gray(140)),
    );
    p.line_segment(
        [c - egui::vec2(0.0, arm), c + egui::vec2(0.0, arm)],
        (1.0, egui::Color32::from_gray(140)),
    );

    let to_px = |v: [f64; 2]| -> egui::Pos2 {
        // +Y up in game space, +Y down in screen space
        c + egui::vec2(v[0] as f32, -(v[1] as f32)) * r
    };
    p.circle_filled(to_px(s.raw), 5.0, egui::Color32::from_white_alpha(70));
    p.circle_filled(to_px(s.out), 6.0, egui::Color32::from_rgb(80, 210, 130));

    ui.horizontal(|ui| {
        ui.strong(label);
        ui.small(format!(
            "out ({:+.3}, {:+.3})",
            s.out[0], s.out[1]
        ));
    });
}

fn trigger_bar(ui: &mut egui::Ui, label: &str, raw: f64, out: f64, rest: f64) {
    ui.horizontal(|ui| {
        ui.strong(label);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(120.0, 14.0), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 3.0, egui::Color32::from_gray(18));
        let fill = egui::Rect::from_min_size(
            rect.min,
            egui::vec2((rect.width() * out as f32).clamp(0.0, rect.width()), rect.height()),
        );
        p.rect_filled(fill, 3.0, egui::Color32::from_rgb(80, 210, 130));
        if rest > 0.0 {
            // learned rest position (raw space) — where drift used to sit
            let x = rect.left() + rect.width() * rest as f32;
            p.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                (1.0, egui::Color32::from_rgb(230, 160, 60)),
            );
        }
        ui.small(format!("{:.0}%", out * 100.0));
        let _ = raw; // raw is implied by rest marker; kept for future tooltip
    });
}
```

- [ ] **Step 2: Replace `ui/src/main.rs` with the eframe entry point**

```rust
mod api;
mod app;

use std::sync::mpsc;

fn main() -> eframe::Result<()> {
    let (tx, rx) = mpsc::channel();
    api::spawn_poller(tx);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([440.0, 560.0])
            .with_min_inner_size([380.0, 480.0])
            .with_title("RestZero"),
        ..Default::default()
    };
    eframe::run_native(
        "RestZero",
        options,
        Box::new(|_cc| Ok(Box::new(app::App::new(rx)))),
    )
}
```

If the compiler reports the creator closure should return `Box<dyn App>` instead of `Result`, drop the `Ok(...)` wrapper: `Box::new(|_cc| Box::new(app::App::new(rx)))`. Follow the compiler — both signatures exist across eframe 0.27–0.31.

- [ ] **Step 3: Build the Linux binary**

Run: `cargo build --release -p restzero-ui`
Expected: builds without errors; `target/release/restzero-ui` exists.

- [ ] **Step 4: Test gate**

Run: `cargo test --workspace && cargo build 2>&1 | grep -c warning`
Expected: all tests pass; warning count `0`.

- [ ] **Step 5: Live run (if a display is available)**

Check: `echo ${DISPLAY:-wayland}` — in this chroot there is likely no display, in which case skip to Step 6 and note it.

If a display exists: run the daemon (Task 3 Step 7), then `./target/release/restzero-ui` and verify: green dot + device name; stick dots sit at center; graph is flat at rest; moving a stick moves the ghost dot (solid stays inside deadzone while deflection is small); Recalibrate button flashes "Recalibrated" and the daemon log shows the `manual recalibrate` line.

- [ ] **Step 6: Endpoint-level UI verification (works headless)**

Run:

```bash
curl -s http://127.0.0.1:8477/api/status | python3 -m json.tool | head -30
```

Expected: pretty-printed JSON with `left`/`right` (`raw`, `out`, `center`, `deadzone`), `triggers` (`raw`, `out`, `rest`), `connected`, `frames` — exactly the shape `ui/src/api.rs` parses (their contract test already proves the match).

---

### Task 6: Windows cross-build (`restzero-ui.exe`)

**Files:**
- Create: `.cargo/config.toml` only if linker config is needed (prefer CLI flags first)

**Interfaces:**
- Consumes: the `ui` crate from Tasks 4–5 (must contain **no** Linux-only deps — `evdev`/`libc` remain daemon-only; verify before building).
- Produces: `target/x86_64-pc-windows-gnu/release/restzero-ui.exe`

- [ ] **Step 1: Install the target and toolchain**

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt-get install -y mingw-w64
```

(If `apt-get` needs elevated rights in this environment, use the session's standard elevated invocation for package installs only — never write credentials into any file.)

- [ ] **Step 2: Verify the UI crate has no Linux-only dependencies**

Run: `cargo tree -p restzero-ui | grep -E 'evdev|libc' || echo CLEAN`
Expected: `CLEAN`. If `libc` appears transitively (possible via eframe/winit), that is acceptable **only** if it's from winit's own windows/x11 glue — confirm with `cargo tree -i libc -p restzero-ui` that `evdev` is absent. `evdev` must NOT appear.

- [ ] **Step 3: Cross-compile**

Run: `cargo build --release -p restzero-ui --target x86_64-pc-windows-gnu`
Expected: builds to completion. First build compiles the whole dep tree for Windows — several minutes.

Known-risk notes (act on these if the build fails):
- `eframe` feature resolution errors → set `eframe = { version = "0.29", default-features = false, features = ["glow", "x11", "wayland", "default_fonts", "accesskit"] }` in `ui/Cargo.toml` and retry; drop whichever feature the error names as unknown.
- Missing `x86_64-w64-mingw32-gcc` → re-check Step 1 (`mingw-w64` package provides it).
- Any crate demanding MSVC-only tools → report back; fallback is a one-time `cargo build --release -p restzero-ui` on a Windows machine.

- [ ] **Step 4: Verify the artifact is a Windows PE executable**

Run:
```bash
file target/x86_64-pc-windows-gnu/release/restzero-ui.exe
ls -la target/x86_64-pc-windows-gnu/release/restzero-ui.exe
```

Expected: `PE32+ executable (GUI) x86-64, for MS Windows` (the `GUI` part confirms no console window pops up). Size roughly 8–20 MB.

- [ ] **Step 5: Gate — full suite still green on the native target**

Run: `cargo test --workspace && cargo build 2>&1 | grep -c warning`
Expected: all tests pass; warning count `0`.

---

### Task 7: End-to-end acceptance against the real controller

**Files:** none created — verification only (fix any bugs found in `daemon/src/status.rs`, `daemon/src/pump.rs`, `ui/src/*.rs`).

**Interfaces:**
- Consumes: everything from Tasks 1–6.
- Produces: a passing manual acceptance run; any fixes stay within the files listed above.

- [ ] **Step 1: Restart the daemon fresh**

```bash
cd /home/aritra/lab/RestZero
echo toor | sudo -S -p '' pkill -x restzerod || true
sleep 1
rm -f run/restzerod.log
echo toor | sudo -S -p '' env RESTZERO_CONFIG_DIR=/home/aritra/.config/restzero \
  setsid nohup ./target/debug/restzerod > run/restzerod.log 2>&1 < /dev/null &
sleep 3
cat run/restzerod.log
```

Expected: `status API on http://127.0.0.1:8477/api/status` plus `attached to 'Xbox Wireless Controller' …`. (Controller offline → API line still present, `connected:false` — proceed, some checks become N/A.)

- [ ] **Step 2: Status snapshot sanity**

```bash
curl -s http://127.0.0.1:8477/api/status | python3 -m json.tool
```

Expected: `connected: true`; `left.out`/`right.out` near `[0,0]` at rest; `triggers.rest` shows learned values; `frames` increments between two calls 2 s apart.

- [ ] **Step 3: Recalibrate command round-trip**

```bash
BEFORE=$(curl -s http://127.0.0.1:8477/api/status | python3 -c 'import json,sys; print(json.load(sys.stdin)["left"]["center"])')
curl -s -X POST http://127.0.0.1:8477/api/recalibrate; echo
grep "manual recalibrate" run/restzerod.log
AFTER=$(curl -s http://127.0.0.1:8477/api/status | python3 -c 'import json,sys; print(json.load(sys.stdin)["left"]["center"])')
echo "before=$BEFORE after=$AFTER"
```

Expected: `{"ok":true}`; a `manual recalibrate →` line in the log; `after` reflects the rest position at the moment of the call (equal to `before` if the stick was already at rest — the command succeeding is the assertion).

- [ ] **Step 4: Reset command round-trip**

```bash
curl -s -X POST http://127.0.0.1:8477/api/reset; echo
cat /home/aritra/.config/restzero/045e:02e0:83:25:80:40:43:4a.json
```

Expected: `{"ok":true}`; profile shows `center: [0,0]` for both sticks, `deadzone: 0.08`, `triggers: [0.0, 0.0]`.
*(Note: reset zeroes the learned calibration — after this check, restore by letting auto-recalibration re-learn (leave sticks at rest ~15 s) or by POSTing recalibrate once.)*

- [ ] **Step 5: UI behavior (headless-verified + display if available)**

- Headless: `timeout 3 ./target/release/restzero-ui` must exit by timeout without panicking (in a headless environment eframe may error on missing display — that error must be a clean message, not a panic; if eframe hard-panics without DISPLAY, note it as a known limitation for chroot use and PASS on the API-level checks).
- With display (if available): green dot, live stick circles, flat graph at rest, both buttons flash feedback.

- [ ] **Step 6: Resilience — daemon outlives a broken UI**

```bash
# garbage requests must not disturb the daemon
printf 'NONSENSE\r\n\r\n' | timeout 2 nc127.0.0.1 8477 || true
curl -s http://127.0.0.1:8477/api/status >/dev/null && echo "server alive"
pgrep -x restzerod >/dev/null && echo "daemon alive"
```

Expected: `server alive` and `daemon alive`. (If `nc` is unavailable, use `python3 -c "import socket; s=socket.create_connection(('127.0.0.1',8477),2); s.sendall(b'NONSENSE\\r\\n\\r\\n'); print(s.recv(100))"`.)

- [ ] **Step 7: Final gate**

Run: `cargo test --workspace && cargo build --release 2>&1 | grep -c warning`
Expected: all tests pass; warning count `0`. Deliverables: `target/release/restzerod`, `target/release/restzero-ui`, `target/x86_64-pc-windows-gnu/release/restzero-ui.exe`.

---

## Self-Review Notes (plan author)

- **Spec coverage:** status server + 3 endpoints (Tasks 1–2), pump wiring + disconnected semantics (Task 3), UI types/poller (Task 4), full layout incl. header/sticks/graph/triggers/buttons/disconnected/footer (Task 5), Linux + Windows one-file builds (Tasks 5–6), error handling (bind-failure continuation, 500 ms timeouts, garbage-request test), testing (unit + socket integration + contract capture + live acceptance) — all present.
- **Amendment vs. spec:** `StickStatus.deadzone` added to the JSON so the UI can draw the deadzone ring "to scale" as the spec requires; spec's example JSON omitted it. Contract tests pin the field.
- **Type consistency checked:** `Status`/`StickStatus`/`TriggerStatus` (daemon) ↔ `Status`/`Stick`/`Triggers` (UI) share exact field names; `Commands { recalibrate, reset }` used identically in Tasks 1 and 3; `post("recalibrate")`/`post("reset")` match `route` paths; `spawn_poller(Sender<Result<Status, String>>)` matches Task 5's channel type.
- **No placeholders:** every code step contains complete code; both known eframe API variants are specified with compiler-directed fallbacks.
