// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-e6b1f63944801215

//! Windows console visibility control.
//!
//! The one-file app is built as a GUI-subsystem executable, allocates its
//! own console (so engine logs are never lost and the parent shell is never
//! touched), and keeps it hidden until the dashboard asks to show it. The
//! same toggle works when the engine runs as `restzerod-win.exe`, except a
//! console shared with a parent terminal is left alone.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};

use winapi::shared::minwindef::DWORD;
use winapi::um::consoleapi::AllocConsole;
use winapi::um::fileapi::{CreateFileW, OPEN_EXISTING};
use winapi::um::handleapi::INVALID_HANDLE_VALUE;
use winapi::um::processenv::SetStdHandle;
use winapi::um::winbase::{STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use winapi::um::wincon::{
    AttachConsole, GetConsoleProcessList, GetConsoleWindow, ATTACH_PARENT_PROCESS,
};
use winapi::um::winnt::{FILE_SHARE_READ, FILE_SHARE_WRITE, GENERIC_READ, GENERIC_WRITE};
use winapi::um::winuser::{IsWindowVisible, SetForegroundWindow, ShowWindow, SW_HIDE, SW_SHOW};

static VISIBLE: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Point Rust's standard streams at the current console buffers. Needed
/// after `AttachConsole`; also makes `AllocConsole` deterministic before the
/// first log line.
unsafe fn bind_stdio() {
    let access = GENERIC_READ | GENERIC_WRITE;
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
    let out = CreateFileW(
        wide("CONOUT$").as_ptr(),
        access,
        share,
        ptr::null_mut(),
        OPEN_EXISTING,
        0,
        ptr::null_mut(),
    );
    if out != INVALID_HANDLE_VALUE {
        SetStdHandle(STD_OUTPUT_HANDLE, out);
        SetStdHandle(STD_ERROR_HANDLE, out);
    }
    let inp = CreateFileW(
        wide("CONIN$").as_ptr(),
        access,
        share,
        ptr::null_mut(),
        OPEN_EXISTING,
        0,
        ptr::null_mut(),
    );
    if inp != INVALID_HANDLE_VALUE {
        SetStdHandle(STD_INPUT_HANDLE, inp);
    }
}

/// True only when this process is the sole owner of its console. A console
/// inherited from `cmd.exe` also belongs to the shell and must not be hidden.
fn exclusive_console() -> bool {
    let mut pid: DWORD = 0;
    unsafe { GetConsoleProcessList(&mut pid, 1) == 1 }
}

/// Default mode for `restzero.exe`: allocate a private console, redirect
/// logs into it, and hide its window immediately.
pub fn init_hidden() {
    unsafe {
        let mut hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            if AllocConsole() == 0 {
                VISIBLE.store(false, Ordering::SeqCst);
                return;
            }
            bind_stdio();
            hwnd = GetConsoleWindow();
        }
        if hwnd.is_null() {
            VISIBLE.store(false, Ordering::SeqCst);
        } else if exclusive_console() {
            ShowWindow(hwnd, SW_HIDE);
            VISIBLE.store(false, Ordering::SeqCst);
        } else {
            VISIBLE.store(IsWindowVisible(hwnd) != 0, Ordering::SeqCst);
        }
    }
}

/// CLI / headless mode: use the parent terminal when there is one,
/// otherwise allocate a visible console. Never hides anything.
pub fn init_visible() {
    unsafe {
        let mut hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 && AllocConsole() == 0 {
                VISIBLE.store(false, Ordering::SeqCst);
                return;
            }
            bind_stdio();
            hwnd = GetConsoleWindow();
        }
        if hwnd.is_null() {
            VISIBLE.store(false, Ordering::SeqCst);
            return;
        }
        if exclusive_console() {
            if IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
        VISIBLE.store(IsWindowVisible(hwnd) != 0, Ordering::SeqCst);
    }
}

/// Flip the console window's visibility. Returns the new visible state.
/// A shared parent console is left untouched.
pub fn toggle() -> bool {
    unsafe {
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            if AllocConsole() == 0 {
                VISIBLE.store(false, Ordering::SeqCst);
                return false;
            }
            bind_stdio();
            let hwnd = GetConsoleWindow();
            if hwnd.is_null() {
                VISIBLE.store(false, Ordering::SeqCst);
                return false;
            }
            // A freshly allocated console starts visible; sync to that
            // before flipping so the first toggle always hides it.
            VISIBLE.store(IsWindowVisible(hwnd) != 0, Ordering::SeqCst);
        }
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() || !exclusive_console() {
            let visible = !hwnd.is_null() && IsWindowVisible(hwnd) != 0;
            VISIBLE.store(visible, Ordering::SeqCst);
            return visible;
        }
        let want_show = !VISIBLE.load(Ordering::SeqCst);
        ShowWindow(hwnd, if want_show { SW_SHOW } else { SW_HIDE });
        if want_show {
            SetForegroundWindow(hwnd);
        }
        VISIBLE.store(want_show, Ordering::SeqCst);
        want_show
    }
}

/// Reveal the console (used when the engine stops with an error while the
/// console is hidden).
pub fn show() -> bool {
    unsafe {
        let mut hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            if AllocConsole() == 0 {
                VISIBLE.store(false, Ordering::SeqCst);
                return false;
            }
            bind_stdio();
            hwnd = GetConsoleWindow();
        }
        if hwnd.is_null() {
            VISIBLE.store(false, Ordering::SeqCst);
            return false;
        }
        if exclusive_console() {
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            VISIBLE.store(true, Ordering::SeqCst);
            true
        } else {
            let visible = IsWindowVisible(hwnd) != 0;
            VISIBLE.store(visible, Ordering::SeqCst);
            visible
        }
    }
}

pub fn is_visible() -> bool {
    VISIBLE.load(Ordering::SeqCst)
}
