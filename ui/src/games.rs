// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-8049096fe327ea54

//! Switch only when the user linked a game to a controller profile.

use crate::api::{Action, Command, Shared, Status};
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc};
use std::time::Duration;

#[derive(Default)]
struct Rule {
    game: String,
    requested_from: Option<String>,
}

impl Rule {
    fn action(&mut self, s: &Status, running: &HashSet<String>) -> Option<Action> {
        let profile = self.choose(s, running)?;
        if s.return_profile.is_some() {
            Some(Action::Switch(profile))
        } else {
            Some(Action::ActivateGame(profile))
        }
    }

    fn choose(&mut self, s: &Status, running: &HashSet<String>) -> Option<String> {
        if !s.connected || s.guide.is_some() {
            return None;
        }
        if let Some(previous) = &s.return_profile {
            // Only the engine knows whether this is still a temporary
            // selection. A series of manual switches can end on the same
            // name between two polls, but clears the restoration target.
            let active = s.profiles.iter().find(|p| p.name == s.profile_name)?;
            self.game = active.game.to_lowercase();
            self.requested_from = None;
            return (!running.contains(&self.game)
                && s.profiles.iter().any(|p| &p.name == previous))
            .then(|| previous.clone());
        }
        // Retry an unacknowledged activation only from its original profile.
        // A manual selection takes precedence until the game exits.
        let retry = self.requested_from.take().as_ref() == Some(&s.profile_name);
        if !retry
            && running.contains(&self.game)
            && s.profiles
                .iter()
                .any(|p| p.game.to_lowercase() == self.game)
        {
            return None;
        }
        self.game.clear();
        let mut matching = s
            .profiles
            .iter()
            .filter(|p| !p.game.is_empty() && running.contains(&p.game.to_lowercase()));
        let profile = matching.next()?;
        if matching.next().is_some() {
            return None;
        }
        self.game = profile.game.to_lowercase();
        if profile.name == s.profile_name {
            return None;
        }
        self.requested_from = Some(s.profile_name.clone());
        Some(profile.name.clone())
    }
}

/// A separate watcher keeps the engine polling normally while the window is
/// hidden. No process enumeration is performed until a game is linked.
pub fn watch(shared: Arc<Shared>) -> mpsc::Sender<()> {
    let (stop, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut rules = HashMap::<u64, Rule>::new();
        while matches!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            let pads: Vec<_> = shared
                .snapshot("")
                .controllers
                .into_iter()
                .map(|info| shared.snapshot(&info.id))
                .filter(|s| s.connected && s.profiles.iter().any(|p| !p.game.is_empty()))
                .collect();
            rules.retain(|id, _| pads.iter().any(|s| s.connection == *id));
            if pads.is_empty() {
                continue;
            }
            let Ok(names) = executables() else { continue };
            for pad in pads {
                let rule = rules.entry(pad.connection).or_default();
                if let Some(action) = rule.action(&pad, &names) {
                    let activating = matches!(action, Action::ActivateGame(_));
                    let command = Command::for_status(&pad, action);
                    let result = shared.submit(command).and_then(|ack| {
                        ack.recv_timeout(Duration::from_secs(2))
                            .map_err(|_| "No confirmation from the engine".to_owned())?
                    });
                    match result {
                        Ok(()) if activating => rule.requested_from = None,
                        Ok(()) => *rule = Rule::default(),
                        Err(e) => eprintln!("RestZero: game profile switch failed: {e}"),
                    }
                }
            }
        }
    });
    stop
}

#[cfg(not(windows))]
fn executables() -> std::io::Result<HashSet<String>> {
    let mut names = HashSet::new();
    for process in std::fs::read_dir("/proc")?.flatten() {
        if process
            .file_name()
            .to_string_lossy()
            .parse::<u32>()
            .is_err()
        {
            continue;
        }
        if let Ok(path) = std::fs::read_link(process.path().join("exe")) {
            if let Some(name) = path.file_name() {
                names.insert(name.to_string_lossy().to_lowercase());
            }
        }
    }
    Ok(names)
}

