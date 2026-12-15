//! Icons, the font and images, built into the binary (R.kt + Resources.kt).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use zui::vector::Vector;

/// Geist, the app's typeface (SIL Open Font License, assets/font/Geist-OFL.txt).
pub static GEIST: &[u8] = include_bytes!("../../../assets/font/geist.ttf");

/// The Zotify mark (login screen).
pub static MARK: &[u8] = include_bytes!("../../../assets/drawable/zotify_mark_color.webp");

/// The app icon (X11 window icon; the desktop entry uses the installed copy).
pub static ICON_PNG: &[u8] = include_bytes!("../../../assets/icon.png");

/// Icons, by their Android resource names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Add,
    Album,
    CheckCircle,
    Close,
    CloudOff,
    Delete,
    Dns,
    DragHandle,
    Edit,
    Error,
    Favorite,
    FavoriteBorder,
    Genre,
    Home,
    HomeFilled,
    LibraryMusic,
    LibraryMusicFilled,
    Lock,
    Logout,
    MoreHoriz,
    MusicNote,
    Pause,
    Person,
    PlayArrow,
    PlaylistAdd,
    PlaylistRemove,
    QueueMusic,
    Refresh,
    Search,
    SearchOff,
    Shuffle,
    SkipNext,
    SkipPrevious,
    Visibility,
    VisibilityOff,
    VolumeDown,
    VolumeOff,
    VolumeUp,
}

impl Icon {
    fn source(self) -> &'static str {
        match self {
            Icon::Add => include_str!("../../../assets/drawable/ic_add.xml"),
            Icon::Album => include_str!("../../../assets/drawable/ic_album.xml"),
            Icon::CheckCircle => include_str!("../../../assets/drawable/ic_check_circle.xml"),
            Icon::Close => include_str!("../../../assets/drawable/ic_close.xml"),
            Icon::CloudOff => include_str!("../../../assets/drawable/ic_cloud_off.xml"),
            Icon::Delete => include_str!("../../../assets/drawable/ic_delete.xml"),
            Icon::Dns => include_str!("../../../assets/drawable/ic_dns.xml"),
            Icon::DragHandle => include_str!("../../../assets/drawable/ic_drag_handle.xml"),
            Icon::Edit => include_str!("../../../assets/drawable/ic_edit.xml"),
            Icon::Error => include_str!("../../../assets/drawable/ic_error.xml"),
            Icon::Favorite => include_str!("../../../assets/drawable/ic_favorite.xml"),
            Icon::FavoriteBorder => include_str!("../../../assets/drawable/ic_favorite_border.xml"),
            Icon::Genre => include_str!("../../../assets/drawable/ic_genre.xml"),
            Icon::Home => include_str!("../../../assets/drawable/ic_home.xml"),
            Icon::HomeFilled => include_str!("../../../assets/drawable/ic_home_filled.xml"),
            Icon::LibraryMusic => include_str!("../../../assets/drawable/ic_library_music.xml"),
            Icon::LibraryMusicFilled => {
                include_str!("../../../assets/drawable/ic_library_music_filled.xml")
            }
            Icon::Lock => include_str!("../../../assets/drawable/ic_lock.xml"),
            Icon::Logout => include_str!("../../../assets/drawable/ic_logout.xml"),
            Icon::MoreHoriz => include_str!("../../../assets/drawable/ic_more_horiz.xml"),
            Icon::MusicNote => include_str!("../../../assets/drawable/ic_music_note.xml"),
            Icon::Pause => include_str!("../../../assets/drawable/ic_pause.xml"),
            Icon::Person => include_str!("../../../assets/drawable/ic_person.xml"),
            Icon::PlayArrow => include_str!("../../../assets/drawable/ic_play_arrow.xml"),
            Icon::PlaylistAdd => include_str!("../../../assets/drawable/ic_playlist_add.xml"),
            Icon::PlaylistRemove => include_str!("../../../assets/drawable/ic_playlist_remove.xml"),
            Icon::QueueMusic => include_str!("../../../assets/drawable/ic_queue_music.xml"),
            Icon::Refresh => include_str!("../../../assets/drawable/ic_refresh.xml"),
            Icon::Search => include_str!("../../../assets/drawable/ic_search.xml"),
            Icon::SearchOff => include_str!("../../../assets/drawable/ic_search_off.xml"),
            Icon::Shuffle => include_str!("../../../assets/drawable/ic_shuffle.xml"),
            Icon::SkipNext => include_str!("../../../assets/drawable/ic_skip_next.xml"),
            Icon::SkipPrevious => include_str!("../../../assets/drawable/ic_skip_previous.xml"),
            Icon::Visibility => include_str!("../../../assets/drawable/ic_visibility.xml"),
            Icon::VisibilityOff => include_str!("../../../assets/drawable/ic_visibility_off.xml"),
            Icon::VolumeDown => include_str!("../../../assets/drawable/ic_volume_down.xml"),
            Icon::VolumeOff => include_str!("../../../assets/drawable/ic_volume_off.xml"),
            Icon::VolumeUp => include_str!("../../../assets/drawable/ic_volume_up.xml"),
        }
    }

    /// The parsed icon (parsed once, on first use).
    pub fn vector(self) -> Rc<Vector> {
        thread_local! {
            static CACHE: RefCell<HashMap<Icon, Rc<Vector>>> = RefCell::new(HashMap::new());
        }
        CACHE.with(|cache| {
            if let Some(v) = cache.borrow().get(&self) {
                return v.clone();
            }
            let v = Rc::new(Vector::parse(self.source()).unwrap_or_else(|_| Vector::empty(24.0, 24.0)));
            cache.borrow_mut().insert(self, v.clone());
            v
        })
    }
}

/// The window icon (X11 only: Wayland compositors take it from the desktop entry).
pub fn window_icon() -> Option<winit::window::Icon> {
    let image = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?.into_rgba8();
    let (w, h) = image.dimensions();
    winit::window::Icon::from_rgba(image.into_raw(), w, h).ok()
}

#[cfg(test)]
const ALL: &[Icon] = &[
    Icon::Add,
    Icon::Album,
    Icon::CheckCircle,
    Icon::Close,
    Icon::CloudOff,
    Icon::Delete,
    Icon::Dns,
    Icon::DragHandle,
    Icon::Edit,
    Icon::Error,
    Icon::Favorite,
    Icon::FavoriteBorder,
    Icon::Genre,
    Icon::Home,
    Icon::HomeFilled,
    Icon::LibraryMusic,
    Icon::LibraryMusicFilled,
    Icon::Lock,
    Icon::Logout,
    Icon::MoreHoriz,
    Icon::MusicNote,
    Icon::Pause,
    Icon::Person,
    Icon::PlayArrow,
    Icon::PlaylistAdd,
    Icon::PlaylistRemove,
    Icon::QueueMusic,
    Icon::Refresh,
    Icon::Search,
    Icon::SearchOff,
    Icon::Shuffle,
    Icon::SkipNext,
    Icon::SkipPrevious,
    Icon::Visibility,
    Icon::VisibilityOff,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_parses() {
        for icon in ALL {
            assert!(Vector::parse(icon.source()).is_ok(), "{icon:?}");
        }
    }
}
