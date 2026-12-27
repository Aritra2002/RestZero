// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-640b7a9fbff74274

//! Physical controller discovery: find the Xbox pad among `/dev/input/event*`.

use std::io;
use std::path::PathBuf;

use evdev::{Device, InputId};

/// Identity of the matched controller.
#[derive(Debug, Clone)]
pub struct Controller {
    pub path: PathBuf,
    pub name: String,
    pub vid: u16,
    pub pid: u16,
    /// Bluetooth MAC (or USB serial); may be empty.
    pub uniq: String,
}

impl Controller {
    pub fn device_key(&self) -> String {
        restzero_core::device_key(self.vid, self.pid, &self.uniq)
    }
}

/// Find the first gamepad matching name substring or VID/PID.
///
/// * `name_filter` — case-insensitive substring of the device name.
/// * `want` — optional `(vid, pid)` exact match.
/// * `exclude` — paths to skip (our own virtual pad).
pub fn find(
    name_filter: &str,
    want: Option<(u16, u16)>,
    exclude: &[PathBuf],
) -> io::Result<Option<(Controller, Device)>> {
    let needle = name_filter.to_lowercase();
    for (path, dev) in evdev::enumerate() {
        if exclude.contains(&path) {
            continue;
        }
        let name = dev.name().unwrap_or("").to_string();
        let id: InputId = dev.input_id();
        let (vid, pid) = (id.vendor(), id.product());
        let name_hit = !needle.is_empty() && name.to_lowercase().contains(&needle);
        let id_hit = want == Some((vid, pid));
        if !name_hit && !id_hit {
            continue;
        }
        // Must expose stick axes or it's not a pad we can fix.
        let has_abs = dev
            .supported_absolute_axes()
            .map(|s| s.contains(evdev::AbsoluteAxisType::ABS_X) && s.contains(evdev::AbsoluteAxisType::ABS_Y))
            .unwrap_or(false);
        if !has_abs {
            continue;
        }
        // Skip uinput-created devices (our own or a stale RestZero pad from a
        // previous run): they clone the controller's name/IDs but sit at
        // /sys/devices/virtual/input/ with no parent device, unlike real
        // hardware which is a child of a bus device (uhid, usb, platform…).
        if !has_bus_parent(&path) {
            continue;
        }
        let uniq = dev.unique_name().unwrap_or("").to_string();
        let ctl = Controller {
            path: path.clone(),
            name,
            vid,
            pid,
            uniq,
        };
        return Ok(Some((ctl, dev)));
    }
    Ok(None)
}

/// True if the event node's input device has a parent device in sysfs.
///
/// uinput-created devices (`/sys/devices/virtual/input/inputN`) have no
/// `device/device` link; real hardware always does (uhid, usb, platform…).
fn has_bus_parent(event_path: &std::path::Path) -> bool {
    let Some(name) = event_path.file_name() else {
        return true;
    };
    let link = std::path::Path::new("/sys/class/input").join(name).join("device/device");
    match std::fs::read_link(&link) {
        Ok(_) => true,
        // Can't tell (no sysfs here?) — don't exclude on a guess.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    }
}

/// Human-readable listing of all input devices (for `--list`).
pub fn list() -> Vec<(PathBuf, String, u16, u16)> {
    let mut out = Vec::new();
    for (path, dev) in evdev::enumerate() {
        let name = dev.name().unwrap_or("?").to_string();
        let id = dev.input_id();
        out.push((path, name, id.vendor(), id.product()));
    }
    out
}
