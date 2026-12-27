//! Exact arithmetic on binary floating-point numbers of unlimited precision.
//!
//! A [`Big`] is `±mant × 2^exp` with an arbitrary-length integer mantissa, so
//! sums, differences and products of `f64` values are represented without any
//! rounding. Predicates fall back to it when interval arithmetic cannot decide
//! a sign. There is no division: points are kept in homogeneous form and only
//! converted back to `f64` (with a correctly bracketed result) by
//! [`Big::ratio_to_f64`].
//!
//! Invariants: `mant` is little-endian, has no zero limb at either end (zero
//! is the empty mantissa), and `neg` is false for zero.

use std::cmp::Ordering;

#[derive(Clone, Debug, Default)]
pub struct Big {
    neg: bool,
    mant: Vec<u64>,
    exp: i64,
}

impl Big {
    pub fn zero() -> Big {
        Big::default()
    }

    pub fn one() -> Big {
        Big { neg: false, mant: vec![1], exp: 0 }
    }

    /// Exact conversion. `x` must be finite.
    pub fn from_f64(x: f64) -> Big {
        debug_assert!(x.is_finite());
        if x == 0.0 {
            return Big::zero();
        }
        let bits = x.to_bits();
        let neg = bits >> 63 != 0;
        let e = ((bits >> 52) & 0x7ff) as i64;
        let frac = bits & 0x000f_ffff_ffff_ffff;
        let (mut m, mut exp) = if e == 0 { (frac, -1074) } else { (frac | (1 << 52), e - 1075) };
        let tz = m.trailing_zeros();
        m >>= tz;
        exp += tz as i64;
        Big { neg, mant: vec![m], exp }
    }

    pub fn from_i64(x: i64) -> Big {
        if x == 0 {
            return Big::zero();
        }
        Big { neg: x < 0, mant: vec![x.unsigned_abs()], exp: 0 }
    }

    #[inline]
    pub fn is_zero(&self) -> bool {
        self.mant.is_empty()
    }

    /// -1, 0 or 1.
    #[inline]
    pub fn sign(&self) -> i32 {
        if self.mant.is_empty() {
            0
        } else if self.neg {
            -1
        } else {
            1
        }
    }

    pub fn neg(&self) -> Big {
        let mut r = self.clone();
        if !r.mant.is_empty() {
            r.neg = !r.neg;
        }
        r
    }

    pub fn negate(&mut self) {
        if !self.mant.is_empty() {
            self.neg = !self.neg;
        }
    }

    pub fn abs(&self) -> Big {
        let mut r = self.clone();
        r.neg = false;
        r
    }

    /// Number of limbs, a measure of how expensive this number is.
    pub fn limbs(&self) -> usize {
        self.mant.len()
    }

    fn normalize(&mut self) {
        while let Some(&0) = self.mant.last() {
            self.mant.pop();
        }
        if self.mant.is_empty() {
            self.neg = false;
            self.exp = 0;
            return;
        }
        let low = self.mant.iter().take_while(|&&l| l == 0).count();
        if low > 0 {
            self.mant.drain(..low);
            self.exp += 64 * low as i64;
        }
    }

    pub fn add(&self, o: &Big) -> Big {
        if self.is_zero() {
            return o.clone();
        }
        if o.is_zero() {
            return self.clone();
        }
        let exp = self.exp.min(o.exp);
        let a = shl(&self.mant, (self.exp - exp) as u64);
        let b = shl(&o.mant, (o.exp - exp) as u64);
        let mut r = if self.neg == o.neg {
            Big { neg: self.neg, mant: add_mag(&a, &b), exp }
        } else {
            match cmp_mag(&a, &b) {
                Ordering::Equal => Big::zero(),
                Ordering::Greater => Big { neg: self.neg, mant: sub_mag(&a, &b), exp },
                Ordering::Less => Big { neg: o.neg, mant: sub_mag(&b, &a), exp },
            }
        };
        r.normalize();
        r
    }

