<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-7be353450feac6ce
-->

# RestZero on Windows

## Download and verify

Open the [latest GitHub release](https://github.com/aritra2002/restzero/releases/latest).
Under **Assets**, download the file ending in `-windows-x86_64.exe` and `SHA256SUMS`.
The executable includes the dashboard, correction engine and ViGEmBus driver
installer. Keep it in a folder where you can run it again.

> The four-tab dashboard and XInput routing in this guide require
> [v1.2.0](../CHANGELOG.md#120---2027-01-02) or later. If your download has a
> different version, use its filename in the commands below.

Open PowerShell in that folder and compare the two hashes:

```powershell
Get-FileHash .\restzero-v1.2.0-windows-x86_64.exe -Algorithm SHA256
Select-String -Path .\SHA256SUMS -SimpleMatch 'restzero-v1.2.0-windows-x86_64.exe'
```

The 64 hexadecimal characters must match, ignoring case. RestZero is
unsigned, so Windows SmartScreen may display a warning. If the hash differs
or you are unsure about the download, stop before running it.

## Connect a controller

1. Double-click the executable. One copy handles all connected controllers.
2. Connect an XInput controller over USB or Bluetooth. Release the sticks,
   triggers and buttons for a few seconds so RestZero can measure drift.
3. If ViGEmBus is missing and an XInput slot is free, Windows may ask for
   administrator permission to install the bundled driver. Approve the
   prompt if you want virtual output. If you decline, the dashboard remains
   available for calibration. Restart RestZero to request installation again.
4. Choose your physical pad from the controller menu. Wait for **Output
   active**, then hover over that indicator to see the virtual Xbox 360 slot.
   In your game, select that virtual controller and keep RestZero running.

The driver creates the virtual Xbox 360 controller. Windows can still expose
the physical controller to games. **Possible double input** means both are
visible to RestZero. If a button press counts twice or your game still drifts,
check which device the game uses. A game that only reads its first controller
may continue to use the physical one.

### How many controllers can I use?

XInput has **four slots total**. Each physical pad needs one additional slot
for corrected output. Two physical controllers plus two virtual controllers
use all four. Other controllers and emulators count toward that limit. Windows
assigns the slots; launching RestZero first does not reserve slot 1.

If a slot is unavailable or the driver loses a virtual pad, RestZero shows
**Output off** and retries automatically. You can still inspect readings
and save profiles. Registering a new virtual controller can briefly pause
input while RestZero identifies its slot. The controller menu stays on the
selected pad through a disconnect until you select another one.

## Calibrate and play

- **Live** compares raw input in blue with corrected output in green. Leave
  the controls untouched for automatic recalibration. **Quick Recenter**
  updates both stick centers and keeps the learned ranges.
- **Guided calibration** measures rest, stick travel and both trigger pulls.
  Release all controls again to verify, then choose **Save calibration**.
  If a released trigger consistently reads high, follow **Capture new rest**
  and verify the new reading with a full pull and release.
- **Health Check** measures drift, jitter, travel and button response. Trace
  each rim slowly to fill all 32 directions. The standard XInput button list
  omits the Xbox Guide button. Review suggested deadzones before applying them.
- **Profiles** holds tuning, **Calibration Lock**, game links, import/export
  and undo history. To switch automatically, enter the game's executable name
  (for example, `game.exe`) and select **Link game**. The desktop app restores
  the previous profile on exit unless you make a manual selection.

Windows identifies controllers by XInput slot. Check the active profile after
reconnecting pads in a different order. The first slot uses
`%APPDATA%\restzero\pad.xinput_slot0.json`. Matching legacy files load
automatically. The dashboard stores preferences in `dashboard.json`.
See the [Calibration Deck guide](../README.md#using-the-calibration-deck)
for shortcuts, profile recovery and portable exports.

## Keep running or quit

In **Settings → Desktop**, use **Show console** to inspect the engine log and
**Hide console** to hide it. **Start RestZero at login** registers the current
executable for your Windows user. If you move the file, update that setting.

Closing the window normally saves profiles and releases the virtual pads.
With **Close to system tray** enabled and a working tray icon, closing the
window leaves correction running. Use **Show** or **Quit** from the tray, or
choose **Quit RestZero** in Settings to stop the app.

## Optional command-line modes

Run one of these commands from PowerShell with other copies closed:

```powershell
.\restzero-v1.2.0-windows-x86_64.exe --monitor
.\restzero-v1.2.0-windows-x86_64.exe --engine-only
.\restzero-v1.2.0-windows-x86_64.exe --version
```

- `--monitor` skips driver setup and virtual output. **Monitor only** shows
  the corrections and saves calibration while games receive raw input.
- `--engine-only` runs the engine with a visible console and a loopback API
  at `127.0.0.1:8477`. Press **Ctrl+C** to save and stop. You can combine it
  with `--monitor`. Per-game profile switching requires the desktop app.
- `--version` prints the version, attribution, license and source build ID.

## Troubleshooting

| Symptom | What to check |
|---|---|
| Waiting for a controller | Check pairing and power. If your pad has multiple input modes, select XInput. A DirectInput-only device will not appear. |
| Output off | Read the message on Live. Free an XInput slot if necessary. After driver installation, Windows may need a restart. |
| Driver setup timed out | Check whether the installer is still running. An installation you authorized can finish after RestZero quits. |
| Stick motion falls short | Use guided calibration and repeat the push in each missing direction, returning to rest between pushes. |
| A raw stick axis never moves | Open **Live → Rescue**. Choose the affected stick's X or Y axis to drive it with the corresponding D-pad pair. D-pad buttons also pass through to the game. |
| No vibration | Check **Output active**, game vibration settings and **Profiles → Forward game vibration**. Choose **Apply settings**. The physical controller and its driver must support vibration. |
| No battery percentage | XInput reports charge levels such as low, medium or full. Some drivers only report a wired connection or omit battery information. |

RestZero bundles ViGEmBus 1.22.0, an end-of-life driver from Nefarius
Software Solutions e.U. See the [BSD 3-Clause notice](../restzerod-win/vendor/LICENSE-ViGEmBus.txt).
