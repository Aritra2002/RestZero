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
