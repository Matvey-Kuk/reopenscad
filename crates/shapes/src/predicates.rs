//! Exact 2D orientation predicate.
//!
//! `orient2d` returns a value whose **sign** is always that of the exact
//! determinant. A floating-point filter answers nearly every call; when the
//! result is too close to zero to trust, the determinant is recomputed
//! exactly with floating-point expansions (Shewchuk-style error-free
//! transformations).

pub type P2 = [f64; 2];

#[inline]
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let x = a + b;
    let bv = x - a;
    let av = x - bv;
    let br = b - bv;
    let ar = a - av;
    (x, ar + br)
}

#[inline]
fn two_product(a: f64, b: f64) -> (f64, f64) {
    let p = a * b;
    // Fused multiply-add gives the exact rounding error of the product.
    (p, a.mul_add(b, -p))
}

/// Adds `b` to the non-overlapping expansion `e[..len]`, in place.
#[inline]
fn grow(e: &mut [f64; 12], len: &mut usize, b: f64) {
    let mut q = b;
    for item in e.iter_mut().take(*len) {
        let (sum, err) = two_sum(q, *item);
        *item = err;
        q = sum;
    }
    e[*len] = q;
    *len += 1;
}

/// The orientation determinant itself, correct to about one ulp even when
/// the three points are almost collinear (where the plain formula loses
/// every digit). Used to place the crossing point of two segments.
pub fn orient2d_value(a: P2, b: P2, c: P2) -> f64 {
    let e = orient2d_expansion(a, b, c);
    // components are in increasing magnitude: add the small ones first
    let mut sum = 0.0;
    for v in e {
        sum += v;
    }
    sum
}

#[cold]
fn orient2d_exact(a: P2, b: P2, c: P2) -> f64 {
    let e = orient2d_expansion(a, b, c);
    for i in (0..12).rev() {
        if e[i] != 0.0 {
            return e[i];
        }
    }
    0.0
}

fn orient2d_expansion(a: P2, b: P2, c: P2) -> [f64; 12] {
    // det = ax*by - ax*cy - cx*by - ay*bx + ay*cx + cy*bx
    let terms = [
        (a[0], b[1]),
        (-a[0], c[1]),
        (-c[0], b[1]),
        (-a[1], b[0]),
        (a[1], c[0]),
        (c[1], b[0]),
    ];
    let mut e = [0.0f64; 12];
    let mut len = 0usize;
    for (x, y) in terms {
        let (p, err) = two_product(x, y);
        grow(&mut e, &mut len, err);
        grow(&mut e, &mut len, p);
    }
    e
}

/// Positive when `a`, `b`, `c` turn counter-clockwise, negative when
/// clockwise, zero when exactly collinear. Only the sign is exact; the
/// magnitude is an estimate of twice the triangle area.
#[inline]
pub fn orient2d(a: P2, b: P2, c: P2) -> f64 {
    let detleft = (a[0] - c[0]) * (b[1] - c[1]);
    let detright = (a[1] - c[1]) * (b[0] - c[0]);
    let det = detleft - detright;
    let detsum = if detleft > 0.0 {
        if detright <= 0.0 {
            return det;
        }
        detleft + detright
    } else if detleft < 0.0 {
        if detright >= 0.0 {
            return det;
        }
        -detleft - detright
    } else {
        // detleft is exactly zero only when a factor is zero; but the
        // subtractions may have rounded, so fall through to the bound.
        detright.abs()
    };
    const ERR_BOUND: f64 = 3.330_669_073_875_471_6e-16; // (3 + 16 eps) eps
    let bound = ERR_BOUND * detsum;
    if det >= bound || -det >= bound {
        if det != 0.0 {
            return det;
        }
    }
    orient2d_exact(a, b, c)
}

/// Sign of [`orient2d`] as -1, 0 or 1.
#[inline]
pub fn orient2d_sign(a: P2, b: P2, c: P2) -> i32 {
    let d = orient2d(a, b, c);
    if d > 0.0 {
        1
    } else if d < 0.0 {
        -1
    } else {
        0
    }
}

