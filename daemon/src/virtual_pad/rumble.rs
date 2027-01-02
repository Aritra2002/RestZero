// SPDX-License-Identifier: AGPL-3.0-or-later
// dFX:AN-f68a149ea424a74b

//! Translate uinput effect slots to the effects owned by this physical pad.

use std::io;

use evdev::uinput::{UInputEvent, VirtualDevice};
use evdev::{Device, FFEffect, FFEffectData, FFEffectKind, InputEventKind, UInputEventType};

pub(super) struct Rumble {
    slots: Slots<FFEffect>,
    pending: Vec<UInputEvent>,
}

impl Rumble {
    pub(super) fn new(count: usize) -> Self {
        Self {
            slots: Slots::new(count),
            pending: Vec::new(),
        }
    }

    pub(super) fn pump(
        &mut self,
        dev: &mut VirtualDevice,
        src: &mut Device,
        enabled: bool,
    ) -> io::Result<()> {
        self.slots.set_enabled(enabled);
        // One nonblocking evdev batch per tick. Reuse the buffer to release
        // the borrow on `dev` before beginning any uinput requests.
        match dev.fetch_events() {
            Ok(events) => self.pending.extend(events),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                return Ok(())
            }
            Err(e) => return Err(e),
        }

        let mut result = Ok(());
        for event in self.pending.drain(..) {
            // A process can be waiting on each upload/erase ioctl. Finish
            // the entire batch even after a failed hardware operation.
            result = result.and(self.slots.process(dev, src, event));
        }
        result
    }
}

impl Slots<FFEffect> {
    fn process(
        &mut self,
        dev: &mut VirtualDevice,
        src: &mut Device,
        event: UInputEvent,
    ) -> io::Result<()> {
        match event.kind() {
            InputEventKind::UInput(code) if code == UInputEventType::UI_FF_UPLOAD.0 => {
                let mut request = dev.process_ff_upload(event).map_err(io::Error::other)?;
                // Linux has already assigned a virtual ID. Only FF_RUMBLE
                // is advertised; the hardware may assign a different ID.
                let result = self.upload(src, request.effect_id(), request.effect());
                request.set_retval(retval(&result));
                result // Drop completes UI_END_FF_UPLOAD, including on error.
            }
            InputEventKind::UInput(code) if code == UInputEventType::UI_FF_ERASE.0 => {
                let mut request = dev.process_ff_erase(event).map_err(io::Error::other)?;
                let result = self.erase(request.effect_id());
                request.set_retval(retval(&result));
                result
            }
            InputEventKind::ForceFeedback(id) => self.play(src, id, event.value()),
            _ => Ok(()),
        }
    }
}

/// Owning a physical effect reserves it; dropping it stops and erases it.
trait Effect: Sized {
    type Source;
    fn upload(src: &mut Self::Source, data: FFEffectData) -> io::Result<Self>;
    fn update(&mut self, data: FFEffectData) -> io::Result<()>;
    fn play(&mut self, count: i32) -> io::Result<()>;
}

impl Effect for FFEffect {
    type Source = Device;

    fn upload(src: &mut Device, data: FFEffectData) -> io::Result<Self> {
        src.upload_ff_effect(data)
    }

    fn update(&mut self, data: FFEffectData) -> io::Result<()> {
        FFEffect::update(self, data)
    }

    fn play(&mut self, count: i32) -> io::Result<()> {
        if count == 0 {
            self.stop()
        } else {
            FFEffect::play(self, count)
        }
    }
}

struct Slot<E> {
    data: FFEffectData,
    motor: Option<E>,
}

struct Slots<E> {
    entries: Vec<Option<Slot<E>>>,
    enabled: bool,
}

impl<E: Effect> Slots<E> {
    fn new(count: usize) -> Self {
        Self {
            entries: (0..count).map(|_| None).collect(),
            enabled: false,
        }
    }

    fn set_enabled(&mut self, enabled: bool) {
        if self.enabled && !enabled {
            // EVIOCRMFF also stops playback. Keep only the definitions so
            // games needn't re-upload after a later unmute.
            for slot in self.entries.iter_mut().flatten() {
                slot.motor = None;
            }
        }
        self.enabled = enabled;
    }

    fn upload(&mut self, src: &mut E::Source, id: i16, data: FFEffectData) -> io::Result<()> {
        if !matches!(data.kind, FFEffectKind::Rumble { .. }) {
            return Err(invalid());
        }
        let entry = self.entries.get_mut(id as usize).ok_or_else(invalid)?;
        if let Some(Slot {
            data: saved,
            motor: Some(motor),
        }) = entry
        {
            // Update in place even on devices with just one effect slot.
            motor.update(data)?;
            *saved = data;
        } else {
            let motor = self.enabled.then(|| E::upload(src, data)).transpose()?;
            *entry = Some(Slot { data, motor });
        }
        Ok(())
    }

    fn play(&mut self, src: &mut E::Source, id: u16, count: i32) -> io::Result<()> {
        if !self.enabled || count < 0 {
            return Ok(());
        }
        if let Some(Some(slot)) = self.entries.get_mut(id as usize) {
            if slot.motor.is_none() && count > 0 {
                slot.motor = Some(E::upload(src, slot.data)?);
            }
            if let Some(motor) = &mut slot.motor {
                motor.play(count)?;
            }
        }
        Ok(())
    }

