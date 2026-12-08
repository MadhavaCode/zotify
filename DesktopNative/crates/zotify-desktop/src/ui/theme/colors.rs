//! Zotify's palette (Color.kt): near-black base, a few lifted surfaces, and white text in three
//! strengths.
// The theme is kept whole, as in the Kotlin app, including values no screen uses yet.
#![allow(dead_code)]

use zui::Color;

pub const BLACK: Color = Color::argb(0xFF08080A);
pub const SURFACE1: Color = Color::argb(0xFF101013);
pub const SURFACE2: Color = Color::argb(0xFF17171B);
pub const SURFACE3: Color = Color::argb(0xFF212127);
pub const HAIRLINE: Color = Color::argb(0x17FFFFFF);

pub const TEXT_PRIMARY: Color = Color::argb(0xFFF5F5F7);
pub const TEXT_SECONDARY: Color = Color::argb(0xFF9D9DA6);
pub const TEXT_TERTIARY: Color = Color::argb(0xFF63636C);

pub const ERROR: Color = Color::argb(0xFFFF7A7A);

/// Accent when nothing is playing; matches the app icon.
pub const DEFAULT_ACCENT: Color = Color::argb(0xFFA9B6FF);

/// The pure black behind the app icon.
pub const ICON_BLACK: Color = Color::argb(0xFF000000);

/// Accent for black-and-white album art.
pub const NEUTRAL_ACCENT: Color = Color::argb(0xFFD4D4DC);

/// Material colour-scheme values the Material components drew with (Theme.kt).
pub mod scheme {
    use super::*;
    pub const PRIMARY: Color = TEXT_PRIMARY;
    pub const ON_PRIMARY: Color = BLACK;
    pub const SURFACE_VARIANT: Color = SURFACE2;
    pub const ON_SURFACE_VARIANT: Color = TEXT_SECONDARY;
    pub const SURFACE_CONTAINER_HIGHEST: Color = Color::argb(0xFF2A2A31);
    pub const OUTLINE: Color = Color::argb(0xFF3A3A42);
    pub const SCRIM: Color = Color::argb(0xFF000000);
}
