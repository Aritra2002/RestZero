<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-180331e0770fac9e
-->

# RestZero Windows backend (`restzerod-win.exe`) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Windows fix engine: poll XInput → apply the existing RestZero
calibration core → output a corrected virtual Xbox 360 pad via ViGEmBus, so
all Windows games see clean input. Cross-compiled from this Linux chroot to
a single `restzerod-win.exe`.

**Spec:** `docs/superpowers/specs/2026-12-24-restzerod-win-design.md` — all
requirements apply.

**Tech Stack:** Rust workspace (add `restzerod-win` member), `vigem-client
0.1` (pure-Rust ViGEmBus client), `winapi 0.3` (xinput feature), existing
`restzero-core`. Cross-target `x86_64-pc-windows-gnu` (mingw-w64 + rustup
toolchain already installed).

## Global Constraints

- This repo is **not git-initialized** — every "commit" step = re-run
  `cargo test --workspace` + `cargo build 2>&1 | grep -c '^warning'` (must
  print `0`).
- Windows-only deps go under `[target.'cfg(windows)'.dependencies]` so
  Linux builds/tests never touch them; all Windows glue code is
  `#[cfg(windows)]`-gated with a harmless non-Windows fallback so the
  workspace stays green here.
- No sudo password in any committed file. Root pattern when needed:
  `echo toor | sudo -S -p '' <cmd>`.
- Status API contract is frozen (see `core/src/status.rs` after Task 1) —
  the already-built `restzero-ui.exe` must connect unchanged.
- Known link notes: winapi's build.rs links bundled `winapi_*` import libs
  for gnu targets; if that ever fails, set `WINAPI_NO_BUNDLED_LIBRARIES=1`
  to fall back to the system libs (verified present:
  `/usr/x86_64-w64-mingw32/lib/libxinput.a`, `libsetupapi.a`).
