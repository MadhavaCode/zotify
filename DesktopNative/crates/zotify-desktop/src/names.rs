//! The names Zotify goes by on this desktop. A build with the `next` feature (made before the
//! switch from the Kotlin app) uses names of its own, so the two never meet: not on the
//! session bus, not in the window list, not in their files.

/// D-Bus name: single instance + desktop media controls (MPRIS).
#[cfg(not(feature = "next"))]
pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.zotify";
#[cfg(feature = "next")]
pub const BUS_NAME: &str = "org.mpris.MediaPlayer2.zotify_next";

/// Window class / Wayland app_id (the .desktop entry's StartupWMClass).
#[cfg(not(feature = "next"))]
pub const APP_ID: &str = "zotify";
#[cfg(feature = "next")]
pub const APP_ID: &str = "zotify-next";

/// The .desktop entry's name (MPRIS DesktopEntry).
#[cfg(not(feature = "next"))]
pub const DESKTOP_ENTRY: &str = "zotify-desktop";
#[cfg(feature = "next")]
pub const DESKTOP_ENTRY: &str = "zotify-desktop-next";
