// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-4b83deddde9b85eb

//! The notification icon belongs to a hidden window on its own message loop.

use super::{wide, Signals, TrayEvent};
use std::mem;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering};
use winapi::shared::minwindef::{BOOL, FALSE, LPARAM, LRESULT, TRUE, UINT, WPARAM};
use winapi::shared::windef::{HWND, HWND__, POINT};
use winapi::um::{
    commctrl::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    libloaderapi::GetModuleHandleW,
    processthreadsapi::GetCurrentThreadId,
    shellapi::*,
    winuser::*,
};

const NOTIFY: UINT = WM_APP + 1;
const SHOW: UINT = WM_APP + 2;
const MENU: UINT = WM_APP + 3;

pub(super) struct Native {
    ui_thread: u32,
    window: AtomicPtr<HWND__>,
}

impl Native {
    pub(super) fn new() -> Self {
        Self {
            ui_thread: unsafe { GetCurrentThreadId() },
            window: AtomicPtr::new(null_mut()),
        }
    }

    pub(super) fn wake_worker(&self) {
        let hwnd = self.window.load(Ordering::SeqCst);
        if !hwnd.is_null() {
            // Interrupt both a modal TrackPopupMenu and a blocking GetMessage.
            unsafe {
                PostMessageW(hwnd, WM_CANCELMODE, 0, 0);
                PostMessageW(hwnd, WM_NULL, 0, 0);
            }
        }
    }

    pub(super) fn wake_dashboard(&self) {
        // winit repaints via WM_PAINT, which can be suppressed while hidden.
        // Wake just the UI thread's application window, never its helper window.
        unsafe extern "system" fn show(hwnd: HWND, _: LPARAM) -> BOOL {
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_APPWINDOW != 0 {
                if IsWindowVisible(hwnd) == FALSE {
                    ShowWindowAsync(hwnd, SW_SHOWNA);
                }
                return FALSE;
            }
            TRUE
        }
        unsafe {
            EnumThreadWindows(self.ui_thread, Some(show), 0);
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Show,
    Menu,
}

fn action(notification: u32) -> Option<Action> {
    match notification & 0xffff {
        NIN_SELECT | NIN_KEYSELECT => Some(Action::Show),
        WM_CONTEXTMENU => Some(Action::Menu),
        // The default protocol sends raw mouse messages with no packed ID.
        WM_LBUTTONUP if notification >> 16 == 0 => Some(Action::Show),
        WM_RBUTTONUP if notification >> 16 == 0 => Some(Action::Menu),
        _ => None,
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    // All optional fields are flags, integers, arrays or nullable handles.
    let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
    data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data
}

fn add_icon(hwnd: HWND) -> bool {
    let mut data = icon_data(hwnd);
    data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    data.uCallbackMessage = NOTIFY;
    let tip = wide("RestZero");
    data.szTip[..tip.len()].copy_from_slice(&tip);
    unsafe {
        // Both binaries embed restzero.ico as resource 1. LR_SHARED gives
        // ownership to Windows; the caller must not call DestroyIcon on it.
        data.hIcon = LoadImageW(
            GetModuleHandleW(null()),
            MAKEINTRESOURCEW(1),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_SHARED,
        )
        .cast();
        if data.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &mut data) == FALSE {
            return false;
        }
        *data.u.uVersion_mut() = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &mut data);
    }
    true
}

// Translate even synchronously delivered shell notifications into messages
// for the Rust loop. No Rust pointers are stored on the native window.
unsafe extern "system" fn callback(
    hwnd: HWND,
    message: UINT,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    taskbar_created: usize,
) -> LRESULT {
    match message {
        NOTIFY => {
            let next = match action(l as u32) {
                Some(Action::Show) => SHOW,
                Some(Action::Menu) => MENU,
                None => return 0,
            };
            PostMessageW(hwnd, next, w, l);
        }
        WM_CLOSE | WM_DESTROY => PostQuitMessage(0),
        _ if message == taskbar_created as UINT => {
            // Explorer has restarted. If restoring the icon fails, leave
            // the loop so the dashboard is made visible again.
            if !add_icon(hwnd) {
                PostMessageW(hwnd, WM_CANCELMODE, 0, 0);
                PostQuitMessage(1);
            }
        }
        _ => return DefSubclassProc(hwnd, message, w, l),
    }
    0
}

fn popup(hwnd: HWND, message: &MSG) -> Option<TrayEvent> {
    let mut position = POINT {
        x: message.wParam as i16 as i32,
        y: (message.wParam >> 16) as i16 as i32,
    };
    // The menu and its owner are both local to this thread. TrackPopupMenu
    // returns the command synchronously, so the menu can be destroyed here.
    let selected = unsafe {
        if message.lParam >> 16 == 0 || (position.x == -1 && position.y == -1) {
            GetCursorPos(&mut position);
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Some(TrayEvent::Show);
        }
        let items = AppendMenuW(menu, MF_STRING, 1, wide("Show RestZero").as_ptr()) != FALSE
            && AppendMenuW(menu, MF_STRING, 2, wide("Quit RestZero").as_ptr()) != FALSE;
        let command = if items {
            SetForegroundWindow(hwnd);
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                position.x,
                position.y,
                0,
                hwnd,
                null(),
            )
        } else {
            1 // No menu available: restore access to the dashboard.
        };
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        command
    };
    match selected {
        1 => Some(TrayEvent::Show),
        2 => Some(TrayEvent::Quit),
        _ => None,
    }
}

