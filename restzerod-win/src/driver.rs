// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-2a5c21d6e99119d7

//! The signed ViGEmBus installer is bundled for systems missing the driver.
//! Only the first attempt to connect a virtual pad may request installation.
//! Windows handles elevation (`runas`); the installer runs `/quiet /norestart`.

use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Official ViGEmBus 1.22.0 x64 installer (BSD-3-Clause — see
/// `vendor/LICENSE-ViGEmBus.txt`), embedded at build time.
const INSTALLER: &[u8] = include_bytes!("../vendor/ViGEmBus_1.22.0_x64_x86_arm64.exe");

/// NUL-terminated UTF-16 for the Win32 `W` APIs.
fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Stage the bundled installer into `%TEMP%` and run it elevated + silent.
/// `Ok(())` on exit code 0 (success) or 3010 (success, reboot advised).
pub fn install(shutdown: &AtomicBool) -> Result<(), String> {
    let path = std::env::temp_dir().join("restzero-ViGEmBus-setup.exe");
    fs::write(&path, INSTALLER)
        .map_err(|e| format!("could not stage the ViGEmBus installer: {e}"))?;

    let exe = wide(&path.to_string_lossy());
    let params = wide("/quiet /norestart");
    let verb = wide("runas"); // ← this is what raises the UAC prompt

    unsafe {
        use winapi::shared::minwindef::{DWORD, FALSE};
        use winapi::shared::winerror::WAIT_TIMEOUT;
        use winapi::um::errhandlingapi::GetLastError;
        use winapi::um::handleapi::CloseHandle;
        use winapi::um::processthreadsapi::GetExitCodeProcess;
        use winapi::um::shellapi::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
        use winapi::um::synchapi::WaitForSingleObject;
        use winapi::um::winbase::WAIT_OBJECT_0;
        use winapi::um::winuser::SW_SHOWNORMAL;

        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as DWORD;
        info.fMask = SEE_MASK_NOCLOSEPROCESS; // keep hProcess so we can wait
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = SW_SHOWNORMAL;

        if shutdown.load(Ordering::Acquire) {
            let _ = fs::remove_file(&path);
            return Err("RestZero is shutting down".into());
        }
        if ShellExecuteExW(&mut info) == FALSE {
            let err = GetLastError();
            let _ = fs::remove_file(&path);
            return Err(if err == 1223 {
                // ERROR_CANCELLED — user said No to the UAC prompt.
                "the Windows permission prompt was declined — RestZero installs \
                 its driver once; please approve the Windows dialog"
                    .into()
            } else {
                format!("could not start the ViGEmBus installer (Windows error {err})")
            });
        }
        if info.hProcess.is_null() {
            let _ = fs::remove_file(&path);
            return Err("the ViGEmBus installer did not start".into());
        }

        let result = crate::wait_for_installer(shutdown, Duration::from_secs(180), |ms| {
            let mut code: DWORD = 0;
            match WaitForSingleObject(info.hProcess, ms) {
                WAIT_TIMEOUT => Ok(None),
                WAIT_OBJECT_0 if GetExitCodeProcess(info.hProcess, &mut code) != FALSE => {
                    Ok(Some(code))
                }
                _ => Err(format!(
                    "Cannot read ViGEmBus installer status (Windows error {})",
                    GetLastError()
                )),
            }
        });
        CloseHandle(info.hProcess);
        let _ = fs::remove_file(&path);

        match result? {
            0 | 3010 => Ok(()), // 3010 = success, reboot suggested
            1602 | 1603 => Err("the ViGEmBus installer was cancelled or failed".into()),
            other => Err(format!("the ViGEmBus installer exited with code {other}")),
        }
    }
}
