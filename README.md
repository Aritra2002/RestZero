<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-90943d62c729b085
-->

# RestZero

![RestZero — Centered control, zero drift](assets/branding/restzero-banner.png)

System-wide game-controller drift repair for Linux and Windows.

RestZero reads a drifting controller, continuously recenters the sticks and
triggers to zero (adapting as drift changes direction, grows, or clears),
applies a radial deadzone, learns the real full range of every stick direction
and trigger, and emits the corrected state to games through a virtual pad.
When a stick sensor dies on one axis, four independent D-pad rescue toggles can
drive that axis from the D-pad instead.

## Download

Prebuilt binaries are published on the
[GitHub Releases page](https://github.com/aritra2002/restzero/releases/latest).
Open the latest release and download the archive for your platform:

| Platform | Release asset | Contents |
|---|---|---|
| Linux x86_64 | `restzero-v<version>-linux-x86_64.tar.gz` | `restzerod`, `restzero-ui`, `start.sh`, `stop.sh`, docs |
| Windows x86_64 | `restzero-v<version>-windows-x86_64.zip` | `restzero.exe`, `restzerod-win.exe`, `restzero-ui.exe`, docs |

Each release also includes `SHA256SUMS` (checksums for the archives) and
`MANIFEST.sha256` (hashes for the tagged source tree and release binaries).
The current version is listed in `CHANGELOG.md`; all releases follow
[Semantic Versioning](https://semver.org/).

### Linux quick start (release archive)

```bash
tar xzf restzero-v<version>-linux-x86_64.tar.gz
cd restzero-v<version>-linux-x86_64
./start.sh          # starts restzerod, prompts for sudo if needed
./restzero-ui       # optional dashboard (run in another terminal)
sudo ./stop.sh      # stops restzerod
```

### Windows quick start (release archive)

Extract `restzero-v<version>-windows-x86_64.zip` and double-click
**`restzero.exe`**. It contains the engine, dashboard, and ViGEmBus driver
installer in one file. Windows SmartScreen may warn because the binaries are
not code-signed — choose **More info → Run anyway**. See
`docs/windows-setup.md` inside the zip (or `docs/windows-setup.md` in this
repository) for details.

## Components

| Component | Platform | Purpose |
|---|---|---|
| `restzero-core` | shared | Calibration, deadzone, throw learning, trigger guard, profile persistence, status API |
| `restzerod` | Linux | evdev grab → correction → uinput virtual pad + status API |
| `restzero-ui` | Linux / Windows | Native egui dashboard talking to `127.0.0.1:8477` |
| `restzero.exe` | Windows | One-file app: embedded ViGEmBus installer + engine + dashboard |
| `restzerod-win.exe` | Windows | Headless engine with visible console |
| `restzero-ui.exe` | Windows | Standalone dashboard |

## Branding

The approved **Centered Zero** identity lives in `assets/branding/`: vector
sources (`restzero-mark.svg`, `restzero-icon.svg`, `restzero-wordmark.svg`,
`restzero-banner.svg`), PNG exports from 16 to 512 px, the README banner
`restzero-banner.png`, and the multi-size Windows `restzero.ico`. The same
mark is embedded in the dashboard header, the desktop window icon, and the
Windows executable resources.

## Build and test

```bash
cargo test --workspace
cargo build --release --workspace
```

The workspace version lives in `Cargo.toml` (`[workspace.package].version`)
and is shown by `--version`, the dashboard, `Cargo.lock`, and the Windows
executable metadata. See `CHANGELOG.md` for release history and
`RELEASING.md` for the tag/publish process.

Windows cross-compile (from Linux with mingw-w64):

```bash
cargo build --release --target x86_64-pc-windows-gnu \
  -p restzerod-win -p restzero-ui --bins
```

Linux helper scripts:

```bash
sudo ./scripts/start.sh
sudo ./scripts/stop.sh
```

See `docs/windows-setup.md` for the Windows guide, including monitor mode,
D-pad rescue and console behavior.

## Contributing

Contributions are welcome under the Developer Certificate of Origin (DCO):
sign off every commit with `git commit -s`. Contributors keep copyright in
their own changes and license them under `AGPL-3.0-or-later`; existing
attribution stays with Aritra Naskar.

Before opening a pull request:

```bash
python3 scripts/provenance.py stamp   # only needed for new/moved files
cargo test --workspace
python3 scripts/provenance.py verify
```

See `CONTRIBUTING.md` for the full contributor terms, attribution rules and
the path-fingerprint workflow. `MANIFEST.sha256` and release binaries are
maintainer release artifacts; contributors don't update them.

## Author and license

**Aritra Naskar** — [github.com/aritra2002](https://github.com/aritra2002)
— [github.com/aritra2002/restzero](https://github.com/aritra2002/restzero)

Copyright (C) 2026 Aritra Naskar. Contributors retain copyright in their
own contributions under `AGPL-3.0-or-later`.

This project is licensed under the **GNU Affero General Public License,
version 3 or later** (`AGPL-3.0-or-later`). See `LICENSE` for the full
terms and `NOTICE` for the attribution notice. If you run a modified
version as a network service, the AGPL requires offering its
Corresponding Source to users of that service.

Every source, script, config and doc file carries a visible SPDX header
and a path-derived `dFX:AN-…` fingerprint; existing copyright lines are
preserved and contributors may add their own. Release binaries also contain
runtime attribution, Windows PE version metadata and a build ID derived
from the compiled source tree (documentation is excluded, so doc-only edits
never require rebuilding the app). See `PROVENANCE.md` for the scheme.

Contributor check:

```bash
python3 scripts/provenance.py verify
```

Maintainer release check (after rebuilding release artifacts):

```bash
python3 scripts/release-notes.py
python3 scripts/make-manifest.py
./scripts/verify-provenance.sh --require-binaries
```

See `PROVENANCE.md` for the full provenance scheme and `RELEASING.md` for
how tagged releases are built and published.

The fingerprints, build ID and manifest are provenance evidence, not
copy-protection DRM; the license and public authorship history are the
legal protection.