struct TrayWindow<'a> {
    hwnd: HWND,
    native: &'a Native,
}

impl Drop for TrayWindow<'_> {
    fn drop(&mut self) {
        self.native.window.store(null_mut(), Ordering::SeqCst);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &mut icon_data(self.hwnd));
            RemoveWindowSubclass(self.hwnd, Some(callback), 1);
            DestroyWindow(self.hwnd);
        }
    }
}

pub(super) fn run(signals: &Signals) -> Result<(), String> {
    // Use a hidden top-level window to receive TaskbarCreated broadcasts.
    // The built-in STATIC class requires no process-wide class registration.
    let created = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) };
    if created == 0 {
        return Err("Cannot monitor the Windows notification area".into());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null_mut(),
        )
    };
    if hwnd.is_null() {
        return Err(format!(
            "Cannot create tray window: {}",
            std::io::Error::last_os_error()
        ));
    }
    let _window = TrayWindow {
        hwnd,
        native: &signals.native,
    };
    if unsafe { SetWindowSubclass(hwnd, Some(callback), 1, created as usize) } == FALSE {
        return Err("Cannot receive notification icon events".into());
    }
    signals.native.window.store(hwnd, Ordering::SeqCst);
    if signals.stopping() {
        return Ok(());
    }
    if !add_icon(hwnd) {
        return Err("Cannot add RestZero to the Windows notification area".into());
    }
    signals.registered();

    let mut message: MSG = unsafe { mem::zeroed() };
    while !signals.stopping() {
        if unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } <= 0 {
            return Err("The Windows notification area is unavailable".into());
        }
        match message.message {
            SHOW => signals.emit(TrayEvent::Show),
            MENU => {
                if let Some(event) = popup(hwnd, &message) {
                    signals.emit(event);
                }
            }
            _ => unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_keyboard_and_mouse_activation_and_legacy_callbacks() {
        let packed = 1 << 16; // Version 4 packs the icon ID into the high word.
        assert_eq!(action(packed | NIN_SELECT), Some(Action::Show));
        assert_eq!(action(packed | NIN_KEYSELECT), Some(Action::Show));
        assert_eq!(action(packed | WM_CONTEXTMENU), Some(Action::Menu));
        assert_eq!(action(WM_LBUTTONUP), Some(Action::Show));
        assert_eq!(action(WM_RBUTTONUP), Some(Action::Menu));
        assert_eq!(action(packed | WM_MOUSEMOVE), None);
        assert_eq!(action(packed | WM_RBUTTONUP), None);
    }
}
