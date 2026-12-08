//! Material 3's indeterminate CircularProgressIndicator (1.5.0): 40 dp by default, round caps,
//! a 6 s cycle of a global turn (1080°), a stepped extra turn (90° in 300 ms every 1.5 s) and
//! the arc growing from 10 % to 87 % and back.

use crate::anim::Easing;
use crate::color::Color;
use crate::geom::Rect;
use crate::modifier::Modifier;
use crate::ui::Ui;

const CYCLE_MS: f32 = 6000.0;
const MIN_PROGRESS: f32 = 0.1;
const MAX_PROGRESS: f32 = 0.87;

/// The extra rotation's keyframes at [t] ms into the cycle.
fn additional_rotation(t: f32) -> f32 {
    let decelerate = Easing::bezier(0.05, 0.7, 0.1, 1.0);
    let step = (t / 1500.0).floor();
    let within = t - step * 1500.0;
    let base = step * 90.0;
    if within < 300.0 && step < 4.0 { base + 90.0 * decelerate.transform(within / 300.0) } else { (base + 90.0).min(360.0) }
}

fn progress(t: f32) -> f32 {
    if t < 3000.0 {
        let e = Easing::bezier(0.2, 0.0, 0.0, 1.0).transform(t / 3000.0);
        MIN_PROGRESS + (MAX_PROGRESS - MIN_PROGRESS) * e
    } else {
        MAX_PROGRESS + (MIN_PROGRESS - MAX_PROGRESS) * ((t - 3000.0) / 3000.0)
    }
}

impl Ui<'_> {
    /// CircularProgressIndicator(color, strokeWidth): size it with the modifier (40 dp default).
    #[track_caller]
    pub fn progress_indicator(&mut self, color: Color, stroke_dp: f32, modifier: Modifier) {
        let t = self.infinite_ms(CYCLE_MS as i64);
        let global = 1080.0 * (t / CYCLE_MS);
        let rotation = global + additional_rotation(t);
        let sweep = progress(t) * 360.0;
        let scale = self.scale();
        let stroke = stroke_dp * scale;
        self.leaf(modifier.size(40.0).draw_behind(move |d| {
            let half = stroke / 2.0;
            let (w, _) = d.size;
            let oval = Rect::new(half, half, w - stroke, w - stroke);
            d.arc(color, oval, rotation, sweep.max(0.1), stroke);
        }));
    }
}
