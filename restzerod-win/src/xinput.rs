// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-415499a362e977ea

//! XInput slot polling, battery status and motor output.
//!
//! The ViGEm virtual pad also occupies an XInput slot — it must be
//! excluded, or the pipeline would "correct" its own output (feedback
//! loop). The exclusion is re-evaluated every tick because user indices
//! shift when devices connect/disconnect.

use winapi::shared::winerror::ERROR_DEVICE_NOT_CONNECTED;
pub use winapi::um::xinput::XUSER_MAX_COUNT;
use winapi::um::xinput::{
    XInputGetBatteryInformation, XInputGetCapabilities, XInputGetState, XInputSetState,
    BATTERY_DEVTYPE_GAMEPAD, BATTERY_LEVEL_EMPTY, BATTERY_LEVEL_FULL, BATTERY_LEVEL_LOW,
    BATTERY_LEVEL_MEDIUM, BATTERY_TYPE_ALKALINE, BATTERY_TYPE_DISCONNECTED, BATTERY_TYPE_NIMH,
    BATTERY_TYPE_WIRED, XINPUT_BATTERY_INFORMATION, XINPUT_CAPABILITIES, XINPUT_STATE,
    XINPUT_VIBRATION,
};

use crate::pipeline::RawPad;

/// Raw state of one connected slot, or `None` if that slot is empty.
pub fn poll_slot(index: u32) -> Option<RawPad> {
    let mut state: XINPUT_STATE = unsafe { std::mem::zeroed() };
    let err = unsafe { XInputGetState(index, &mut state) };
    if err != 0 {
        // 0 = success; any other status on a live call is
        // ERROR_DEVICE_NOT_CONNECTED (1167) in practice.
        return None;
    }
    let g = state.Gamepad;
    Some(RawPad {
        thumb_lx: g.sThumbLX,
        thumb_ly: g.sThumbLY,
        thumb_rx: g.sThumbRX,
        thumb_ry: g.sThumbRY,
        lt: g.bLeftTrigger,
        rt: g.bRightTrigger,
        buttons: g.wButtons,
    })
}

/// All connected slots that are not one of our own virtual pads.
///
/// The exclusion is re-evaluated every tick because user indices shift
/// when devices connect/disconnect — including our own.
pub fn connected_slots(exclude: &[u32]) -> Vec<u32> {
    (0..XUSER_MAX_COUNT)
        .filter(|i| !exclude.contains(i) && poll_slot(*i).is_some())
        .collect()
}

/// Supported buttons and vibration are independent of the current state.
/// Some older drivers don't supply a capabilities report.
pub fn capabilities(index: u32) -> (Option<u32>, bool) {
    let mut caps: XINPUT_CAPABILITIES = unsafe { std::mem::zeroed() };
    let known = unsafe { XInputGetCapabilities(index, 0, &mut caps) } == 0;
    let motors = caps.Vibration;
    (
        known.then_some(u32::from(caps.Gamepad.wButtons)),
        crate::has_motors(known.then_some((motors.wLeftMotorSpeed, motors.wRightMotorSpeed))),
    )
}

/// XInput reports four charge levels, with no meaningful level on a wired pad.
pub fn battery(index: u32) -> Option<String> {
    if index >= XUSER_MAX_COUNT {
        return None;
    }
    let mut info = XINPUT_BATTERY_INFORMATION {
        BatteryType: BATTERY_TYPE_DISCONNECTED,
        BatteryLevel: BATTERY_LEVEL_EMPTY,
    };
    if unsafe { XInputGetBatteryInformation(index, BATTERY_DEVTYPE_GAMEPAD, &mut info) } != 0 {
        return None;
    }
    battery_label(info.BatteryType, info.BatteryLevel).map(str::to_owned)
}

fn battery_label(kind: u8, level: u8) -> Option<&'static str> {
    match kind {
        BATTERY_TYPE_WIRED => Some("wired"),
        BATTERY_TYPE_ALKALINE | BATTERY_TYPE_NIMH => match level {
            BATTERY_LEVEL_EMPTY => Some("empty"),
            BATTERY_LEVEL_LOW => Some("low"),
            BATTERY_LEVEL_MEDIUM => Some("medium"),
            BATTERY_LEVEL_FULL => Some("full"),
            _ => None,
        },
        _ => None,
    }
}

fn vibration(large: u8, small: u8) -> XINPUT_VIBRATION {
    // ViGEm gives us one byte per motor. Map 0..255 to all of 0..65535.
    XINPUT_VIBRATION {
        wLeftMotorSpeed: u16::from(large) * 257,
        wRightMotorSpeed: u16::from(small) * 257,
    }
}

pub(crate) fn set_rumble(index: u32, large: u8, small: u8) -> Result<(), String> {
    let mut motors = vibration(large, small);
    match unsafe { XInputSetState(index, &mut motors) } {
        0 => Ok(()),
        // Detach can race the final stop. Never retry it on a reused slot.
        ERROR_DEVICE_NOT_CONNECTED if large == 0 && small == 0 => Ok(()),
        err => Err(format!(
            "XInputSetState failed on slot {index} (Windows error {err})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{battery_label, vibration};
    use winapi::um::xinput::*;

    #[test]
    fn only_known_wireless_batteries_have_a_level() {
        assert_eq!(
            battery_label(BATTERY_TYPE_WIRED, BATTERY_LEVEL_EMPTY),
            Some("wired")
        );
        assert_eq!(
            battery_label(BATTERY_TYPE_DISCONNECTED, BATTERY_LEVEL_FULL),
            None
        );
        assert_eq!(battery_label(BATTERY_TYPE_UNKNOWN, BATTERY_LEVEL_LOW), None);
        assert_eq!(battery_label(BATTERY_TYPE_NIMH, 9), None);
        for kind in [BATTERY_TYPE_ALKALINE, BATTERY_TYPE_NIMH] {
            assert_eq!(battery_label(kind, BATTERY_LEVEL_EMPTY), Some("empty"));
            assert_eq!(battery_label(kind, BATTERY_LEVEL_LOW), Some("low"));
            assert_eq!(battery_label(kind, BATTERY_LEVEL_MEDIUM), Some("medium"));
            assert_eq!(battery_label(kind, BATTERY_LEVEL_FULL), Some("full"));
        }
    }

    #[test]
    fn vibration_preserves_both_motors_and_full_range() {
        let v = vibration(255, 1);
        assert_eq!((v.wLeftMotorSpeed, v.wRightMotorSpeed), (65535, 257));
        let v = vibration(0, 0);
        assert_eq!((v.wLeftMotorSpeed, v.wRightMotorSpeed), (0, 0));
    }
}
