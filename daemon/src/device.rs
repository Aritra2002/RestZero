// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-640b7a9fbff74274

//! Find physical gamepads by their evdev capabilities before any device is grabbed.

use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::{fs, io};

use evdev::{AbsoluteAxisType as Axis, AttributeSetRef, BusType, Device, Key, PropType};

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

    fn matches(&self, name_filter: &str, want: Option<(u16, u16)>) -> bool {
        match want {
            Some(id) => id == (self.vid, self.pid),
            None => {
                name_filter.is_empty()
                    || self
                        .name
                        .to_lowercase()
                        .contains(&name_filter.to_lowercase())
            }
        }
    }
}

/// Find the first gamepad matching [`discover`]'s criteria.
pub fn find(
    name_filter: &str,
    want: Option<(u16, u16)>,
    exclude: &[PathBuf],
) -> io::Result<Option<(Controller, Device)>> {
    Ok(discover(name_filter, want, exclude)?.into_iter().next())
}

/// Return every eligible pad in event-number order. A VID/PID takes
/// precedence over the case-insensitive name substring; an empty name
/// with no VID/PID matches every eligible device. Never grab during a scan.
pub fn discover(
    name_filter: &str,
    want: Option<(u16, u16)>,
    exclude: &[PathBuf],
) -> io::Result<Vec<(Controller, Device)>> {
    scan(Path::new("/dev/input"), exclude, |path| {
        let (ctl, dev) = open(path)?;
        Ok(ctl.matches(name_filter, want).then_some((ctl, dev)))
    })
}

fn scan<T>(
    dir: &Path,
    exclude: &[PathBuf],
    mut probe: impl FnMut(&Path) -> io::Result<Option<T>>,
) -> io::Result<Vec<T>> {
    // evdev::enumerate discards all open errors. Keep an access diagnostic
    // for an empty scan without losing pads that the user *can* open.
    let mut found = Vec::new();
    let mut denied = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(number) = name
            .to_str()
            .and_then(|s| s.strip_prefix("event"))
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let path = entry.path();
        if exclude.contains(&path) {
            continue;
        }
        match probe(&path) {
            Ok(Some(pad)) => found.push((number, pad)),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                denied.get_or_insert_with(|| {
                    io::Error::new(e.kind(), format!("cannot access {}: {e}", path.display()))
                });
            }
            // Unrelated devices, filter misses and hot-unplug races are normal.
            _ => {}
        }
    }
    if found.is_empty() {
        if let Some(err) = denied {
            return Err(err);
        }
    }
    found.sort_unstable_by_key(|p| p.0);
    Ok(found.into_iter().map(|(_, pad)| pad).collect())
}

/// Open a specific event node or a stable by-id alias. Explicit device paths
/// get the same safety checks as automatically discovered devices.
pub fn open(path: &Path) -> io::Result<(Controller, Device)> {
    // evdev tries a read/write open before it checks capabilities. Don't
    // open unrelated character devices (e.g. a serial port) for --device.
    const INPUT_MAJOR: u32 = 13; // linux/major.h
    let meta = path.metadata()?;
    if !meta.file_type().is_char_device()
        || libc::major(meta.rdev()) != INPUT_MAJOR
        || !potential_gamepad(path)
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "expected a physical gamepad with two sticks and analog triggers",
        ));
    }
    let dev = Device::open(path)?;
    let id = dev.input_id();
    if id.bus_type() == BusType::BUS_VIRTUAL
        || !gamepad_input(
            dev.supported_keys().unwrap_or_default(),
            dev.supported_absolute_axes().unwrap_or_default(),
            dev.properties(),
            dev.supported_relative_axes().is_some(),
        )
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not a dedicated gamepad input device",
        ));
    }
    axes(&dev)?;
    let ctl = Controller {
        path: path.to_path_buf(),
        name: dev.name().unwrap_or("?").to_owned(),
        vid: id.vendor(),
        pid: id.product(),
        uniq: dev.unique_name().unwrap_or_default().to_owned(),
    };
    Ok((ctl, dev))
}

