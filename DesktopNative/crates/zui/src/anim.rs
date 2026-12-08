//! Animation, matching Jetpack Compose exactly: springs (SpringSimulation + the duration
//! estimate from SpringEstimation.kt), tweens with cubic Bézier easing (Easing.kt + Bezier.kt),
//! and Animatable semantics (a new target keeps the current value and velocity; the first frame
//! of an animation plays at time 0; it ends on the frame its estimated duration has passed,
//! landing exactly on the target).
//!
//! Animations are driven by the frame clock: [tick] runs once per frame with the frame's time,
//! and returns whether anything still moves (then another frame is needed).

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::task::{Context, Poll, Waker};

use crate::color::Color;

pub const STIFFNESS_HIGH: f32 = 10_000.0;
pub const STIFFNESS_MEDIUM: f32 = 1_500.0;
pub const STIFFNESS_MEDIUM_LOW: f32 = 400.0;
pub const STIFFNESS_LOW: f32 = 200.0;
pub const STIFFNESS_VERY_LOW: f32 = 50.0;
pub const DAMPING_NO_BOUNCY: f32 = 1.0;
/// Spring.DefaultDisplacementThreshold.
pub const DEFAULT_THRESHOLD: f32 = 0.01;

// Easing

const ONE_ULP_AT_1: f32 = 1.192_092_9e-7;
const EPSILON: f64 = 1e-7;
const FLOAT_EPSILON: f32 = 1.05e-6;
const TAU: f64 = std::f64::consts::PI * 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    /// CubicBezierEasing(a, b, c, d), with the curve's vertical bounds precomputed.
    Bezier {
        a: f32,
        b: f32,
        c: f32,
        d: f32,
        min: f32,
        max: f32,
    },
}

impl Easing {
    pub fn bezier(a: f32, b: f32, c: f32, d: f32) -> Easing {
        let (min, max) = cubic_vertical_bounds(0.0, b, d, 1.0);
        Easing::Bezier { a, b, c, d, min, max }
    }

