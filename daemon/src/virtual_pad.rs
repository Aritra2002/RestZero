// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a567ed899dfa5101

//! uinput virtual gamepad: clone the physical controller's capabilities so
//! games/Android see an identical device, with our corrected values.

use std::borrow::Cow;
use std::io;
use std::os::fd::{AsRawFd, RawFd};
use std::path::{Path, PathBuf};

use evdev::uinput::{VirtualDevice, VirtualDeviceBuilder};
use evdev::{
    AbsInfo, AttributeSet, AttributeSetRef, BusType, Device, EventType, FFEffectType, InputEvent,
    InputId, UinputAbsSetup,
};

mod rumble;
use rumble::Rumble;

fn virtual_name(name: &str) -> &str {
    // evdev 0.12 asserts name.len() + 1 < UINPUT_MAX_NAME_SIZE.
    &name[..name.floor_char_boundary(libc::UINPUT_MAX_NAME_SIZE - 2)]
}

fn virtual_id(id: InputId, has_sysfs: bool) -> InputId {
    if has_sysfs {
        id
    } else {
        // The scanner cannot see the uinput symlink or learn our event node.
        InputId::new(
            BusType::BUS_VIRTUAL,
            id.vendor(),
            id.product(),
            id.version(),
        )
    }
}

fn file_flags(fd: RawFd) -> io::Result<i32> {
    // SAFETY: F_GETFL takes only the descriptor and returns its flags by value.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(flags)
}

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = file_flags(fd)?;
    // SAFETY: F_SETFL takes an integer third argument and borrows the fd.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn rumble_slots(fd: RawFd, supported: &AttributeSetRef<FFEffectType>, max: usize) -> usize {
    // Device::open can silently fall back to a read-only fd.
    if supported.contains(FFEffectType::FF_RUMBLE)
        && file_flags(fd).is_ok_and(|flags| flags & libc::O_ACCMODE == libc::O_RDWR)
    {
        // FF_MAX_EFFECTS == FF_GAIN: higher codes are device controls.
        max.min(FFEffectType::FF_GAIN.0 as usize)
    } else {
        0
    }
}

/// EV_FF writes can also reach the physical device's evdev readers. Sending
/// them back to uinput would feed playback commands into our own event queue.
fn input_frame(events: &[InputEvent]) -> Cow<'_, [InputEvent]> {
    let input = |e: &InputEvent| {
        !matches!(
            e.event_type(),
            EventType::FORCEFEEDBACK | EventType::FORCEFEEDBACKSTATUS
        )
    };
    if events.iter().all(input) {
        Cow::Borrowed(events)
    } else {
        Cow::Owned(events.iter().copied().filter(input).collect())
    }
}

pub struct VirtualPad {
    dev: VirtualDevice,
    rumble: Option<Rumble>,
    /// Event node assigned by the kernel (e.g. `/dev/input/event6`).
    pub node: Option<PathBuf>,
}

impl VirtualPad {
    /// Build a virtual pad mirroring `src`'s name, IDs, keys and abs axes.
    ///
    /// `seed` supplies corrected initial values for axes we rewrite (sticks);
    /// without it the kernel's cached raw values (including drift) would be
    /// visible to readers before our first emitted frame.
    pub fn clone_from(src: &Device, seed: &[(u16, i32)]) -> io::Result<Self> {
        let slots = rumble_slots(
            src.as_raw_fd(),
            src.supported_ff().unwrap_or_default(),
            src.max_ff_effects(),
        );
        let (mut dev, rumble) = match Self::build(src, seed, slots) {
            Ok(dev) => (dev, (slots != 0).then(|| Rumble::new(slots))),
            Err(e) if slots != 0 => {
                // An unavailable uinput FF implementation must not take
                // away the user's corrected input device.
                let dev = Self::build(src, seed, 0)?;
                eprintln!("RestZero: virtual pad created without rumble: {e}");
                (dev, None)
            }
            Err(e) => return Err(e),
        };
        let node = dev
            .enumerate_dev_nodes_blocking()
            .ok()
            .and_then(|mut nodes| nodes.find_map(Result::ok));
        Ok(Self { dev, rumble, node })
    }