    pub fn sub(&self, o: &Big) -> Big {
        if o.is_zero() {
            return self.clone();
        }
        let oneg = !o.neg;
        if self.is_zero() {
            return Big { neg: oneg, mant: o.mant.clone(), exp: o.exp };
        }
        let exp = self.exp.min(o.exp);
        let a = shl(&self.mant, (self.exp - exp) as u64);
        let b = shl(&o.mant, (o.exp - exp) as u64);
        let mut r = if self.neg == oneg {
            Big { neg: self.neg, mant: add_mag(&a, &b), exp }
        } else {
            match cmp_mag(&a, &b) {
                Ordering::Equal => Big::zero(),
                Ordering::Greater => Big { neg: self.neg, mant: sub_mag(&a, &b), exp },
                Ordering::Less => Big { neg: oneg, mant: sub_mag(&b, &a), exp },
            }
        };
        r.normalize();
        r
    }

    pub fn mul(&self, o: &Big) -> Big {
        if self.is_zero() || o.is_zero() {
            return Big::zero();
        }
        let a = &self.mant;
        let b = &o.mant;
        let mut m = vec![0u64; a.len() + b.len()];
        for (i, &x) in a.iter().enumerate() {
            let mut carry = 0u128;
            for (j, &y) in b.iter().enumerate() {
                let t = x as u128 * y as u128 + m[i + j] as u128 + carry;
                m[i + j] = t as u64;
                carry = t >> 64;
            }
            m[i + b.len()] = carry as u64;
        }
        let mut r = Big { neg: self.neg != o.neg, mant: m, exp: self.exp + o.exp };
        r.normalize();
        r
    }

    /// Multiplies by an `f64` exactly.
    pub fn mul_f64(&self, x: f64) -> Big {
        self.mul(&Big::from_f64(x))
    }

    /// Sign of `self - o`.
    pub fn cmp(&self, o: &Big) -> Ordering {
        match (self.sign(), o.sign()) {
            (a, b) if a != b => a.cmp(&b),
            (0, _) => Ordering::Equal,
            _ => match self.sub(o).sign() {
                1 => Ordering::Greater,
                -1 => Ordering::Less,
                _ => Ordering::Equal,
            },
        }
    }

    fn bit_len(&self) -> u64 {
        match self.mant.last() {
            None => 0,
            Some(&top) => 64 * self.mant.len() as u64 - top.leading_zeros() as u64,
        }
    }

    /// Brackets `num / den` between two adjacent-or-equal `f64` values and
    /// also returns the value nearest to the quotient: `(lo, nearest, hi)`.
    /// `den` must not be zero. Results outside the normal `f64` range are
    /// bracketed loosely by zero or infinity.
    pub fn ratio_to_f64(num: &Big, den: &Big) -> (f64, f64, f64) {
        assert!(!den.is_zero(), "division by zero");
        if num.is_zero() {
            return (0.0, 0.0, 0.0);
        }
        let neg = num.neg != den.neg;
        // Scale the numerator so the integer quotient has 64 or 65 bits.
        let ln = num.bit_len() as i64;
        let ld = den.bit_len() as i64;
        let shift = ld + 64 - ln; // bits appended to (or, if negative, dropped from) the numerator
        let mut sticky = false;
        let n = if shift >= 0 {
            shl(&num.mant, shift as u64)
        } else {
            let drop = (-shift) as u64;
            let full = (drop / 64) as usize;
            sticky = num.mant[..full].iter().any(|&l| l != 0)
                || (drop % 64 != 0 && num.mant[full] & ((1u64 << (drop % 64)) - 1) != 0);
            shr(&num.mant, drop)
        };
        let ln = ld + 64;
        // Take the top `ld - 1` bits as the starting remainder (less than den),
        // then bring down the remaining bits one at a time.
        let rest = (ln - (ld - 1)).max(0) as u64;
        let mut rem = shr(&n, rest);
        let mut q: u128 = 0;
        for i in (0..rest).rev() {
            // rem = rem * 2 + bit i of n
            rem = shl(&rem, 1);
            let bit = (n[(i / 64) as usize] >> (i % 64)) & 1;
            if bit != 0 {
                if rem.is_empty() {
                    rem.push(1);
                } else {
                    rem[0] |= 1;
                }
            }
            q <<= 1;
            if cmp_mag(&rem, &den.mant) != Ordering::Less {
                rem = sub_mag(&rem, &den.mant);
                trim(&mut rem);
                q |= 1;
            }
        }
        trim(&mut rem);
        let inexact = sticky || !rem.is_empty();
        // |num/den| = (q + fraction) * 2^(num.exp - den.exp - shift)
        let e = num.exp - den.exp - shift;
        let down = {
            let f = q as f64;
            if f as u128 > q {
                f.next_down()
            } else {
                f
            }
        };
        let up = {
            let qq = if inexact { q + 1 } else { q };
            let f = qq as f64;
            if (f as u128) < qq {
                f.next_up()
            } else {
                f
            }
        };
        let near = q as f64;
        let (lo, mid, hi) = (scale2(down, e, false), scale2(near, e, false), scale2(up, e, true));
        if neg {
            (-hi, -mid, -lo)
        } else {
            (lo, mid, hi)
        }
    }