    pub fn transform(&self, fraction: f32) -> f32 {
        match *self {
            Easing::Linear => fraction,
            Easing::Bezier { a, b, c, d, min, max } => {
                if fraction > 0.0 && fraction < 1.0 {
                    let f = fraction.max(ONE_ULP_AT_1);
                    let t = find_first_cubic_root(0.0 - f, a - f, c - f, 1.0 - f);
                    if t.is_nan() {
                        // Compose throws here; a valid easing never gets here.
                        return fraction;
                    }
                    evaluate_cubic(b, d, t).clamp(min, max)
                } else {
                    fraction
                }
            }
        }
    }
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

/// Bezier.kt's evaluateCubic(p1, p2, t): a curve from 0 to 1 with control points p1, p2.
fn evaluate_cubic(p1: f32, p2: f32, t: f32) -> f32 {
    let a = 1.0 / 3.0 + (p1 - p2);
    let b = p2 - 2.0 * p1;
    let c = p1;
    3.0 * ((a * t + b) * t + c) * t
}

fn evaluate_cubic4(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let a = p3 + 3.0 * (p1 - p2) - p0;
    let b = 3.0 * (p2 - 2.0 * p1 + p0);
    let c = 3.0 * (p1 - p0);
    ((a * t + b) * t + c) * t + p0
}

fn close_to(a: f64, b: f64) -> bool {
    (a - b).abs() < EPSILON
}

fn clamp_valid_root(r: f32) -> f32 {
    let s = r.clamp(0.0, 1.0);
    if (s - r).abs() > FLOAT_EPSILON { f32::NAN } else { s }
}

/// Bezier.kt's findFirstCubicRoot (Cardano's method).
fn find_first_cubic_root(p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    let (p0, p1, p2, p3) = (p0 as f64, p1 as f64, p2 as f64, p3 as f64);
    let mut a = 3.0 * (p0 - 2.0 * p1 + p2);
    let mut b = 3.0 * (p1 - p0);
    let mut c = p0;
    let d = -p0 + 3.0 * (p1 - p2) + p3;
    if close_to(d, 0.0) {
        if close_to(a, 0.0) {
            if close_to(b, 0.0) {
                return f32::NAN;
            }
            return clamp_valid_root((-c / b) as f32);
        }
        let q = (b * b - 4.0 * a * c).sqrt();
        let a2 = 2.0 * a;
        let root = clamp_valid_root(((q - b) / a2) as f32);
        if !root.is_nan() {
            return root;
        }
        return clamp_valid_root(((-b - q) / a2) as f32);
    }
    a /= d;
    b /= d;
    c /= d;
    let o3 = (3.0 * b - a * a) / 9.0;
    let q2 = (2.0 * a * a * a - 9.0 * a * b + 27.0 * c) / 54.0;
    let discriminant = q2 * q2 + o3 * o3 * o3;
    let a3 = a / 3.0;
    if discriminant < 0.0 {
        let mp33 = -(o3 * o3 * o3);
        let r = mp33.sqrt();
        let t = -q2 / r;
        let cos_phi = t.clamp(-1.0, 1.0);
        let phi = cos_phi.acos();
        let t1 = 2.0 * (r as f32).cbrt() as f64;
        let mut root = clamp_valid_root((t1 * (phi / 3.0).cos() - a3) as f32);
        if !root.is_nan() {
            return root;
        }
        root = clamp_valid_root((t1 * ((phi + TAU) / 3.0).cos() - a3) as f32);
        if !root.is_nan() {
            return root;
        }
        return clamp_valid_root((t1 * ((phi + 2.0 * TAU) / 3.0).cos() - a3) as f32);
    } else if discriminant == 0.0 {
        let u1 = -(q2 as f32).cbrt();
        let root = clamp_valid_root(2.0 * u1 - a3 as f32);
        if !root.is_nan() {
            return root;
        }
        return clamp_valid_root(-u1 - a3 as f32);
    }
    let sd = discriminant.sqrt();
    let u1 = ((-q2 + sd) as f32).cbrt();
    let v1 = ((q2 + sd) as f32).cbrt();
    clamp_valid_root(u1 - v1 - a3 as f32)
}

fn quadratic_roots(p0: f32, p1: f32, p2: f32, roots: &mut Vec<f32>) {
    let (a, b, c) = (p0 as f64, p1 as f64, p2 as f64);
    let d = a - 2.0 * b + c;
    if d != 0.0 {
        let v1 = -(b * b - a * c).sqrt();
        let v2 = -a + b;
        let mut found = Vec::new();
        for r in [(-(v1 + v2) / d) as f32, ((v1 - v2) / d) as f32] {
            let v = clamp_valid_root(r);
            if !v.is_nan() {
                found.push(v);
            }
        }
        if found.len() == 2 {
            if found[0] > found[1] {
                found.swap(0, 1);
            } else if found[0] == found[1] {
                found.pop();
            }
        }
        roots.extend(found);
    } else if b != c {
        let v = clamp_valid_root(((2.0 * b - c) / (2.0 * b - 2.0 * c)) as f32);
        if !v.is_nan() {
            roots.push(v);
        }
    }
}

/// Bezier.kt's computeCubicVerticalBounds.
fn cubic_vertical_bounds(p0: f32, p1: f32, p2: f32, p3: f32) -> (f32, f32) {
    let d0 = 3.0 * (p1 - p0);
    let d1 = 3.0 * (p2 - p1);
    let d2 = 3.0 * (p3 - p2);
    let mut roots = Vec::new();
    quadratic_roots(d0, d1, d2, &mut roots);
    let dd0 = 2.0 * (d1 - d0);
    let dd1 = 2.0 * (d2 - d1);
    let line = clamp_valid_root(-dd0 / (dd1 - dd0));
    if !line.is_nan() {
        roots.push(line);
    }
    let mut min = p0.min(p3);
    let mut max = p0.max(p3);
    for t in roots {
        let y = evaluate_cubic4(p0, p1, p2, p3, t);
        min = min.min(y);
        max = max.max(y);
    }
    (min, max)
}

// Springs

/// SpringSimulation.updateValues: where a spring from [value] (moving at [velocity]) towards
/// [target] is after [ms].
pub fn spring_step(damping: f32, stiffness: f32, target: f32, value: f32, velocity: f32, ms: i64) -> (f32, f32) {
    let natural_freq = (stiffness as f64).sqrt();
    let adjusted = (value - target) as f64;
    let last_velocity = velocity as f64;
    let delta_t = ms as f64 / 1000.0;
    let damping_sq = damping as f64 * damping as f64;
    let r = -(damping as f64) * natural_freq;
    let (displacement, current_velocity);
    if damping > 1.0 {
        let s = natural_freq * (damping_sq - 1.0).sqrt();
        let gamma_plus = r + s;
        let gamma_minus = r - s;
        let coeff_b = (gamma_minus * adjusted - last_velocity) / (gamma_minus - gamma_plus);
        let coeff_a = adjusted - coeff_b;
        displacement = coeff_a * (gamma_minus * delta_t).exp() + coeff_b * (gamma_plus * delta_t).exp();
        current_velocity = coeff_a * gamma_minus * (gamma_minus * delta_t).exp() + coeff_b * gamma_plus * (gamma_plus * delta_t).exp();
    } else if damping == 1.0 {
        let coeff_a = adjusted;
        let coeff_b = last_velocity + natural_freq * adjusted;
        let n_fd_t = -natural_freq * delta_t;
        displacement = (coeff_a + coeff_b * delta_t) * n_fd_t.exp();
        current_velocity = (coeff_a + coeff_b * delta_t) * n_fd_t.exp() * (-natural_freq) + coeff_b * n_fd_t.exp();
    } else {
        let damped_freq = natural_freq * (1.0 - damping_sq).sqrt();
        let cos_coeff = adjusted;
        let sin_coeff = (1.0 / damped_freq) * ((-r * adjusted) + last_velocity);
        let d_fd_t = damped_freq * delta_t;
        displacement = (r * delta_t).exp() * (cos_coeff * d_fd_t.cos() + sin_coeff * d_fd_t.sin());
        current_velocity = displacement * r + (r * delta_t).exp() * (-damped_freq * cos_coeff * d_fd_t.sin() + damped_freq * sin_coeff * d_fd_t.cos());
    }
    ((displacement + target as f64) as f32, current_velocity as f32)
}

/// SpringEstimation.kt's estimateAnimationDurationMillis (Float overload).
pub fn estimate_duration_ms(stiffness: f32, damping: f32, initial_velocity: f32, initial_displacement: f32, delta: f32) -> i64 {
    if damping == 0.0 {
        return i64::MAX / 1_000_000;
    }
    let (stiffness, damping) = (stiffness as f64, damping as f64);
    let damping_coefficient = 2.0 * damping * stiffness.sqrt();
    let partial_root = damping_coefficient * damping_coefficient - 4.0 * stiffness;
    let partial_root_real = if partial_root < 0.0 { 0.0 } else { partial_root.sqrt() };
    let partial_root_imaginary = if partial_root < 0.0 { partial_root.abs().sqrt() } else { 0.0 };
    let first_root_real = (-damping_coefficient + partial_root_real) * 0.5;
    let first_root_imaginary = partial_root_imaginary * 0.5;
    let second_root_real = (-damping_coefficient - partial_root_real) * 0.5;
    let initial_position = initial_displacement as f64;
    let initial_velocity = initial_velocity as f64;
    if initial_position == 0.0 && initial_velocity == 0.0 {
        return 0;
    }
    let v0 = if initial_position < 0.0 { -initial_velocity } else { initial_velocity };
    let p0 = initial_position.abs();
    let delta = delta as f64;
    let seconds = if damping > 1.0 {
        estimate_over_damped(first_root_real, second_root_real, p0, v0, delta)
    } else if damping < 1.0 {
        estimate_under_damped(first_root_real, first_root_imaginary, p0, v0, delta)
    } else {
        estimate_critically_damped(first_root_real, p0, v0, delta)
    };
    // Kotlin's Double.toLong(): NaN → 0, saturating.
    let ms = seconds * 1000.0;
    if ms.is_nan() { 0 } else { ms as i64 }
}

fn estimate_under_damped(r: f64, imaginary: f64, p0: f64, v0: f64, delta: f64) -> f64 {
    let c1 = p0;
    let c2 = (v0 - r * c1) / imaginary;
    let c = (c1 * c1 + c2 * c2).sqrt();
    (delta / c).ln() / r
}

fn estimate_critically_damped(r: f64, p0: f64, v0: f64, delta: f64) -> f64 {
    let c1 = p0;
    let c2 = v0 - r * c1;
    let t1 = (delta / c1).abs().ln() / r;
    let t2 = {
        let guess = (delta / c2).abs().ln();
        let mut t = guess;
        for _ in 0..=5 {
            t = guess - (t / r).abs().ln();
        }
        t
    } / r;
    let mut t_curr = if !t1.is_finite() {
        t2
    } else if !t2.is_finite() {
        t1
    } else {
        t1.max(t2)
    };
    let t_inflection = -(r * c1 + c2) / (r * c2);
    let x_inflection = c1 * (r * t_inflection).exp() + c2 * t_inflection * (r * t_inflection).exp();
    let signed_delta = if t_inflection.is_nan() || t_inflection <= 0.0 {
        -delta
    } else if t_inflection > 0.0 && -x_inflection < delta {
        if c2 < 0.0 && c1 > 0.0 {
            t_curr = 0.0;
        }
        -delta
    } else {
        t_curr = -(2.0 / r) - (c1 / c2);
        delta
    };
    let mut t_delta = f64::MAX;
    let mut iterations = 0;
    while t_delta > 0.001 && iterations < 100 {
        iterations += 1;
        let t_last = t_curr;
        let f = (c1 + c2 * t_curr) * (r * t_curr).exp() + signed_delta;
        let f_prime = (c2 * (r * t_curr + 1.0) + c1 * r) * (r * t_curr).exp();
        t_curr -= f / f_prime;
        t_delta = (t_last - t_curr).abs();
    }
    t_curr
}

fn estimate_over_damped(r1: f64, r2: f64, p0: f64, v0: f64, delta: f64) -> f64 {
    let c2 = (r1 * p0 - v0) / (r1 - r2);
    let c1 = p0 - c2;
    let t1 = (delta / c1).abs().ln() / r1;
    let t2 = (delta / c2).abs().ln() / r2;
    let mut t_curr = if !t1.is_finite() {
        t2
    } else if !t2.is_finite() {
        t1
    } else {
        t1.max(t2)
    };
    let t_inflection = ((c1 * r1) / (-c2 * r2)).ln() / (r2 - r1);
    let x_inflection = || c1 * (r1 * t_inflection).exp() + c2 * (r2 * t_inflection).exp();
    let signed_delta = if t_inflection.is_nan() || t_inflection <= 0.0 {
        -delta
    } else if t_inflection > 0.0 && -x_inflection() < delta {
        if c2 > 0.0 && c1 < 0.0 {
            t_curr = 0.0;
        }
        -delta
    } else {
        t_curr = (-(c2 * r2 * r2) / (c1 * r1 * r1)).ln() / (r1 - r2);
        delta
    };
    if (c1 * r1 * (r1 * t_curr).exp() + c2 * r2 * (r2 * t_curr).exp()).abs() < 0.0001 {
        return t_curr;
    }
    let mut t_delta = f64::MAX;
    let mut iterations = 0;
    while t_delta > 0.001 && iterations < 100 {
        iterations += 1;
        let t_last = t_curr;
        let f = c1 * (r1 * t_curr).exp() + c2 * (r2 * t_curr).exp() + signed_delta;
        let f_prime = c1 * r1 * (r1 * t_curr).exp() + c2 * r2 * (r2 * t_curr).exp();
        t_curr -= f / f_prime;
        t_delta = (t_last - t_curr).abs();
    }
    t_curr
}

// Specs

/// An animation spec (FiniteAnimationSpec): a spring or a tween.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spec {
    /// spring(dampingRatio, stiffness, visibilityThreshold): None → 0.01 in every dimension.
    Spring {
        damping: f32,
        stiffness: f32,
        threshold: Option<f32>,
    },
    Tween {
        duration_ms: i32,
        delay_ms: i32,
        easing: Easing,
    },
    /// snap(delayMillis): jumps to the target after the delay.
    Snap {
        delay_ms: i32,
    },
}

