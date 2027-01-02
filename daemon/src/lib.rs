// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-7280013879ab6482

//! Linux device supervision for the single-file app and headless engine.

pub mod device;
mod pump;
mod virtual_pad;

pub use restzero_core::status;

use status::{Output, Shared, Status};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Clone, Default)]
pub struct Args {
    pub name: String,
    pub vidpid: Option<(u16, u16)>,
    pub device: Option<PathBuf>,
    pub deadzone: f64,
    pub dry_run: bool,
}

/// The development engine keeps the loopback API. The desktop app uses
/// its own bridge so a second process cannot supply the dashboard's state.
pub fn run_engine(args: Args, shutdown: Arc<AtomicBool>) -> Result<(), String> {
    let shared = Shared::new();
    status::spawn(shared.clone());
    run_embedded(args, shutdown, shared)
}

struct Worker {
    key: String,
    handle: JoinHandle<std::io::Result<()>>,
}

/// Serial-less gamepads may share a VID/PID. Preserve the first pad's
/// existing profile and reserve subsequent USB ports across reconnections.
#[derive(Default)]
struct Identities(HashMap<(String, String), String>);

impl Identities {
    fn assign(&mut self, base: String, port: &str) -> String {
        let next = self.0.keys().filter(|(k, _)| k == &base).count();
        self.0
            .entry((base.clone(), port.into()))
            .or_insert_with(|| {
                if next == 0 {
                    base
                } else {
                    format!("{base}:port:{port}")
                }
            })
            .clone()
    }
}

pub fn run_embedded(
    args: Args,
    shutdown: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> Result<(), String> {
    let mut workers: HashMap<PathBuf, Worker> = HashMap::new();
    let mut ids = Identities::default();
    while !shutdown.load(Ordering::Acquire) {
        let mut detail = String::new();
        let finished: Vec<_> = workers
            .iter()
            .filter(|(_, w)| w.handle.is_finished())
            .map(|(p, _)| p.clone())
            .collect();
        for path in finished {
            let w = workers.remove(&path).unwrap();
            shared.remove(&w.key);
            match w.handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => detail = format!("{}: {e}. Reconnecting…", path.display()),
                Err(_) => {
                    detail = format!(
                        "Controller reader stopped for {}. Retrying…",
                        path.display()
                    )
                }
            }
        }
        let mut exclude: Vec<_> = workers.keys().cloned().collect();
        for w in workers.values() {
            let node = shared.snapshot(&w.key).virtual_node;
            if !node.is_empty() {
                exclude.push(node.into());
            }
        }
        let found = match &args.device {
            Some(path) if workers.contains_key(path) => Ok(Vec::new()),
            Some(path) => device::open(path).map(|device| vec![device]),
            None => device::discover(&args.name, args.vidpid, &exclude),
        };
        match found {
            Err(e) => detail = format!("Controller scan: {e}"),
            Ok(found) => {
                for (mut ctl, dev) in found {
                    if workers.contains_key(&ctl.path) {
                        continue;
                    }
                    let port = dev
                        .physical_path()
                        .filter(|p| !p.is_empty())
                        .map(String::from)
                        .unwrap_or_else(|| ctl.path.display().to_string());
                    let base = ctl.device_key();
                    let key = if ctl.uniq.is_empty() {
                        ids.assign(base, &port)
                    } else {
                        base
                    };
                    if workers.values().any(|w| w.key == key) {
                        continue;
                    }
                    if let Some(event) = ctl.path.file_name() {
                        ctl.name = format!("{} · {}", ctl.name, event.to_string_lossy());
                    }
                    let path = ctl.path.clone();
                    let handle = {
                        let (key, args, shared, shutdown) =
                            (key.clone(), args.clone(), shared.clone(), shutdown.clone());
                        thread::spawn(move || pump::run(&ctl, dev, key, &args, &shared, &shutdown))
                    };
                    workers.insert(path, Worker { key, handle });
                }
            }
        }
        shared.publish(Status {
            output: Output::Waiting,
            detail,
            ..Default::default()
        });
        for _ in 0..15 {
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    for (_, worker) in workers {
        let _ = worker.handle.join();
    }
    shared.stop("Engine stopped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_discovery_checks_all_compatible_gamepads() {
        let args = Args::default();
        assert!(args.name.is_empty());
        assert!(args.device.is_none() && args.vidpid.is_none());
        assert_eq!(args.deadzone, 0.0);
        assert!(!args.dry_run);
    }

    #[test]
    fn identical_controllers_get_distinct_profiles_even_after_reconnection() {
        let mut ids = Identities::default();
        let first = ids.assign("045e:028e".into(), "usb1");
        let second = ids.assign("045e:028e".into(), "usb2");
        assert_eq!(first, "045e:028e");
        assert_ne!(first, second);
        assert_eq!(second, ids.assign("045e:028e".into(), "usb2"));
        assert_eq!(first, ids.assign("045e:028e".into(), "usb1"));
    }
}
