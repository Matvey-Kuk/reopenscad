//! When is a run settled, and how well is the mean known.
//!
//! The reported value is a time mean; its band is the standard error of the
//! mean from block averages (blocks are grown until they stop being
//! correlated). The swing (standard deviation) is reported separately.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stat {
    pub mean: f64,
    /// Standard error of the mean.
    pub sem: f64,
    /// Standard deviation of the samples: how much the value swings.
    pub swing: f64,
    pub samples: usize,
}

/// Mean, blocked standard error and swing of a series.
pub fn block_stat(x: &[f64]) -> Stat {
    let n = x.len();
    if n == 0 {
        return Stat::default();
    }
    let mean = x.iter().sum::<f64>() / n as f64;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n as f64;
    // Flyvbjerg-Petersen: halve the series until fewer than 8 blocks are
    // left; the largest estimate is the one free of correlation.
    let mut cur: Vec<f64> = x.to_vec();
    let mut sem: f64 = 0.0;
    while cur.len() >= 8 {
        let m = cur.len();
        let mu = cur.iter().sum::<f64>() / m as f64;
        let v = cur.iter().map(|v| (v - mu) * (v - mu)).sum::<f64>() / (m as f64 - 1.0);
        sem = sem.max((v / m as f64).sqrt());
        cur = cur.chunks_exact(2).map(|p| 0.5 * (p[0] + p[1])).collect();
    }
    if n < 8 {
        sem = var.sqrt();
    }
    Stat { mean, sem, swing: var.sqrt(), samples: n }
}

fn state_of(w: &[f64], floor: f64) -> MeanState {
    let st = block_stat(w);
    let scale = st.mean.abs().max(floor).max(1e-300);
    if w.len() < 16 {
        return MeanState { mean: st.mean, sem: st.sem, swing: st.swing, trend: f64::INFINITY, rel_sem: f64::INFINITY, samples: w.len(), diff: f64::INFINITY };
    }
    let (a, b) = w.split_at(w.len() / 2);
    let (sa, sb) = (block_stat(a), block_stat(b));
    let d = (sa.mean - sb.mean).abs();
    // The quieter half sets the noise, so a start-up cannot excuse itself.
    let noise = 3.0 * std::f64::consts::SQRT_2 * sa.sem.min(sb.sem);
    let trend = if !d.is_finite() { f64::INFINITY } else if d <= noise { 0.0 } else { d / scale };
    MeanState { mean: st.mean, sem: st.sem, swing: st.swing, trend, rel_sem: st.sem / scale, samples: w.len(), diff: d }
}

/// The running mean of a series: see `Monitor::mean_state`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeanState {
    pub mean: f64,
    /// Standard error of the mean (blocked).
    pub sem: f64,
    /// Standard deviation of the samples.
    pub swing: f64,
    /// Difference between the two halves of the averaging window as a share
    /// of the value's size; 0 when it is within their noise.
    pub trend: f64,
    /// `sem` as a share of the value's size.
    pub rel_sem: f64,
    pub samples: usize,
    /// Difference between the means of the two halves, in the value's unit
    /// (it is part of a returned band even when `trend` is 0).
    pub diff: f64,
}

/// One tracked quantity.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub name: String,
    pub x: Vec<f64>,
    /// Size below which differences do not matter (same unit as the samples).
    pub floor: f64,
    /// Whether the run waits for this series (`settled_on_mean`).
    pub primary: bool,
}

/// The verdict on a set of series.
#[derive(Clone, Debug, PartialEq)]
pub enum Settle {
    /// Not enough samples for three windows yet.
    Early,
    /// Still drifting: the named series changes by `drift` (relative to its
    /// size) between windows.
    Drifting { series: usize, drift: f64 },
    Settled,
}

/// Tracks series sampled at a fixed interval and decides when all of them
/// have stopped drifting: the means of the last three windows must agree
/// within `tol` of the value (or within the series' floor).
#[derive(Clone, Debug)]
pub struct Monitor {
    pub series: Vec<Series>,
    /// Samples per window.
    pub window: usize,
    pub tol: f64,
}

impl Monitor {
    pub fn new(window: usize, tol: f64) -> Monitor {
        Monitor { series: Vec::new(), window: window.max(4), tol }
    }

    pub fn add(&mut self, name: &str, floor: f64) -> usize {
        self.series.push(Series { name: name.to_string(), x: Vec::new(), floor, primary: false });
        self.series.len() - 1
    }

    /// As `add`, for a series the run waits for.
    pub fn add_primary(&mut self, name: &str, floor: f64) -> usize {
        let id = self.add(name, floor);
        self.series[id].primary = true;
        id
    }