impl Spec {
    pub fn spring(damping: f32, stiffness: f32) -> Spec {
        Spec::Spring { damping, stiffness, threshold: None }
    }

    pub fn spring_t(damping: f32, stiffness: f32, threshold: f32) -> Spec {
        Spec::Spring { damping, stiffness, threshold: Some(threshold) }
    }

    pub fn tween(duration_ms: i32, delay_ms: i32, easing: Easing) -> Spec {
        Spec::Tween { duration_ms, delay_ms, easing }
    }

    /// The same spring with a visibility threshold (for specs that leave it to the caller).
    pub fn with_threshold(self, threshold: f32) -> Spec {
        match self {
            Spec::Spring { damping, stiffness, threshold: None } => Spec::Spring { damping, stiffness, threshold: Some(threshold) },
            other => other,
        }
    }

    /// Compose's default spring (spring()): no bounce, medium stiffness.
    pub fn default_spring() -> Spec {
        Spec::spring(DAMPING_NO_BOUNCY, STIFFNESS_MEDIUM)
    }
}

pub const MAX_DIMS: usize = 4;

/// What a running animation needs (TargetBasedAnimation over a vector of [dims] floats).
#[derive(Clone, Debug)]
struct Run {
    spec: Spec,
    dims: usize,
    initial: [f32; MAX_DIMS],
    initial_velocity: [f32; MAX_DIMS],
    target: [f32; MAX_DIMS],
    duration_ns: i64,
}

