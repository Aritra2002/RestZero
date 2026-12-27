// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-415499a362e977ea

//! XInput slot polling.
//!
//! The ViGEm virtual pad also occupies an XInput slot — it must be
//! excluded, or the pipeline would "correct" its own output (feedback
//! loop). The exclusion is re-evaluated every tick because user indices
//! shift when devices connect/disconnect.

use winapi::um::xinput::{XInputGetState, XINPUT_STATE};
pub use winapi::um::xinput::XUSER_MAX_COUNT;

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
