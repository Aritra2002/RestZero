<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-2d82c8b9892b4a0f
-->

# RestZero Windows backend (`restzerod-win.exe`) — Design Spec

**Date:** 2026-12-24
**Status:** Approved in-session (design presented; user approved "Yes, build it")

## Goal

A Windows fix engine that makes RestZero system-wide on Windows: read the
physical controller via **XInput**, apply the existing calibration core, and
output a corrected **virtual Xbox 360 pad via ViGEmBus** so all games see
clean input. Cross-compiled from this Linux chroot to a single
`restzerod-win.exe` (no installers, no runtime deps beyond the ViGEmBus driver).

## Non-goals (v1)

- Rumble/feedback pass-through (ViGEm notification API — later).
- Xbox guide button (XInput's `XINPUT_STATE` doesn't report it; keystroke
  API later).
- Multiple simultaneous physical pads: v1 tracks the first connected
  non-virtual XInput slot (documented).
- Android (unchanged).

## Architecture

```
restzerod-win.exe (Windows)                          restzero-ui.exe (unchanged)
  poll XInputGetState @5 ms (skip virtual slot)
    → normalize [-1,1] (AxisRange)
    → recenter (StickCal) + radial deadzone       127.0.0.1:8477
    → trigger rest correction (TriggerCal)   ──── GET  /api/status
    → AutoSampler rest-state machine              POST /api/recalibrate
    → XGamepad → ViGEmBus virtual X360 pad ──▶    POST /api/reset
       (games see the corrected pad)
```

- **Same `core` crate** as Linux: calibration, deadzone, autosample,
  rest detection, trigger calibration, profiles — all already unit-tested.
- **Same status API**: `status.rs` moves from `daemon/` into `core/`
  (`restzero_core::status`) so both daemons serve the identical contract.
  The existing UI binary connects with zero changes.
- **Same profile JSON**; key is `xinput:slot{N}` because XInput exposes no
  serial/MAC. Config dir on Windows: `%APPDATA%\restzero` (or
  `RESTZERO_CONFIG_DIR` override), matching `profile::default_dir()`.

## Components

### 1. Refactor: `status.rs` → core

- Move `daemon/src/status.rs` (types, `Shared`, `route`, `serve_connection`,
  `spawn`, 9 tests) to `core/src/status.rs`; `pub mod status;` in
  `core/src/lib.rs`.
- `daemon/src/main.rs`: `mod status;` → `pub use restzero_core::status;`
  (keeps `crate::status::…` paths working in `main.rs`/`pump.rs`).
- No behavior change; gates: `cargo test --workspace` green, 0 warnings.

### 2. `profile::default_dir()` Windows branch

- `cfg(windows)`: `%APPDATA%\restzero` (fall back to `HOME`/`.` if unset).
- `RESTZERO_CONFIG_DIR` override keeps priority on all platforms.

### 3. New workspace crate `restzerod-win`

```
restzerod-win/
  Cargo.toml     name = "restzerod-win", [[bin]] name = "restzerod"
  src/
    main.rs      cfg(windows) real entry; cfg(not(windows)) prints a notice
    pipeline.rs  platform-agnostic correction — PURE, tested on Linux
    xinput.rs    cfg(windows): XInputGetState polling, slot discovery
    pad.rs       cfg(windows): ViGEmBus client + X360 target wrapper
```

- Dependencies: `restzero-core`, `ctrlc`, `serde_json` — plus
  `vigem-client = "0.1"` and `winapi = { version = "0.3", features = ["xinput", …] }`
  under `[target.'cfg(windows)'.dependencies]` so **Linux builds/tests skip
  them entirely** (workspace stays green here).

### 4. `pipeline.rs` (the testable heart)

`Pipeline` struct owns: two `Stick`-equivalent states (cal + deadzone +
sampler), two `TriggerCal`, current `Profile`, `PumpStats`-like status.

- `push(raw: RawPadState, now_ms) -> CorrectedPadState` where
  `RawPadState { thumb_lx: i16, thumb_ly: i16, thumb_rx: i16, thumb_ry: i16,
  lt: u8, rt: u8, buttons: u16 }` (exact XInput shapes, so glue is a
  transmute-free copy).
- Normalization: sticks `AxisRange::new(-32768.0, 32767.0)`;
  triggers deflection `/255`.
- Same rules as the Linux pump: buttons/triggers-as-held gate the sampler;
  trigger rest learned while released; commits persist the profile.
- Commands: `force_recenter()` / `reset_profile()` — same semantics as
  `pump.rs` (manual recalibrate commits current rest as center; reset
  restores defaults and persists).
- Unit tests (run on Linux): recenter math, deadzone, trigger rest
  correction, sampler gating by trigger-held, command effects, profile
  round-trip, **virtual-slot exclusion is glue-side but the
  "which slot" decision function is pure and tested**.

### 5. `xinput.rs` + `pad.rs` (Windows glue, cfg-gated)

- `xinput.rs`: `poll_slot(index) -> Option<RawPadState>` via
  `XInputGetState`; `find_physical(virtual_index)` scans slots 0..3,
  **skipping the ViGEm pad's user index** (returned by
  `target.get_user_index()`) — prevents the engine from correcting its own
  output (feedback loop). Falls back to "last known index if still
  connected" for stability.
- `pad.rs`: `VirtualPad::new()` → `Client::connect()` (maps `BusNotFound`
  to a friendly "install the ViGEmBus driver" error), `Xbox360Wired`
  plugin + `wait_ready`, `update(&XGamepad)`; `user_index()` for exclusion.
- Poll loop: 5 ms tick; physical state change (or 100 ms heartbeat) →
  `target.update()`; status published at 15 Hz; `ctrlc` saves the profile.
- Disconnect handling: physical gone → keep virtual pad plugged, publish
  `connected: false`, keep polling (reconnect is automatic).

## Error handling

- ViGEmBus missing → clear stderr message + exit code 1 (never a panic).
- XInput slot flaps → loop tolerates `ERROR_DEVICE_NOT_CONNECTED`.
- Status server failures → identical to Linux (log once, fix continues).
- Profile I/O errors → logged, never fatal.

## Testing

- **core + pipeline**: all unit tests run on Linux (target-independent
  code). Workspace gates: `cargo test --workspace`, 0 warnings.
- **cfg(windows) glue**: compile-verified only via cross-build; reviewed
  for API correctness against `vigem-client` docs (runtime test happens on
  the user's Windows machine).
- **Cross-build**: `cargo build --release -p restzerod-win --target
  x86_64-pc-windows-gnu` → valid PE32+ (MZ/PE header check, `GUI` not
  required — this is a console-subsystem daemon, console output is wanted).
- **End-to-end on Windows (user)**: install ViGEmBus → run `restzerod-win.exe`
  → run `restzero-ui.exe` → green dot, sticks correct, drift graph flat.

## Deliverables

1. `target/release/restzerod` — Linux daemon (unchanged behavior, status
   module now from core).
2. `target/x86_64-pc-windows-gnu/release/restzerod-win.exe` — Windows daemon.
3. `restzero-ui.exe` — already built; connects to either daemon.
4. Windows setup instructions (ViGEmBus link, run order).