impl Run {
    fn new(spec: Spec, dims: usize, initial: [f32; MAX_DIMS], velocity: [f32; MAX_DIMS], target: [f32; MAX_DIMS]) -> Run {
        let duration_ns = match spec {
            Spec::Spring { damping, stiffness, threshold } => {
                let threshold = threshold.unwrap_or(DEFAULT_THRESHOLD);
                (0..dims)
                    .map(|i| {
                        estimate_duration_ms(stiffness, damping, velocity[i] / threshold, (initial[i] - target[i]) / threshold, 1.0).saturating_mul(1_000_000)
                    })
                    .max()
                    .unwrap_or(0)
            }
            Spec::Tween { duration_ms, delay_ms, .. } => (duration_ms as i64 + delay_ms as i64) * 1_000_000,
            Spec::Snap { delay_ms } => delay_ms as i64 * 1_000_000,
        };
        Run { spec, dims, initial, initial_velocity: velocity, target, duration_ns }
    }

    fn finished(&self, play_ns: i64) -> bool {
        play_ns >= self.duration_ns
    }

    fn value_at(&self, play_ns: i64) -> ([f32; MAX_DIMS], [f32; MAX_DIMS]) {
        let mut value = self.target;
        let mut velocity = [0.0; MAX_DIMS];
        if self.finished(play_ns) {
            return (value, velocity);
        }
        match self.spec {
            Spec::Spring { damping, stiffness, .. } => {
                let ms = play_ns / 1_000_000;
                for i in 0..self.dims {
                    let (v, vel) = spring_step(damping, stiffness, self.target[i], self.initial[i], self.initial_velocity[i], ms);
                    value[i] = v;
                    velocity[i] = vel;
                }
            }
            Spec::Tween { duration_ms, delay_ms, easing } => {
                for i in 0..self.dims {
                    value[i] = tween_value(duration_ms, delay_ms, easing, play_ns, self.initial[i], self.target[i]);
                    // FloatTweenSpec.getVelocityFromNanos: the change over the last millisecond.
                    let before = tween_value(duration_ms, delay_ms, easing, play_ns - 1_000_000, self.initial[i], self.target[i]);
                    velocity[i] = (value[i] - before) * 1000.0;
                }
            }
            Spec::Snap { .. } => {
                value = self.initial;
            }
        }
        (value, velocity)
    }
}