    /// The `f64` nearest to this number (within one unit in the last place).
    pub fn to_f64(&self) -> f64 {
        Big::ratio_to_f64(self, &Big::one()).1
    }
}

/// `x × 2^e` for positive `x`. Exact while the result is a normal number;
/// otherwise rounded down (or up, if `up`), so brackets stay valid.
fn scale2(x: f64, e: i64, up: bool) -> f64 {
    if x == 0.0 {
        return 0.0;
    }
    let bits = x.to_bits();
    let xe = ((bits >> 52) & 0x7ff) as i64;
    let ne = xe + e;
    if xe != 0 && (1..=2046).contains(&ne) {
        return f64::from_bits((bits & !(0x7ff << 52)) | ((ne as u64) << 52));
    }
    if ne > 2046 {
        return if up { f64::INFINITY } else { f64::MAX };
    }
    // Underflow: far below anything a design uses.
    if up {
        f64::MIN_POSITIVE
    } else {
        0.0
    }
}

fn trim(v: &mut Vec<u64>) {
    while let Some(&0) = v.last() {
        v.pop();
    }
}

fn shl(m: &[u64], bits: u64) -> Vec<u64> {
    if m.is_empty() {
        return Vec::new();
    }
    let limbs = (bits / 64) as usize;
    let b = (bits % 64) as u32;
    let mut r = Vec::with_capacity(m.len() + limbs + 1);
    r.resize(limbs, 0);
    if b == 0 {
        r.extend_from_slice(m);
    } else {
        let mut carry = 0u64;
        for &l in m {
            r.push((l << b) | carry);
            carry = l >> (64 - b);
        }
        if carry != 0 {
            r.push(carry);
        }
    }
    r
}

fn shr(m: &[u64], bits: u64) -> Vec<u64> {
    let limbs = (bits / 64) as usize;
    if limbs >= m.len() {
        return Vec::new();
    }
    let b = (bits % 64) as u32;
    let mut r = Vec::with_capacity(m.len() - limbs);
    for i in limbs..m.len() {
        let lo = m[i] >> b;
        let hi = if b != 0 && i + 1 < m.len() { m[i + 1] << (64 - b) } else { 0 };
        r.push(lo | hi);
    }
    trim(&mut r);
    r
}

fn cmp_mag(a: &[u64], b: &[u64]) -> Ordering {
    let la = a.iter().rposition(|&l| l != 0).map_or(0, |p| p + 1);
    let lb = b.iter().rposition(|&l| l != 0).map_or(0, |p| p + 1);
    if la != lb {
        return la.cmp(&lb);
    }
    for i in (0..la).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    Ordering::Equal
}

