// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-20267efda8721f12

//! Per-controller calibration profiles, persisted as JSON.
//!
//! Keyed by [`device_key`] = `vid:pid:uniq` where `uniq` is the Bluetooth MAC
//! (or USB serial) — so a profile follows the *physical controller*, no matter
//! which `eventN` node it lands on after reconnecting.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Profile of one stick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StickProfile {
    /// Center estimate (normalized).
    pub center: (f64, f64),
    /// Deadzone radius (normalized).
    pub deadzone: f64,
    /// Learned full-scale throw per direction, normalized: `[X+, X−, Y+, Y−]`.
    /// Many pads never report ±1.0 at the physical stop (and each direction
    /// may stop at a different value); normalizing each direction by its own
    /// largest observed push guarantees a full deflection reads as full
    /// output — in every direction, on both sticks. `0` = unlearned for
    /// that direction → pure passthrough.
    #[serde(default)]
    pub full_scale: [f64; 4],
}

impl Default for StickProfile {
    fn default() -> Self {
        Self {
            center: (0.0, 0.0),
            deadzone: 0.08,
            full_scale: [0.0; 4],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// `vid:pid:uniq` — see [`device_key`].
    pub key: String,
    pub left: StickProfile,
    pub right: StickProfile,
    /// Trigger rest baselines as `(LT, RT)` deflection fractions (`0..1`).
    /// `0.0` = not yet learned. Optional so v1 files still load.
    #[serde(default)]
    pub triggers: (f64, f64),
    /// Learned full-pull throw per trigger as `(LT, RT)` deflection
    /// fractions — a trigger whose physical stop reports only 0.94 still
    /// reaches 100 % output. `0.0` = unlearned → passthrough.
    #[serde(default)]
    pub trigger_full: (f64, f64),
    /// Rescue a dead left-stick X axis by driving left-stick X from the
    /// D-pad's left/right buttons (full deflection while held). Off by
    /// default; a calibration can't restore a sensor that never moves.
    #[serde(default)]
    pub rescue_lx: bool,
    /// Rescue a dead left-stick Y axis from D-pad up/down.
    #[serde(default)]
    pub rescue_ly: bool,
    /// Rescue a dead right-stick X axis by driving right-stick X from the
    /// D-pad's left/right buttons (full deflection while held). Off by
    /// default; a calibration can't restore a sensor that never moves.
    #[serde(default)]
    pub rescue_rx: bool,
    /// Rescue a dead right-stick Y axis from D-pad up/down. All four rescue
    /// flags are independent and can be enabled at once.
    #[serde(default)]
    pub rescue_ry: bool,
    /// Unix seconds of last save.
    pub updated_at_unix: u64,
    /// Schema version for future migration.
    pub schema: u32,
}

pub const SCHEMA: u32 = 1;

impl Profile {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            left: StickProfile::default(),
            right: StickProfile::default(),
            triggers: (0.0, 0.0),
            trigger_full: (0.0, 0.0),
            rescue_lx: false,
            rescue_ly: false,
            rescue_rx: false,
            rescue_ry: false,
            updated_at_unix: now_unix(),
            schema: SCHEMA,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("profile serializes")
    }

    pub fn from_json(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }
}

/// Stable identity for a physical controller.
///
/// `uniq` may be empty (some HID devices expose no serial) — the key then
/// degrades to `vid:pid`, which still distinguishes different models.
pub fn device_key(vid: u16, pid: u16, uniq: &str) -> String {
    let base = format!("{vid:04x}:{pid:04x}");
    if uniq.is_empty() {
        base
    } else {
        format!("{base}:{uniq}")
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Sanitize a device key for use as a filename.
///
/// Windows forbids `:` in filenames (and parses `xinput:slot0` as a device
/// namespace → `ERROR_INVALID_PARAMETER`), so colons become `_` everywhere —
/// keys keep their colons, only the filename changes. [`load`] falls back to
/// the legacy colon name so pre-change profiles still open.
fn file_for(dir: &Path, key: &str) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect();
    dir.join(format!("{safe}.json"))
}

/// Pre-sanitization naming (colons allowed) — only used as a read fallback.
fn legacy_file_for(dir: &Path, key: &str) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_') { c } else { '_' })
        .collect();
    dir.join(format!("{safe}.json"))
}

/// Save `profile` under `dir`, creating the directory if needed.
pub fn save(dir: &Path, profile: &Profile) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut p = profile.clone();
    p.updated_at_unix = now_unix();
    // write-then-rename so a crash never truncates an existing profile
    let target = file_for(dir, &profile.key);
    let tmp = target.with_extension("json.tmp");
    fs::write(&tmp, p.to_json())?;
    fs::rename(&tmp, &target)
}

/// Load the profile for `key`, or `Ok(None)` if it doesn't exist yet.
pub fn load(dir: &Path, key: &str) -> io::Result<Option<Profile>> {
    let path = file_for(dir, key);
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Profiles saved before the filename sanitization carried colons.
            match fs::read_to_string(legacy_file_for(dir, key)) {
                Ok(s) => s,
                Err(e2) if e2.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e2) => return Err(e2),
            }
        }
        Err(e) => return Err(e),
    };
    Profile::from_json(&raw)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Default storage location: `$RESTZERO_CONFIG_DIR`, else
