//! Slow-drifting soft light behind the login form (AuroraBackground.kt). One loop every 22 s,
//! updated 15 times a second (it looks the same as every frame, at a fraction of the work), and
//! still while the window isn't focused.

use std::cell::Cell;
use std::rc::Rc;

use zrt::rt;
use zui::Color;
use zui::geom::{Point, Rect};
use zui::modifier::Modifier;
use zui::paint::{Blend, Brush};
use zui::record::DrawScope;
use zui::ui::Ui;

use crate::ui::theme::colors;

const PERIOD_MS: f64 = 22_000.0;
const FPS: i64 = 15;

#[track_caller]
pub fn aurora_background(ui: &mut Ui, modifier: Modifier) {
    let phase: Rc<Cell<f32>> = ui.remember(|| Cell::new(0.0));
    let focused = zui::window_focused();
    let p = phase.clone();
    ui.launched_effect(&focused, move || async move {
        if !focused {
            return;
        }
        let start = rt::elapsed_ms() as f64 - (p.get() as f64 / (2.0 * std::f64::consts::PI) * PERIOD_MS);
        loop {
            let elapsed = (rt::elapsed_ms() as f64 - start).rem_euclid(PERIOD_MS);
            p.set((elapsed / PERIOD_MS * 2.0 * std::f64::consts::PI) as f32);
            zui::request_draw();
            rt::sleep_ms(1000 / FPS).await;
        }
    });
    ui.leaf(modifier.draw_behind(move |d| {
        let t = phase.get();
        let (w, h) = d.size;
        d.fill(colors::BLACK);
        glow(d, Color::argb(0xFF4C55E0), 0.30, 0.18 + 0.07 * t.cos(), 0.12 + 0.05 * t.sin(), 0.95);
        glow(d, Color::argb(0xFF8E5CF7), 0.22, 0.82 + 0.06 * (t * 1.3).sin(), 0.06 + 0.06 * t.cos(), 0.8);
        glow(d, Color::argb(0xFF26B3A8), 0.13, 0.62 + 0.08 * (t * 0.7).cos(), 0.34 + 0.04 * (t * 1.6).sin(), 0.7);
        // Fade to black so the form sits on a calm background.
        d.rect_brush(
            &Brush::vertical_stops(vec![(0.25, Color::TRANSPARENT), (0.72, colors::BLACK.with_alpha(0.85)), (1.0, colors::BLACK)], 0.0, h),
            Rect::new(0.0, 0.0, w, h),
            Blend::SrcOver,
        );
    }));
}

fn glow(d: &mut DrawScope, color: Color, alpha: f32, x: f32, y: f32, radius: f32) {
    let (w, h) = d.size;
    let center = Point::new(w * x, h * y);
    let r = w * radius;
    let brush = Brush::radial(vec![color.with_alpha(alpha), color.with_alpha(alpha * 0.35), Color::TRANSPARENT], Some(center), r);
    d.circle_brush(&brush, center, r);
}
