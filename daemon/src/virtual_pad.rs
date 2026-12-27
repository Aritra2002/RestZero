// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-a567ed899dfa5101

//! uinput virtual gamepad: clone the physical controller's capabilities so
//! games/Android see an identical device, with our corrected values.

use std::io;
use std::path::PathBuf;

use evdev::uinput::{VirtualDevice, VirtualDeviceBuilder};
use evdev::{AbsInfo, Device, InputEvent, InputId, UinputAbsSetup};

pub struct VirtualPad {
    dev: VirtualDevice,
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
        let name = src.name().unwrap_or("RestZero virtual pad");
        let id: InputId = src.input_id();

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

        let mut dev = b.build()?;

        // Resolve the /dev/input/eventN node the kernel assigned us.
        let node = dev
            .enumerate_dev_nodes_blocking()?
            .filter_map(|r| r.ok())
            .find(|p| p.to_string_lossy().contains("event"));

        Ok(Self { dev, node })
    }

    pub fn emit(&mut self, events: &[InputEvent]) -> io::Result<()> {
        self.dev.emit(events)
    }
}
