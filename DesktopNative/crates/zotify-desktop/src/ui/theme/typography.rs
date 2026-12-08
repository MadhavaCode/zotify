//! Geist in the styles the app uses (Type.kt): size sp / line height sp / weight / tracking em.
// The theme is kept whole, as in the Kotlin app, including values no screen uses yet.
#![allow(dead_code)]

use zui::text::TextStyle;

pub const DISPLAY_LARGE: TextStyle = TextStyle::new(46.0, 50.0, 700, -0.045);
pub const DISPLAY_MEDIUM: TextStyle = TextStyle::new(38.0, 44.0, 700, -0.04);
pub const DISPLAY_SMALL: TextStyle = TextStyle::new(34.0, 40.0, 700, -0.035);
pub const HEADLINE_LARGE: TextStyle = TextStyle::new(28.0, 34.0, 700, -0.03);
pub const HEADLINE_MEDIUM: TextStyle = TextStyle::new(24.0, 30.0, 600, -0.025);
pub const HEADLINE_SMALL: TextStyle = TextStyle::new(21.0, 28.0, 600, -0.02);
pub const TITLE_LARGE: TextStyle = TextStyle::new(19.0, 26.0, 600, -0.015);
pub const TITLE_MEDIUM: TextStyle = TextStyle::new(16.0, 22.0, 500, -0.01);
pub const TITLE_SMALL: TextStyle = TextStyle::new(15.0, 20.0, 500, -0.005);
pub const BODY_LARGE: TextStyle = TextStyle::new(16.0, 24.0, 400, -0.005);
pub const BODY_MEDIUM: TextStyle = TextStyle::new(14.0, 20.0, 400, 0.0);
pub const BODY_SMALL: TextStyle = TextStyle::new(13.0, 18.0, 400, 0.0);
pub const LABEL_LARGE: TextStyle = TextStyle::new(15.0, 20.0, 600, -0.005);
pub const LABEL_MEDIUM: TextStyle = TextStyle::new(13.0, 16.0, 500, 0.0);
pub const LABEL_SMALL: TextStyle = TextStyle::new(11.0, 14.0, 500, 0.04);
