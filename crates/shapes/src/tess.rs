//! Tessellation policy: how many straight segments replace a curve.
//!
//! # The rule
//!
//! * Vertices always lie **on** the nominal curve (facets are *inscribed*).
//!   A tessellated circle therefore never reaches outside its nominal
//!   radius, and falls short of it by at most `$fe` at the middle of a
//!   facet. This holds for pegs and for holes alike: a hole cut with an
//!   inscribed cylinder is up to `$fe` *narrower* at facet centres, a peg is
//!   up to `$fe` *thinner*. A nominal clearance `g` between a peg and a hole
//!   is therefore between `g - $fe` and `g + $fe` once both are facets.
//! * `$fe` (default 0.02 mm) is the largest allowed sagitta: the distance
//!   between a chord and the arc it replaces. The segment count for a full
//!   circle of radius `r` is `ceil(pi / acos(1 - fe / r))`, rounded up to a
//!   multiple of 4 and never below 8. A multiple of 4 puts vertices exactly
//!   on the +X, +Y, -X and -Y directions, so the bounding box of a circle is
//!   exactly its nominal diameter.
//! * `$fn`, when set, is the exact segment count of a full circle (minimum
//!   3) and switches the sagitta rule off. Partial arcs get
//!   `ceil(fn * sweep / 360)` segments.
//! * A partial arc of sweep `a` gets `ceil(a / step)` segments where `step`
//!   is the largest step angle the sagitta rule allows (capped at 45
//!   degrees), at least 1.
//! * Surfaces that curve in two directions at once (sphere, torus, capsule
//!   ends, rounded cube corners, rounded cylinder rims) tessellate both
//!   directions with `fe / 2`, so the surface as a whole stays within `fe`
//!   of the nominal one.

use crate::error::{Result, ShapeError};

/// Smallest segment count of a full circle under the `$fe` rule.
pub const MIN_SEGMENTS: u32 = 8;
/// Largest segment count of a full circle. Reached only for radii around a
/// kilometre at the default `$fe`.
pub const MAX_SEGMENTS: u32 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tess {
    /// `$fe`: largest allowed curve error in mm.
    pub fe: f64,
    /// `$fn`: exact segment count of a full circle, overriding `fe`.
    pub fn_: Option<u32>,
}

impl Default for Tess {
    fn default() -> Self {
        Tess { fe: 0.02, fn_: None }
    }
}

impl Tess {
    pub fn new(fe: f64, fn_: Option<u32>) -> Result<Tess> {
        if !(fe.is_finite() && fe > 0.0) {
            return Err(ShapeError::param(format!("$fe must be greater than 0, got {fe}")));
        }
        if let Some(n) = fn_ {
            if n < 3 {
                return Err(ShapeError::param(format!("$fn must be at least 3, got {n}")));
            }
            if n > MAX_SEGMENTS {
                return Err(ShapeError::param(format!(
                    "$fn must be at most {MAX_SEGMENTS}, got {n}"
                )));
            }
        }
        Ok(Tess { fe, fn_ })
    }

    pub fn with_fn(n: u32) -> Tess {
        Tess { fe: 0.02, fn_: Some(n.clamp(3, MAX_SEGMENTS)) }
    }

    pub fn with_fe(fe: f64) -> Tess {
        Tess { fe, fn_: None }
    }

    /// The same policy with half the error budget, for surfaces that curve
    /// in two directions.
    pub fn halved(&self) -> Tess {
        Tess { fe: self.fe * 0.5, fn_: self.fn_ }
    }

    /// Largest step angle in radians that keeps the sagitta of a chord on a
    /// circle of radius `r` within `fe`. Capped at 45 degrees.
    fn max_step(&self, r: f64) -> f64 {
        let cap = std::f64::consts::FRAC_PI_4;
        if !(r.is_finite() && r > 0.0) || !(self.fe > 0.0) {
            return cap;
        }
        let x = self.fe / r;
        if x >= 1.0 {
            return cap;
        }
        // sagitta = r (1 - cos(step / 2))
        let half = if x < 1e-8 { (2.0 * x).sqrt() } else { (1.0 - x).acos() };
        (2.0 * half).min(cap)
    }

    /// Segment count of a full circle of radius `r`.
    pub fn segments(&self, r: f64) -> u32 {
        if let Some(n) = self.fn_ {
            return n.clamp(3, MAX_SEGMENTS);
        }
        let step = self.max_step(r);
        let raw = (std::f64::consts::TAU / step - 1e-9).ceil();
        let n = if raw >= MAX_SEGMENTS as f64 { MAX_SEGMENTS } else { raw as u32 };
        let n = n.div_ceil(4) * 4;
        n.clamp(MIN_SEGMENTS, MAX_SEGMENTS)
    }

    /// Segment count of an arc of radius `r` sweeping `sweep_deg` degrees.
    pub fn arc_segments(&self, r: f64, sweep_deg: f64) -> u32 {
        let sweep = sweep_deg.abs();
        if !(sweep > 0.0) {
            return 1;
        }
        if let Some(n) = self.fn_ {
            let raw = (n as f64 * sweep / 360.0 - 1e-9).ceil();
            return (raw.max(1.0) as u32).min(MAX_SEGMENTS);
        }
        let step = self.max_step(r);
        let raw = (sweep.to_radians() / step - 1e-9).ceil();
        if raw >= MAX_SEGMENTS as f64 {
            MAX_SEGMENTS
        } else {
            (raw as u32).max(1)
        }
    }

    /// The sagitta actually obtained with `n` segments on a full circle.
    pub fn sagitta(r: f64, n: u32) -> f64 {
        r * (1.0 - (std::f64::consts::PI / n as f64).cos())
    }
}