#[cfg(windows)]
fn executables() -> std::io::Result<HashSet<String>> {
    use winapi::um::{
        handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
        tlhelp32::*,
    };
    let mut names = HashSet::new();
    // The Toolhelp snapshot provides executable names without opening any
    // game or reading command lines. Its handle is owned by this function.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as u32;
        let mut ok = Process32FirstW(snapshot, &mut entry);
        while ok != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            names.insert(String::from_utf16_lossy(&entry.szExeFile[..end]).to_lowercase());
            ok = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
    }
    if names.is_empty() {
        return Err(std::io::Error::other("No process list"));
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use restzero_core::status::PresetInfo;

    fn pad(current: &str) -> Status {
        Status {
            connected: true,
            id: "a".into(),
            connection: 1,
            profile_name: current.into(),
            profiles: [("Default", ""), ("Flight", "plane.exe"), ("Race", "car")]
                .map(|(n, g)| PresetInfo {
                    name: n.into(),
                    game: g.into(),
                })
                .to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn disconnect_during_a_game_preserves_the_manual_selection_and_game_edits() {
        use restzero_core::controller::Controller;
        let path =
            std::env::temp_dir().join(format!("restzero-game-switch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        let load = || Controller::load(path.clone(), "one".into(), false).unwrap();
        let mut p = load();
        p.execute(&Action::Create {
            name: "Race".into(),
            duplicate: false,
        })
        .unwrap();
        p.execute(&Action::Game("car".into())).unwrap();
        p.execute(&Action::Switch("Default".into())).unwrap();
        let running = HashSet::from(["car".into()]);
        let play = |p: &mut Controller| {
            let s = p.status("one");
            let action = Rule::default().action(&s, &running).unwrap();
            p.apply(&Command::for_status(&s, action)).unwrap();
            assert_eq!(p.status("one").profile_name, "Race");
        };
        play(&mut p);
        p.execute(&Action::Rescue { axis: 0, on: true }).unwrap();
        p.save().unwrap();
        drop(p);

        // The game may have ended while disconnected, or the app itself
        // may have quit before its watcher could send a restoration command.
        let mut reattached = load();
        assert_eq!(reattached.status("one").profile_name, "Default");
        assert!(!reattached.profile().rescue_lx);
        play(&mut reattached);
        assert!(reattached.profile().rescue_lx);
        reattached
            .execute(&Action::Create {
                name: "Manual".into(),
                duplicate: false,
            })
            .unwrap();
        reattached.save().unwrap();
        assert_eq!(load().status("one").profile_name, "Manual");
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn a_manual_switch_back_to_the_game_profile_cancels_automatic_restoration() {
        let mut rule = Rule::default();
        let running = HashSet::from(["car".into()]);
        let mut s = pad("Race");
        s.return_profile = Some("Default".into());
        assert!(rule.action(&s, &running).is_none());

        // Two selections between watcher ticks can leave the same name active.
        // The engine clears the return profile when the player switches.
        s.return_profile = None;
        s.revision += 2;
        assert!(rule.action(&s, &running).is_none());
        assert!(rule.action(&s, &HashSet::new()).is_none());
    }

    #[test]
    fn switches_once_restores_on_exit_and_honors_manual_overrides() {
        let mut rule = Rule::default();
        let running = HashSet::from(["plane.exe".to_owned()]);
        let empty = HashSet::new();
        assert_eq!(
            rule.choose(&pad("Default"), &running).as_deref(),
            Some("Flight")
        );
        let mut flight = pad("Flight");
        flight.return_profile = Some("Default".into());
        assert_eq!(rule.choose(&flight, &running), None);
        assert_eq!(rule.choose(&flight, &empty).as_deref(), Some("Default"));
        assert_eq!(rule.choose(&pad("Default"), &empty), None);
        assert_eq!(
            rule.choose(&pad("Default"), &running).as_deref(),
            Some("Flight")
        );
        assert_eq!(rule.choose(&pad("Race"), &running), None);
        assert_eq!(rule.choose(&pad("Race"), &empty), None);
    }

    #[test]
    fn competing_games_and_calibration_are_left_alone() {
        let mut rule = Rule::default();
        let mut s = pad("Default");
        assert_eq!(
            rule.choose(&s, &HashSet::from(["plane.exe".into(), "car".into()])),
            None
        );
        s.guide = Some(Default::default());
        assert_eq!(rule.choose(&s, &HashSet::from(["car".into()])), None);
        s.guide = None;
        assert_eq!(
            rule.choose(&s, &HashSet::from(["car".into()])).as_deref(),
            Some("Race")
        );
    }

    #[test]
    fn unlinking_a_running_game_allows_a_different_link_to_take_effect() {
        let mut rule = Rule::default();
        let mut s = pad("Race");
        s.return_profile = Some("Default".into());
        assert!(rule.action(&s, &HashSet::from(["car".into()])).is_none());

        // Unlinking is a manual choice. The old process no longer has any
        // relationship to the controller, even if it stays open.
        s.return_profile = None;
        s.profiles
            .iter_mut()
            .find(|p| p.name == "Race")
            .unwrap()
            .game
            .clear();
        let running = HashSet::from(["car".into(), "plane.exe".into()]);
        assert!(
            matches!(rule.action(&s, &running), Some(Action::ActivateGame(p)) if p == "Flight")
        );
    }

    #[test]
    fn an_unapplied_game_switch_is_retried_while_the_match_is_unique() {
        let mut rule = Rule::default();
        let running = HashSet::from(["car".into()]);
        let s = pad("Default");
        assert_eq!(rule.choose(&s, &running).as_deref(), Some("Race"));
        // The save failed. No new profile was published and nothing was confirmed.
        assert_eq!(rule.choose(&s, &running).as_deref(), Some("Race"));
        assert_eq!(
            rule.choose(&s, &HashSet::from(["car".into(), "plane.exe".into()])),
            None
        );
        assert_eq!(rule.choose(&s, &HashSet::new()), None);
    }

    #[test]
    fn a_failed_restore_keeps_the_previous_profile_until_it_takes_effect() {
        let mut rule = Rule::default();
        let running = HashSet::from(["car".into()]);
        let stopped = HashSet::new();
        assert_eq!(
            rule.choose(&pad("Flight"), &running).as_deref(),
            Some("Race")
        );
        let mut race = pad("Race");
        race.return_profile = Some("Flight".into());
        assert_eq!(rule.choose(&race, &running), None);
        assert_eq!(rule.choose(&race, &stopped).as_deref(), Some("Flight"));
        assert_eq!(rule.choose(&race, &stopped).as_deref(), Some("Flight"));
        assert_eq!(rule.choose(&pad("Flight"), &stopped), None);
        assert_eq!(rule.choose(&pad("Race"), &stopped), None);
    }
}
