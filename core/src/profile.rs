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

/// Learning and response controls. Missing fields use the original v1 behavior.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tuning {
    pub locked: bool,
    pub learn_range: bool,
    pub trigger_guard: bool,
    pub rumble: bool,
    pub hold_ms: u64,
    pub sample_ms: u64,
    pub noise: f64,
    pub response: f64,
    pub trigger_deadzone: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            locked: false,
            learn_range: true,
            trigger_guard: true,
            rumble: true,
            hold_ms: crate::RestConfig::default().hold_ms,
            sample_ms: crate::AutoConfig::default().window_ms,
            noise: crate::RestConfig::default().noise_floor,
            response: 1.0,
            trigger_deadzone: 0.0,
        }
    }
}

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
    /// Older files use `0.0` for both unknown and fully released.
    #[serde(default)]
    pub triggers: (f64, f64),
    /// Distinguish a measured zero from a new profile on reconnect.
    #[serde(default)]
    pub trigger_measured: [bool; 2],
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
    #[serde(default)]
    pub tuning: Tuning,
    /// Unix seconds of last save.
    pub updated_at_unix: u64,
    /// Schema version for future migration.
    pub schema: u32,
}

pub const SCHEMA: u32 = 1;
pub const MAX_PROFILES: usize = 32;

impl Profile {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            left: StickProfile::default(),
            right: StickProfile::default(),
            triggers: (0.0, 0.0),
            trigger_measured: [false; 2],
            trigger_full: (0.0, 0.0),
            rescue_lx: false,
            rescue_ly: false,
            rescue_rx: false,
            rescue_ry: false,
            tuning: Tuning::default(),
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

