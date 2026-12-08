//! VelocityTracker1D (Compose's default: Lsq2, a least-squares fit of a quadratic over the
//! last 100 ms of samples, stopping at a gap of more than 40 ms; at least 2 samples).

const HISTORY_SIZE: usize = 20;
const HORIZON_MS: i64 = 100;
const ASSUME_STOPPED_MS: i64 = 40;

#[derive(Default)]
pub struct VelocityTracker {
    samples: [Option<(i64, f32)>; HISTORY_SIZE],
    index: usize,
}

impl VelocityTracker {
    pub fn new() -> VelocityTracker {
        VelocityTracker::default()
    }

    pub fn reset(&mut self) {
        *self = VelocityTracker::default();
    }

    /// A position (px) at [time_ms].
    pub fn add(&mut self, time_ms: i64, position: f32) {
        self.index = (self.index + 1) % HISTORY_SIZE;
        self.samples[self.index] = Some((time_ms, position));
    }

    /// Units per second at the newest sample (0 when it can't be estimated).
    pub fn velocity(&self) -> f32 {
        let Some(newest) = self.samples[self.index] else {
            return 0.0;
        };
        let mut x = Vec::with_capacity(HISTORY_SIZE);
        let mut y = Vec::with_capacity(HISTORY_SIZE);
        let mut previous = newest;
        let mut index = self.index;
        while x.len() < HISTORY_SIZE {
            let Some(sample) = self.samples[index] else {
                break;
            };
            let age = newest.0 - sample.0;
            let delta = (sample.0 - previous.0).abs();
            previous = sample;
            if age > HORIZON_MS || delta > ASSUME_STOPPED_MS {
                break;
            }
            x.push(-(age as f32));
            y.push(sample.1);
            index = if index == 0 { HISTORY_SIZE - 1 } else { index - 1 };
        }
        if x.len() < 2 {
            return 0.0;
        }
        poly_fit_slope(&x, &y, (x.len() - 1).min(2)) * 1000.0
    }
}

/// The first-order coefficient of a least-squares polynomial fit of [degree] (1 or 2), by the
/// same Gram-Schmidt QR as Compose's polyFitLeastSquares.
fn poly_fit_slope(x: &[f32], y: &[f32], degree: usize) -> f32 {
    let m = x.len();
    let n = degree + 1;
    let mut a = vec![vec![0f32; m]; n];
    for h in 0..m {
        a[0][h] = 1.0;
        for i in 1..n {
            a[i][h] = a[i - 1][h] * x[h];
        }
    }
    let dot = |p: &[f32], q: &[f32]| p.iter().zip(q).map(|(a, b)| a * b).sum::<f32>();
    let mut q = vec![vec![0f32; m]; n];
    let mut r = vec![vec![0f32; n]; n];
    for j in 0..n {
        let mut w = a[j].clone();
        for qi in q.iter().take(j) {
            let d = dot(&w, qi);
            for h in 0..m {
                w[h] -= d * qi[h];
            }
        }
        let inverse_norm = 1.0 / dot(&w, &w).sqrt().max(1e-6);
        for v in w.iter_mut() {
            *v *= inverse_norm;
        }
        for i in 0..n {
            r[j][i] = if i < j { 0.0 } else { dot(&w, &a[i]) };
        }
        q[j] = w;
    }
    let mut b = vec![0f32; n];
    for i in (0..n).rev() {
        b[i] = dot(&q[i], y);
        for j in (i + 1)..n {
            b[i] -= r[i][j] * b[j];
        }
        b[i] /= r[i][i];
    }
    b[1]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_motion() {
        let mut t = VelocityTracker::new();
        for i in 0..10 {
            t.add(i * 8, i as f32 * 4.0);
        }
        assert!((t.velocity() - 500.0).abs() < 0.5, "{}", t.velocity());
    }

    #[test]
    fn stopped_after_a_gap() {
        let mut t = VelocityTracker::new();
        t.add(0, 0.0);
        t.add(100, 10.0);
        assert_eq!(t.velocity(), 0.0);
    }
}
