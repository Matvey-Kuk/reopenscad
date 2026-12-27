//! Interval arithmetic on `f64`, used as the fast filter in front of exact
//! arithmetic.
//!
//! An [`Iv`] always encloses the true real value. Bounds are widened only when
//! an operation actually rounded (detected with error-free transformations),
//! so computations on "nice" coordinates stay exact and can certify a zero.
//! A NaN bound means "unknown"; [`Iv::sign`] then returns `None`.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Iv {
    pub lo: f64,
    pub hi: f64,
}

/// Exact error of `a + b` relative to the rounded sum `s`.
#[inline(always)]
fn sum_err(a: f64, b: f64, s: f64) -> f64 {
    let bb = s - a;
    (a - (s - bb)) + (b - bb)
}

#[inline(always)]
fn add_down(a: f64, b: f64) -> f64 {
    let s = a + b;
    if !s.is_finite() {
        // Overflow of finite terms: the true sum is beyond the largest
        // number, which is then a lower bound. (-inf is one as it is; NaN
        // stays NaN, "unknown".)
        return if s == f64::INFINITY && a.is_finite() && b.is_finite() { f64::MAX } else { s };
    }
    if sum_err(a, b, s) < 0.0 {
        s.next_down()
    } else {
        s
    }
}

#[inline(always)]
fn add_up(a: f64, b: f64) -> f64 {
    let s = a + b;
    if !s.is_finite() {
        return if s == f64::NEG_INFINITY && a.is_finite() && b.is_finite() { f64::MIN } else { s };
    }
    if sum_err(a, b, s) > 0.0 {
        s.next_up()
    } else {
        s
    }
}

/// Products smaller than this may have lost their error term to underflow.
const TINY: f64 = 1e-280;

#[inline(always)]
fn mul_down(a: f64, b: f64) -> f64 {
    let p = a * b;
    if !p.is_finite() {
        return if p == f64::INFINITY && a.is_finite() && b.is_finite() { f64::MAX } else { p };
    }
    if p.abs() < TINY {
        return if a == 0.0 || b == 0.0 { 0.0 } else { p.next_down() };
    }
    if a.mul_add(b, -p) < 0.0 {
        p.next_down()
    } else {
        p
    }
}

#[inline(always)]
fn mul_up(a: f64, b: f64) -> f64 {
    let p = a * b;
    if !p.is_finite() {
        return if p == f64::NEG_INFINITY && a.is_finite() && b.is_finite() { f64::MIN } else { p };
    }
    if p.abs() < TINY {
        return if a == 0.0 || b == 0.0 { 0.0 } else { p.next_up() };
    }
    if a.mul_add(b, -p) > 0.0 {
        p.next_up()
    } else {
        p
    }
}

impl Iv {
    pub const ZERO: Iv = Iv { lo: 0.0, hi: 0.0 };
    pub const ANY: Iv = Iv { lo: f64::NEG_INFINITY, hi: f64::INFINITY };

    #[inline(always)]
    pub fn pt(x: f64) -> Iv {
        Iv { lo: x, hi: x }
    }

    #[inline(always)]
    pub fn is_point(&self) -> bool {
        self.lo == self.hi
    }

    #[inline(always)]
    pub fn mid(&self) -> f64 {
        0.5 * self.lo + 0.5 * self.hi
    }

    #[inline(always)]
    pub fn width(&self) -> f64 {
        self.hi - self.lo
    }