fn tween_value(duration_ms: i32, delay_ms: i32, easing: Easing, play_ns: i64, from: f32, to: f32) -> f32 {
    let duration_ns = duration_ms as i64 * 1_000_000;
    let play = (play_ns - delay_ms as i64 * 1_000_000).clamp(0, duration_ns);
    let fraction = if duration_ms == 0 { 1.0 } else { play as f32 / duration_ns as f32 };
    let eased = easing.transform(fraction);
    from * (1.0 - eased) + to * eased
}

// The frame clock

thread_local! {
    static CLOCK: Clock = Clock::default();
    static INSTANT: Cell<bool> = const { Cell::new(false) };
}

/// While on, every animation that starts lands on its target at the next frame (nothing is on
/// screen to watch it: a window being made ready before it's first shown).
pub fn set_instant(on: bool) {
    INSTANT.with(|i| i.set(on));
}

pub fn is_instant() -> bool {
    INSTANT.with(|i| i.get())
}

#[derive(Default)]
struct Clock {
    running: RefCell<Vec<Weak<Inner>>>,
    frame_ns: Cell<i64>,
}

/// The time of the frame being built (ns), as given to [tick].
pub fn frame_time_ns() -> i64 {
    CLOCK.with(|c| c.frame_ns.get())
}

/// Moves every running animation to [frame_ns]. Returns whether any is still running.
pub fn tick(frame_ns: i64) -> bool {
    CLOCK.with(|c| c.frame_ns.set(frame_ns));
    let taken: Vec<Weak<Inner>> = CLOCK.with(|c| std::mem::take(&mut *c.running.borrow_mut()));
    let mut still = Vec::new();
    for weak in taken {
        let Some(inner) = weak.upgrade() else {
            continue;
        };
        if inner.advance(frame_ns) {
            still.push(weak);
        }
    }
    CLOCK.with(|c| {
        // Animations started meanwhile were added to the (emptied) list: keep both.
        let mut list = c.running.borrow_mut();
        for weak in still {
            if !list.iter().any(|w| w.ptr_eq(&weak)) {
                list.push(weak);
            }
        }
        !list.is_empty()
    })
}

thread_local! {
    static FRAME_CALLBACKS: RefCell<Vec<Box<dyn FnOnce(i64)>>> = const { RefCell::new(Vec::new()) };
}

