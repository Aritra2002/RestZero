<!--
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
dFX:AN-7be353450feac6ce
-->

# RestZero on Windows — Setup Guide

Download `restzero-v<version>-windows-x86_64.zip` from the
[GitHub Releases page](https://github.com/aritra2002/restzero/releases/latest),
extract it, and run the executable described below.

**One file. One double-click. One permission prompt — the first time only.**

## The file

| File | What it is |
|---|---|
| **`restzero.exe`** | Everything in one: the fix engine, the dashboard window, **and** the ViGEmBus driver installer. This is the file you click. |
| `restzerod-win.exe` | *(optional)* Headless engine only — no window, just the console log. Useful for running at login. |
| `restzero-ui.exe` | *(optional)* Dashboard only, if you run the headless engine separately. |

No installer, no downloads, no runtime dependencies — `restzero.exe` is
self-contained (the official ViGEmBus driver installer is embedded inside it).

## First run (one time ever)

1. Double-click **`restzero.exe`**.
2. **SmartScreen** may say *"Windows protected your PC"* (the app isn't
   code-signed). Click **More info → Run anyway**.
3. The engine starts with its console **hidden** and asks Windows for the
   driver once. **One UAC prompt**: *"Allow this app to make changes to your
   device?"* → **Yes**. Windows requires this for *any* kernel driver — it
   cannot be skipped, and it never happens again.
4. The driver installs silently and the dashboard opens. Whenever you want
   to read the engine log, click **Show console** in the dashboard; the
   same button (**Hide console**) hides it again.

## Every run after that

Double-click `restzero.exe` → dashboard opens, console stays hidden → turn
on your controller → the dot turns green → play. Games see the **corrected**
virtual Xbox 360 pad, not your drifting one.

The top row of the dashboard has **Show console / Hide console**,
**⚡ Recalibrate now** and **↺ Reset profile**. Below it, the **D-PAD
RESCUE** row has separate **LEFT STICK** and **RIGHT STICK** groups, each
with **X: D-pad** and **Y: D-pad** toggles. Show the console whenever you
want to watch the engine log or press Ctrl-C there.

To stop: close the dashboard window (the profile is saved), or show the
console and close it / press Ctrl-C.

> The console is the engine's log and starts hidden — show it from the
> dashboard instead of leaving it open. Don't run two copies of
> `restzero.exe` at once.

## Using it without the driver (monitor mode)

If you'd rather not install any driver at all:

```
restzero.exe --monitor
```

- **No UAC prompt, no ViGEmBus** — the app never touches the driver.
- The dashboard works fully: live stick circles (ghost = raw, solid =
  corrected), 60 s drift graph with separate **X (left/right)** and
  **Y (up/down)** lanes (solid = corrected, dashed = raw), trigger gauges
  (ghost = raw, solid = output, orange tick = learned rest), input lamps,
  **Show/Hide console**, **LEFT STICK / RIGHT STICK** D-pad rescue toggles
  (**X: D-pad**, **Y: D-pad**), **⚡ Recalibrate** and **↺ Reset**, and
  profiles are saved to `%APPDATA%\restzero` — so your
  calibration is ready the moment you enable the driver later.
- **Games are NOT corrected in this mode** — they keep seeing the raw,
  drifting controller. Monitor mode is for diagnosing the drift and
  preparing calibration.
- Declining the UAC prompt also drops the app into monitor mode instead
  of closing it.

Why can't the in-game fix work driver-free? Games read controllers via
XInput, and Windows only lets **kernel drivers** create new XInput
devices — there is no user-mode API for a system-wide virtual pad.
ViGEmBus *is* that driver (hence the one-time UAC click). Workarounds
that need no driver are per-game only: in-game deadzone settings, or
Steam Input deadzones for Steam games. On **Linux no driver is needed
at all** — uinput is built into the kernel.

## Tips

- **Start `restzero.exe` before powering on the controller.** The virtual
  pad then claims XInput slot 0 — the slot some games read first (the
  physical pad would otherwise take slot 0).

- **Dashboard, engine and console:** in `restzero.exe` the dashboard
  belongs to the app — closing it saves the profile and stops the engine.
  The console starts hidden and lives only as long as the app; **Show
  console** / **Hide console** toggles its window. To run the fix with no
  dashboard at all, use `restzerod-win.exe` or `restzero.exe --engine-only`
  (both keep their console visible). `restzero-ui.exe` is a separate viewer
  for an already-running engine — closing it never stops that engine. A
  second `restzero.exe` is redundant; close the first one.
- **Dashboard window:** fixed size (it can't be resized by dragging an
  edge) so every control always fits without scrolling; the **maximize**
  button still works and all panels scale up to fill the screen. The
  header has two rows — device status plus console/actions on top, then a
  D-pad rescue row with separate LEFT STICK and RIGHT STICK groups.
- **Automatic drift fix (any direction, any realistic size, continuously):**
  leave the sticks untouched for a few seconds and auto-calibration learns
  their resting position — horizontal, vertical-only, diagonal, large drift up
  to half the stick's range, and jittery worn pots alike — then recenters it to
  exact zero. Monitoring never stops: if drift changes direction, grows, or
  disappears back toward true zero, the center automatically adapts again and
  the corrected output is re-sent to games even while the pad is idle. The
  first rest is learned in ~6–8 s (4 s rest hold + 2 s sampling window, twice
  for larger jumps); **⚡ Recalibrate now** is instant and is never overwritten
  by the sampler afterwards.
- **Continuous trigger drift correction:** both triggers' resting positions
  are monitored continuously too, independent of buttons or the other trigger.
  Small drift is followed immediately; a larger resting offset (up to a 30 %
  rest cap) is adopted after it holds steady, so a trigger that powers on
  drifted is still zeroed — while real pulls above the cap are never learned
  as rest. Drift that clears or changes is followed back automatically, and
  the corrected trigger values are re-sent to games even with no new input.
- **Full-range learning (360°, short throws, both sticks, both triggers):**
  the stick's travel is a circle, not four lines — rotate each stick fully
  around the gate once (cardinals *and* the diagonals/corners) and every
  direction learns its own physical stop from the **recentered** position,
  so even a drifted pad that can't reach the nominal maximum still reads
  100 % in-game. Asymmetric throws are corrected per direction; learning
  only ever grows and needs two agreeing frames, so a one-frame glitch
  can't poison a direction. A **short/weak axis** (e.g. a worn X axis that
  only reaches 60 % and never hits the normal edge) is still normalized:
  push it fully to the same side on three separate pushes and that
  confirmed limit becomes 100 % — one partial hold is never learned, and a
  later harder push raises the limit. Each trigger likewise learns its
  own full pull.
