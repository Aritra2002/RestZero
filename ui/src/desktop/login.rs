// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-04893f7906cdd247

#[cfg(target_os = "linux")]
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[cfg(target_os = "linux")]
fn autostart(config: Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf, String> {
    config
        .filter(|dir| dir.is_absolute())
        .or_else(|| {
            home.filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(".config"))
        })
        .map(|dir| dir.join("autostart/restzero.desktop"))
        .ok_or_else(|| "Cannot find your configuration directory".into())
}

#[cfg(target_os = "linux")]
fn desktop_exec(exe: &Path) -> Result<String, String> {
    let path = exe
        .to_str()
        .ok_or("Desktop entries require a UTF-8 executable path")?;
    // Desktop Entry §7: quote the executable as a single argument. The key
    // file unescapes backslashes before the Exec parser sees the argument.
    let mut exec = String::from("\"");
    for ch in path.chars() {
        match ch {
            '\\' => exec.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                exec.push_str(r"\\");
                exec.push(ch);
            }
            '%' => exec.push_str("%%"),
            '\n' => exec.push_str(r"\n"),
            '\r' => exec.push_str(r"\r"),
            '\t' => exec.push_str(r"\t"),
            '\0' | '=' => return Err("Invalid executable path for a desktop entry".into()),
            _ => exec.push(ch),
        }
    }
    exec.push('"');
    Ok(exec)
}

#[cfg(target_os = "linux")]
fn enabled_at(path: &Path, command: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|text| {
        text.lines()
            .any(|line| line.strip_prefix("Exec=") == Some(command))
            && !text.lines().any(|line| {
                matches!(
                    line.trim(),
                    "Hidden=true" | "X-GNOME-Autostart-enabled=false"
                )
            })
    })
}

#[cfg(target_os = "linux")]
fn set_at(path: &Path, command: Option<&str>) -> io::Result<()> {
    use io::Write;
    let Some(command) = command else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=RestZero\nExec={command}\nTerminal=false\n"
    );
    fs::create_dir_all(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    // Replace atomically, without following a preexisting symlink at `path`.
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp)?;
    let result = file
        .write_all(entry.as_bytes())
        .and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(target_os = "linux")]