/// withFrameNanos: [f] runs at the start of the next frame, with its time (ns), before
/// animations move and before the frame is built.
pub fn with_frame(f: impl FnOnce(i64) + 'static) {
    FRAME_CALLBACKS.with(|c| c.borrow_mut().push(Box::new(f)));
    crate::request_frame();
}

/// withFrameNanos as a suspend call: waits for the next frame, returns its time (ns).
pub async fn next_frame() -> i64 {
    let done = zrt::rt::Deferred::new();
    let at = std::rc::Rc::new(std::cell::Cell::new(0i64));
    let (d, a) = (done.clone(), at.clone());
    with_frame(move |ns| {
        a.set(ns);
        d.complete();
    });
    done.wait().await;
    at.get()
}

/// Runs the frame callbacks waiting (see [with_frame]); true if there were any.
pub fn run_frame_callbacks(frame_ns: i64) -> bool {
    let taken = FRAME_CALLBACKS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    let any = !taken.is_empty();
    for f in taken {
        f(frame_ns);
    }
    any
}

/// Whether any animation is running (another frame is needed).
pub fn any_running() -> bool {
    CLOCK.with(|c| c.running.borrow().iter().any(|w| w.upgrade().is_some_and(|i| i.state.borrow().run.is_some())))
}

/// How an animateTo ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Finished,
    /// Another animation (or a snap) took over.
    Interrupted,
}

struct State {
    dims: usize,
    value: [f32; MAX_DIMS],
    velocity: [f32; MAX_DIMS],
    target: [f32; MAX_DIMS],
    run: Option<Run>,
    /// When the running animation started (ns), or None until its first frame.
    start_ns: Option<i64>,
    /// Bumped by every new animation or snap: a waiting animateTo knows it was interrupted.
    generation: u64,
    ended: Option<(u64, End)>,
    wakers: Vec<Waker>,
    /// Clamp bounds (Animatable.updateBounds), per dimension 0 only.
    lower: Option<f32>,
    upper: Option<f32>,
}

struct Inner {
    state: RefCell<State>,
}

impl Inner {
    /// One frame. Returns whether it's still running.
    fn advance(&self, frame_ns: i64) -> bool {
        let mut s = self.state.borrow_mut();
        let Some(run) = s.run.clone() else {
            return false;
        };
        let start = *s.start_ns.get_or_insert(frame_ns);
        let play = frame_ns - start;
        let (mut value, velocity) = run.value_at(play);
        let mut finished = run.finished(play);
        if let Some(lower) = s.lower
            && value[0] < lower
        {
            value[0] = lower;
            finished = true;
        }
        if let Some(upper) = s.upper
            && value[0] > upper
        {
            value[0] = upper;
            finished = true;
        }
        s.value = value;
        s.velocity = if finished { [0.0; MAX_DIMS] } else { velocity };
        if finished {
            s.run = None;
            s.start_ns = None;
            let generation = s.generation;
            s.ended = Some((generation, End::Finished));
            let wakers: Vec<Waker> = std::mem::take(&mut s.wakers);
            drop(s);
            for w in wakers {
                w.wake();
            }
            return false;
        }
        true
    }
}

/// Compose's Animatable over a vector of up to 4 floats. Cheap to clone (shared).
#[derive(Clone)]
pub struct AnimVec {
    inner: Rc<Inner>,
}

impl AnimVec {
    pub fn new(dims: usize, value: [f32; MAX_DIMS]) -> AnimVec {
        AnimVec {
            inner: Rc::new(Inner {
                state: RefCell::new(State {
                    dims,
                    value,
                    velocity: [0.0; MAX_DIMS],
                    target: value,
                    run: None,
                    start_ns: None,
                    generation: 0,
                    ended: None,
                    wakers: Vec::new(),
                    lower: None,
                    upper: None,
                }),
            }),
        }
    }

    pub fn value(&self) -> [f32; MAX_DIMS] {
        self.inner.state.borrow().value
    }

    pub fn velocity(&self) -> [f32; MAX_DIMS] {
        self.inner.state.borrow().velocity
    }

    pub fn target(&self) -> [f32; MAX_DIMS] {
        self.inner.state.borrow().target
    }

    pub fn is_running(&self) -> bool {
        self.inner.state.borrow().run.is_some()
    }

    fn interrupt(&self, s: &mut State) -> Vec<Waker> {
        let previous = s.generation;
        s.generation += 1;
        if s.run.is_some() {
            s.ended = Some((previous, End::Interrupted));
        }
        std::mem::take(&mut s.wakers)
    }