- **Any stick dead on X or Y (D-pad rescue):** the drift graph's **X L/R**
  and **Y U/D** lanes and the `raw (…)` readout under LEFT/RIGHT show
  whether the raw sensor moves. If an axis moves only partway, use the
  short-throw learning above. If raw **X** stays flat at `0.000` no matter
  how far a stick is pushed left/right, that horizontal sensor is dead —
  turn on **X: D-pad** in the **LEFT STICK** group (left stick) or **RIGHT
  STICK** group (right stick). If raw **Y** stays flat while pushing
  up/down, turn on **Y: D-pad** in the matching stick group. All four
  toggles are independent and **can be on at the same time** (each turns
  green): D-pad left/right then drives the rescued
  stick's horizontal axis and D-pad up/down drives its vertical axis at
  full deflection (so D-pad can rescue one axis, both axes of one stick,
  or axes on both sticks together). Opposite D-pad directions on the same
  axis cancel; D-pad buttons still pass through to games, any working
  axis/other stick is untouched unless its rescue is on, and raw/learning
  values stay sensor-only (so rescue never poisons calibration). All four
  settings are saved per profile; **↺ Reset profile** turns them all off.
  Available on both Windows and Linux.
- **⚡ Recalibrate now = full relearn:** it re-centers both sticks *and*
  clears every learned range (stick directions + both triggers) — rotate
  both sticks through a full circle and pull both triggers fully once
  afterwards.
