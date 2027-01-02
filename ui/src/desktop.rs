// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-f48c172fa6b5be7d

//! Optional per-user login and system tray integration for the native dashboard.

use eframe::egui::{self, ViewportCommand, ViewportId};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, OnceLock, Weak,
};
use std::thread;

#[cfg(target_os = "linux")]
mod linux;
mod login;
#[cfg(target_os = "linux")]
mod menu;
#[cfg(target_os = "linux")]
use linux::run;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows::run;

pub use login::{login_enabled, set_login};

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[derive(Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    Quit,
    Unavailable(String),
}

/// The engine can receive a signal before the window exists. Once the tray
/// is running, use its native wake-up path even if the window is hidden.
#[derive(Default)]
pub struct Shutdown {
    pub flag: Arc<AtomicBool>,
    tray: OnceLock<Weak<Signals>>,
}

impl Shutdown {
    pub fn listen() -> Arc<Self> {
        let shutdown = Arc::new(Self::default());
        let weak = Arc::downgrade(&shutdown);
        if let Err(e) = ctrlc::set_handler(move || {
            if let Some(shutdown) = weak.upgrade() {
                shutdown.request();
            }
        }) {
            eprintln!("RestZero: cannot listen for shutdown signals: {e}");
        }
        shutdown
    }

    fn request(&self) {
        self.flag.store(true, Ordering::Release);
        if let Some(signals) = self.tray.get().and_then(Weak::upgrade) {
            signals.emit(TrayEvent::Quit);
        }
    }

    pub fn requested(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    pub fn bind(&self, tray: &Tray) {
        let _ = self.tray.set(Arc::downgrade(&tray.signals));
    }
}

pub struct Tray {
    events: mpsc::Receiver<TrayEvent>,
    signals: Arc<Signals>,
    worker: Option<thread::JoinHandle<()>>,
}

struct Signals {
    ctx: egui::Context,
    events: mpsc::Sender<TrayEvent>,
    ready: AtomicBool,
    stop: AtomicBool,
    #[cfg(windows)]
    native: windows::Native,
}

impl Signals {
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn registered(&self) {
        self.ready.store(true, Ordering::Release);
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn emit(&self, event: TrayEvent) {
        if self.stopping() {
            return;
        }
        let restore = match event {
            TrayEvent::Show => true,
            TrayEvent::Quit => false,
            TrayEvent::Unavailable(_) => self.ready.swap(false, Ordering::AcqRel),
        };
        #[cfg(windows)]
        let wake = restore || event == TrayEvent::Quit;
        if self.events.send(event).is_err() {
            return;
        }
        if restore {
            for command in [
                ViewportCommand::Visible(true),
                ViewportCommand::Minimized(false),
                ViewportCommand::Focus,
            ] {
                self.ctx.send_viewport_cmd_to(ViewportId::ROOT, command);
            }
        }
        #[cfg(windows)]
        if wake {
            self.native.wake_dashboard();
        }
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

impl Tray {
    /// Start on the UI thread. Registration is asynchronous; failures reach
    /// `poll` as `Unavailable` and the dashboard stays accessible.
    pub fn start(ctx: egui::Context) -> Result<Self, String> {
        let mut tray = Self::channel(ctx);
        let signals = tray.signals.clone();
        let worker = thread::Builder::new()
            .name("RestZero tray".into())
            .spawn(move || {
                if let Err(reason) = run(&signals) {
                    signals.emit(TrayEvent::Unavailable(reason));
                }
            })
            .map_err(|e| format!("Cannot start system tray: {e}"))?;
        tray.worker = Some(worker);
        Ok(tray)
    }

    fn channel(ctx: egui::Context) -> Self {
        let (tx, events) = mpsc::channel();
        Self {
            events,
            signals: Arc::new(Signals {
                ctx,
                events: tx,
                ready: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                #[cfg(windows)]
                native: windows::Native::new(),
            }),
            worker: None,
        }
    }

    /// Do not hide the dashboard until the desktop has accepted the icon.
    pub fn ready(&self) -> bool {
        self.signals.ready.load(Ordering::Acquire)
    }

    pub fn poll(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn run(_: &Arc<Signals>) -> Result<(), String> {
    Err("System tray unavailable on this platform".into())
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.signals.stop.store(true, Ordering::SeqCst);
        if let Some(worker) = self.worker.take() {
            #[cfg(windows)]
            self.signals.native.wake_worker();
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn termination_reaches_the_engine_and_wakes_a_hidden_dashboard() {
        let shutdown = Shutdown::default();
        let tray = Tray::channel(egui::Context::default());
        shutdown.bind(&tray);
        let engine = shutdown.flag.clone();
        shutdown.request();
        assert!(engine.load(Ordering::Acquire));
        assert_eq!(tray.poll(), Some(TrayEvent::Quit));
        drop(tray);
        shutdown.request();
    }

    #[test]
    fn activation_restores_the_root_window_and_quit_goes_to_the_app() {
        let ctx = egui::Context::default();
        let tray = Tray::channel(ctx.clone());
        let frame = ctx.run(Default::default(), |_| {
            tray.signals.emit(TrayEvent::Show);
            tray.signals.emit(TrayEvent::Quit);
        });
        assert_eq!(tray.poll(), Some(TrayEvent::Show));
        assert_eq!(tray.poll(), Some(TrayEvent::Quit));
        assert_eq!(tray.poll(), None);
        assert_eq!(
            frame.viewport_output[&ViewportId::ROOT].commands,
            [
                ViewportCommand::Visible(true),
                ViewportCommand::Minimized(false),
                ViewportCommand::Focus,
            ]
        );
    }

    #[test]
    fn losing_a_registered_tray_revokes_hiding_and_shows_the_window() {
        let ctx = egui::Context::default();
        let tray = Tray::channel(ctx.clone());
        assert!(!tray.ready());
        tray.signals.registered();
        assert!(tray.ready());
        let frame = ctx.run(Default::default(), |_| {
            tray.signals
                .emit(TrayEvent::Unavailable("host went away".into()));
        });
        assert!(!tray.ready());
        assert_eq!(
            tray.poll(),
            Some(TrayEvent::Unavailable("host went away".into()))
        );
        assert!(frame.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::Visible(true)));
    }

    #[test]
    fn drop_stops_the_worker_and_ignores_late_activations() {
        let ctx = egui::Context::default();
        let mut tray = Tray::channel(ctx.clone());
        let signals = tray.signals.clone();
        let state = signals.clone();
        let (done, stopped) = mpsc::channel();
        tray.worker = Some(thread::spawn(move || {
            while !state.stopping() {
                thread::park_timeout(std::time::Duration::from_secs(2));
            }
            done.send(()).unwrap();
        }));
        drop(tray);
        assert!(stopped.try_recv().is_ok());
        let frame = ctx.run(Default::default(), |_| signals.emit(TrayEvent::Show));
        assert!(frame.viewport_output[&ViewportId::ROOT].commands.is_empty());
    }
}