    /// Starts animating to [target] from where it is (keeping its velocity). The returned
    /// future ends when it lands, or when something else takes over. Dropping it doesn't stop
    /// the animation (use [AnimVec::stop]).
    pub fn animate_to(&self, target: [f32; MAX_DIMS], spec: Spec) -> AnimEnd {
        self.animate_to_with_velocity(target, spec, None)
    }

    pub fn animate_to_with_velocity(&self, target: [f32; MAX_DIMS], spec: Spec, velocity: Option<[f32; MAX_DIMS]>) -> AnimEnd {
        let wakers;
        let generation;
        {
            let mut s = self.inner.state.borrow_mut();
            wakers = self.interrupt(&mut s);
            let dims = s.dims;
            // Instant: a zero-length tween, which still lands on the next frame (so a loop of
            // animations waits a frame each time rather than spinning).
            let (spec, velocity) = if is_instant() { (Spec::tween(0, 0, Easing::Linear), Some([0.0; MAX_DIMS])) } else { (spec, velocity) };
            let initial_velocity = velocity.unwrap_or(s.velocity);
            let run = Run::new(spec, dims, s.value, initial_velocity, target);
            s.target = target;
            s.velocity = initial_velocity;
            s.start_ns = None;
            generation = s.generation;
            if run.duration_ns <= 0 && !matches!(spec, Spec::Tween { .. }) {
                // Nothing to animate: lands at once (Compose still waits a frame; the value is the same).
                s.value = target;
                s.velocity = [0.0; MAX_DIMS];
                s.run = None;
                s.ended = Some((generation, End::Finished));
            } else {
                s.run = Some(run);
            }
        }
        for w in wakers {
            w.wake();
        }
        if self.is_running() {
            CLOCK.with(|c| {
                let mut list = c.running.borrow_mut();
                let me = Rc::downgrade(&self.inner);
                if !list.iter().any(|w| w.ptr_eq(&me)) {
                    list.push(me);
                }
            });
            crate::request_frame();
        }
        AnimEnd { inner: self.inner.clone(), generation }
    }

    /// Jumps to [value] (stopping any animation).
    pub fn snap_to(&self, value: [f32; MAX_DIMS]) {
        let wakers;
        {
            let mut s = self.inner.state.borrow_mut();
            wakers = self.interrupt(&mut s);
            s.run = None;
            s.start_ns = None;
            s.value = value;
            s.target = value;
            s.velocity = [0.0; MAX_DIMS];
        }
        for w in wakers {
            w.wake();
        }
        crate::request_frame();
    }

    /// Stops where it is.
    pub fn stop(&self) {
        let value = self.value();
        let wakers;
        {
            let mut s = self.inner.state.borrow_mut();
            wakers = self.interrupt(&mut s);
            s.run = None;
            s.start_ns = None;
            s.target = value;
            s.velocity = [0.0; MAX_DIMS];
        }
        for w in wakers {
            w.wake();
        }
    }

    pub fn update_bounds(&self, lower: Option<f32>, upper: Option<f32>) {
        let mut s = self.inner.state.borrow_mut();
        s.lower = lower;
        s.upper = upper;
    }
}

/// Waits for an animation to end (Animatable.animateTo returning).
pub struct AnimEnd {
    inner: Rc<Inner>,
    generation: u64,
}

impl Future for AnimEnd {
    type Output = End;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<End> {
        let mut s = self.inner.state.borrow_mut();
        if s.generation != self.generation {
            return Poll::Ready(End::Interrupted);
        }
        if let Some((generation, end)) = s.ended
            && generation == self.generation
        {
            return Poll::Ready(end);
        }
        if s.run.is_none() {
            return Poll::Ready(End::Finished);
        }
        s.wakers.push(cx.waker().clone());
        Poll::Pending
    }
}

/// Animatable<Float>.
#[derive(Clone)]
pub struct Anim(AnimVec);

impl Anim {
    pub fn new(value: f32) -> Anim {
        Anim(AnimVec::new(1, [value, 0.0, 0.0, 0.0]))
    }
    pub fn value(&self) -> f32 {
        self.0.value()[0]
    }
    pub fn velocity(&self) -> f32 {
        self.0.velocity()[0]
    }
    pub fn target(&self) -> f32 {
        self.0.target()[0]
    }
    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }
    pub fn animate_to(&self, target: f32, spec: Spec) -> AnimEnd {
        self.0.animate_to([target, 0.0, 0.0, 0.0], spec)
    }
    pub fn animate_to_with_velocity(&self, target: f32, spec: Spec, velocity: f32) -> AnimEnd {
        self.0.animate_to_with_velocity([target, 0.0, 0.0, 0.0], spec, Some([velocity, 0.0, 0.0, 0.0]))
    }
    pub fn snap_to(&self, value: f32) {
        self.0.snap_to([value, 0.0, 0.0, 0.0]);
    }
    pub fn stop(&self) {
        self.0.stop();
    }
    pub fn update_bounds(&self, lower: Option<f32>, upper: Option<f32>) {
        self.0.update_bounds(lower, upper);
    }
}

