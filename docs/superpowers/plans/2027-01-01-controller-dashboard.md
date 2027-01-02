<!--
SPDX-License-Identifier: AGPL-3.0-or-later
dFX:AN-171d44b6a1a4deaf
-->

# RestZero controller dashboard implementation plan

Preserve the existing Calibration Deck, embedded engine, profile compatibility, platform release layout and attribution. Use the selected controller as the unit of calibration, diagnostics and profile history. The approved navigation is Live, Health Check, Profiles and Settings.

1. **Controller safety** — cover two connected pads, reconnects, failed saves, malformed files, locked learning, rest detection, a cancelled draft and a complete calibration in `core/tests/controller_management.rs`. Run `cargo +1.100.1 test -p restzero-core --test controller_management`. Implement a shared normalized pipeline in `core/src/controller.rs`, atomic per-device profile storage in `core/src/profile.rs` and targeted acknowledgements in `core/src/status.rs`.
2. **Input and output** — drive the common controller from Linux evdev and Windows XInput. Validate Linux axis layouts and physical device discovery, test D-pad polarity and simulated input frames, and run the existing Windows synthetic pipeline suite on Linux. Clear lost outputs, reacquire available slots, forward vibration on supported devices and report battery and errors. Keep standalone engine entry points.
3. **Dashboard** — retain live scopes, history, button lights, standby and motion preference. Test actual versus animated measurements, time-based history, command progress, display scaling and recovery. Implement selection, lock, quick recenter, guided calibration, Health Check, game profiles, import/export, undo, advanced tuning and desktop preferences. Verify keyboard operation, narrow windows, zoom and reduced motion with simulated status data.
4. **Delivery** — refresh player and development instructions. Run `cargo +1.100.1 test --workspace --locked`, build the Linux UI and cross-build the Windows app with MinGW. Check the version, source fingerprint, build ID, generated manifest and `scripts/verify-provenance.sh --require-binaries`. Keep hardware-only checks explicit: physical controllers, native Windows driver, reconnect, rumble, game selection and desktop tray integration.