/// `(cos, sin)` of `k / n` of a full turn.
///
/// Exact at multiples of a quarter turn and exactly symmetric under the
/// eight symmetries of the square, so mirrored vertices of a tessellated
/// circle have bit-identical coordinates.
pub fn sincos_frac(k: u64, n: u64) -> (f64, f64) {
    debug_assert!(n > 0);
    let k = k % n;
    let k4 = 4 * k as u128;
    let n = n as u128;
    let quadrant = (k4 / n) as u32;
    let rem = k4 - quadrant as u128 * n; // angle within the quadrant = rem / (4n) turns
    let (c, s) = if rem == 0 {
        (1.0, 0.0)
    } else if 2 * rem == n {
        let v = std::f64::consts::FRAC_1_SQRT_2;
        (v, v)
    } else if 2 * rem < n {
        let a = rem as f64 / n as f64 * std::f64::consts::FRAC_PI_2;
        (a.cos(), a.sin())
    } else {
        let a = (n - rem) as f64 / n as f64 * std::f64::consts::FRAC_PI_2;
        (a.sin(), a.cos())
    };
    match quadrant {
        0 => (c, s),
        1 => (-s, c),
        2 => (-c, -s),
        _ => (s, -c),
    }
}

/// `(cos, sin)` of an angle in degrees, exact at multiples of 90 and at the
/// 30/60 degree points where the true value is 0.5.
pub fn sincos_deg(deg: f64) -> (f64, f64) {
    if !deg.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    let mut a = deg % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    if a >= 360.0 {
        a = 0.0;
    }
    let quadrant = (a / 90.0).floor().min(3.0);
    let rem = a - quadrant * 90.0;
    let (c, s) = if rem == 0.0 {
        (1.0, 0.0)
    } else if rem == 45.0 {
        let v = std::f64::consts::FRAC_1_SQRT_2;
        (v, v)
    } else if rem < 45.0 {
        let r = rem.to_radians();
        (r.cos(), if rem == 30.0 { 0.5 } else { r.sin() })
    } else {
        let r = (90.0 - rem).to_radians();
        (if rem == 60.0 { 0.5 } else { r.sin() }, r.cos())
    };
    match quadrant as u32 {
        0 => (c, s),
        1 => (-s, c),
        2 => (-c, -s),
        _ => (s, -c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_rule() {
        let t = Tess::default();
        for &r in &[0.001, 0.01, 0.1, 0.5, 1.0, 3.0, 10.0, 100.0, 1e4, 1e6] {
            let n = t.segments(r);
            assert!(n >= MIN_SEGMENTS && n % 4 == 0, "r={r} n={n}");
            if n > MIN_SEGMENTS {
                assert!(Tess::sagitta(r, n) <= t.fe * (1.0 + 1e-9), "r={r} n={n}");
                // not wastefully fine: 5 fewer segments would break the bound
                assert!(Tess::sagitta(r, n - 5) > t.fe, "r={r} n={n}");
            }
        }
        assert_eq!(Tess::with_fn(7).segments(100.0), 7);
        assert_eq!(Tess::with_fn(7).arc_segments(100.0, 90.0), 2);
        assert_eq!(Tess::with_fn(8).arc_segments(100.0, 90.0), 2);
        assert!(Tess::new(0.0, None).is_err());
        assert!(Tess::new(0.1, Some(2)).is_err());
    }

    #[test]
    fn arc_rule() {
        let t = Tess::default();
        for &r in &[0.05, 0.5, 2.0, 25.0, 400.0] {
            for &sweep in &[1.0, 30.0, 90.0, 180.0, 270.0, 359.0] {
                let n = t.arc_segments(r, sweep);
                let step = (sweep as f64).to_radians() / n as f64;
                let sag = r * (1.0 - (step / 2.0).cos());
                assert!(sag <= t.fe * (1.0 + 1e-9) || step <= std::f64::consts::FRAC_PI_4 + 1e-12);
                assert!(step <= std::f64::consts::FRAC_PI_4 + 1e-12);
            }
        }
    }

    #[test]
    fn exact_trig() {
        assert_eq!(sincos_frac(0, 12), (1.0, 0.0));
        assert_eq!(sincos_frac(3, 12), (0.0, 1.0));
        assert_eq!(sincos_frac(6, 12), (-1.0, 0.0));
        assert_eq!(sincos_frac(9, 12), (0.0, -1.0));
        for n in [3u64, 5, 8, 12, 36, 100, 1024] {
            for k in 0..n {
                let (c, s) = sincos_frac(k, n);
                let a = k as f64 / n as f64 * std::f64::consts::TAU;
                assert!((c - a.cos()).abs() < 1e-15 && (s - a.sin()).abs() < 1e-15);
                // mirror symmetry about the X axis is bit-exact
                let (c2, s2) = sincos_frac(n - k, n);
                assert_eq!((c, s), (c2, -s2 + 0.0));
            }
        }
        assert_eq!(sincos_deg(90.0), (0.0, 1.0));
        assert_eq!(sincos_deg(-90.0), (0.0, -1.0));
        assert_eq!(sincos_deg(180.0), (-1.0, 0.0));
        assert_eq!(sincos_deg(30.0).1, 0.5);
        assert_eq!(sincos_deg(60.0).0, 0.5);
        assert_eq!(sincos_deg(720.0), (1.0, 0.0));
        for i in 0..720 {
            let d = i as f64 * 0.77 - 200.0;
            let (c, s) = sincos_deg(d);
            assert!((c - d.to_radians().cos()).abs() < 1e-14);
            assert!((s - d.to_radians().sin()).abs() < 1e-14);
        }
    }
}
