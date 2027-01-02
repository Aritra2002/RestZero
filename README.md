<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-90943d62c729b085
-->

# RestZero

![RestZero — Centered control, zero drift](assets/branding/restzero-banner.png)

RestZero corrects controller drift on Linux and Windows. It learns where your
sticks and triggers rest, compensates for uneven travel and sends the corrected
input to games through a virtual controller. Leave it running while you play.

## Download

Download **one executable** from [GitHub Releases](https://github.com/aritra2002/restzero/releases/latest).
It opens the dashboard and starts the correction engine automatically.

| Platform | v1.1.1 download |
|---|---|
| Linux x86_64 | [`restzero-v1.1.1-linux-x86_64`](https://github.com/aritra2002/restzero/releases/download/v1.1.1/restzero-v1.1.1-linux-x86_64) |
| Windows x86_64 | [`restzero-v1.1.1-windows-x86_64.exe`](https://github.com/aritra2002/restzero/releases/download/v1.1.1/restzero-v1.1.1-windows-x86_64.exe) |

`SHA256SUMS` lists the hashes of both downloads and `MANIFEST.sha256`. The
manifest covers the tagged source tree and the two executables under their
build paths. Use the checksums from the same release as your download.

> The dashboard guide below describes the current source tree. The published
> `v1.1.1` tag predates the four-tab dashboard. See [Unreleased](CHANGELOG.md#unreleased)
> for the changes since that build.

### Linux

Save `SHA256SUMS` beside the executable, then run these commands from that folder:

```bash
sha256sum --check --ignore-missing SHA256SUMS
chmod +x restzero-v1.1.1-linux-x86_64
./restzero-v1.1.1-linux-x86_64
```

Check that the executable reports `OK` before launching it. RestZero needs
access to the gamepad's `/dev/input/event*` node and `/dev/uinput`. If output
is unavailable, check that the `uinput` kernel module is loaded and that your
desktop user has the appropriate device permissions. Use device-specific
permissions: access to all input devices can expose keyboard input.

The Linux engine looks for dedicated evdev gamepads with two sticks and two
analog triggers. It grabs each supported controller while forwarding input to
its virtual pad. If output fails, RestZero releases the grab and retries.
Vibration also requires write access to a controller that supports rumble.

### Windows

Double-click `restzero-v1.1.1-windows-x86_64.exe` and connect an XInput
controller. The app includes the ViGEmBus installer. Windows may ask for
permission to install the driver. Select the virtual Xbox 360 controller in
your game if it lists both devices. See [Windows setup](docs/windows-setup.md)
for checksum verification, monitor mode, slot limits and troubleshooting.

## Using the Calibration Deck

![Live dashboard with simulated stick drift, trigger readings, input history and button presses](docs/calibration-deck.png)

**Live** opens first. Connect a controller over USB or Bluetooth, release all
controls and give automatic calibration a few seconds. The engine keeps
checking for drift and reconnecting controllers in the background. Use the
controller menu to choose a pad. A disconnected selection stays pinned until
it returns or you select another device.

Check the output indicator before starting a game. **Output active** means
RestZero is sending corrected input to a virtual controller. Hover over it
to see the virtual device or slot. **Monitor only** and **Output off** let
you preview corrections while games receive raw input. Battery and vibration
availability depend on the controller and driver.

### Live: inspect and calibrate

- **Blue** shows raw input, **green** shows corrected output and **amber**
  marks learned centers and trigger rest. Numbers show the latest sample.
  In full motion the indicators ease toward it. Solid green buttons are held;
  a blue outline marks a recent tap.
- **Drift history** covers 60 seconds. Toggle Left and Right, pause the graph
  and hover to inspect X/Y readings. Gaps mark missing samples. Pausing the
  graph leaves correction running.
- **Quick Recenter** measures both stick centers after 0.8 seconds of stable
  rest. It keeps learned travel, trigger calibration and tuning intact.
- **Guided calibration** starts with **Capture rest**. Rotate both sticks
  around their rims, repeat any missing directions, pull both triggers fully and
  release everything. Review the measurements and choose **Save calibration**
  after verification. **Cancel** discards the draft. If a released trigger
  consistently reads above its saved baseline, **Capture new rest** lets you
  verify a replacement after a full pull and release.
- **Calibration Lock** pauses automatic learning while correction continues.
  Toggle **Auto learning** on Live or change the setting in Profiles. A very
  slow movement or a trigger held at startup can resemble drift; release the
  controls before connecting or calibrating.
- **Rescue** lets the D-pad drive Left X, Left Y, Right X or Right Y. Each
  axis needs both opposing D-pad directions. The original button presses
  still pass through, and learning uses the sensor readings.

### Health Check: measure drift and range

Choose **Start check** and leave the controller still for at least four
seconds and 40 readings. Movement restarts the timer. Then trace each stick
around the rim, squeeze the triggers and press the listed buttons. Keep the
page visible while measuring. **View results** compares raw and corrected
drift, jitter and travel. Circle error needs all 32 directions per stick.

Choose **Apply deadzones** to review and confirm the suggested changes.
Skipping the rest test omits suggestions. **Copy JSON report** includes the
device label, profile name and diagnostic details. Review it before sharing.

### Profiles: tune, undo and share

Type a unique name to create or duplicate a profile. Each controller stores
up to 32 profiles, eight manual calibration revisions per profile and the
most recently deleted profile. At capacity, restoring a deletion asks you to
swap it with the active profile, preserving both histories.

- Adjust stick and trigger deadzones, stick response and vibration, then
  choose **Apply settings**. Advanced controls cover travel learning, trigger
  dropout filtering, rest delay, sample duration and noise tolerance.
- Enter a game executable name without its folder and choose **Link game**.
  The desktop app checks local process names only for linked profiles. A
  single match activates that profile temporarily. Quitting the game restores
  your previous choice. Manual selection takes precedence. Clear the field
  and choose **Unlink** to remove the association.
- **Copy JSON** and **Export file** share calibration and settings without
  the device ID, game link or history. To import, drop a file into the open
  import section, enter a file path or paste JSON. Review and confirm the
  replacement. **Undo** restores the previous calibration.
- **History and reset** lets you restore an earlier revision or reset the
  active profile. A reset clears its calibration, tuning and Rescue settings
  after confirmation. Other profiles stay intact.

Profiles are saved as `pad.*.json` under `~/.config/restzero` on Linux and
`%APPDATA%\restzero` on Windows. Matching older profiles load automatically.
Malformed files are preserved with an `.invalid-…` suffix. Portable files go
in `exports/`. Linux uses the device identifier when available and distinguishes
identical serial-less pads by port during a session. Windows uses XInput slots;
check the active profile if Windows reorders your controllers.

### Settings and shortcuts

Use **Ctrl+1** through **Ctrl+4** to switch tabs, **Ctrl + plus/minus** to
zoom and **Ctrl+0** to reset zoom. **Esc** dismisses a review, cancels guided
calibration or closes Rescue. The window opens at 1120×720, resizes down to
960×640 and scrolls when needed.

Choose **Follow system**, **Full motion** or **Reduced motion**. The footer
also toggles reduced motion. `RESTZERO_REDUCED_MOTION=1` forces it on.
Dashboard preferences use `dashboard.json` and import the old `ui.conf`
motion setting. On Linux the dashboard honors `XDG_CONFIG_HOME`.
`RESTZERO_CONFIG_DIR` overrides both profile and dashboard directories.

Login startup, closing to the system tray and GitHub release checks are
opt-in. Hiding requires a working tray and keeps correction active. **Quit
RestZero** in Settings or **Quit** in the tray stops the engine, releases
controllers and saves profiles. Updates install manually.

## Branding

The approved **Centered Zero** identity lives in `assets/branding/`: vector
sources (`restzero-mark.svg`, `restzero-icon.svg`, `restzero-wordmark.svg`,
`restzero-banner.svg`), PNG exports from 16 to 512 px, the README banner
`restzero-banner.png`, and the multi-size Windows `restzero.ico`. The same
mark is embedded in the dashboard header, the desktop window icon, and the
Windows executable resources.

## Build and test

Use Rust 1.100.1. The [release workflow](.github/workflows/release.yml)
lists Linux build dependencies. On Linux:

```bash
cargo +1.100.1 test --locked --workspace
cargo +1.100.1 build --release --locked -p restzero-ui --bin restzero-ui
./target/release/restzero-ui
```

The workspace version lives in `Cargo.toml` (`[workspace.package].version`)
and is shown by `--version`, the dashboard, `Cargo.lock`, and the Windows
executable metadata. See `CHANGELOG.md` for release history and
`RELEASING.md` for the tag/publish process.

Windows cross-compile (from Linux with mingw-w64):

```bash
rustup target add --toolchain 1.100.1 x86_64-pc-windows-gnu
cargo +1.100.1 build --release --locked --target x86_64-pc-windows-gnu \
  -p restzerod-win --bin restzero
```

### Standalone development mode

Both desktop apps share status and commands with the engine in memory. For
Linux development, run these commands in separate terminals to inspect a
controller without grabbing it or creating a virtual device:

```bash
cargo +1.100.1 run --locked -p restzerod -- --dry-run
RESTZERO_API=http://127.0.0.1:8477 cargo +1.100.1 run --locked -p restzero-ui
```

`--dry-run` still learns and saves calibration. For isolated testing, set
`RESTZERO_CONFIG_DIR` to a temporary directory in both terminals. A Linux UI
launched with `RESTZERO_API` uses that server and skips embedded startup.
Standalone engines expose `GET /api/status`, `GET /api/status/<hex-id>` and
`POST /api/command` on loopback. Commands identify the controller, connection,
profile and revision. See [the status API](core/src/status.rs) for the wire
format. Closing a standalone viewer leaves the separate engine running.

## Contributing

Contributions are welcome under the Developer Certificate of Origin (DCO):
sign off every commit with `git commit -s`. Contributors keep copyright in
their own changes and license them under `AGPL-3.0-or-later`; existing
attribution stays with Aritra Naskar.

Before opening a pull request:

```bash
python3 scripts/provenance.py stamp   # only needed for new/moved files
cargo +1.100.1 test --locked --workspace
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

Maintainer release check (after rebuilding release artifacts):

```bash
python3 scripts/release-notes.py
python3 scripts/make-manifest.py
./scripts/verify-provenance.sh --require-binaries
```

See `PROVENANCE.md` for the full provenance scheme and `RELEASING.md` for
how tagged releases are built and published.

The fingerprints, build ID and manifest provide provenance evidence. The
license and public authorship history provide legal protection.