/// `%APPDATA%\restzero` on Windows, else `~/.config/restzero`.
pub fn default_dir() -> PathBuf {
    if let Ok(d) = std::env::var("RESTZERO_CONFIG_DIR") {
        return PathBuf::from(d);
    }
    #[cfg(windows)]
    if let Ok(d) = std::env::var("APPDATA") {
        return PathBuf::from(d).join("restzero");
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join(".config").join("restzero")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "restzero-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn key_format() {
        assert_eq!(device_key(0x045e, 0x02e0, "83:25:80:40:43:4a"),
                   "045e:02e0:83:25:80:40:43:4a");
        assert_eq!(device_key(0x045e, 0x02e0, ""), "045e:02e0");
    }

    #[test]
    fn json_roundtrip() {
        let mut p = Profile::new("045e:02e0:aa:bb");
        p.left.center = (0.03, -0.02);
        p.left.deadzone = 0.1;
        let back = Profile::from_json(&p.to_json()).expect("roundtrip");
        assert_eq!(back.left.center, (0.03, -0.02));
        assert_eq!(back.left.deadzone, 0.1);
        assert_eq!(back.key, "045e:02e0:aa:bb");
        assert_eq!(back.schema, SCHEMA);
    }

    #[test]
    fn save_and_load() {
        let dir = tmpdir("save-load");
        let key = device_key(0x045e, 0x02e0, "83:25:80:40:43:4a");
        let mut p = Profile::new(&key);
        p.right.center = (0.07, 0.01);
        save(&dir, &p).expect("save");

        let loaded = load(&dir, &key).expect("load").expect("exists");
        assert_eq!(loaded.right.center, (0.07, 0.01));
        assert!(loaded.updated_at_unix > 0);

        // unknown key → None, not an error
        assert!(load(&dir, "dead:beef").expect("no error").is_none());
    }

    #[test]
    fn load_missing_dir_is_none_not_error() {
        let dir = tmpdir("missing");
        assert!(load(&dir, "045e:02e0").expect("ok").is_none());
    }

    #[test]
    fn v1_file_without_triggers_still_loads() {
        // A profile written before trigger calibration existed has no
        // `triggers` field — it must load with the default (unlearned).
        let dir = tmpdir("v1-compat");
        fs::create_dir_all(&dir).unwrap();
        let legacy = r#"{
            "key": "045e:02e0:aa",
            "left": { "center": [0.01, -0.02], "deadzone": 0.08 },
            "right": { "center": [0.003, 0.12], "deadzone": 0.08 },
            "updated_at_unix": 1798098152,
            "schema": 1
        }"#;
        fs::write(file_for(&dir, "045e:02e0:aa"), legacy).unwrap();
        let p = load(&dir, "045e:02e0:aa").expect("ok").expect("exists");
        assert_eq!(p.triggers, (0.0, 0.0));
        assert_eq!(p.right.center, (0.003, 0.12));
        assert!(
            !p.rescue_lx && !p.rescue_ly && !p.rescue_rx && !p.rescue_ry,
            "rescue flags default off"
        );
        // and re-saving persists the new field
        save(&dir, &p).expect("save");
        let raw = fs::read_to_string(file_for(&dir, "045e:02e0:aa")).unwrap();
        assert!(raw.contains("triggers"), "field missing from {raw}");
    }

    #[test]
    fn corrupt_file_is_error_not_panic() {
        let dir = tmpdir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        fs::write(file_for(&dir, "bad:key"), "{ not json").unwrap();
        assert!(load(&dir, "bad:key").is_err());
    }

    #[test]
    fn hostile_key_stays_inside_dir() {
        let dir = tmpdir("hostile");
        let f = file_for(&dir, "../../etc/passwd");
        assert!(f.starts_with(&dir), "path escaped: {f:?}");
        assert!(!f.to_string_lossy().contains(".."), "contains ..: {f:?}");
    }

    #[test]
    fn filenames_never_contain_colon() {
        // Windows rejects ':' in filenames (error 87 on save) — keys keep
        // their colons, filenames must not.
        let dir = tmpdir("nocolon");
        let key = device_key(0x045e, 0x02e0, "83:25:80:40:43:4a");
        let f = file_for(&dir, &key);
        assert!(!f.to_string_lossy().contains(':'), "colon in {f:?}");
        // and the profile still round-trips under the sanitized name
        let mut p = Profile::new(&key);
        p.right.center = (0.05, 0.0);
        save(&dir, &p).expect("save");
        assert_eq!(
            load(&dir, &key).expect("load").expect("exists").right.center,
            (0.05, 0.0)
        );
    }

    #[test]
    fn legacy_colon_filename_still_loads() {
        // Profiles written before sanitization used colons in the filename.
        let dir = tmpdir("legacy");
        fs::create_dir_all(&dir).unwrap();
        let key = "045e:02e0:aa:bb";
        let p = Profile::new(key);
        fs::write(legacy_file_for(&dir, key), p.to_json()).unwrap();
        let loaded = load(&dir, key).expect("load").expect("exists");
        assert_eq!(loaded.key, key);
    }
}