/// Animatable<Color> (animates in Oklab, like Compose's Color.VectorConverter).
#[derive(Clone)]
pub struct ColorAnim(AnimVec);

impl ColorAnim {
    pub fn new(color: Color) -> ColorAnim {
        ColorAnim(AnimVec::new(4, color.to_oklab_vector()))
    }
    pub fn value(&self) -> Color {
        Color::from_oklab_vector(self.0.value())
    }
    pub fn target(&self) -> Color {
        Color::from_oklab_vector(self.0.target())
    }
    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }
    pub fn animate_to(&self, target: Color, spec: Spec) -> AnimEnd {
        self.0.animate_to(target.to_oklab_vector(), spec)
    }
    pub fn snap_to(&self, color: Color) {
        self.0.snap_to(color.to_oklab_vector());
    }
}

/// Animatable<Offset> (x, y).
#[derive(Clone)]
pub struct OffsetAnim(AnimVec);

impl OffsetAnim {
    pub fn new(x: f32, y: f32) -> OffsetAnim {
        OffsetAnim(AnimVec::new(2, [x, y, 0.0, 0.0]))
    }
    pub fn value(&self) -> (f32, f32) {
        let v = self.0.value();
        (v[0], v[1])
    }
    pub fn velocity(&self) -> (f32, f32) {
        let v = self.0.velocity();
        (v[0], v[1])
    }
    pub fn target(&self) -> (f32, f32) {
        let v = self.0.target();
        (v[0], v[1])
    }
    pub fn is_running(&self) -> bool {
        self.0.is_running()
    }
    pub fn animate_to(&self, x: f32, y: f32, spec: Spec) -> AnimEnd {
        self.0.animate_to([x, y, 0.0, 0.0], spec)
    }
    pub fn snap_to(&self, x: f32, y: f32) {
        self.0.snap_to([x, y, 0.0, 0.0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_matches_known_points() {
        let e = fast_out_slow_in();
        assert_eq!(e.transform(0.0), 0.0);
        assert_eq!(e.transform(1.0), 1.0);
        // FastOutSlowIn at 0.5 ≈ 0.7756 (Compose).
        assert!((e.transform(0.5) - 0.7756).abs() < 0.001, "{}", e.transform(0.5));
        let linear_like = Easing::bezier(0.0, 0.0, 1.0, 1.0);
        assert!((linear_like.transform(0.3) - 0.3).abs() < 1e-4);
    }

    #[test]
    fn critically_damped_spring_lands() {
        // settle: damping 1, stiffness 420, from 0 to 1 with the default 0.01 threshold.
        // Exact answer: (1 + u)e^-u = 0.01 at u ≈ 6.638, t = u / sqrt(420) ≈ 323.9 ms; Compose's
        // estimate (Newton's method, truncated to whole ms) lands within a couple of ms.
        let ms = estimate_duration_ms(420.0, 1.0, 0.0, -100.0, 1.0);
        assert!((320..=325).contains(&ms), "{ms}");
        let (v, _) = spring_step(1.0, 420.0, 1.0, 0.0, 0.0, ms);
        assert!((1.0 - v).abs() <= 0.011, "{v}");
    }

    #[test]
    fn instant_lands_on_the_next_frame() {
        set_instant(true);
        let a = Anim::new(0.0);
        drop(a.animate_to(1.0, Spec::spring(1.0, 50.0)));
        // Not at once (a loop of animations still waits a frame each time) …
        assert_eq!(a.value(), 0.0);
        assert!(a.is_running());
        // … but on the next frame, however slow the spring.
        tick(1_000_000);
        assert_eq!(a.value(), 1.0);
        assert!(!a.is_running());
        set_instant(false);
        drop(a.animate_to(0.0, Spec::spring(1.0, 50.0)));
        tick(2_000_000);
        tick(18_000_000);
        assert!(a.value() > 0.5, "off again: animates normally ({})", a.value());
    }

    #[test]
    fn under_damped_overshoots() {
        let (v, _) = spring_step(0.55, 600.0, 1.0, 0.0, 0.0, 120);
        assert!(v > 1.0, "{v}");
    }
}
