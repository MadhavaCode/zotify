//! The app's motion, in one place so everything moves alike (Motion.kt).
//!
//! - Things that travel (pages, sheets, cards) use springs: they start at once, ease in
//!   naturally, and a new touch mid-way carries on from where they are rather than jumping.
//! - Fades use the emphasized curves: in quickly and settle slowly; out quickly.
//! - Presses go in fast and firm, and come back with a little give.
// The theme is kept whole, as in the Kotlin app, including values no screen uses yet.
#![allow(dead_code)]

use zui::anim::{Easing, STIFFNESS_HIGH, Spec};

/// Material's emphasized curve: a fast start that settles gently.
pub fn emphasized() -> Easing {
    Easing::bezier(0.2, 0.0, 0.0, 1.0)
}

/// For things arriving: most of the way at once, then a long soft landing.
pub fn emphasized_decelerate() -> Easing {
    Easing::bezier(0.05, 0.7, 0.1, 1.0)
}

/// For things leaving: slow to go, then gone.
pub fn emphasized_accelerate() -> Easing {
    Easing::bezier(0.3, 0.0, 0.8, 0.15)
}

pub fn fast_out_slow_in() -> Easing {
    Easing::bezier(0.4, 0.0, 0.2, 1.0)
}

pub fn linear_out_slow_in() -> Easing {
    Easing::bezier(0.0, 0.0, 0.2, 1.0)
}

pub fn fast_out_linear_in() -> Easing {
    Easing::bezier(0.4, 0.0, 1.0, 1.0)
}

/// Moving into place with no bounce: pages, rows, panels.
pub fn settle() -> Spec {
    Spec::spring(1.0, 420.0)
}

/// Arriving with a touch of overshoot: cards, toasts, things that pop.
pub fn pop() -> Spec {
    Spec::spring(0.78, 520.0)
}

/// A quick, firm move: a press going in.
pub fn snappy() -> Spec {
    Spec::spring(1.0, STIFFNESS_HIGH)
}

/// Coming back from a press: a little give.
pub fn release() -> Spec {
    Spec::spring(0.55, 600.0)
}

/// Fading in: quick to show, landing gently (but without a long dim tail).
pub fn fade_in(duration_ms: i32, delay_ms: i32) -> Spec {
    Spec::tween(duration_ms, delay_ms, linear_out_slow_in())
}

pub fn fade_in_default() -> Spec {
    fade_in(240, 0)
}

/// Pages sliding across the whole screen: quick to go, no bounce.
pub fn page() -> Spec {
    Spec::spring(1.0, 480.0)
}

/// Fading out: gone fast, so the next thing has the stage.
pub fn fade_out(duration_ms: i32) -> Spec {
    Spec::tween(duration_ms, 0, emphasized_accelerate())
}

pub fn fade_out_default() -> Spec {
    fade_out(150)
}

/// One page turning into another where it stands (switching tabs): a true cross-fade, the new
/// page over the old, so the colours blend straight across, never through black. Past the
/// half-way mix quickly (two pages showing at once is the busy part), then a soft landing.
pub fn cross_fade() -> Spec {
    Spec::tween(280, 0, linear_out_slow_in())
}