fn add_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut r = Vec::with_capacity(a.len() + 1);
    let mut carry = false;
    for i in 0..a.len() {
        let y = if i < b.len() { b[i] } else { 0 };
        let (s, c1) = a[i].overflowing_add(y);
        let (s, c2) = s.overflowing_add(carry as u64);
        r.push(s);
        carry = c1 || c2;
    }
    if carry {
        r.push(1);
    }
    r
}

/// `a - b` for `a >= b`.
fn sub_mag(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut r = Vec::with_capacity(a.len());
    let mut borrow = false;
    for i in 0..a.len() {
        let y = if i < b.len() { b[i] } else { 0 };
        let (s, b1) = a[i].overflowing_sub(y);
        let (s, b2) = s.overflowing_sub(borrow as u64);
        r.push(s);
        borrow = b1 || b2;
    }
    debug_assert!(!borrow);
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_small_arithmetic() {
        let a = Big::from_f64(0.1);
        let b = Big::from_f64(0.2);
        let c = Big::from_f64(0.3);
        // 0.1 + 0.2 != 0.3 in binary, and we must see that exactly.
        assert_eq!(a.add(&b).cmp(&c), Ordering::Greater);
        assert_eq!(a.add(&b).sub(&b).cmp(&a), Ordering::Equal);
        assert_eq!(Big::from_f64(3.0).mul(&Big::from_f64(-0.5)).to_f64(), -1.5);
        assert_eq!(Big::from_f64(1e300).add(&Big::from_f64(1e-300)).sub(&Big::from_f64(1e300)).to_f64(), 1e-300);
        assert_eq!(Big::from_f64(-7.25).sign(), -1);
        assert_eq!(Big::from_f64(2.0).sub(&Big::from_f64(2.0)).sign(), 0);
    }

    #[test]
    fn ratio_brackets() {
        let one = Big::from_f64(1.0);
        let three = Big::from_f64(3.0);
        let (lo, mid, hi) = Big::ratio_to_f64(&one, &three);
        assert!(lo < hi && hi == lo.next_up());
        assert_eq!(mid, 1.0 / 3.0);
        assert!(lo <= mid && mid <= hi);
        let (lo, mid, hi) = Big::ratio_to_f64(&three.neg(), &Big::from_f64(4.0));
        assert_eq!((lo, mid, hi), (-0.75, -0.75, -0.75));
        let (lo, _, hi) = Big::ratio_to_f64(&Big::from_f64(1e200), &Big::from_f64(-7e-100));
        assert!(lo <= 1e200 / -7e-100 && 1e200 / -7e-100 <= hi && hi <= lo.next_up());
        // Random cross-check against f64 division.
        let mut s = 0x9e3779b97f4a7c15u64;
        for _ in 0..2000 {
            let mut next = || {
                s ^= s << 13;
                s ^= s >> 7;
                s ^= s << 17;
                (s >> 11) as f64 / (1u64 << 53) as f64 * 200.0 - 100.0
            };
            let (a, b) = (next(), next());
            if b == 0.0 {
                continue;
            }
            let (lo, mid, hi) = Big::ratio_to_f64(&Big::from_f64(a), &Big::from_f64(b));
            let q = a / b;
            assert!(lo <= q && q <= hi, "{a} / {b}: {lo} {q} {hi}");
            assert!(hi <= lo.next_up());
            assert!((mid - q).abs() <= (hi - lo));
            // Products are exact: (a*b) computed exactly, divided by b, gives a.
            let p = Big::from_f64(a).mul(&Big::from_f64(b));
            let (lo, mid, hi) = Big::ratio_to_f64(&p, &Big::from_f64(b));
            assert_eq!((lo, mid, hi), (a, a, a));
        }
    }
}