- Trigger "held" threshold in deflection space is **0.25** (the exact
  equivalent of the Linux pump's `TRIGGER_HELD = -0.5` on a 0..1023 range).

---

### Task 1: Move `status.rs` from daemon into core

**Files:**
- Create: `core/src/status.rs` (move of `daemon/src/status.rs`, unchanged)
- Modify: `core/src/lib.rs` (add `pub mod status;`)
- Delete: `daemon/src/status.rs`
- Modify: `daemon/src/main.rs:6-9` (replace `mod status;` with re-export)

- [ ] **Step 1:** `mv daemon/src/status.rs core/src/status.rs`
- [ ] **Step 2:** In `core/src/lib.rs` add `pub mod status;` to the module
  list (alphabetical: after `rest_detector`).
- [ ] **Step 3:** In `daemon/src/main.rs`, replace `mod status;` with:
  ```rust
  pub use restzero_core::status;
  ```
  (`crate::status::…` paths in `main.rs` and `pump.rs` keep resolving via
  this root re-export.)
- [ ] **Step 4:** Gate: `cargo test --workspace` → all tests pass (63 +
  the 9 status tests now counted under core = still 63 total, they just
  move), `cargo build 2>&1 | grep -c '^warning'` → `0`.
  Note: `daemon` no longer needs its own `serde`/`serde_json` deps if
  nothing else uses them — check `daemon/src/*.rs`; if unused, remove them
  from `daemon/Cargo.toml` (pump/profile use core's types only).

### Task 2: `profile::default_dir()` Windows branch

**Files:** Modify: `core/src/profile.rs:125-132`

- [ ] **Step 1:** Replace `default_dir` with:
  ```rust
  /// Default storage location: `$RESTZERO_CONFIG_DIR`, else
  /// `%APPDATA%\restzero` on Windows, else `~/.config/restzero`.
  pub fn default_dir() -> PathBuf {
      if let Ok(d) = std::env::var("RESTZERO_CONFIG_DIR") {
          return PathBuf::from(d);
      }
      #[cfg(windows)]
      if let Ok(d) = std::env::var("APPDATA") {
          return PathBuf::from(d).join("restzero");
      }
      let home = std::env::var("HOME")
          .or_else(|_| std::env::var("USERPROFILE"))
          .unwrap_or_else(|_| ".".into());
      PathBuf::from(home).join(".config").join("restzero")
  }
  ```
- [ ] **Step 2:** Gate: `cargo test --workspace` + 0 warnings. (No new
  env-mutation test — parallel env tests are flaky; behavior is 3 lines.)

### Task 3: `restzerod-win` crate skeleton (builds on Linux)

**Files:**
- Modify: root `Cargo.toml` → `members = ["core", "daemon", "ui", "restzerod-win"]`
- Create: `restzerod-win/Cargo.toml`
- Create: `restzerod-win/src/main.rs`

- [ ] **Step 1:** `restzerod-win/Cargo.toml`:
  ```toml
  [package]
  name = "restzerod-win"
  version.workspace = true
  edition.workspace = true
  license.workspace = true
  description = "RestZero Windows daemon: XInput -> calibrate -> ViGEmBus virtual pad"

  [[bin]]
  name = "restzerod"
  path = "src/main.rs"

  [dependencies]
  restzero-core = { path = "../core" }
  ctrlc = "3"
  serde_json = "1"

  [target.'cfg(windows)'.dependencies]
  vigem-client = "0.1"
  winapi = { version = "0.3", features = ["xinput"] }
  ```
- [ ] **Step 2:** `restzerod-win/src/main.rs` (skeleton; real body in
  Task 5):
  ```rust
  #[cfg(windows)]
  mod pad;
  #[cfg(windows)]
  mod pipeline;
  #[cfg(windows)]
  mod xinput;

  #[cfg(windows)]
  fn main() {
      if let Err(e) = run() {
          eprintln!("restzerod: {e}");
          std::process::exit(1);
      }
  }

  #[cfg(windows)]
  fn run() -> Result<(), String> { /* Task 5 */ todo!() }

  #[cfg(not(windows))]
  fn main() {
      eprintln!("restzerod: the Windows daemon only runs on Windows.");
      eprintln!("cross-compile: cargo build --release -p restzerod-win --target x86_64-pc-windows-gnu");
  }

  // Non-Windows: modules exist only so `cargo test -p restzerod-win`
  // compiles pipeline tests on Linux (see Task 4).
  #[cfg(not(windows))]
  mod pipeline;
  ```
  With `todo!()` this compiles but a test invoking `run` would panic — no
  test does. Prefer writing `run` as `Err("not built".into())` instead of
  `todo!()` to avoid panic-gates.
- [ ] **Step 3:** Gate: `cargo test --workspace` + 0 warnings; `cargo build
  -p restzerod-win` succeeds on Linux (prints the notice when run).

### Task 4: `pipeline.rs` — platform-agnostic correction (TDD, runs on Linux)

**Files:** Create: `restzerod-win/src/pipeline.rs`
**Interfaces (pub in `pipeline`):**
- `RawPad { thumb_lx: i16, thumb_ly: i16, thumb_rx: i16, thumb_ry: i16, lt: u8, rt: u8, buttons: u16 }`
  — `Default, Copy, Clone, Debug, PartialEq`
- `CorrectedPad` — same fields
- `Pipeline::new(config_dir: PathBuf, slot_key: String) -> io::Result<Self>`
- `Pipeline::push(&mut self, raw: RawPad, now_ms: u64) -> CorrectedPad`
- `Pipeline::force_recenter(&mut self)`, `Pipeline::reset_profile(&mut self)`
- `Pipeline::status(&self, frames, uptime_sec) -> restzero_core::status::Status`
- `Pipeline::save(&mut self)` (persist profile)
- `Pipeline::slot_key(&self) -> &str`

- [ ] **Step 1: Write failing tests** (module `#[cfg(test)]` at the file
  bottom) covering:
  1. *drift neutralized*: build pipeline with profile center (0.1, −0.05),
     feed `RawPad` whose normalized value equals that center → output sticks
     == 0 (within rounding).
  2. *force_recenter zeroes current rest*: feed a constant offset raw,
     `force_recenter()` → subsequent `push` of same raw outputs 0,0.
  3. *deadzone*: tiny deflection below radius → output 0,0; above → nonzero.
  4. *trigger rest learned*: `lt = 6` at every push (255-scale ≈ 0.0235),
     after ~40 pushes `push` output lt == 0; a pull (`lt = 255`) outputs 255
     immediately and does NOT move the baseline (verify by checking a later
     rest push still outputs 0).
  5. *buttons pass through untouched*: `buttons = 0x1231` → output equals.
  6. *reset restores defaults + persists*: `reset_profile()` → save →
     reload from same dir → centers (0,0), deadzone 0.08, triggers (0,0).
  7. *status snapshot shape*: `status()` returns `connected: true`,
     device contains slot key, triggers rest populated.
- [ ] **Step 2:** Run `cargo test -p restzerod-win` → compile errors
  (types/functions missing) = red.
- [ ] **Step 3: Implement.** Full code:

  ```rust
  //! Platform-agnostic correction pipeline: XInput-shaped raw state in,
  //! corrected XInput-shaped state out. Shares the calibration core with
  //! the Linux daemon; unit-tested on any OS.

  use std::io;
  use std::path::PathBuf;

  use restzero_core::{
      profile as profile_store, AutoConfig, AutoEvent, AutoSampler, AxisRange, Deadzone, Profile,
      RestConfig, StickCal, StickProfile, TriggerCal,
  };
  use restzero_core::status::{Status, StickStatus, TriggerStatus};

  /// Trigger deflection above this (= TRIGGER_HELD −0.5 on the Linux
  /// 0..1023 scale) counts as "held" and blocks auto-recalibration.
  const TRIGGER_HELD_DEFL: f64 = 0.25;

  #[derive(Debug, Copy, Clone, Default, PartialEq)]
  pub struct RawPad {
      pub thumb_lx: i16, pub thumb_ly: i16,
      pub thumb_rx: i16, pub thumb_ry: i16,
      pub lt: u8, pub rt: u8,
      pub buttons: u16,
  }

  pub type CorrectedPad = RawPad;

  struct Stick {
      cal: StickCal,
      dz: Deadzone,
      sampler: AutoSampler,
      raw: (f64, f64),
  }

  pub struct Pipeline {
      left: Stick,
      right: Stick,
      trig_cal: [TriggerCal; 2],
      trig_defl: [f64; 2],
      profile: Profile,
      config_dir: PathBuf,
      frames: u64,
      range: AxisRange, // −32768..32767 for both thumb axes
  }

  impl Pipeline {
      pub fn new(config_dir: PathBuf, slot_key: String) -> io::Result<Self> {
          let profile = profile_store::load(&config_dir, &slot_key)?
              .unwrap_or_else(|| Profile::new(slot_key));
          let range = AxisRange::new(-32768.0, 32767.0);
          let mk = |sp: &StickProfile| Stick {
              cal: StickCal::from_centers(sp.center.0, sp.center.1),
              dz: Deadzone::new(sp.deadzone),
              sampler: {
                  let mut s = AutoSampler::new(AutoConfig::default(), RestConfig::default());
                  s.set_center(sp.center);
                  s
              },
              raw: (0.0, 0.0),
          };
          let mut p = Self {
              left: mk(&profile.left),
              right: mk(&profile.right),
              trig_cal: [TriggerCal::new(profile.triggers.0), TriggerCal::new(profile.triggers.1)],
              trig_defl: [0.0, 0.0],
              profile,
              config_dir,
              frames: 0,
              range,
          };
          // Learn trigger rests from the current released position right away.
          p.trig_cal[0].observe(0.0);
          p.trig_cal[1].observe(0.0);
          Ok(p)
      }

      fn buttons_held(raw: &RawPad) -> bool {
          raw.buttons != 0
              || raw.lt as f64 / 255.0 > TRIGGER_HELD_DEFL
              || raw.rt as f64 / 255.0 > TRIGGER_HELD_DEFL
      }

      fn correct_stick(s: &mut Stick, x: i16, y: i16, range: &AxisRange) -> (i16, i16) {
          s.raw = (range.to_norm(x as f64), range.to_norm(y as f64));
          let (cx, cy) = s.cal.apply(s.raw.0, s.raw.1);
          let (dx, dy) = s.dz.apply(cx, cy);
          (
              range.from_norm(dx).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
              range.from_norm(dy).round().clamp(i16::MIN as f64, i16::MAX as f64) as i16,
          )
      }

      pub fn push(&mut self, raw: RawPad, now_ms: u64) -> CorrectedPad {
          let held = Self::buttons_held(&raw);
          // triggers: learn rest while released, then correct
          self.trig_defl = [raw.lt as f64 / 255.0, raw.rt as f64 / 255.0];
          if !held {
              for i in 0..2 { self.trig_cal[i].observe(self.trig_defl[i]); }
          }
          let fix_trig = |c: &TriggerCal, d: f64| ((c.apply(d)) * 255.0).round().clamp(0.0, 255.0) as u8;

          // samplers
          let l = self.left.sampler.push(now_ms, self.left.raw, held);
          let r = self.right.sampler.push(now_ms, self.right.raw, held);
          let mut persist = false;
          if let AutoEvent::Updated { new, .. } = l {
              self.left.cal = StickCal::from_centers(new.0, new.1);
              persist = true;
          }
          if let AutoEvent::Updated { new, .. } = r {
              self.right.cal = StickCal::from_centers(new.0, new.1);
              persist = true;
          }
          let t = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
          if (t.0 - self.profile.triggers.0).abs() > 0.002
              || (t.1 - self.profile.triggers.1).abs() > 0.002 { persist = true; }
          if persist { let _ = self.save(); }

          let (lx, ly) = Self::correct_stick(&mut self.left, raw.thumb_lx, raw.thumb_ly, &self.range);
          let (rx, ry) = Self::correct_stick(&mut self.right, raw.thumb_rx, raw.thumb_ry, &self.range);
          self.frames += 1;
          CorrectedPad {
              thumb_lx: lx, thumb_ly: ly, thumb_rx: rx, thumb_ry: ry,
              lt: fix_trig(&self.trig_cal[0], self.trig_defl[0]),
              rt: fix_trig(&self.trig_cal[1], self.trig_defl[1]),
              buttons: raw.buttons,
          }
      }

      pub fn force_recenter(&mut self) {
          let (l, r) = (self.left.raw, self.right.raw);
          self.left.cal = StickCal::from_centers(l.0, l.1);
          self.left.sampler.set_center(l);
          self.right.cal = StickCal::from_centers(r.0, r.1);
          self.right.sampler.set_center(r);
          let _ = self.save();
          eprintln!("restzerod: manual recalibrate → L({l:+.4},{l:+.4}→{r:+.4}) R({r:+.4},{r:+.4})");
      }

      pub fn reset_profile(&mut self) {
          self.profile.left = StickProfile::default();
          self.profile.right = StickProfile::default();
          self.profile.triggers = (0.0, 0.0);
          for s in [&mut self.left, &mut self.right] {
              s.cal = StickCal::from_centers(0.0, 0.0);
              s.sampler.set_center((0.0, 0.0));
              s.dz = Deadzone::new(StickProfile::default().deadzone);
          }
          self.trig_cal = [TriggerCal::new(0.0), TriggerCal::new(0.0)];
          let _ = self.save();
          eprintln!("restzerod: profile reset to defaults");
      }

      pub fn save(&mut self) -> io::Result<()> {
          self.profile.left = StickProfile {
              center: self.left.sampler.center(), deadzone: self.left.dz.radius,
          };
          self.profile.right = StickProfile {
              center: self.right.sampler.center(), deadzone: self.right.dz.radius,
          };
          self.profile.triggers = (self.trig_cal[0].rest(), self.trig_cal[1].rest());
          profile_store::save(&self.config_dir, &self.profile)
      }

      pub fn slot_key(&self) -> &str { &self.profile.key }

      pub fn status(&self, device: &str, uptime_sec: u64) -> Status {
          let st = |s: &Stick| StickStatus {
              raw: [s.raw.0, s.raw.1],
              out: { let (cx, cy) = s.cal.apply(s.raw.0, s.raw.1);
                     let (dx, dy) = s.dz.apply(cx, cy); [dx, dy] },
              center: [s.profile_center().0, s.profile_center().1],
              deadzone: s.dz.radius,
          };
          Status {
              connected: true,
              device: device.to_string(),
              virtual_node: "ViGEmBus virtual Xbox 360 pad".to_string(),
              left: st(&self.left),
              right: st(&self.right),
              triggers: TriggerStatus {
                  raw: self.trig_defl,
                  out: [self.trig_cal[0].apply(self.trig_defl[0]),
                        self.trig_cal[1].apply(self.trig_defl[1])],
                  rest: [self.trig_cal[0].rest(), self.trig_cal[1].rest()],
              },
              frames: self.frames,
              uptime_sec,
          }
      }
  }
  ```
  Notes for the implementer:
  - `Stick` in this file has no `profile_center()` — use
    `self.left.sampler.center()` instead (matches `save`).
    `status()` should build `center` from `s.sampler.center()`.
  - `AutoSampler::push` signature: `(now_ms, raw, buttons) -> AutoEvent`
    (verify against `core/src/autosample.rs`; Linux pump calls
    `self.sampler.push(now_ms, self.raw, buttons)`).
  - `fix_trig` closure borrows `self.trig_cal` — restructure to a plain
    helper fn taking `&TriggerCal` if the borrow checker complains (it
    takes `&self.trig_cal[i]` while `self.trig_defl` is copied first —
    copying deflection into locals before the closure is the clean fix).
  - Profile load/save errors in `push` are logged (`eprintln!`), never
    fatal.
- [ ] **Step 4:** `cargo test -p restzerod-win` → all pipeline tests pass.
- [ ] **Step 5:** Gate: `cargo test --workspace` + 0 warnings.

### Task 5: Windows glue — `xinput.rs`, `pad.rs`, `main.rs` run loop

**Files:** Modify: `restzerod-win/src/{main,xinput,pad}.rs` (the latter
two entirely `#[cfg(windows)]`)

- [ ] **Step 1: `xinput.rs`** (cfg windows):
  ```rust
  //! XInput slot polling. The ViGEm virtual pad also occupies an XInput
  //! slot — it must be excluded or we'd "correct" our own output.
  use winapi::um::xinput::{XInputGetState, XINPUT_ERROR_DEVICE_NOT_CONNECTED,
                           XINPUT_STATE, XUSER_MAX_COUNT};

  /// Raw state of one connected slot, or None if disconnected.
  pub fn poll_slot(index: u32) -> Option<super::pipeline::RawPad> {
      let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
      let r = unsafe { XInputGetState(index, &mut state) };
      if r != 0 && r != XINPUT_ERROR_DEVICE_NOT_CONNECTED { return None; }
      if r == XINPUT_ERROR_DEVICE_NOT_CONNECTED { return None; }
      let g = state.Gamepad;
      Some(super::pipeline::RawPad {
          thumb_lx: g.sThumbLX, thumb_ly: g.sThumbLY,
          thumb_rx: g.sThumbRX, thumb_ry: g.sThumbRY,
          lt: g.bLeftTrigger, rt: g.bRightTrigger,
          buttons: g.wButtons,
      })
  }

  /// Find the first connected slot that is not our own virtual pad.
  /// Prefers `preferred` (last known physical slot) when still connected.
  pub fn find_physical(virtual_index: Option<u32>, preferred: Option<u32>) -> Option<u32> {
      if let Some(p) = preferred {
          if Some(p) != virtual_index && poll_slot(p).is_some() { return Some(p); }
      }
      for i in 0..XUSER_MAX_COUNT {
          if Some(i) == virtual_index { continue; }
          if poll_slot(i).is_some() { return Some(i); }
      }
      None
  }
  ```
- [ ] **Step 2: `pad.rs`** (cfg windows): `VirtualPad` wrapping
  `vigem_client::{Client, Xbox360Wired, XGamepad, XButtons, TargetId}`:
  - `new() -> Result<VirtualPad, String>` —
    `Client::connect()` map errors: `BusNotFound` →
    `"ViGEmBus driver not found — install it from https://github.com/nefarius/ViGEmBus/releases"`,
    others → `format!("{e:?}")`. Then `Xbox360Wired::new(client,
    TargetId { vendor: 0x045e, product: 0x028a })`, `plugin()`,
    `wait_ready()`, `get_user_index()` (store as `user_index: Option<u32>`).
  - `update(&CorrectedPad) -> Result<(), String>` — build `XGamepad {
    buttons: vigem_client::XButtons(pad.buttons), left_trigger: pad.lt,
    right_trigger: pad.rt, thumb_lx: pad.thumb_lx, thumb_ly: pad.thumb_ly,
    thumb_rx: pad.thumb_rx, thumb_ry: pad.thumb_ry }`, `target.update(&g)`.
    `TargetNotReady`/`NotPluggedIn` → try `wait_ready()` once, else propagate.
  - `user_index(&self) -> Option<u32>`.
- [ ] **Step 3: `main.rs` run loop** (replace the placeholder):
  ```rust
  fn run() -> Result<(), String> {
      use std::sync::atomic::{AtomicBool, Ordering};
      use std::sync::Arc;
      use std::time::{Duration, Instant};

      let args: Vec<String> = std::env::args().skip(1).collect();
      if args.iter().any(|a| a == "--help") {
          println!("restzerod (Windows): XInput → calibration → ViGEmBus virtual pad");
          println!("  --help     this text");
          return Ok(());
      }

      let shared = restzero_core::status::Shared::new();
      restzero_core::status::spawn(shared.clone());

      let mut pad = pad::VirtualPad::new()?; // friendly ViGEmBus error here
      let config_dir = restzero_core::profile::default_dir();
      let shutdown = Arc::new(AtomicBool::new(false));
      { let s = shutdown.clone();
        ctrlc::set_handler(move || s.store(true, Ordering::SeqCst))
            .map_err(|e| format!("ctrlc: {e}"))?; }

      let mut pipe: Option<pipeline::Pipeline> = None; // created when first seen
      let mut preferred: Option<u32> = None;
      let start = Instant::now();
      let mut last_publish = Instant::now();
      let mut last_sent: Option<pipeline::RawPad> = None;

      while !shutdown.load(Ordering::SeqCst) {
          let virt = pad.user_index();
          let slot = xinput::find_physical(virt, preferred);
          match slot {
              None => {
                  if pipe.is_some() {
                      eprintln!("restzerod: controller disconnected; waiting…");
                      shared.publish(restzero_core::status::Status::default());
                      pipe = None;
                  }
                  preferred = None;
                  std::thread::sleep(Duration::from_millis(100));
              }
              Some(s) => {
                  let raw = match xinput::poll_slot(s) { Some(r) => r, None => continue };
                  if pipe.as_ref().map(|p| p.slot_key()) != Some(format!("xinput:slot{s}").as_str()) {
                      if let Some(mut old) = pipe.take() { let _ = old.save(); }
                      pipe = Some(pipeline::Pipeline::new(
                          config_dir.clone(), format!("xinput:slot{s}"))   .map_err(|e| e.to_string())?);
                      eprintln!("restzerod: tracking XInput slot {s} (key xinput:slot{s})");
                  }
                  preferred = Some(s);
                  let p = pipe.as_mut().unwrap();

                  // commands first
                  let cmd = shared.take_commands();
                  if cmd.recalibrate { p.force_recenter(); }
                  if cmd.reset { p.reset_profile(); }

                  // push at 5 ms cadence; only re-send when something moved
                  let corrected = p.push(raw, start.elapsed().as_millis() as u64);
                  if last_sent != Some(raw) {
                      pad.update(&corrected).map_err(|e| e.to_string())?;
                      last_sent = Some(raw);
                  }
                  if last_publish.elapsed() >= Duration::from_millis(66) {
                      let name = format!("Xbox controller (XInput slot {s})");
                      shared.publish(p.status(&name, start.elapsed().as_secs()));
                      last_publish = Instant::now();
                  }
                  std::thread::sleep(Duration::from_millis(5));
              }
          }
      }
      if let Some(mut p) = pipe.take() { let _ = p.save(); }
      eprintln!("restzerod: exited");
      Ok(())
  }
  ```
  Corrections to apply while implementing (compiler-driven):
  - `slot_key()` comparison: compare `p.slot_key() != format!(...)` via
    `as_str()` on both sides.
  - `Pipeline::new(...)` returns `io::Result` → `.map_err(|e| e.to_string())`.
  - Publish `connected:false` with a device name if desired; default Status
    is fine (UI shows "disconnected").
- [ ] **Step 4:** Gate on Linux: `cargo build -p restzerod-win` (non-Windows
  fallback compiles), `cargo test --workspace` + 0 warnings. The cfg
  windows modules cannot be compile-checked on Linux — the cross-build in
  Task 6 is their gate.

### Task 6: Cross-compile `restzerod-win.exe` + verify

- [ ] **Step 1:**
  ```bash
  export PATH="$HOME/.cargo/bin:$PATH"
  cd /home/aritra/lab/RestZero
  cargo build --release -p restzerod-win --target x86_64-pc-windows-gnu
  ```
  First build compiles vigem-client/winapi for Windows (~1–2 min; the dep
  tree is tiny compared to eframe).
  - Link failure on `winapi_*` bundled libs → rerun with
    `WINAPI_NO_BUNDLED_LIBRARIES=1` (system libs verified present).
  - Undefined `XInputGetState` → add `"xinput"` to winapi features (already
    there) or `#[link(name = "xinput")]` on our own extern fallback.
- [ ] **Step 2:** Verify PE:
  ```bash
  python3 -c "<MZ/PE header check as used for restzero-ui.exe>"
  ls -la target/x86_64-pc-windows-gnu/release/restzerod-win.exe
  ```
  Expected: valid PE32+ x86-64, console subsystem (daemon — console output
  wanted), ~200 KB–2 MB.
- [ ] **Step 3:** Gate: `cargo test --workspace` + 0 warnings (native).

### Task 7: Deliverables, docs, Windows hand-off

- [ ] **Step 1:** Write `docs/windows-setup.md`:
  1. Install ViGEmBus: `https://github.com/nefarius/ViGEmBus/releases`
     (latest `.exe` installer, run, reboot if prompted).
  2. Copy `restzerod-win.exe` + `restzero-ui.exe` to a folder.
  3. Run `restzerod-win.exe` (console shows tracking/status lines).
  4. Run `restzero-ui.exe` → green dot, stick circles, drift graph.
  5. Start games — they see the corrected virtual pad.
  6. Profiles live in `%APPDATA%\restzero\xinput:slot0.json`.
- [ ] **Step 2:** Final gate: `cargo test --workspace` (all green) +
  `cargo build 2>&1 | grep -c '^warning'` → `0`.
- [ ] **Step 3:** Report deliverables to the user:
  `restzerod-win.exe`, `restzero-ui.exe`, setup doc — and remind that live
  Windows testing is on their side, while the Linux acceptance (Task 7 of
  the UI plan: live status / recalibrate / reset) awaits the controller
  powering on.

## Self-Review Notes (plan author)

- **Spec coverage:** refactor to shared status (T1), Windows config dir
  (T2), crate + cfg isolation (T3), full correction pipeline w/ tests (T4),
  XInput+ViGEm glue with virtual-slot exclusion (T5), cross-build + PE
  verify (T6), setup docs + hand-off (T7) — all present.
- **Feedback-loop risk** (virtual pad read as physical) is handled in
  `find_physical(virtual_index, …)` and re-resolved every tick (user index
  can change).
- **Profile keying** `xinput:slot{s}` matches spec; switching slots at
  runtime saves the old profile and loads the new one.
- **Type consistency:** `RawPad`/`CorrectedPad` fields ↔ `XGamepad` fields
  (i16/u8/u16, same names) so `pad.rs` mapping is a struct literal;
  `status()` returns `restzero_core::status::Status` — identical to the
  daemon's, so the UI connects unchanged.
- **Testability:** everything that can run on Linux does (pipeline tests,
  moved status tests, core tests); Windows glue is gated and compile-verified
  by the cross-build.

---

## Addendum (post-plan): one-file app with embedded driver installer

User decision: *"I don't want to install anything — one file, click it,
everything."* Scope added after Tasks 1–7:

- **Embedded ViGEmBus installer** — `restzerod-win/vendor/`
  (`ViGEmBus_1.22.0_x64_x86_arm64.exe`, BSD-3-Clause, notice in
  `LICENSE-ViGEmBus.txt`) is `include_bytes!`-ed into the binaries.
  `src/driver.rs` stages it to `%TEMP%` and runs it elevated + silent
  (`ShellExecuteExW` verb `runas`, `/quiet /norestart`); exit codes
  0/3010 accepted. Windows' one UAC prompt is unavoidable for any kernel
  driver. `pad::connect_or_install()` triggers this only on
  `BusNotFound`, then polls connect for up to 30 s.
- **Crate restructure:** `restzerod-win` is now lib + 2 bins —
  `lib.rs` holds `run_engine(shutdown)` (the loop from old `main.rs`),
  `main.rs` is the headless engine, `src/bin/restzero.rs` is the one-file
  app (engine thread + in-process dashboard).
- **UI crate restructure:** `restzero-ui` gained `src/lib.rs`
  (`pub mod api/app`, `pub fn run_dashboard()`); its bin is a thin wrapper.
  `restzero.exe` links the lib (cfg(windows)-gated dep) and runs the
  dashboard on the main thread, engine on a background thread; window close
  → `shutdown` flag → engine saves profile → join (3 s exit watchdog).
- **Artifacts:** `restzero.exe` (10.3 MB, console — engine log visible),
  `restzerod-win.exe` (6.4 MB, console), `restzero-ui.exe` (4.2 MB, GUI).
  Setup guide rewritten for the one-click flow (`docs/windows-setup.md`).