fn gamepad_input(
    keys: &AttributeSetRef<Key>,
    axes: &AttributeSetRef<Axis>,
    props: &AttributeSetRef<PropType>,
    relative: bool,
) -> bool {
    // The Linux gamepad spec requires at least South (BTN_GAMEPAD) and East.
    // A grab takes the *whole* event node. Reject keyboards, pointers, touch
    // and sensor interfaces even on composite devices with the same IDs.
    keys.contains(Key::BTN_SOUTH)
        && keys.contains(Key::BTN_EAST)
        && !relative
        && props.iter().next().is_none()
        && !axes.iter().any(|axis| axis.0 >= Axis::ABS_MT_SLOT.0)
        && !keys.iter().any(|key| {
            (Key::KEY_ESC..=Key::KEY_SPACE).contains(&key)
                || (Key::KEY_KP7..=Key::KEY_KPDOT).contains(&key)
                || (Key::BTN_LEFT..=Key::BTN_TASK).contains(&key)
                || (Key::BTN_TOOL_PEN..=Key::BTN_TOOL_QUADTAP).contains(&key)
                || (Key::KEY_NUMERIC_0..=Key::KEY_NUMERIC_9).contains(&key)
                || key == Key::KEY_POWER
        })
}

/// Stick X/Y pairs followed by left and right analog triggers, in that order.
pub fn axes(dev: &Device) -> io::Result<[Axis; 6]> {
    let supported = dev.supported_absolute_axes().unwrap_or_default();
    let abs = dev.get_abs_state()?;
    axis_layout(|axis| {
        let info = abs.get(axis.0 as usize)?;
        supported
            .contains(axis)
            .then_some((info.minimum, info.maximum))
    })
}

fn axis_layout(range: impl Fn(Axis) -> Option<(i32, i32)>) -> io::Result<[Axis; 6]> {
    let xy = [Axis::ABS_X, Axis::ABS_Y];
    let rx = [Axis::ABS_RX, Axis::ABS_RY];
    let z = [Axis::ABS_Z, Axis::ABS_RZ];
    let pedals = [Axis::ABS_BRAKE, Axis::ABS_GAS];
    // Linux's gamepad spec assigns the lower left trigger to HAT2Y.
    let lower = [Axis::ABS_HAT2Y, Axis::ABS_HAT2X];

    // Some HID layouts put the second stick on Z/RZ. Prefer RX/RY when
    // ambiguous; never infer the layout from a possibly held stick/trigger.
    let (right, triggers) = if z.map(&range) == xy.map(&range)
        && rx.map(&range) != xy.map(&range)
        && rx
            .iter()
            .all(|&a| range(a).is_some_and(|(min, _)| min >= 0))
    {
        (z, rx)
    } else {
        (rx, z)
    };
    for ([sx, sy], [lt, rt]) in [
        (right, triggers),
        (rx, pedals),
        (z, pedals),
        (rx, lower),
        (z, lower),
    ] {
        let codes = [xy[0], xy[1], sx, sy, lt, rt];
        // Exclude switches (0..1) and digital hats (-1..1) as well as bad ranges.
        if codes
            .iter()
            .all(|&a| range(a).is_some_and(|(min, max)| max.saturating_sub(min) > 2))
        {
            return Ok(codes);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "expected two sticks and two analog triggers with usable ranges",
    ))
}

/// A missing sysfs mount tells us nothing. Physical Bluetooth pads can live
/// under `devices/virtual/misc/uhid` even though uinput pads are excluded.
fn potential_gamepad(event_path: &Path) -> bool {
    !sysfs_event(event_path).is_some_and(|path| excluded_input(&path))
}

fn sysfs_event(path: &Path) -> Option<PathBuf> {
    let node = path.canonicalize().ok()?;
    Some(Path::new("/sys/class/input").join(node.file_name()?))
}

fn excluded_input(event: &Path) -> bool {
    if fs::read_link(event).is_ok_and(|target| {
        target
            .parent()
            .and_then(Path::parent)
            .is_some_and(|p| p.ends_with("devices/virtual/input"))
    }) {
        return true;
    }
    // Don't raise access warnings for unreadable headsets, keyboards or
    // touchscreens. All supported layouts use codes in the low 32 bits of
    // the sysfs bitmap. Assume usable ranges until evdev can check them.
    let Some(mask) = fs::read_to_string(event.join("device/capabilities/abs"))
        .ok()
        .and_then(|s| u64::from_str_radix(s.split_whitespace().next_back()?, 16).ok())
    else {
        return false;
    };
    axis_layout(|a| (mask & (1 << a.0) != 0).then_some((0, 255))).is_err()
}

/// Read just the supplies attached to this input node or its HID/bus parent.
pub fn battery(event_path: &Path) -> Option<String> {
    battery_for(&sysfs_event(event_path)?.join("device"))
}