- **Trigger glitch guard:** momentary dropouts (a trigger that collapses
  to 0 exactly when squeezed hard) and mid-pull jitter from a worn pot or
  flaky link are filtered before games and the learners see them — pulls
  still register on their first frame; only an abrupt collapse from a
  firm pull is bridged for ~100 ms. The dashboard's **RAW** trigger bar
  always shows the true sensor reading, so if RAW itself drops at full
  pull, that's the pad's hardware, not the software.
- **Multiple controllers:** every connected pad is tracked with its own
  profile and its own virtual pad (up to 4 XInput slots total); the
  dashboard shows whichever was used most recently.
- **Profiles** live in `%APPDATA%\restzero\` (`xinput_slot0.json` etc.) —
  delete the file for a fresh start, or use **↺ Reset profile** in the
  dashboard.
- **Status API:** the engine serves `http://127.0.0.1:8477/api/status` on
  localhost only — nothing is exposed to the network.
- **Headless:** `restzerod-win.exe` (or `restzero.exe --engine-only`) runs
  the engine without the dashboard window.
- **Known v1 limits:** no rumble pass-through; the Xbox guide button isn't
  reported by XInput.
- **Licensing:** embeds the ViGEmBus driver installer (BSD-3-Clause,
  © Nefarius Software Solutions e.U.) — see
  `restzerod-win/vendor/LICENSE-ViGEmBus.txt`. ViGEmBus is end-of-life but
  final (v1.22.0) and stable.

## Troubleshooting

| Symptom | Fix |
|---|---|
| SmartScreen "Windows protected your PC" | **More info → Run anyway.** (The app isn't code-signed; that's expected.) |
| UAC prompt declined | The app continues in **monitor mode** (diagnostics only). Run it again and approve the prompt to enable the fix. |
| Console says driver still unavailable | Reboot Windows once (the installer sometimes needs it), run again. |
| Dashboard shows "Backend not reachable" | The engine isn't running or stopped on an error — it reveals the console automatically on an engine error; otherwise click **Show console** to read the log, then run `restzero.exe` again. |
| Games don't see the corrected pad | Start `restzero.exe` **before** powering on the controller (virtual pad gets slot 0), keep the app running, and check Device Manager → "ViGEmBus Virtual Xbox 360 Controller". Games may also list *two* controllers (physical + virtual) — pick the virtual one; hiding the physical pad needs a separate tool (HidHide). |
| Left stick left/right does nothing | Watch the LEFT scope / **X L/R** graph lane while pushing left/right. If `raw` X changes, push fully each way three times to learn a short throw. If `raw` X stays `0.000`, the X sensor is dead — enable **X: D-pad** under **LEFT STICK** to use D-pad left/right for left-stick horizontal. |
| Left stick up/down does nothing | Watch the LEFT scope / **Y U/D** graph lane while pushing up/down. If `raw` Y changes, push fully each way three times to learn a short throw. If `raw` Y stays `0.000`, the Y sensor is dead — enable **Y: D-pad** under **LEFT STICK** to use D-pad up/down for left-stick vertical. |
| Right stick left/right does nothing | Watch the RIGHT scope / **X L/R** graph lane while pushing left/right. If `raw` X changes, push fully each way three times to learn a short throw. If `raw` X stays `0.000`, the X sensor is dead — enable **X: D-pad** under **RIGHT STICK** to use D-pad left/right for horizontal. |
| Right stick up/down does nothing | Watch the RIGHT scope / **Y U/D** graph lane while pushing up/down. If `raw` Y changes, push fully each way three times to learn a short throw. If `raw` Y stays `0.000`, the Y sensor is dead — enable **Y: D-pad** under **RIGHT STICK** to use D-pad up/down for vertical. |
| Console window disappeared | It starts hidden by design — click **Show console** in the dashboard; **Hide console** hides it again. |
| UAC prompt appeared with no console window | Expected on first run: the console is hidden while the bundled ViGEmBus installer asks for permission. Approve it, then use **Show console** if you want to see the log. |
| Controller not tracked | Turn it on; the console prints the slot as soon as it connects. Re-pair via Bluetooth if Windows lost it. |