    fn build(src: &Device, seed: &[(u16, i32)], slots: usize) -> io::Result<VirtualDevice> {
        let name = virtual_name(src.name().unwrap_or("RestZero virtual pad"));
        let id = virtual_id(src.input_id(), Path::new("/sys/class/input").is_dir());

        let mut b = VirtualDeviceBuilder::new()?;
        b = b.name(name.as_bytes());
        b = b.input_id(id);

        // Clone key (button) capabilities.
        if let Some(keys) = src.supported_keys() {
            b = b.with_keys(keys)?;
        }

        // Clone absolute axes with their exact ranges/fuzz/flat.
        let abs_state = src.get_abs_state()?;
        if let Some(axes) = src.supported_absolute_axes() {
            for axis in axes.iter() {
                let info = abs_state[axis.0 as usize];
                let value = seed
                    .iter()
                    .find(|(code, _)| *code == axis.0)
                    .map(|(_, v)| *v)
                    .unwrap_or(info.value);
                let setup = UinputAbsSetup::new(
                    axis,
                    AbsInfo::new(
                        value,
                        info.minimum,
                        info.maximum,
                        info.fuzz,
                        info.flat,
                        info.resolution,
                    ),
                );
                b = b.with_absolute_axis(&setup)?;
            }
        }

        // Clone switches (rare on pads; harmless).
        if let Some(sws) = src.supported_switches() {
            b = b.with_switches(sws)?;
        }

        if slots != 0 {
            b = b
                .with_ff(&AttributeSet::from_iter([FFEffectType::FF_RUMBLE]))?
                .with_ff_effects_max(slots as u32);
        }
        let dev = b.build()?;
        if slots != 0 {
            set_nonblocking(dev.as_raw_fd())?;
        }
        Ok(dev)
    }

    pub fn rumble_supported(&self) -> bool {
        self.rumble.is_some()
    }

    /// Service virtual requests even while muted so games never wait for a
    /// timeout. A disabled or unsupported motor produces no playback.
    pub fn pump_rumble(&mut self, src: &mut Device, enabled: bool) -> io::Result<()> {
        if let Some(rumble) = &mut self.rumble {
            rumble.pump(&mut self.dev, src, enabled)?;
        }
        Ok(())
    }

    pub fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.dev.emit(&input_frame(events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::Key;
    use std::os::unix::net::UnixStream;

    #[test]
    fn long_names_fit_the_evdev_builder_without_splitting_utf8() {
        let name = format!("{}🎮 Pad", "a".repeat(77));
        assert_eq!(virtual_name(&name), "a".repeat(77));
        assert_eq!(virtual_name("Arcade"), "Arcade");
    }

    #[test]
    fn virtual_bus_marks_the_clone_when_sysfs_is_unavailable() {
        let id = InputId::new(BusType::BUS_BLUETOOTH, 12, 34, 56);
        assert_eq!(
            virtual_id(id.clone(), true).bus_type(),
            BusType::BUS_BLUETOOTH
        );
        let clone = virtual_id(id, false);
        assert_eq!(clone.bus_type(), BusType::BUS_VIRTUAL);
        assert_eq!(
            (clone.vendor(), clone.product(), clone.version()),
            (12, 34, 56)
        );
    }

    #[test]
    fn only_advertise_rumble_on_a_writable_device_with_effect_slots() {
        let (device, _) = UnixStream::pair().unwrap();
        let rw = device.as_raw_fd();
        let ro = std::fs::File::open("/dev/null").unwrap();
        let ff = AttributeSet::from_iter([FFEffectType::FF_RUMBLE]);
        assert_eq!(rumble_slots(rw, &ff, 12), 12);
        assert_eq!(rumble_slots(rw, &ff, 0), 0);
        assert_eq!(rumble_slots(ro.as_raw_fd(), &ff, 12), 0);
        assert_eq!(
            rumble_slots(rw, &AttributeSet::from_iter([FFEffectType::FF_GAIN]), 12),
            0
        );
        assert_eq!(rumble_slots(rw, &ff, usize::MAX), 96);
    }

    #[test]
    fn nonblocking_reads_return_immediately_on_an_idle_descriptor() {
        use std::io::Read;
        let (mut device, _peer) = UnixStream::pair().unwrap();
        set_nonblocking(device.as_raw_fd()).unwrap();
        assert_ne!(
            file_flags(device.as_raw_fd()).unwrap() & libc::O_NONBLOCK,
            0
        );
        assert_eq!(
            device.read(&mut [0; 4]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn feedback_echoes_do_not_reenter_the_virtual_device() {
        let button = InputEvent::new(EventType::KEY, Key::BTN_SOUTH.0, 1);
        let frame = [
            InputEvent::new(EventType::FORCEFEEDBACK, 4, 2),
            button,
            InputEvent::new(EventType::FORCEFEEDBACKSTATUS, 4, 0),
        ];
        let filtered = input_frame(&frame);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].kind(), button.kind());
        assert_eq!(filtered[0].value(), 1);
        assert!(matches!(
            input_frame(&[button]),
            std::borrow::Cow::Borrowed(_)
        ));
    }
}
