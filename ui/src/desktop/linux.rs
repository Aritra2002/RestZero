// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-9b36aedc0e955609

//! StatusNotifierItem exported on a private connection to the session bus.

use super::{menu, Signals, TrayEvent};
use std::collections::HashMap;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};
use zbus::zvariant::{ObjectPath, OwnedValue};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "/StatusNotifierItem";
type Pixmaps = Vec<(i32, i32, Vec<u8>)>;

struct Item {
    signals: Arc<Signals>,
    icon: Pixmaps,
}

impl Item {
    fn new(signals: Arc<Signals>) -> Result<Self, String> {
        let mut image = eframe::icon_data::from_png_bytes(include_bytes!(
            "../../../assets/branding/restzero-32.png"
        ))
        .map_err(|e| e.to_string())?;
        // SNI pixels are ARGB32 in network byte order; egui decodes RGBA.
        for pixel in image.rgba.as_chunks_mut::<4>().0 {
            pixel.rotate_right(1);
        }
        let icon = vec![(image.width as i32, image.height as i32, image.rgba)];
        Ok(Self { signals, icon })
    }
}

#[zbus::interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    fn activate(&self, _x: i32, _y: i32) {
        self.signals.emit(TrayEvent::Show);
    }

    fn secondary_activate(&self, x: i32, y: i32) {
        self.activate(x, y);
    }

    // Shells with DBusMenu support display the exported menu directly.
    fn context_menu(&self, x: i32, y: i32) {
        self.activate(x, y);
    }

    fn scroll(&self, _delta: i32, _orientation: &str) {}

    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }

    #[zbus(property)]
    fn id(&self) -> &str {
        "restzero"
    }

    #[zbus(property)]
    fn title(&self) -> &str {
        "RestZero"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }

    #[zbus(property)]
    fn window_id(&self) -> u32 {
        0
    }

    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmaps {
        self.icon.clone()
    }

    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Pixmaps {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> &str {
        ""
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (&str, Pixmaps, &str, &str) {
        ("", Vec::new(), "RestZero", "")
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked(menu::PATH)
    }
}

fn available(host: bool, items: &[String], service: &str, owner: &str) -> bool {
    host && items.iter().any(|item| {
        // Watchers can identify us by the requested service or its unique
        // owner, and can omit the default /StatusNotifierItem object path.
        let name = item.strip_suffix(ITEM).unwrap_or(item);
        name == service || name == owner
    })
}

async fn check_host(bus: &zbus::Connection, service: &str) -> zbus::Result<bool> {
    // A new watcher may own the same name but have lost our registration.
    // Read both properties fresh, without a D-Bus proxy's property cache.
    let reply = bus
        .call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &(WATCHER,),
        )
        .await?;
    let mut props: HashMap<String, OwnedValue> = reply.body().deserialize()?;
    let host = props
        .remove("IsStatusNotifierHostRegistered")
        .and_then(|value| bool::try_from(value).ok())
        .unwrap_or(false);
    let items = props
        .remove("RegisteredStatusNotifierItems")
        .and_then(|value| Vec::<String>::try_from(value).ok())
        .unwrap_or_default();
    Ok(bus
        .unique_name()
        .is_some_and(|owner| available(host, &items, service, owner.as_str())))
}

// zbus 4's blocking calls don't take deadlines. Let the worker wait for
// each async reply, a shutdown request, or a stuck host, whichever comes first.
struct WakeThread(thread::Thread);
impl Wake for WakeThread {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn wait<T>(signals: &Signals, future: impl Future<Output = zbus::Result<T>>) -> Result<T, String> {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(WakeThread(thread::current())));
    let mut ctx = Context::from_waker(&waker);
    let deadline = Instant::now() + Duration::from_secs(4);
    while !signals.stopping() {
        if let Poll::Ready(result) = future.as_mut().poll(&mut ctx) {
            return result.map_err(|e| format!("System tray unavailable: {e}"));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("The system tray stopped responding".into());
        }
        thread::park_timeout(remaining);
    }
    Err("Tray stopped".into())
}

pub(super) fn run(signals: &Arc<Signals>) -> Result<(), String> {
    let service = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let item = Item::new(signals.clone())?;
    let bus = wait(signals, async {
        let bus = zbus::connection::Builder::session()?
            .serve_at(ITEM, item)?
            .serve_at(menu::PATH, menu::Menu(signals.clone()))?
            .name(service.as_str())?
            .build()
            .await?;
        bus.call_method(
            Some(WATCHER),
            WATCHER_PATH,
            Some(WATCHER),
            "RegisterStatusNotifierItem",
            &(service.as_str(),),
        )
        .await?;
        Ok(bus)
    })?;

    // Allow a short grace period for shells that register asynchronously.
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut registered = false;
    while !signals.stopping() {
        if wait(signals, check_host(&bus, &service))? {
            if !registered {
                registered = true;
                signals.registered();
            }
        } else if registered || Instant::now() >= deadline {
            return Err("No active system tray host for RestZero".into());
        }
        let delay = if registered {
            Duration::from_secs(2)
        } else {
            Duration::from_millis(200)
        };
        let next = Instant::now() + delay;
        while !signals.stopping() && Instant::now() < next {
            thread::park_timeout(next.saturating_duration_since(Instant::now()));
        }
    }
    // Dropping this dedicated connection unregisters the item and its menu.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Tray;
    use super::*;

    #[test]
    fn requires_both_a_host_and_this_item_in_the_watcher() {
        let service = "org.kde.StatusNotifierItem-123-1";
        let owner = ":1.15";
        let ours = vec!["org.kde.StatusNotifierItem-123-1/StatusNotifierItem".to_owned()];
        assert!(!available(false, &ours, service, owner));
        assert!(!available(true, &[], service, owner));
        assert!(!available(
            true,
            &[":1.150/StatusNotifierItem".into()],
            service,
            owner
        ));
        assert!(available(true, &ours, service, owner));
        assert!(available(
            true,
            &[":1.15/StatusNotifierItem".into()],
            service,
            owner
        ));
        assert!(available(true, &[service.into()], service, owner));
    }

    #[test]
    fn item_sends_show_and_exports_the_embedded_icon_in_network_argb_order() {
        let tray = Tray::channel(Default::default());
        let item = Item::new(tray.signals.clone()).unwrap();
        item.activate(0, 0);
        assert_eq!(tray.poll(), Some(TrayEvent::Show));
        let props = zbus::block_on(zbus::object_server::Interface::get_all(&item)).unwrap();
        assert_eq!(<&str>::try_from(&props["Status"]).unwrap(), "Active");
        assert_eq!(props["IconPixmap"].value_signature().as_str(), "a(iiay)");
        assert_eq!(props["ToolTip"].value_signature().as_str(), "(sa(iiay)ss)");
        assert_eq!(
            <&ObjectPath>::try_from(&props["Menu"]).unwrap().as_str(),
            "/Menu"
        );
        let image = eframe::icon_data::from_png_bytes(include_bytes!(
            "../../../assets/branding/restzero-32.png"
        ))
        .unwrap();
        let pixmaps = item.icon_pixmap();
        let (width, height, pixels) = &pixmaps[0];
        assert_eq!((*width, *height, pixels.len()), (32, 32, 32 * 32 * 4));
        for (pixel, rgba) in pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(image.rgba.as_chunks::<4>().0)
        {
            assert_eq!(*pixel, [rgba[3], rgba[0], rgba[1], rgba[2]]);
        }
    }
}
