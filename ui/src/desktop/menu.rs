// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Aritra Naskar <https://github.com/aritra2002>
// dFX:AN-47f0350efff1c281

//! Static DBusMenu for shells that expose status items exclusively as menus.

use super::{Signals, TrayEvent};
use std::collections::HashMap;
use std::sync::Arc;
use zbus::zvariant::{OwnedValue, Value};

pub(super) const PATH: &str = "/Menu";
pub(super) struct Menu(pub(super) Arc<Signals>);

type Properties = HashMap<&'static str, Value<'static>>;
type Layout = (i32, Properties, Vec<Value<'static>>);
const SHOW: i32 = 1;
const QUIT: i32 = 2;

fn properties(id: i32, names: &[String]) -> Properties {
    let mut result = Properties::new();
    if id == 0 {
        result.insert("children-display", Value::from("submenu"));
    } else if matches!(id, SHOW | QUIT) {
        let label = if id == SHOW {
            "Show RestZero"
        } else {
            "Quit RestZero"
        };
        result.insert("label", Value::from(label));
        result.insert("enabled", Value::from(true));
        result.insert("visible", Value::from(true));
    }
    if !names.is_empty() {
        result.retain(|key, _| names.iter().any(|name| name == *key));
    }
    result
}

#[zbus::interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    fn get_layout(&self, parent: i32, depth: i32, names: Vec<String>) -> (u32, Layout) {
        let mut children = Vec::new();
        if parent == 0 && depth != 0 {
            for id in [SHOW, QUIT] {
                children.push(Value::from((
                    id,
                    properties(id, &names),
                    Vec::<Value>::new(),
                )));
            }
        }
        (1, (parent, properties(parent, &names), children))
    }

    fn get_group_properties(&self, ids: Vec<i32>, names: Vec<String>) -> Vec<(i32, Properties)> {
        [0, SHOW, QUIT]
            .into_iter()
            .filter(|id| ids.is_empty() || ids.contains(id))
            .map(|id| (id, properties(id, &names)))
            .collect()
    }

    fn get_property(&self, id: i32, name: &str) -> zbus::fdo::Result<Value<'static>> {
        properties(id, &[])
            .remove(name)
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("Unknown menu property".into()))
    }

    fn event(&self, id: i32, event: &str, _data: OwnedValue, _timestamp: u32) {
        if event == "clicked" {
            match id {
                SHOW => self.0.emit(TrayEvent::Show),
                QUIT => self.0.emit(TrayEvent::Quit),
                _ => {}
            }
        }
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        let mut errors = Vec::new();
        for (id, name, data, time) in events {
            if matches!(id, 0 | SHOW | QUIT) {
                self.event(id, &name, data, time);
            } else {
                errors.push(id);
            }
        }
        errors
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        let errors = ids
            .into_iter()
            .filter(|id| !matches!(*id, 0 | SHOW | QUIT))
            .collect();
        (Vec::new(), errors)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Tray;
    use super::*;

    #[test]
    fn layout_provides_two_working_actions_in_the_dbusmenu_wire_format() {
        let tray = Tray::channel(Default::default());
        let menu = Menu(tray.signals.clone());
        let layout = menu.get_layout(0, -1, Vec::new());
        let message = zbus::Message::method("/Menu", "GetLayout")
            .unwrap()
            .build(&layout)
            .unwrap();
        assert_eq!(message.body().signature().unwrap().as_str(), "u(ia{sv}av)");
        let (_, (_, _, children)) = layout;
        assert_eq!(children.len(), 2);
        for (child, label) in children.into_iter().zip(["Show RestZero", "Quit RestZero"]) {
            let (id, props, _): (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>) =
                child.try_into().unwrap();
            assert_eq!(<&str>::try_from(&props["label"]).unwrap(), label);
            menu.event(id, "hovered", OwnedValue::from(0), 0);
            menu.event(id, "clicked", OwnedValue::from(0), 0);
        }
        assert_eq!(tray.poll(), Some(TrayEvent::Show));
        assert_eq!(tray.poll(), Some(TrayEvent::Quit));
        assert_eq!(tray.poll(), None);
    }
}