    fn erase(&mut self, id: u32) -> io::Result<()> {
        let entry = self.entries.get_mut(id as usize).ok_or_else(invalid)?;
        *entry = None;
        Ok(())
    }
}

fn invalid() -> io::Error {
    io::Error::from_raw_os_error(libc::EINVAL)
}

fn retval(result: &io::Result<()>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(e) => -e.raw_os_error().filter(|n| *n > 0).unwrap_or(libc::EIO),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use evdev::FFReplay;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Debug, PartialEq)]
    enum Write {
        Upload(FFEffectData),
        Update(FFEffectData),
        Play(i32),
        Erase,
    }

    // One log per physical effect, independent of the virtual slot number.
    struct Motor(Rc<RefCell<Vec<Write>>>);

    impl Effect for Motor {
        type Source = Vec<Rc<RefCell<Vec<Write>>>>;

        fn upload(src: &mut Self::Source, data: FFEffectData) -> io::Result<Self> {
            let log = Rc::new(RefCell::new(vec![Write::Upload(data)]));
            src.push(log.clone());
            Ok(Self(log))
        }

        fn update(&mut self, data: FFEffectData) -> io::Result<()> {
            self.0.borrow_mut().push(Write::Update(data));
            Ok(())
        }

        fn play(&mut self, count: i32) -> io::Result<()> {
            self.0.borrow_mut().push(Write::Play(count));
            Ok(())
        }
    }

    impl Drop for Motor {
        fn drop(&mut self) {
            self.0.borrow_mut().push(Write::Erase);
        }
    }

    fn vibration(strength: u16) -> FFEffectData {
        FFEffectData {
            direction: 0,
            trigger: Default::default(),
            replay: FFReplay {
                length: 50,
                delay: 4,
            },
            kind: FFEffectKind::Rumble {
                strong_magnitude: strength,
                weak_magnitude: 42,
            },
        }
    }

    #[test]
    fn slots_route_updates_repeats_stops_and_erasure_to_the_correct_motor() {
        let mut motors = Vec::new();
        let mut slots = Slots::<Motor>::new(2);
        slots.set_enabled(true);
        let a = vibration(30);
        let b = vibration(600);
        slots.upload(&mut motors, 1, a).unwrap();
        slots.upload(&mut motors, 0, b).unwrap();
        slots.play(&mut motors, 1, 3).unwrap();
        slots.upload(&mut motors, 1, b).unwrap();
        slots.play(&mut motors, 1, 0).unwrap();
        slots.erase(1).unwrap();
        slots.play(&mut motors, 1, 1).unwrap();
        slots.play(&mut motors, 0, 1).unwrap();
        drop(slots);
        assert_eq!(motors.len(), 2);
        assert_eq!(
            *motors[0].borrow(),
            [
                Write::Upload(a),
                Write::Play(3),
                Write::Update(b),
                Write::Play(0),
                Write::Erase
            ]
        );
        assert_eq!(
            *motors[1].borrow(),
            [Write::Upload(b), Write::Play(1), Write::Erase]
        );
    }

    #[test]
    fn mute_releases_the_motor_and_only_a_fresh_play_restarts_it() {
        let mut motors = Vec::new();
        let mut slots = Slots::<Motor>::new(1);
        slots.set_enabled(true);
        let a = vibration(200);
        let b = vibration(500);
        slots.upload(&mut motors, 0, a).unwrap();
        slots.play(&mut motors, 0, 1).unwrap();
        slots.set_enabled(false);
        slots.upload(&mut motors, 0, b).unwrap();
        slots.play(&mut motors, 0, 2).unwrap();
        slots.set_enabled(true);
        slots.play(&mut motors, 0, 0).unwrap();
        assert_eq!(motors.len(), 1);
        assert_eq!(
            *motors[0].borrow(),
            [Write::Upload(a), Write::Play(1), Write::Erase]
        );
        slots.play(&mut motors, 0, 4).unwrap();
        assert_eq!(*motors[1].borrow(), [Write::Upload(b), Write::Play(4)]);
    }

    #[test]
    fn bad_requests_return_negative_errno_and_never_touch_a_motor() {
        let mut motors = Vec::new();
        let mut slots = Slots::<Motor>::new(1);
        slots.set_enabled(true);
        let data = vibration(200);
        for id in [-1, 1, i16::MAX] {
            assert_eq!(retval(&slots.upload(&mut motors, id, data)), -libc::EINVAL);
        }
        let other = FFEffectData {
            kind: FFEffectKind::Damper,
            ..data
        };
        assert_eq!(retval(&slots.upload(&mut motors, 0, other)), -libc::EINVAL);
        assert_eq!(retval(&slots.erase(u32::MAX)), -libc::EINVAL);
        slots.play(&mut motors, u16::MAX, 1).unwrap();
        assert!(motors.is_empty());
        assert_eq!(retval(&Ok(())), 0);
        assert_eq!(
            retval(&Err(io::Error::from_raw_os_error(libc::ENOSPC))),
            -libc::ENOSPC
        );
        assert_eq!(retval(&Err(io::Error::other("driver error"))), -libc::EIO);
    }
}