/// True when `p` lies on the closed segment `a`-`b`.
pub fn on_segment(a: P2, b: P2, p: P2) -> bool {
    orient2d(a, b, p) == 0.0
        && p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
}

/// True when the closed segments `a`-`b` and `c`-`d` share at least one
/// point (crossing, touching or overlapping).
pub fn segments_intersect(a: P2, b: P2, c: P2, d: P2) -> bool {
    let o1 = orient2d_sign(a, b, c);
    let o2 = orient2d_sign(a, b, d);
    let o3 = orient2d_sign(c, d, a);
    let o4 = orient2d_sign(c, d, b);
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    (o1 == 0 && in_box(a, b, c))
        || (o2 == 0 && in_box(a, b, d))
        || (o3 == 0 && in_box(c, d, a))
        || (o4 == 0 && in_box(c, d, b))
}

#[inline]
fn in_box(a: P2, b: P2, p: P2) -> bool {
    p[0] >= a[0].min(b[0]) && p[0] <= a[0].max(b[0]) && p[1] >= a[1].min(b[1]) && p[1] <= a[1].max(b[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_signs() {
        assert!(orient2d([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]) > 0.0);
        assert!(orient2d([0.0, 0.0], [0.0, 1.0], [1.0, 0.0]) < 0.0);
        assert_eq!(orient2d([0.0, 0.0], [1.0, 1.0], [2.0, 2.0]), 0.0);
    }

    #[test]
    fn near_collinear_is_exact() {
        // Points on the line y = x, perturbed by single ulps. The exact sign
        // is known from integer reasoning on the scaled coordinates.
        let base = 0.5f64;
        let ulp = f64::EPSILON / 2.0; // spacing just below 1.0 is eps/2; at 0.5 it is eps/2 too (for [0.5,1))
        let mut wrong = 0;
        for i in 0..64i64 {
            for j in 0..64i64 {
                let c = [base + i as f64 * ulp, base + j as f64 * ulp];
                let a = [12.0, 12.0];
                let b = [24.0, 24.0];
                let got = orient2d_sign(a, b, c);
                // a->b is the diagonal; c is left of it when y > x.
                let want = (j - i).signum() as i32;
                if got != want {
                    wrong += 1;
                }
            }
        }
        assert_eq!(wrong, 0);
    }

    #[test]
    fn antisymmetry_under_stress() {
        let mut s = 0x9E3779B97F4A7C15u64;
        let mut rnd = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..20000 {
            let a = [rnd() * 1e3, rnd() * 1e3];
            let d = [rnd() - 0.5, rnd() - 0.5];
            let t1 = rnd() * 7.0;
            let t2 = rnd() * 7.0;
            let b = [a[0] + d[0] * t1, a[1] + d[1] * t1];
            let c = [a[0] + d[0] * t2, a[1] + d[1] * t2];
            let s1 = orient2d_sign(a, b, c);
            assert_eq!(s1, orient2d_sign(b, c, a));
            assert_eq!(s1, orient2d_sign(c, a, b));
            assert_eq!(s1, -orient2d_sign(b, a, c));
            assert_eq!(s1, -orient2d_sign(a, c, b));
        }
    }

    #[test]
    fn segment_tests() {
        assert!(segments_intersect([0.0, 0.0], [2.0, 2.0], [0.0, 2.0], [2.0, 0.0]));
        assert!(segments_intersect([0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [1.0, 5.0]));
        assert!(segments_intersect([0.0, 0.0], [2.0, 0.0], [1.0, 0.0], [3.0, 0.0]));
        assert!(!segments_intersect([0.0, 0.0], [2.0, 0.0], [2.5, 0.0], [3.0, 0.0]));
        assert!(!segments_intersect([0.0, 0.0], [2.0, 0.0], [0.0, 1.0], [2.0, 1.0]));
        assert!(on_segment([0.0, 0.0], [2.0, 2.0], [1.0, 1.0]));
        assert!(!on_segment([0.0, 0.0], [2.0, 2.0], [3.0, 3.0]));
    }
}