    pub fn validate(&self) -> Result<(), String> {
        use crate::{
            calibrator::MAX_CENTER,
            throw::{SHORT_FULL_MIN, TRIGGER_FULL_MIN},
        };
        if self.schema != SCHEMA {
            return Err(format!("Unsupported profile version {}", self.schema));
        }
        for stick in [&self.left, &self.right] {
            if !(-MAX_CENTER..=MAX_CENTER).contains(&stick.center.0)
                || !(-MAX_CENTER..=MAX_CENTER).contains(&stick.center.1)
                || !(0.0..=0.9).contains(&stick.deadzone)
                || stick
                    .full_scale
                    .iter()
                    .any(|v| *v != 0.0 && !(SHORT_FULL_MIN..=1.0).contains(v))
            {
                return Err("Invalid stick center, range or deadzone".into());
            }
        }
        if [self.triggers.0, self.triggers.1]
            .iter()
            .any(|v| !(0.0..=0.30).contains(v))
            || [self.trigger_full.0, self.trigger_full.1]
                .iter()
                .any(|v| *v != 0.0 && !(TRIGGER_FULL_MIN..=1.0).contains(v))
        {
            return Err("Invalid trigger baseline or travel".into());
        }
        let t = &self.tuning;
        if !(1000..=15000).contains(&t.hold_ms)
            || !(500..=5000).contains(&t.sample_ms)
            || !(0.005..=0.08).contains(&t.noise)
            || !(0.5..=2.0).contains(&t.response)
            || !(0.0..=0.4).contains(&t.trigger_deadzone)
        {
            return Err("Calibration settings out of range".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Revision {
    pub label: String,
    pub at: u64,
    pub data: Profile,
}

fn default_name() -> String {
    "Default".into()
}

/// Keep the active v1 profile at the root of the file. Presets and undo
/// snapshots are written in the same atomic rename, including on switches.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Preset {
    #[serde(flatten)]
    pub data: Profile,
    #[serde(default = "default_name")]
    pub name: String,
    #[serde(default)]
    pub game: String,
    #[serde(default)]
    pub history: Vec<Revision>,
}

impl Preset {
    pub fn new(data: Profile, name: String) -> Self {
        Self {
            data,
            name,
            game: String::new(),
            history: Vec::new(),
        }
    }

    pub fn remember(&mut self, label: &str) {
        self.history.insert(
            0,
            Revision {
                label: label.to_owned(),
                at: now_unix(),
                data: self.data.clone(),
            },
        );
        self.history.truncate(8);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Library {
    #[serde(flatten)]
    pub active: Preset,
    #[serde(default)]
    pub presets: Vec<Preset>,
    /// The most recently removed preset, including its own undo history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted: Option<Preset>,
    /// Only set for temporary game activation. Save this alongside all edits
    /// so an unplug or exit cannot turn the game into the startup selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_profile: Option<String>,
}

pub(crate) fn valid_label(s: &str, max: usize) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= max && !s.chars().any(char::is_control)
}

impl Library {
    fn new(key: &str) -> Self {
        Self {
            active: Preset::new(Profile::new(key), default_name()),
            presets: Vec::new(),
            deleted: None,
            return_profile: None,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Preset> {
        std::iter::once(&self.active).chain(&self.presets)
    }

    pub fn validate(&self, key: &str) -> Result<(), String> {
        let mut names = std::collections::HashSet::new();
        let mut games = std::collections::HashSet::new();
        if self.presets.len() >= MAX_PROFILES {
            return Err(format!(
                "A controller can have up to {MAX_PROFILES} profiles"
            ));
        }
        for p in self.iter() {
            if !valid_label(&p.name, 40) || !names.insert(p.name.to_lowercase()) {
                return Err("Choose a unique profile name of 1–40 characters".into());
            }
            if !p.game.is_empty()
                && (!valid_label(&p.game, 120)
                    || p.game.contains(['/', '\\'])
                    || !games.insert(p.game.to_lowercase()))
            {
                return Err("Enter a unique game executable name without its folder".into());
            }
        }
        for p in self.iter().chain(self.deleted.iter()) {
            if p.history.len() > 8 {
                return Err("Invalid profile history".into());
            }
            for data in std::iter::once(&p.data).chain(p.history.iter().map(|r| &r.data)) {
                if data.key != key {
                    return Err("Profile belongs to a different controller".into());
                }
                data.validate()?;
            }
        }
        Ok(())
    }

    pub fn open(dir: &Path, key: &str) -> io::Result<(Self, String)> {
        let path = existing_path(dir, key)?;
        match read_library(&path, key) {
            Ok(book) => Ok((book.unwrap_or_else(|| Self::new(key)), String::new())),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                let backup = path.with_extension(format!(
                    "json.invalid-{}",
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                ));
                fs::rename(&path, &backup)?;
                Ok((
                    Self::new(key),
                    format!(
                        "Invalid profile ({e}). Original kept at {}. Using defaults.",
                        backup.display()
                    ),
                ))
            }
            Err(e) => Err(e),
        }
    }

    pub fn save(&mut self, dir: &Path) -> io::Result<()> {
        self.validate(&self.active.data.key)
            .map_err(io::Error::other)?;
        let path = file_for(dir, &self.active.data.key);
        check_owner(&path, &self.active.data.key)?;
        self.active.data.updated_at_unix = now_unix();
        let bytes = serde_json::to_vec_pretty(self)?;
        atomic_write(&path, &bytes)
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

/// Keep common keys readable. Escape `_`, uppercase and all other bytes so
/// even a case-insensitive volume can distinguish every controller. The dot
/// after `pad` separates this namespace from both legacy filename formats.
fn file_for(dir: &Path, key: &str) -> PathBuf {
    use std::fmt::Write;
    let mut encoded = String::new();
    for b in key.bytes() {
        match b {
            b'a'..=b'z' | b'0'..=b'9' | b'-' => encoded.push(b as char),
            b':' => encoded.push('_'),
            _ => write!(encoded, "%{b:02x}").unwrap(),
        }
    }
    // Leave room for the temporary and backup suffixes on long device paths.
    let mut path = dir.to_owned();
    let mut rest = encoded.as_str();
    while rest.len() > 180 {
        path.push(format!("pad.{}", &rest[..180]));
        rest = &rest[180..];
    }
    path.join(format!("pad.{rest}.json"))
}

fn legacy_file_for(dir: &Path, key: &str, colons: bool) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || (colons && c == ':') {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(format!("{safe}.json"))
}

pub fn atomic_write(target: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = target.with_extension(format!(
        "tmp-{}-{}-{}",
        std::process::id(),
        now_unix(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    let result = file.write_all(bytes);
    drop(file);
    let result = result.and_then(|_| fs::rename(&tmp, target));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub fn save(dir: &Path, profile: &Profile) -> io::Result<()> {
    let path = existing_path(dir, &profile.key)?;
    let mut book = read_library(&path, &profile.key)?.unwrap_or_else(|| Library::new(&profile.key));
    book.active.data = profile.clone();
    book.save(dir)
}

/// A legacy file may have been written by a different pad whose original
/// identifier sanitized to the same string. Never migrate or modify that file.
fn existing_path(dir: &Path, key: &str) -> io::Result<PathBuf> {
    let path = file_for(dir, key);
    if path.try_exists()? || key.chars().count() > 250 {
        return Ok(path);
    }
    for colons in [false, true] {
        if colons && (cfg!(windows) || !key.contains(':')) {
            break;
        }
        let old = legacy_file_for(dir, key, colons);
        match check_owner(&old, key) {
            Ok(false) => continue,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) if e.kind() != io::ErrorKind::InvalidData => return Err(e),
            _ => return Ok(old), // open() preserves a damaged original
        }
    }
    Ok(path)
}

fn check_owner(path: &Path, key: &str) -> io::Result<bool> {
    #[derive(Deserialize)]
    struct Owner {
        key: String,
    }
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    let owner: Owner =
        serde_json::from_slice(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if owner.key != key {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Profile path belongs to another controller",
        ));
    }
    Ok(true)
}

fn read_library(path: &Path, key: &str) -> io::Result<Option<Library>> {
    let raw = match fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut book: Library =
        serde_json::from_slice(&raw).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if book.active.data.key != key {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Profile path belongs to another controller",
        ));
    }
    book.validate(key)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    // Re-evaluate running games on each new attachment. Never depend on the
    // previous dashboard or its watcher surviving a disconnect.
    if let Some(name) = book.return_profile.take() {
        if let Some(manual) = book.presets.iter_mut().find(|p| p.name == name) {
            std::mem::swap(&mut book.active, manual);
        }
    }
    Ok(Some(book))
}

/// Load the profile for `key`, or `Ok(None)` if it doesn't exist yet.
pub fn load(dir: &Path, key: &str) -> io::Result<Option<Profile>> {
    Ok(read_library(&existing_path(dir, key)?, key)?.map(|book| book.active.data))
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
        let d = std::env::temp_dir().join(format!("restzero-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn key_format() {
        assert_eq!(
            device_key(0x045e, 0x02e0, "83:25:80:40:43:4a"),
            "045e:02e0:83:25:80:40:43:4a"
        );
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
    fn two_open_libraries_keep_distinct_keys_even_on_case_insensitive_filesystems() {
        let dir = tmpdir("distinct");
        let keys = [
            "045e:02e0:a:b",
            "045e:02e0:a_b",
            "045e:02e0:A_b",
            "045e:02e0:a/b",
        ];
        let mut books = keys.map(|key| Library::open(&dir, key).unwrap().0);
        for (i, book) in books.iter_mut().enumerate() {
            book.active.name = format!("Game {i}");
            book.save(&dir).unwrap();
        }
        let mut paths = std::collections::HashSet::new();
        for (i, key) in keys.iter().enumerate() {
            let (book, warning) = Library::open(&dir, key).unwrap();
            assert!(warning.is_empty());
            assert_eq!(book.active.name, format!("Game {i}"));
            assert!(paths.insert(file_for(&dir, key).to_string_lossy().to_lowercase()));
        }
    }

    #[test]
    fn a_legacy_name_is_only_used_by_the_matching_controller() {
        let dir = tmpdir("old-sanitized");
        fs::create_dir_all(&dir).unwrap();
        let original = "045e:02e0:a:b";
        let other = "045e:02e0:a_b";
        let path = dir.join("045e_02e0_a_b.json");
        let mut p = Profile::new(original);
        p.rescue_lx = true;
        fs::write(&path, p.to_json()).unwrap();
        let (mut book, _) = Library::open(&dir, other).unwrap();
        assert!(!book.active.data.rescue_lx);
        book.save(&dir).unwrap();
        assert!(load(&dir, original).unwrap().unwrap().rescue_lx);
        assert_eq!(fs::read_to_string(path).unwrap(), p.to_json());
    }

    #[test]
    fn a_save_cannot_overwrite_a_foreign_profile_that_appeared_after_open() {
        let dir = tmpdir("foreign");
        let (mut book, _) = Library::open(&dir, "a").unwrap();
        fs::create_dir_all(&dir).unwrap();
        let path = file_for(&dir, "a");
        let other = Profile::new("b").to_json();
        fs::write(&path, &other).unwrap();
        assert!(book.save(&dir).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), other);
    }

    #[test]
    fn long_physical_identifiers_still_round_trip() {
        let dir = tmpdir("long-key");
        let key = device_key(1, 2, &"long port:⚙/".repeat(30));
        let mut p = Profile::new(&key);
        p.rescue_ly = true;
        save(&dir, &p).unwrap();
        assert!(load(&dir, &key).unwrap().unwrap().rescue_ly);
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
            load(&dir, &key)
                .expect("load")
                .expect("exists")
                .right
                .center,
            (0.05, 0.0)
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn legacy_colon_filename_still_loads() {
        // Profiles written before sanitization used colons in the filename.
        let dir = tmpdir("legacy");
        fs::create_dir_all(&dir).unwrap();
        let key = "045e:02e0:aa:bb";
        let p = Profile::new(key);
        fs::write(legacy_file_for(&dir, key, true), p.to_json()).unwrap();
        let loaded = load(&dir, key).expect("load").expect("exists");
        assert_eq!(loaded.key, key);
    }
}
