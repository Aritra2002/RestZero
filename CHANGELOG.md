<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-08ae197982173f12
-->

# Changelog

All notable changes to RestZero are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.2.0] - 2027-01-02

### Added

- Four Calibration Deck tabs: Live, Health Check, Profiles and Settings.
  Pin a controller, check virtual output and battery status, pause and
  inspect 60 seconds of drift history, or identify recent button taps.
- Quick Recenter preserves learned travel. Guided calibration measures rest,
  stick reach and trigger travel, verifies release and waits for an explicit
  save. Calibration Lock pauses learning while correction continues.
- Health Check measures drift, jitter, trigger travel, stick circularity and
  supported buttons. Review suggested deadzones or copy a JSON report.
- Up to 32 named profiles per controller, per-game switching, eight undo
  revisions, deleted-profile recovery, advanced tuning and portable JSON
  import/export.
- Optional login startup, close to system tray and GitHub release checks.
  Vibration forwarding is available on supported Linux and Windows devices.

### Changed

- Live numbers show the latest sample while the stick and trigger indicators
  move smoothly. The Rescue drawer can reverse mid-animation. Calibration,
  profile switches and reconnections have distinct transitions. Motion can
  follow the system preference or be reduced in Settings.
- Keyboard shortcuts, zoom and scrolling keep controls accessible in smaller
  windows. Live and Health Check show the buttons each controller supports.
  Rescue offers an axis when both opposing D-pad directions are available.
- Both desktop apps communicate with the engine in memory. Standalone tools
  retain the loopback API. Use matching engine and dashboard versions: the
  new command format identifies the controller, connection, profile and
  revision. The dashboard shows pending, applied, saved and failed changes.
- Linux discovers multiple compatible evdev pads and additional axis
  layouts. Windows waits for a physical controller and a spare XInput slot
  before creating each virtual pad. Games may see both devices.

### Fixed

- Improved detection of steady rest, held triggers and short travel. Brief
  trigger dropouts can be filtered for games without adding false travel
  measurements. Guided calibration can verify a new trigger baseline.
- Disconnects, lost virtual outputs and incomplete input reports now release
  held output and stop vibration. Reconnection and driver retries run in
  the background.
- Profile writes validate device ownership, preserve damaged files and use
  atomic replacement. Stale replies and readings cannot carry over to a
  different controller. Game profiles restore the manual selection on reload.

## [1.1.1] - 2026-12-29

### Fixed

- Windows release binaries no longer crash on startup. CI and release
  builds are pinned to the verified Rust 1.100.1 toolchain, with Windows
  executables built on Ubuntu 24.04 and Linux executables on Ubuntu 22.04
  for glibc compatibility.
- Dashboard footer now shows a readable uptime (`up 2m 05s`, hours/days as
  needed) and no longer displays the raw frame counter.

### Changed

- Single double-clickable binary per platform: `restzero-ui` on Linux and
  `restzero.exe` on Windows now auto-start the fix engine in the background
  on launch — no separate engine binary or manual startup needed on either
  platform.

## [1.1.0] - 2026-12-28

### Added

- Calibration Deck dashboard overhaul: new Calibration Deck shell (default
  1120×720, resizable down to 960×640) with embedded Space Grotesk and
  JetBrains Mono typefaces and their OFL license texts, the approved dark
  chassis/panel palette, layered panel/inset surfaces, and a consistent
  vector icon set.
- Hero Stick Stage with large scopes, deadzone ring, amber cardinal ticks,
  raw hollow dot, solid corrected output dot, dashed correction tether,
  learned-centre ring, `Centered`/`Correcting` state pill, and lock ripple
  animation when the learned centre updates.
- Precision trigger faders with 0/25/50/75/100 ticks, ghost raw fill, green
  output fill, amber rest notch and delta label, smooth interpolation and a
  settle flash when the rest point moves.