    /// The time mean of a series and how well it is known, over the second
    /// half of its samples (the first half is taken as start-up).
    pub fn mean_state(&self, id: usize) -> MeanState {
        let s = &self.series[id];
        state_of(&s.x[s.x.len() / 2..], s.floor)
    }

    /// As `mean_state` for a sum of series, each times a factor, taken
    /// sample by sample (so that noise the series share cancels as it
    /// does in the quantity itself). `floor`: size below which differences
    /// do not matter.
    pub fn combo_state(&self, terms: &[(usize, f64)], floor: f64) -> MeanState {
        let n = terms.iter().map(|t| self.series[t.0].x.len()).min().unwrap_or(0);
        let x: Vec<f64> = (n / 2..n).map(|k| terms.iter().map(|t| t.1 * self.series[t.0].x[k]).sum()).collect();
        state_of(&x, floor)
    }

    /// Whether every primary series has a settled time mean: its two
    /// halves agree (within `tol` of its size, or within their noise) and
    /// the error of the mean is below twice `tol` of its size. Also returns the
    /// worst of those two measures over the primary series (infinite before
    /// `3 * window` samples). A steady value settles as before; a value
    /// that swings settles once its mean is known well enough.
    pub fn settled_on_mean(&self) -> (bool, f64) {
        if self.samples() < 3 * self.window {
            return (false, f64::INFINITY);
        }
        let mut worst: f64 = 0.0;
        let mut any = false;
        for id in 0..self.series.len() {
            if self.series[id].primary {
                let m = self.mean_state(id);
                // The mean may be half as well known as the trend limit.
                worst = worst.max(m.trend).max(0.5 * m.rel_sem);
                any = true;
            }
        }
        // Nothing to wait for: fall back on every series' window drift.
        if !any {
            return match self.check() {
                Settle::Settled => (true, 0.0),
                Settle::Drifting { drift, .. } => (false, drift),
                Settle::Early => (false, f64::INFINITY),
            };
        }
        (worst <= self.tol, worst)
    }

    pub fn push(&mut self, id: usize, v: f64) {
        self.series[id].x.push(v);
    }

    pub fn samples(&self) -> usize {
        self.series.iter().map(|s| s.x.len()).min().unwrap_or(0)
    }

    /// Drift of one series over its last three windows, as a share of its
    /// size; `None` before three windows exist. Window means that differ by
    /// less than three standard errors of a window mean count as no drift:
    /// a quantity that swings (a turbulent jet) is settled once its windows
    /// agree within their own noise, and the noise is reported in the band.
    /// A steady ramp fails this, because its windows differ by far more
    /// than the error inside one window.
    pub fn drift(&self, id: usize) -> Option<f64> {
        let (s, w) = (&self.series[id], self.window);
        let n = s.x.len();
        if n < 3 * w {
            return None;
        }
        let win = |k: usize| &s.x[n - (3 - k) * w..n - (2 - k) * w];
        let m: Vec<f64> = (0..3).map(|k| win(k).iter().sum::<f64>() / w as f64).collect();
        let hi = m.iter().cloned().fold(f64::MIN, f64::max);
        let lo = m.iter().cloned().fold(f64::MAX, f64::min);
        if !(hi - lo).is_finite() {
            return Some(f64::INFINITY);
        }
        // The quietest window sets the noise: a start-up transient makes
        // the early windows look noisy, and must not excuse itself.
        let noise = (0..3).map(|k| block_stat(win(k)).sem).fold(f64::MAX, f64::min);
        if hi - lo <= 3.0 * noise {
            return Some(0.0);
        }
        Some((hi - lo) / m[2].abs().max(s.floor).max(1e-300))
    }

    pub fn check(&self) -> Settle {
        if self.samples() < 3 * self.window {
            return Settle::Early;
        }
        let mut worst = (0usize, 0.0f64);
        for id in 0..self.series.len() {
            let drift = self.drift(id).unwrap_or(f64::INFINITY);
            if drift > worst.1 {
                worst = (id, drift);
            }
        }
        if worst.1 > self.tol {
            Settle::Drifting { series: worst.0, drift: worst.1 }
        } else {
            Settle::Settled
        }
    }

