//! Zotify as a tray item (a StatusNotifierItem): listed with the other apps running in the
//! background by the desktop's tray (any StatusNotifierWatcher: Quickshell, Waybar, KDE…), the
//! way Discord is. It lives on the media controls' D-Bus connection (mpris.rs): no thread or
//! timer of its own, and it goes when Zotify quits (the connection closes).
//!
//! A click opens the window; a middle click plays or pauses. No menu.

use std::num::NonZeroUsize;

use zbus::Connection;
use zbus::wire::ObjectPath;
use zbus::{MatchRule, MessageStream, interface};
use zrt::rt::MainHandle;

use super::mpris::{Command, send};
use crate::{assets, names};

pub const OBJECT_PATH: &str = "/StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
/// Sizes of the icon handed to the tray (it picks the one that fits; px).
const ICON_SIZES: [u32; 7] = [16, 22, 24, 32, 48, 64, 128];

pub struct TrayItem {
    pub main: MainHandle,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl TrayItem {
    fn activate(&self, _x: i32, _y: i32) {
        send(&self.main, Command::Raise);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        send(&self.main, Command::PlayPause);
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: String) {}

    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }
    /// The app's own name (the desktop entry's). Trays may also offer to close an app by its
    /// id and title, matched loosely against window titles and processes: so no title of just
    /// "Zotify", which other windows' titles contain (an editor open on the project).
    #[zbus(property)]
    fn id(&self) -> String {
        names::DESKTOP_ENTRY.to_string()
    }
    #[zbus(property)]
    fn title(&self) -> String {
        names::DESKTOP_ENTRY.to_string()
    }
    #[zbus(property)]
    fn status(&self) -> String {
        "Active".to_string()
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    /// The icon comes as pictures (below), so it shows the same wherever Zotify is installed.
    #[zbus(property)]
    fn icon_name(&self) -> String {
        String::new()
    }
    /// The app icon at a few sizes, made when asked (only when a tray reads it).
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        icon_pixmaps()
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    /// No menu (the KDE convention for none).
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'static> {
        ObjectPath::from_static_str_unchecked("/NO_DBUSMENU")
    }
}

/// The icon at [ICON_SIZES]: (width, height, ARGB32 pixels in network byte order).
fn icon_pixmaps() -> Vec<(i32, i32, Vec<u8>)> {
    let Ok(image) = image::load_from_memory_with_format(assets::ICON_PNG, image::ImageFormat::Png) else {
        return Vec::new();
    };
    let image = image.into_rgba8();
    ICON_SIZES
        .iter()
        .map(|&size| {
            let small = image::imageops::resize(&image, size, size, image::imageops::FilterType::Lanczos3);
            let argb: Vec<u8> = small.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            (size as i32, size as i32, argb)
        })
        .collect()
}

/// Tells the tray Zotify is here. No tray running is fine: [watcher_changes] says when one starts.
pub async fn register(connection: &Connection) {
    let Some(me) = connection.unique_name().map(|n| n.to_string()) else { return };
    let result = connection.call_method(Some(WATCHER), WATCHER_PATH, Some(WATCHER), "RegisterStatusNotifierItem", &(me,)).await;
    match result {
        Ok(_) => {}
        // No tray (yet): it'll be told when one appears.
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => {}
        Err(e) => eprintln!("Tray: couldn't add Zotify: {e}"),
    }
}

/// The bus's word each time a tray (StatusNotifierWatcher) starts or stops, e.g. the desktop
/// shell restarting: Zotify registers again each time one starts.
pub async fn watcher_changes(connection: &Connection) -> Option<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")
        .interface("org.freedesktop.DBus")
        .member("NameOwnerChanged")
        .arg(0, WATCHER)
        .build();
    let stream = match rule {
        Ok(rule) => MessageStream::for_match_rule(rule, connection, NonZeroUsize::new(4)).await,
        Err(e) => Err(e),
    };
    match stream {
        Ok(stream) => Some(stream),
        Err(e) => {
            eprintln!("Tray: can't follow the tray restarting: {e}");
            None
        }
    }
}

/// Whether a NameOwnerChanged message says a tray has just started (it has an owner now).
pub fn watcher_started(message: &zbus::Message) -> bool {
    message.body().deserialize::<(String, String, String)>().is_ok_and(|(name, _, new_owner)| name == WATCHER && !new_owner.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tray_starting_is_told_apart_from_one_stopping() {
        let changed = |name: &str, old: &str, new: &str| {
            zbus::Message::signal("/org/freedesktop/DBus", "org.freedesktop.DBus", "NameOwnerChanged").build(&(name, old, new)).unwrap()
        };
        assert!(watcher_started(&changed(WATCHER, "", ":1.5")));
        assert!(!watcher_started(&changed(WATCHER, ":1.5", "")), "a tray stopping");
        assert!(!watcher_started(&changed("org.example.Other", "", ":1.6")));
    }

    #[test]
    fn the_icon_comes_in_every_size_as_argb() {
        let pixmaps = icon_pixmaps();
        assert_eq!(pixmaps.len(), ICON_SIZES.len());
        for ((w, h, data), size) in pixmaps.iter().zip(ICON_SIZES) {
            assert_eq!((*w, *h), (size as i32, size as i32));
            assert_eq!(data.len(), (size * size * 4) as usize);
        }
        // The middle of the icon is solid (alpha first).
        let (w, _, data) = &pixmaps[3];
        let middle = ((w / 2) * w + w / 2) as usize * 4;
        assert_eq!(data[middle], 255);
    }
}