- Larger drift history graph with separate X/Y lanes, hysteresis auto-scale
  (animated ±0.25 → ±0.50 → ±1.00), solid corrected and dashed raw traces,
  L/R series toggles, recenter event markers, and live playhead dots.
- Schematic controller inputs panel (face diamond, D-pad cross, LB/RB,
  Back/Start, L3/R3) with press/release animation, shown when the backend
  reports button state.
- Standby experience with a rotating brand-ring radar sweep, distinct
  controller-missing and engine-offline copy, a copyable start-command chip,
  and a startup grace period.
- Header connection pill, collapsible Rescue drawer with active-rescue count,
  animated buttons/chips with hover/press/focus states, startup fade/rise,
  and connection crossfade.
- Reduced-motion setting (persisted via the footer toggle) and
  `RESTZERO_REDUCED_MOTION=1` environment override, removing ripples,
  scaling, breathing and sliding while preserving brief opacity and state
  feedback.
- Regression coverage for the Calibration Deck motion primitives, history
  auto-scaling/hysteresis, and automatic calibration reliability.

### Fixed

- Automatic stick recalibration no longer stops working intermittently and
  requires a manual “Recalibrate now” click. Noisy trigger drift near the
  rest cap now settles with candidate filtering, rest detection tolerates a
  single-sample spike using a median-of-three glitch filter, the held gate is
  debounced, jump-rejected proposals are retained across motion/button
  interruptions with a TTL, and the Windows pipeline samples the current
  frame before correction. Drift in any direction (including diagonal) and
  drift clearing or changing are continuously re-learned.

## [1.0.0] - 2026-12-26

### Added

- Linux engine (`restzerod`): evdev input grab, stick correction, uinput
  virtual gamepad output, and a localhost status API.
- Windows one-file app (`restzero.exe`): embedded ViGEmBus driver installer,
  engine, and dashboard in a single executable, plus optional console
  binaries `restzerod-win.exe` and `restzero-ui.exe`.
- Continuous automatic recalibration for sticks and triggers: any drift
  direction (including diagonal and vertical-only), changing drift, and drift
  clearing back toward true zero are re-learned automatically, and corrected
  output is re-sent even when raw input is unchanged so games never keep a
  stale corrected frame. Includes radial deadzone filtering, per-direction
  full-range learning for sticks and triggers, and short-throw learning for
  worn axes.
- Four-axis D-pad rescue for dead or failing X/Y stick sensors, available on
  both Linux and Windows, with independent toggles for each stick axis.
- Trigger glitch guard for momentary dropouts and worn-pot jitter.
- Per-controller calibration profiles with automatic saving, reset, and
  manual recalibration.
- Native desktop dashboard with live stick circles, drift history graph,
  trigger gauges, button lamps, calibration controls, and D-pad rescue.
- Linux button-lamp mapping and Windows dashboard controls matching the
  correction engine.
- AGPL-3.0-or-later license, attribution notice, contributor guide under the
  Developer Certificate of Origin (DCO), and per-file provenance headers with
  path-derived `dFX:AN-…` fingerprints.
- Compiled runtime attribution (`--version` and dashboard footer/title),
  Windows PE version metadata, and deterministic source-tree build IDs
  (`dFX-build-v1:…`).
- Provenance and release tooling: header stamping/verification, manifest
  generation/verification, release-asset packaging, and GitHub Actions
  workflows for continuous integration and tagged releases.
- RestZero branding: the approved Centered Zero logo set in
  `assets/branding/` (SVG sources, multi-size PNGs, Windows ICO), README
  banner, dashboard header mark, and matching Linux/Windows window icons.
- GitHub release archives for Linux x86_64 (`restzero-v1.0.0-linux-x86_64.tar.gz`)
  and Windows x86_64 (`restzero-v1.0.0-windows-x86_64.zip`), published with
  `SHA256SUMS` and `MANIFEST.sha256`.

### Security

- Source files, Windows executables, and release assets carry verifiable
  authorship and license metadata; see `PROVENANCE.md`.
