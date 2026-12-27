<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-0f2159ef6ccd4471
-->

# RestZero UI — Design Spec

**Date:** 2026-12-24
**Status:** Approved (design discussed in-session; awaiting spec review)

## Goal

A small, native, cross-platform viewer/control app for RestZero, compiled to **one self-contained file per OS**:

- Linux: `restzero-ui` (run directly)
- Windows: `restzero-ui.exe` (double-click)

No browser, no installer, no runtime dependencies. The UI is a **stateless viewer** — the daemon (`restzerod`) remains the sole owner of the fix; closing the UI changes nothing.

## Non-goals

- Android UI (deferred; daemon already fixes input system-wide on the current device).
- Windows fix backend (ViGEmBus) — later phase. The Windows build opens and reports **"no backend connected"** until then.
- Network exposure: the status server binds `127.0.0.1` only.

## Architecture

```
restzerod (root, always running)              restzero-ui (user-opened)
  ├─ grab → correct → uinput      127.0.0.1   ├─ polls GET /api/status ~15 Hz
  └─ status server :8477  ──────────────────▶ ├─ stick circles (raw vs corrected)
       GET  /api/status                       ├─ drift graph (rolling ~60 s)
       POST /api/recalibrate  ◀────────────── ├─ trigger bars + learned rest values
       POST /api/reset                        └─ buttons: Recalibrate now / Reset profile
```

- **One API, two backends (now and later):** the UI speaks plain HTTP+JSON to `127.0.0.1:8477`. The Linux daemon serves it today; the future Windows backend serves the identical contract, so **the UI source is 100% shared** between OSes.

## Components

### 1. Daemon status server (`daemon/src/status.rs`)

- Thread spawned by `main.rs` when not in `--dry-run` (and in dry-run too, if trivial — decision: spawn always).
- `std::net::TcpListener` on `127.0.0.1:8477` — no framework, minimal hand-rolled HTTP/1.1 (GET/POST, Content-Length, closeConnection). Requests are tiny and local; correctness over features.
- Shared state: `Arc<Mutex<PumpStats + control flags>>` (the pump already maintains `PumpStats`; add trigger rest values + connected flag).
- **Endpoints:**
  - `GET /api/status` → JSON:
    ```json
    {
      "connected": true,
      "device": "Xbox Wireless Controller",
      "virtual_node": "/dev/input/event6",
      "left":  { "raw": [x,y], "out": [x,y], "center": [x,y] },
      "right": { "raw": [x,y], "out": [x,y], "center": [x,y] },
      "triggers": { "raw": [lt,rt], "out": [lt,rt], "rest": [lt,rt] },
      "frames": 12345,
      "uptime_sec": 60
    }
    ```
    All stick values normalized `[-1,1]`; triggers deflection `[0,1]`.
  - `POST /api/recalibrate` → force-commit current rest as center (bypasses sampler timing once); returns `{"ok":true}`.
  - `POST /api/reset` → restore profile centers/deadzones/triggers to defaults, persist, apply live.
- Error behavior: daemon never crashes on UI errors; bad requests get `400`/`404`, server keeps running. If the port is busy (stale instance), log once and continue without the server — the fix must not depend on the UI.

### 2. UI app (`ui/` workspace member)

- **Deps:** `eframe`/`egui` + `ureq` (blocking HTTP, tiny) polled on a background thread; UI thread renders latest snapshot at native repaint rate.
- **Layout (single window, ~440×560):**
  - Header: connection dot (green/red) + device name + virtual node.
  - Two stick circles side by side: ghost dot = raw, solid dot = corrected output, center crosshair, deadzone ring drawn to scale.
  - Drift graph: rolling 60 s line of right-stick (and left) corrected-Y — the "is my drift fixed" at-a-glance view.
  - Trigger bars (LT/RT) with learned rest marked.
  - Buttons: **Recalibrate now**, **Reset profile**.
  - Status footer: frames count, uptime.
- **Disconnected state:** grayed panels + "No backend connected — is restzerod running?" (this is the normal state on Windows today).
- **Polling:** 15 Hz `GET /api/status` on a worker thread; POSTs from button handlers. Any HTTP failure ⇒ UI flips to disconnected, keeps retrying (never hangs, never panics).

### 3. Build & layout

```
core/     unchanged
daemon/   + src/status.rs (server), + shared-state plumbing in pump/main
ui/       + Cargo.toml, + src/main.rs, + src/app.rs (egui), + src/api.rs (HTTP types)
```

- **Linux:** `cargo build --release -p restzero-ui` → `target/release/restzero-ui`.
- **Windows:** cross-compile from this chroot via `x86_64-pc-windows-gnu` + mingw-w64; UI crate must stay free of Linux-only deps (`evdev`, `libc` stay daemon-only). Fallback if cross-compiling fails: one-time `cargo build --release -p restzero-ui` on a Windows machine.
- Release profile: existing workspace settings (lto + strip).

## Error handling

- Status server: never propagates errors into the pump; all failures logged to stderr only.
- UI: every network call has a short timeout (500 ms); failure ⇒ disconnected UI state, auto-retry. Buttons show brief "done"/"failed" feedback.
- JSON parsing failure ⇒ treat as disconnected (forward-compat: unknown fields ignored).

## Testing

- **daemon:** unit tests for request parsing/routing (raw socket-level handler tests without binding), JSON shape snapshot test, `recalibrate`/`reset` effect on a test `PumpStats`.
- **core:** untouched (51 tests stay green).
- **ui:** pure render logic kept thin; API types round-trip tested. Manual live verification against the real controller (stick circles track, graph flat at rest, buttons work).
- **Windows:** verify the produced file is a valid PE (`file` command / header check); runtime test deferred to a Windows machine.

## Future (out of scope here)

- Windows ViGEmBus backend serving the same API.
- Android: same API could feed a phone page later.