    /// The certain sign, or `None` if the interval straddles zero.
    #[inline(always)]
    pub fn sign(&self) -> Option<i32> {
        if self.lo > 0.0 {
            Some(1)
        } else if self.hi < 0.0 {
            Some(-1)
        } else if self.lo == 0.0 && self.hi == 0.0 {
            Some(0)
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn neg(self) -> Iv {
        Iv { lo: -self.hi, hi: -self.lo }
    }

    #[inline(always)]
    pub fn add(self, o: Iv) -> Iv {
        Iv { lo: add_down(self.lo, o.lo), hi: add_up(self.hi, o.hi) }
    }

    #[inline(always)]
    pub fn sub(self, o: Iv) -> Iv {
        Iv { lo: add_down(self.lo, -o.hi), hi: add_up(self.hi, -o.lo) }
    }

    #[inline(always)]
    pub fn mul(self, o: Iv) -> Iv {
        if self.lo == self.hi && o.lo == o.hi {
            return Iv { lo: mul_down(self.lo, o.lo), hi: mul_up(self.lo, o.lo) };
        }
        if (self.lo == 0.0 && self.hi == 0.0) || (o.lo == 0.0 && o.hi == 0.0) {
            return Iv::ZERO;
        }
        let lo = mul_down(self.lo, o.lo)
            .min(mul_down(self.lo, o.hi))
            .min(mul_down(self.hi, o.lo))
            .min(mul_down(self.hi, o.hi));
        let hi = mul_up(self.lo, o.lo)
            .max(mul_up(self.lo, o.hi))
            .max(mul_up(self.hi, o.lo))
            .max(mul_up(self.hi, o.hi));
        if lo.is_nan() || hi.is_nan() {
            return Iv { lo: f64::NAN, hi: f64::NAN };
        }
        Iv { lo, hi }
    }

    /// Quotient. Unknown (`ANY`) if the divisor may be zero.
    pub fn div(self, o: Iv) -> Iv {
        if !(o.lo > 0.0 || o.hi < 0.0) {
            return Iv::ANY;
        }
        if self.lo == 0.0 && self.hi == 0.0 {
            return Iv::ZERO;
        }
        let q = |a: f64, b: f64| -> (f64, f64) {
            let q = a / b;
            // Where the quotient or the check below could lose bits to
            // underflow, or overflowed, it is not claimed exact.
            if q.abs() < TINY || !q.is_finite() || a.abs() < TINY {
                return (q.next_down(), q.next_up());
            }
            let r = q.mul_add(b, -a); // exact residual q*b - a
            if r == 0.0 {
                (q, q)
            } else {
                (q.next_down(), q.next_up())
            }
        };
        let c = [q(self.lo, o.lo), q(self.lo, o.hi), q(self.hi, o.lo), q(self.hi, o.hi)];
        let lo = c[0].0.min(c[1].0).min(c[2].0).min(c[3].0);
        let hi = c[0].1.max(c[1].1).max(c[2].1).max(c[3].1);
        if lo.is_nan() || hi.is_nan() {
            return Iv::ANY;
        }
        Iv { lo, hi }
    }

    /// True if the two intervals share at least one value.
    #[inline(always)]
    pub fn overlaps(&self, o: &Iv) -> bool {
        self.lo <= o.hi && o.lo <= self.hi
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_operations_stay_points() {
        let a = Iv::pt(1.5).add(Iv::pt(2.25)).mul(Iv::pt(4.0));
        assert_eq!(a, Iv::pt(15.0));
        assert_eq!(Iv::pt(3.0).sub(Iv::pt(3.0)).sign(), Some(0));
        assert_eq!(Iv::pt(1.0).div(Iv::pt(4.0)), Iv::pt(0.25));
    }

    #[test]
    fn inexact_operations_enclose() {
        let s = Iv::pt(0.1).add(Iv::pt(0.2));
        assert!(s.lo < s.hi && s.lo <= 0.1 + 0.2 && 0.1 + 0.2 <= s.hi);
        let p = Iv::pt(0.1).mul(Iv::pt(0.1));
        assert!(p.lo < p.hi);
        let q = Iv::pt(1.0).div(Iv::pt(3.0));
        assert!(q.lo < 1.0 / 3.0 && 1.0 / 3.0 < q.hi);
        assert_eq!(Iv::pt(1.0).div(Iv { lo: -1.0, hi: 1.0 }), Iv::ANY);
        assert_eq!(Iv { lo: -1.0, hi: 2.0 }.mul(Iv { lo: -3.0, hi: 0.5 }), Iv { lo: -6.0, hi: 3.0 });
        assert_eq!(Iv { lo: -1e-3, hi: 1e-3 }.sign(), None);
    }

    #[test]
    fn overflow_and_underflow_still_enclose() {
        let big = Iv::pt(1e200);
        let sq = big.mul(big);
        assert!(sq.lo == f64::MAX && sq.hi == f64::INFINITY);
        // (1e200)^2 - (1e200)^2 * 1.5 is negative; the bounds must not say otherwise.
        let d = sq.sub(sq.mul(Iv::pt(1.5)));
        assert_ne!(d.sign(), Some(1));
        assert_ne!(d.sign(), Some(0));
        let s = Iv::pt(f64::MAX).add(Iv::pt(f64::MAX));
        assert!(s.lo == f64::MAX && s.hi == f64::INFINITY);
        let n = Iv::pt(-1e200).mul(Iv::pt(1e200));
        assert!(n.lo == f64::NEG_INFINITY && n.hi == f64::MIN);
        // A quotient whose check would underflow is not called exact.
        let q = Iv::pt(1e-300).div(Iv::pt(3.0));
        assert!(q.lo < q.hi && q.lo <= 1e-300 / 3.0 && 1e-300 / 3.0 <= q.hi);
        let tiny = Iv::pt(1e-200).mul(Iv::pt(1e-200));
        assert!(tiny.lo <= 0.0 && tiny.hi > 0.0);
    }
}