    /// Statistics over the last two windows.
    pub fn stat(&self, id: usize) -> Stat {
        let x = &self.series[id].x;
        let n = x.len();
        block_stat(&x[n.saturating_sub(2 * self.window)..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review finding 6 / missing test 8: a temperature is watched as its
    /// rise, so a slow drift cannot hide behind the Celsius offset; a
    /// delayed step is a trend; two pressures that swing against each other
    /// give a difference whose error is not the independent sum.
    #[test]
    fn drift_offset_delay_and_anticorrelation() {
        let mut m = Monitor::new(100, 0.02);
        let rise = m.add_primary("rise", 0.5);
        let late = m.add("late", 0.5);
        let (pa, pb) = (m.add("pa", 1.0), m.add("pb", 1.0));
        for k in 0..400 {
            // 25.0 -> 25.4 C over the run at ambient 24.8: rise 0.2 -> 0.6.
            m.push(rise, 0.2 + 0.4 * k as f64 / 400.0);
            m.push(late, if k < 330 { 0.0 } else { 12.0 });
            let wob = ((k * 7919) % 13) as f64 - 6.0;
            m.push(pa, 100.0 + wob);
            m.push(pb, 99.0 - wob);
        }
        let r = m.mean_state(rise);
        assert!(r.trend > 0.1 && !m.settled_on_mean().0, "{r:?}");
        assert!(m.mean_state(late).trend > 0.5);
        let d = m.combo_state(&[(pa, 1.0), (pb, -1.0)], 1.0);
        let independent = (m.mean_state(pa).swing.powi(2) + m.mean_state(pb).swing.powi(2)).sqrt();
        assert!((d.mean - 1.0).abs() < 0.5 && d.swing > 1.3 * independent, "{d:?} {independent}");
        // Nothing to wait for falls back on every series, so drift is seen.
        let mut m = Monitor::new(100, 0.02);
        let a = m.add("a", 0.1);
        for k in 0..400 {
            m.push(a, k as f64);
        }
        assert!(!m.settled_on_mean().0);
    }

    #[test]
    fn blocked_error_sees_correlation() {
        // White noise: the blocked error is close to sigma / sqrt(n).
        let mut s = 12345u64;
        let mut rnd = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 11) as f64 / (1u64 << 53) as f64) - 0.5
        };
        let white: Vec<f64> = (0..4096).map(|_| rnd()).collect();
        let st = block_stat(&white);
        let naive = st.swing / (4096f64).sqrt();
        assert!(st.sem > 0.7 * naive && st.sem < 1.6 * naive, "{} {}", st.sem, naive);
        // Each value repeated 16 times: the true error is 4 times the naive one.
        let slow: Vec<f64> = (0..4096).map(|i| white[i / 16]).collect();
        let st = block_stat(&slow);
        let naive = st.swing / (4096f64).sqrt();
        assert!(st.sem > 3.0 * naive, "{} {}", st.sem, naive);
    }

    #[test]
    fn drift_is_not_settled() {
        let mut m = Monitor::new(50, 0.01);
        let a = m.add("ramp", 0.0);
        for i in 0..100 {
            m.push(a, i as f64);
        }
        assert_eq!(m.check(), Settle::Early);
        for i in 100..150 {
            m.push(a, i as f64);
        }
        assert!(matches!(m.check(), Settle::Drifting { .. }));
        for _ in 0..150 {
            m.push(a, 150.0);
        }
        assert_eq!(m.check(), Settle::Settled);
        assert!((m.stat(a).mean - 150.0).abs() < 1e-12);
    }

    #[test]
    fn a_swinging_series_settles_and_a_noisy_ramp_does_not() {
        let mut s = 99u64;
        let mut rnd = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 11) as f64 / (1u64 << 53) as f64) - 0.5
        };
        // Mean 1 with a swing of 30 %: windows differ by more than 1 %.
        let mut m = Monitor::new(100, 0.01);
        let a = m.add("jet", 0.0);
        let b = m.add("ramp", 0.0);
        for i in 0..300 {
            m.push(a, 1.0 + 0.6 * rnd());
            m.push(b, 1.0 + i as f64 / 300.0 + 0.1 * rnd());
        }
        let c = m.add("start-up", 0.0);
        for i in 0..300 {
            m.push(c, 1.0 - (-(i as f64) / 60.0).exp());
        }
        assert_eq!(m.drift(a), Some(0.0));
        assert!(m.drift(b).unwrap() > 0.2);
        assert!(m.drift(c).unwrap() > 0.05, "{:?}", m.drift(c));
        assert!(m.stat(a).sem > 0.005);
        // On the mean: the jet is known to a few percent and has no trend;
        // the ramp has one.
        let (ja, rb) = (m.mean_state(a), m.mean_state(b));
        assert!(ja.trend == 0.0 && ja.rel_sem < 0.05 && (ja.mean - 1.0).abs() < 0.1, "{ja:?}");
        assert!(rb.trend > 0.1, "{rb:?}");
        m.series[a].primary = true;
        m.tol = 0.03;
        assert!(m.settled_on_mean().0);
        m.series[b].primary = true;
        assert!(!m.settled_on_mean().0);
    }
}