fn battery_for(input: &Path) -> Option<String> {
    [
        input.join("device/power_supply"),
        input.join("power_supply"),
    ]
    .into_iter()
    .find_map(|dir| {
        fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
            let read = |field: &str| fs::read_to_string(entry.path().join(field)).ok();
            if read("present").is_some_and(|p| p.trim() == "0")
                || read("type").is_some_and(|t| t.trim() != "Battery")
            {
                return None;
            }
            if let Some(percent) = read("capacity")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .filter(|&v| v <= 100)
            {
                return Some(format!("{percent}%"));
            }
            let level = read("capacity_level")?.trim().to_ascii_lowercase();
            matches!(
                level.as_str(),
                "critical" | "low" | "normal" | "high" | "full"
            )
            .then_some(level)
        })
    })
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

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::AttributeSet;
    use std::os::unix::fs::symlink;

    fn fixture(label: &str, run: impl FnOnce(&Path)) {
        let root = std::env::temp_dir().join(format!("restzero-{label}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        run(&root);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_filter_matches_all_and_vid_pid_takes_priority_over_the_name() {
        let pad = Controller {
            path: "/dev/input/event7".into(),
            name: "Wireless Controller".into(),
            vid: 0x054c,
            pid: 0x09cc,
            uniq: String::new(),
        };
        assert!(pad.matches("", None));
        assert!(pad.matches("LESS cont", None));
        assert!(!pad.matches("xbox", None));
        assert!(pad.matches("xbox", Some((0x054c, 0x09cc))));
        assert!(!pad.matches("wireless", Some((0x045e, 0x02fd))));
    }

    #[test]
    fn uinput_is_distinct_from_bluetooth_uhid() {
        fixture("input", |root| {
            let event = root.join("event7");
            symlink("../../devices/virtual/input/input12/event7", &event).unwrap();
            assert!(excluded_input(&event));
            let bt = root.join("event8");
            symlink(
                "../../devices/virtual/misc/uhid/0005:0001/input/input13/event8",
                &bt,
            )
            .unwrap();
            assert!(!excluded_input(&bt));
        });
    }

    #[test]
    fn ignore_non_pad_nodes_before_opening_them_for_access() {
        fixture("input-capabilities", |root| {
            let caps = root.join("device/capabilities");
            fs::create_dir_all(&caps).unwrap();
            for (bitmap, skip) in [
                ("0\n", true),               // headset buttons
                ("263800001000003\n", true), // touchscreen with X/Y
                ("3003f\n", false),          // sticks, Z/RZ triggers, hat
                ("0 61b\n", false),          // sticks and brake/gas
                ("300027\n", false),         // Z/RZ stick and HAT2 triggers
                ("?\n", false),              // unknown capabilities: try evdev
            ] {
                fs::write(caps.join("abs"), bitmap).unwrap();
                assert_eq!(excluded_input(root), skip, "ABS: {bitmap}");
            }
        });
    }

    #[test]
    fn missing_sysfs_does_not_rule_out_physical_hardware() {
        assert!(potential_gamepad(Path::new("/dev/input/event4294967295")));
    }

    #[test]
    fn scan_reports_access_denied_only_when_there_are_no_matches() {
        fixture("scan", |root| {
            for name in ["event1", "event2", "event10", "event-fake", "js0"] {
                fs::write(root.join(name), b"").unwrap();
            }
            let probe = |path: &Path| match path.file_name().unwrap().to_str().unwrap() {
                "event1" => Err(io::ErrorKind::PermissionDenied.into()),
                "event2" => Ok(Some(2)),
                "event10" => Ok(Some(10)),
                _ => panic!("opened a non-event node"),
            };
            assert_eq!(scan(root, &[], probe).unwrap(), [2, 10]);
            let excluded = [root.join("event2"), root.join("event10")];
            let err = scan(root, &excluded, probe).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
            assert!(err.to_string().contains("event1"));
            assert!(scan(root, &[root.join("event1")], |_| Ok(None::<u8>))
                .unwrap()
                .is_empty());
        });
    }

    #[test]
    fn explicit_device_resolves_aliases_and_rejects_non_devices() {
        assert_eq!(
            open(Path::new("/dev/null")).err().unwrap().kind(),
            io::ErrorKind::Unsupported
        );
        fixture("event", |root| {
            let node = root.join("event4");
            let alias = root.join("usb-gamepad-event-joystick");
            fs::write(&node, b"").unwrap();
            symlink(&node, &alias).unwrap();
            assert_eq!(
                sysfs_event(&alias).unwrap(),
                Path::new("/sys/class/input/event4")
            );
            assert_eq!(
                open(&alias).err().unwrap().kind(),
                io::ErrorKind::Unsupported
            );
        });
    }

    #[test]
    fn battery_is_local_to_the_event_device_and_validated() {
        fixture("power", |root| {
            let input = root.join("input/input7");
            let supply = root.join("power_supply/gamepad");
            fs::create_dir_all(&input).unwrap();
            fs::create_dir_all(&supply).unwrap();
            fs::write(supply.join("capacity"), "57\n").unwrap();
            assert_eq!(battery_for(&input), None);
            symlink(root, input.join("device")).unwrap();
            assert_eq!(battery_for(&input).as_deref(), Some("57%"));
            fs::write(supply.join("capacity"), "101").unwrap();
            assert_eq!(battery_for(&input), None);
            fs::write(supply.join("capacity_level"), "Low\n").unwrap();
            assert_eq!(battery_for(&input).as_deref(), Some("low"));
            fs::write(supply.join("present"), "0\n").unwrap();
            assert_eq!(battery_for(&input), None);
        });
    }

    const XY: [Axis; 2] = [Axis::ABS_X, Axis::ABS_Y];
    const RX_RY: [Axis; 2] = [Axis::ABS_RX, Axis::ABS_RY];
    const Z_RZ: [Axis; 2] = [Axis::ABS_Z, Axis::ABS_RZ];

    #[test]
    fn axis_order_for_standard_and_alternate_pads() {
        let pedals = [Axis::ABS_BRAKE, Axis::ABS_GAS];
        let lower = [Axis::ABS_HAT2Y, Axis::ABS_HAT2X];
        for (stick, triggers) in [
            (RX_RY, Z_RZ),
            (RX_RY, pedals),
            (Z_RZ, pedals),
            (RX_RY, lower),
        ] {
            let expected = [XY[0], XY[1], stick[0], stick[1], triggers[0], triggers[1]];
            let found = axis_layout(|a| expected.contains(&a).then_some((0, 255)));
            assert_eq!(found.unwrap(), expected);
        }
    }

    #[test]
    fn identify_z_rz_stick_by_range_even_with_six_axes_present() {
        let found = axis_layout(|a| match a {
            Axis::ABS_X | Axis::ABS_Y | Axis::ABS_Z | Axis::ABS_RZ => Some((-32768, 32767)),
            Axis::ABS_RX | Axis::ABS_RY => Some((0, 255)),
            _ => None,
        });
        assert_eq!(
            found.unwrap(),
            [XY[0], XY[1], Z_RZ[0], Z_RZ[1], RX_RY[0], RX_RY[1]]
        );
    }

    #[test]
    fn missing_or_broken_axis_never_becomes_a_control() {
        let standard = [XY, RX_RY, Z_RZ].concat();
        for broken in &standard {
            for bad in [None, Some((7, 7)), Some((255, 0)), Some((0, 1))] {
                assert!(axis_layout(|a| if a == *broken {
                    bad
                } else {
                    standard.contains(&a).then_some((0, 255))
                })
                .is_err());
            }
        }
        assert!(axis_layout(|a| match a {
            Axis::ABS_X | Axis::ABS_Y | Axis::ABS_RX | Axis::ABS_RY => Some((-128, 127)),
            Axis::ABS_HAT2X | Axis::ABS_HAT2Y => Some((-1, 1)),
            _ => None,
        })
        .is_err());
    }

    #[test]
    fn require_gamepad_buttons_and_reject_mixed_input_interfaces() {
        let mut buttons = AttributeSet::from_iter([Key::BTN_SOUTH]);
        let mut axes = AttributeSet::from_iter([XY, RX_RY, Z_RZ].concat());
        let props = AttributeSet::new();
        assert!(!gamepad_input(&buttons, &axes, &props, false));
        buttons.insert(Key::BTN_EAST);
        buttons.insert(Key::KEY_RECORD); // Xbox Share
        assert!(gamepad_input(&buttons, &axes, &props, false));
        assert!(!gamepad_input(&buttons, &axes, &props, true));
        for key in [
            Key::KEY_A,
            Key::KEY_SPACE,
            Key::KEY_KP1,
            Key::BTN_LEFT,
            Key::BTN_TOUCH,
        ] {
            buttons.insert(key);
            assert!(!gamepad_input(&buttons, &axes, &props, false));
            buttons.remove(key);
        }
        for prop in [PropType::POINTER, PropType::DIRECT, PropType::ACCELEROMETER] {
            assert!(!gamepad_input(
                &buttons,
                &axes,
                &AttributeSet::from_iter([prop]),
                false
            ));
        }
        axes.insert(Axis::ABS_MT_POSITION_X);
        assert!(!gamepad_input(&buttons, &axes, &props, false));
    }
}
