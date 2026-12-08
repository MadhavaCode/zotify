//! Square art with rounded corners (CoverArt.kt): a quiet placeholder icon until the picture
//! arrives, and a hairline edge so dark covers don't melt into the background.

use std::rc::Rc;

use zotify_core::data::urls::{self, cover_size};
use zui::anim::Anim;
use zui::modifier::{Align, Modifier};
use zui::paint::Shape;
use zui::ui::Ui;

use crate::assets::Icon;
use crate::ui::images::{Images, async_image};
use crate::ui::theme::colors;

pub struct CoverOptions {
    /// None: sized by the modifier (Dp.Unspecified).
    pub size: Option<f32>,
    pub corner: f32,
    pub pixel_size: u32,
    pub placeholder: Icon,
    pub version: Option<String>,
    /// The picture's scale inside its frame (read while drawing): a tile's hover.
    pub zoom: Option<Rc<Anim>>,
    /// Covers that may come next in this same frame (the next and previous songs), decoded
    /// ahead at its size so a song change shows them at once.
    pub ahead: Vec<String>,
}

impl CoverOptions {
    pub fn new(size: f32) -> CoverOptions {
        CoverOptions {
            size: Some(size),
            corner: 8.0,
            pixel_size: cover_size::SMALL,
            placeholder: Icon::MusicNote,
            version: None,
            zoom: None,
            ahead: Vec::new(),
        }
    }
    pub fn by_modifier() -> CoverOptions {
        CoverOptions { size: None, ..CoverOptions::new(0.0) }
    }
    pub fn corner(mut self, dp: f32) -> Self {
        self.corner = dp;
        self
    }
    pub fn pixels(mut self, px: u32) -> Self {
        self.pixel_size = px;
        self
    }
    pub fn placeholder(mut self, icon: Icon) -> Self {
        self.placeholder = icon;
        self
    }
    pub fn version(mut self, v: Option<String>) -> Self {
        self.version = v;
        self
    }
    pub fn zoom(mut self, zoom: Rc<Anim>) -> Self {
        self.zoom = Some(zoom);
        self
    }
    pub fn ahead(mut self, cover_art_ids: impl IntoIterator<Item = String>) -> Self {
        self.ahead = cover_art_ids.into_iter().collect();
        self
    }
}

#[track_caller]
pub fn cover_art(ui: &mut Ui, images: &Rc<Images>, cover_art_id: Option<&str>, options: CoverOptions, modifier: Modifier) {
    let shape = Shape::rounded(options.corner);
    let modifier = match options.size {
        Some(size) => modifier.size(size),
        None => modifier,
    };
    let images = images.clone();
    let id = cover_art_id.map(str::to_string);
    ui.boxed(modifier.clip(shape).background(colors::SURFACE3), Align::CENTER, move |ui| {
        ui.icon(&options.placeholder.vector(), colors::TEXT_TERTIARY, Modifier::new().fill_max_width_fraction(0.42));
        if let Some(id) = &id {
            let url = urls::cover_art(id, options.pixel_size, options.version.as_deref());
            let m = match &options.zoom {
                Some(zoom) => {
                    let zoom = zoom.clone();
                    Modifier::new().fill_max_size().graphics_layer(move |l, _| {
                        let s = zoom.value();
                        l.scale_x = s;
                        l.scale_y = s;
                    })
                }
                None => Modifier::new().fill_max_size(),
            };
            let ahead: Vec<String> = options.ahead.iter().map(|id| urls::cover_art(id, options.pixel_size, None)).collect();
            async_image(ui, &images, Some(&url), &ahead, m);
        }
        ui.leaf(Modifier::new().fill_max_size().border(0.5, colors::HAIRLINE, shape));
    });
}