fn login_path() -> Result<PathBuf, String> {
    autostart(
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

#[cfg(target_os = "linux")]
fn current_command() -> Result<String, String> {
    desktop_exec(&std::env::current_exe().map_err(|e| e.to_string())?)
}

#[cfg(target_os = "linux")]
pub fn login_enabled() -> bool {
    login_path().is_ok_and(|path| current_command().is_ok_and(|cmd| enabled_at(&path, &cmd)))
}

#[cfg(target_os = "linux")]
pub fn set_login(enabled: bool) -> Result<(), String> {
    let command = enabled.then(current_command).transpose()?;
    set_at(&login_path()?, command.as_deref()).map_err(|e| format!("Cannot update autostart: {e}"))
}

#[cfg(any(windows, test))]
fn run_value(path: impl Iterator<Item = u16>) -> Result<Vec<u16>, String> {
    let quote = u16::from(b'"');
    let mut command = vec![quote];
    for ch in path {
        if ch == 0 || ch == quote {
            return Err("Invalid executable path for Windows startup".into());
        }
        command.push(ch);
    }
    command.push(quote);
    if command.len() > 260 {
        return Err("The Windows startup command exceeds 260 characters".into());
    }
    command.push(0);
    Ok(command)
}

#[cfg(windows)]
pub use registry::{login_enabled, set_login};

#[cfg(windows)]
mod registry {
    use super::super::wide;
    use std::{io, os::windows::ffi::OsStrExt, ptr::null_mut};
    use winapi::um::{winnt::REG_SZ, winreg::*};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "RestZero";

    fn current_command() -> Result<Vec<u16>, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        super::run_value(exe.as_os_str().encode_wide())
    }

    pub fn login_enabled() -> bool {
        let Ok(expected) = current_command() else {
            return false;
        };
        let mut value = vec![0u16; expected.len()];
        let mut bytes = (value.len() * 2) as u32;
        // The registry APIs take byte counts, including the UTF-16 terminator.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(NAME).as_ptr(),
                RRF_RT_REG_SZ,
                null_mut(),
                value.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        status == 0 && value == expected
    }

    pub fn set_login(enabled: bool) -> Result<(), String> {
        let (key, name) = (wide(RUN), wide(NAME));
        let status = if enabled {
            let value = current_command()?;
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    (value.len() * 2) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        };
        let error = io::Error::from_raw_os_error(status);
        if status == 0 || (!enabled && error.kind() == io::ErrorKind::NotFound) {
            Ok(())
        } else {
            Err(format!("Cannot update Windows startup: {error}"))
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn login_enabled() -> bool {
    false
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn set_login(_: bool) -> Result<(), String> {
    Err("Start at login is unavailable on this platform".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_keeps_one_quoted_utf16_argument_and_a_terminator() {
        let value = run_value(r"C:\Users\Zoë\Game pads\RestZero.exe".encode_utf16()).unwrap();
        assert_eq!(
            String::from_utf16(&value).unwrap(),
            "\"C:\\Users\\Zoë\\Game pads\\RestZero.exe\"\0"
        );
        assert!(run_value("a\"b".encode_utf16()).is_err());
        assert!(run_value("a\0b".encode_utf16()).is_err());
        assert!(run_value("a".repeat(260).encode_utf16()).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn autostart_uses_only_absolute_config_paths() {
        assert_eq!(
            autostart(Some("/local/config".into()), None).unwrap(),
            Path::new("/local/config/autostart/restzero.desktop")
        );
        assert_eq!(
            autostart(Some("relative".into()), Some("/home/zoe".into())).unwrap(),
            Path::new("/home/zoe/.config/autostart/restzero.desktop")
        );
        assert!(autostart(None, Some("".into())).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn desktop_exec_escapes_both_the_argument_and_the_key_file() {
        use std::os::unix::ffi::OsStrExt;
        let exe = Path::new("/home/Zoë/Game pads/50% '\"$`\\restzero");
        assert_eq!(
            desktop_exec(exe).unwrap(),
            r#""/home/Zoë/Game pads/50%% '\\"\\$\\`\\\\restzero""#
        );
        assert_eq!(
            desktop_exec(Path::new("/a\nname\r\t")).unwrap(),
            r#""/a\nname\r\t""#
        );
        assert!(desktop_exec(Path::new(std::ffi::OsStr::from_bytes(b"/\xff"))).is_err());
        assert!(desktop_exec(Path::new("/invalid=path")).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn setting_and_clearing_an_isolated_entry_is_idempotent() {
        let root = std::env::temp_dir().join(format!("restzero-login-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let file = root.join("autostart/restzero.desktop");
        let command = r#""/tmp/Game pads/restzero""#;
        assert!(!enabled_at(&file, command));
        set_at(&file, None).unwrap();
        assert!(!file.parent().unwrap().exists());
        set_at(&file, Some(command)).unwrap();
        set_at(&file, Some(command)).unwrap();
        assert!(enabled_at(&file, command));
        assert!(!enabled_at(&file, r#""/old/restzero""#));
        let contents = std::fs::read_to_string(&file).unwrap();
        assert!(contents.starts_with("[Desktop Entry]\n"));
        assert!(contents.lines().any(|line| line == "Type=Application"));
        assert!(contents
            .lines()
            .any(|line| line == r#"Exec="/tmp/Game pads/restzero""#));
        std::fs::write(&file, format!("{contents}Hidden=true\n")).unwrap();
        assert!(!enabled_at(&file, command));
        set_at(&file, None).unwrap();
        set_at(&file, None).unwrap();
        assert!(!file.exists());
        let target = root.join("other");
        std::fs::write(&target, "unrelated").unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        set_at(&file, Some(command)).unwrap();
        assert_eq!(std::fs::read_to_string(target).unwrap(), "unrelated");
        std::fs::remove_dir_all(root).unwrap();
    }
}
