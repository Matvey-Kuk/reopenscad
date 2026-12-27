//! Exact geometric predicates and the point type the kernel computes with.
//!
//! Every predicate returns the true sign. Each tries plain `f64` with a proven
//! error bound, then interval arithmetic ([`Iv`]), and only then exact
//! arithmetic ([`Big`]). No tolerance is involved anywhere.
//!
//! A [`Pt`] is either an input vertex (explicit `f64` coordinates) or a point
//! constructed from input vertices, such as the intersection of an edge with a
//! triangle's plane. Constructed points carry an interval enclosure of their
//! coordinates and, lazily, exact homogeneous coordinates `(X, Y, Z, W)` with
//! `W > 0`. They are defined directly from input coordinates, never from
//! other constructed points' rounded values, so precision needs stay bounded.
//!
//! Conventions: `orient3d(a, b, c, d) > 0` when `d` is on the side of the
//! triangle's normal `(b-a) × (c-a)`, i.e. outside for an outward-wound face.
//! `orient2d` drops one axis and uses the remaining two in cyclic order
//! (`axis 0 -> (y, z)`, `1 -> (z, x)`, `2 -> (x, y)`), so a triangle whose
//! normal has a positive component along `axis` projects counter-clockwise.

use crate::big::Big;
use crate::iv::Iv;
use std::cell::OnceCell;
use std::cmp::Ordering;

pub type P3 = [f64; 3];

#[inline(always)]
fn ivp(p: &P3) -> [Iv; 3] {
    [Iv::pt(p[0]), Iv::pt(p[1]), Iv::pt(p[2])]
}

#[inline(always)]
fn iv_sub3(a: &[Iv; 3], b: &[Iv; 3]) -> [Iv; 3] {
    [a[0].sub(b[0]), a[1].sub(b[1]), a[2].sub(b[2])]
}

#[inline(always)]
fn iv_det3(u: &[Iv; 3], v: &[Iv; 3], w: &[Iv; 3]) -> Iv {
    let c0 = v[1].mul(w[2]).sub(v[2].mul(w[1]));
    let c1 = v[2].mul(w[0]).sub(v[0].mul(w[2]));
    let c2 = v[0].mul(w[1]).sub(v[1].mul(w[0]));
    u[0].mul(c0).add(u[1].mul(c1)).add(u[2].mul(c2))
}

#[inline(always)]
fn iv_cross(u: &[Iv; 3], v: &[Iv; 3]) -> [Iv; 3] {
    [
        u[1].mul(v[2]).sub(u[2].mul(v[1])),
        u[2].mul(v[0]).sub(u[0].mul(v[2])),
        u[0].mul(v[1]).sub(u[1].mul(v[0])),
    ]
}

fn big3(p: &P3) -> [Big; 3] {
    [Big::from_f64(p[0]), Big::from_f64(p[1]), Big::from_f64(p[2])]
}

fn big_sub3(a: &[Big; 3], b: &[Big; 3]) -> [Big; 3] {
    [a[0].sub(&b[0]), a[1].sub(&b[1]), a[2].sub(&b[2])]
}

fn big_diff(a: &P3, b: &P3) -> [Big; 3] {
    big_sub3(&big3(a), &big3(b))
}

fn big_cross(u: &[Big; 3], v: &[Big; 3]) -> [Big; 3] {
    [
        u[1].mul(&v[2]).sub(&u[2].mul(&v[1])),
        u[2].mul(&v[0]).sub(&u[0].mul(&v[2])),
        u[0].mul(&v[1]).sub(&u[1].mul(&v[0])),
    ]
}

fn big_dot(u: &[Big; 3], v: &[Big; 3]) -> Big {
    u[0].mul(&v[0]).add(&u[1].mul(&v[1])).add(&u[2].mul(&v[2]))
}

fn big_det3(u: &[Big; 3], v: &[Big; 3], w: &[Big; 3]) -> Big {
    big_dot(u, &big_cross(v, w))
}

/// Below this a floating-point product may have lost bits to underflow, so
/// the relative error bounds of the fast filters do not hold.
const UNDERFLOW: f64 = 1e-280;

/// Sign of `det[b-a, c-a, d-a]`: positive when `d` is on the normal side of
/// triangle `abc`.
pub fn orient3d(a: &P3, b: &P3, c: &P3, d: &P3) -> i32 {
    match orient3d_quick(a, b, c, d) {
        Some(s) => s,
        // (Two of the points the same: in one plane, whatever the others.)
        None if d == a || d == b || d == c || a == b || a == c || b == c => 0,
        None => orient3d_slow(a, b, c, d),
    }
}

/// [`orient3d`] where plain floating point is enough to be certain of the
/// sign, `None` where it is not (the points are in one plane, or nearly).
#[inline]
pub fn orient3d_quick(a: &P3, b: &P3, c: &P3, d: &P3) -> Option<i32> {
    let (ux, uy, uz) = (b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let (vx, vy, vz) = (c[0] - a[0], c[1] - a[1], c[2] - a[2]);
    let (wx, wy, wz) = (d[0] - a[0], d[1] - a[1], d[2] - a[2]);
    let (m0a, m0b) = (vy * wz, vz * wy);
    let (m1a, m1b) = (vz * wx, vx * wz);
    let (m2a, m2b) = (vx * wy, vy * wx);
    let det = ux * (m0a - m0b) + uy * (m1a - m1b) + uz * (m2a - m2b);
    let perm = ux.abs() * (m0a.abs() + m0b.abs())
        + uy.abs() * (m1a.abs() + m1b.abs())
        + uz.abs() * (m2a.abs() + m2b.abs());
    // A product of two differences that lost bits to underflow would be
    // multiplied on, and its error with it: then plain floating point does
    // not settle it. (The last three products may underflow: the absolute
    // term covers those.)
    let small = |m: f64, x: f64, y: f64| m.abs() < UNDERFLOW && x != 0.0 && y != 0.0;
    if small(m0a, vy, wz) || small(m0b, vz, wy) || small(m1a, vz, wx) || small(m1b, vx, wz) || small(m2a, vx, wy) || small(m2b, vy, wx)
    {
        return None;
    }
    let bound = 7.771_561_172_376_103e-16 * perm + UNDERFLOW;
    if det > bound {
        return Some(1);
    }
    if -det > bound {
        return Some(-1);
    }
    None
}

#[cold]
fn orient3d_slow(a: &P3, b: &P3, c: &P3, d: &P3) -> i32 {
    // All four in one plane across an axis (a flat face of an upright
    // box, the commonest case of all): zero, without the arithmetic.
    if (0..3).any(|k| a[k] == b[k] && a[k] == c[k] && a[k] == d[k]) {
        return 0;
    }
    let ia = ivp(a);
    let det = iv_det3(&iv_sub3(&ivp(b), &ia), &iv_sub3(&ivp(c), &ia), &iv_sub3(&ivp(d), &ia));
    if let Some(s) = det.sign() {
        return s;
    }
    big_det3(&big_diff(b, a), &big_diff(c, a), &big_diff(d, a)).sign()
}

/// Sign of `det[u, v, w]` for explicit vectors.
pub fn det3_sign(u: &P3, v: &P3, w: &P3) -> i32 {
    if let Some(s) = iv_det3(&ivp(u), &ivp(v), &ivp(w)).sign() {
        return s;
    }
    big_det3(&big3(u), &big3(v), &big3(w)).sign()
}

/// Sign of `(b-a) × (c-a)` in 2D: positive for a counter-clockwise turn.
pub fn orient2d(a: &[f64; 2], b: &[f64; 2], c: &[f64; 2]) -> i32 {
    let l = (b[0] - a[0]) * (c[1] - a[1]);
    let r = (b[1] - a[1]) * (c[0] - a[0]);
    let det = l - r;
    let bound = 3.330_669_073_875_471_6e-16 * (l.abs() + r.abs()) + UNDERFLOW;
    if det > bound {
        return 1;
    }
    if -det > bound {
        return -1;
    }
    if a == b || a == c || b == c {
        return 0;
    }
    let (ax, ay) = (Iv::pt(a[0]), Iv::pt(a[1]));
    let iv = Iv::pt(b[0])
        .sub(ax)
        .mul(Iv::pt(c[1]).sub(ay))
        .sub(Iv::pt(b[1]).sub(ay).mul(Iv::pt(c[0]).sub(ax)));
    if let Some(s) = iv.sign() {
        return s;
    }
    let d = |x: f64, y: f64| Big::from_f64(x).sub(&Big::from_f64(y));
    d(b[0], a[0]).mul(&d(c[1], a[1])).sub(&d(b[1], a[1]).mul(&d(c[0], a[0]))).sign()
}

/// Whether `d` lies inside (positive), on (zero) or outside (negative) the
/// circle through `a`, `b`, `c`, which must be given counter-clockwise.
pub fn incircle(a: &[f64; 2], b: &[f64; 2], c: &[f64; 2], d: &[f64; 2]) -> i32 {
    let (adx, ady) = (a[0] - d[0], a[1] - d[1]);
    let (bdx, bdy) = (b[0] - d[0], b[1] - d[1]);
    let (cdx, cdy) = (c[0] - d[0], c[1] - d[1]);
    let (bdxcdy, cdxbdy) = (bdx * cdy, cdx * bdy);
    let alift = adx * adx + ady * ady;
    let (cdxady, adxcdy) = (cdx * ady, adx * cdy);
    let blift = bdx * bdx + bdy * bdy;
    let (adxbdy, bdxady) = (adx * bdy, bdx * ady);
    let clift = cdx * cdx + cdy * cdy;
    let det = alift * (bdxcdy - cdxbdy) + blift * (cdxady - adxcdy) + clift * (adxbdy - bdxady);
    let perm = (bdxcdy.abs() + cdxbdy.abs()) * alift
        + (cdxady.abs() + adxcdy.abs()) * blift
        + (adxbdy.abs() + bdxady.abs()) * clift;
    // Shewchuk's bound for this formula, with the differences themselves
    // rounded: (10 + 96 eps) eps, eps = 2^-53.
    let bound = 1.110_223_024_625_158e-15 * perm + UNDERFLOW;
    if det > bound {
        return 1;
    }
    if -det > bound {
        return -1;
    }
    let big = |p: &[f64; 2]| {
        let (x, y) = (Big::from_f64(p[0]).sub(&Big::from_f64(d[0])), Big::from_f64(p[1]).sub(&Big::from_f64(d[1])));
        let lift = x.mul(&x).add(&y.mul(&y));
        (x, y, lift)
    };
    let (a, b, c) = (big(a), big(b), big(c));
    let minor = |p: &(Big, Big, Big), q: &(Big, Big, Big)| p.0.mul(&q.1).sub(&q.0.mul(&p.1));
    a.2.mul(&minor(&b, &c)).add(&b.2.mul(&minor(&c, &a))).add(&c.2.mul(&minor(&a, &b))).sign()
}

/// The two coordinates kept when `axis` is dropped, in cyclic order.
#[inline(always)]
pub fn drop_axis(p: &P3, axis: usize) -> [f64; 2] {
    [p[(axis + 1) % 3], p[(axis + 2) % 3]]
}

/// True if the three points lie on one line (or any two coincide).
pub fn collinear(a: &P3, b: &P3, c: &P3) -> bool {
    (0..3).all(|axis| orient2d(&drop_axis(a, axis), &drop_axis(b, axis), &drop_axis(c, axis)) == 0)
}

/// Exact normal `(b-a) × (c-a)` of a triangle, as signs per axis plus an
/// approximate magnitude, used to pick a projection axis.
pub fn normal_signs(a: &P3, b: &P3, c: &P3) -> [i32; 3] {
    let mut s = [0; 3];
    for (axis, out) in s.iter_mut().enumerate() {
        *out = orient2d(&drop_axis(a, axis), &drop_axis(b, axis), &drop_axis(c, axis));
    }
    s
}

/// The axis along which the triangle's normal is largest, and the exact sign
/// of the normal along it. The sign is never zero for a non-degenerate
/// triangle.
pub fn dominant_axis(a: &P3, b: &P3, c: &P3) -> (usize, i32) {
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [
        (u[1] * v[2] - u[2] * v[1]).abs(),
        (u[2] * v[0] - u[0] * v[2]).abs(),
        (u[0] * v[1] - u[1] * v[0]).abs(),
    ];
    let mut order = [0usize, 1, 2];
    order.sort_by(|&i, &j| n[j].partial_cmp(&n[i]).unwrap_or(Ordering::Equal));
    for axis in order {
        let s = orient2d(&drop_axis(a, axis), &drop_axis(b, axis), &drop_axis(c, axis));
        if s != 0 {
            return (axis, s);
        }
    }
    (0, 0)
}

/// Exact homogeneous coordinates; `w > 0`.
#[derive(Clone, Debug)]
pub struct Hom {
    pub x: [Big; 3],
    pub w: Big,
}

#[derive(Clone, Debug)]
enum Def {
    Explicit,
    /// Edge `e0 e1` meets the plane of triangle `t0 t1 t2`.
    Lpi(Box<[P3; 5]>),
    /// Built directly in exact form.
    Exact,
}

/// A point: an input vertex or one constructed exactly from input vertices.
#[derive(Clone, Debug)]
pub struct Pt {
    pub iv: [Iv; 3],
    def: Def,
    hom: OnceCell<Box<Hom>>,
}

/// Counts of exact fallbacks, for performance reports.
pub mod stats {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub static EXACT_PREDICATES: AtomicU64 = AtomicU64::new(0);
    pub static EXACT_POINTS: AtomicU64 = AtomicU64::new(0);
    #[inline]
    pub fn bump(c: &AtomicU64) {
        c.fetch_add(1, Relaxed);
    }
    pub fn take() -> (u64, u64) {
        (EXACT_PREDICATES.swap(0, Relaxed), EXACT_POINTS.swap(0, Relaxed))
    }
}

impl Pt {
    pub fn explicit(p: P3) -> Pt {
        Pt { iv: ivp(&p), def: Def::Explicit, hom: OnceCell::new() }
    }

    /// The coordinates, if this is an input vertex.
    #[inline]
    pub fn as_explicit(&self) -> Option<P3> {
        match self.def {
            Def::Explicit => Some([self.iv[0].lo, self.iv[1].lo, self.iv[2].lo]),
            _ => None,
        }
    }

    #[inline]
    pub fn is_explicit(&self) -> bool {
        matches!(self.def, Def::Explicit)
    }

    /// The point where segment `e0 e1` crosses the plane of triangle
    /// `t0 t1 t2`. The caller guarantees the endpoints are strictly on
    /// opposite sides of the plane.
    pub fn lpi(e0: &P3, e1: &P3, t0: &P3, t1: &P3, t2: &P3) -> Pt {
        let it0 = ivp(t0);
        let ie0 = ivp(e0);
        let n = iv_cross(&iv_sub3(&ivp(t1), &it0), &iv_sub3(&ivp(t2), &it0));
        let dir = iv_sub3(&ivp(e1), &ie0);
        let den = n[0].mul(dir[0]).add(n[1].mul(dir[1])).add(n[2].mul(dir[2]));
        let off = iv_sub3(&it0, &ie0);
        let num = n[0].mul(off[0]).add(n[1].mul(off[1])).add(n[2].mul(off[2]));
        let t = num.div(den);
        let mut iv = [Iv::ZERO; 3];
        let mut loose = false;
        for k in 0..3 {
            let mut c = ie0[k].add(t.mul(dir[k]));
            // The point lies on the edge, so it is inside the edge's box.
            let (lo, hi) = if e0[k] <= e1[k] { (e0[k], e1[k]) } else { (e1[k], e0[k]) };
            if !(c.lo >= lo) {
                c.lo = lo;
            }
            if !(c.hi <= hi) {
                c.hi = hi;
            }
            if c.lo > c.hi {
                // Cannot happen for a valid enclosure; be safe.
                c = Iv { lo, hi };
            }
            // A triangle in an axis plane fixes that coordinate exactly.
            if t0[k] == t1[k] && t1[k] == t2[k] {
                c = Iv::pt(t0[k]);
            }
            let scale = lo.abs().max(hi.abs());
            if c.hi - c.lo > 1e-11 * scale {
                loose = true;
            }
            iv[k] = c;
        }
        let pt = Pt { iv, def: Def::Lpi(Box::new([*e0, *e1, *t0, *t1, *t2])), hom: OnceCell::new() };
        if loose {
            return pt.tightened();
        }
        pt
    }

    /// A point given by exact homogeneous coordinates (any sign of `w`).
    pub fn from_hom(mut x: [Big; 3], mut w: Big) -> Pt {
        assert!(!w.is_zero());
        if w.sign() < 0 {
            w.negate();
            for c in &mut x {
                c.negate();
            }
        }
        let hom = Hom { x, w };
        let iv = hom_iv(&hom);
        let cell = OnceCell::new();
        let _ = cell.set(Box::new(hom));
        Pt { iv, def: Def::Exact, hom: cell }
    }

    /// Narrows the interval enclosure to the tightest one, from exact
    /// coordinates.
    pub fn tighten(&mut self) {
        let iv = hom_iv(self.hom());
        for k in 0..3 {
            self.iv[k] = Iv { lo: self.iv[k].lo.max(iv[k].lo), hi: self.iv[k].hi.min(iv[k].hi) };
        }
    }

    fn tightened(mut self) -> Pt {
        let iv = hom_iv(self.hom());
        for k in 0..3 {
            // Intersect: both enclosures are valid.
            self.iv[k] = Iv { lo: self.iv[k].lo.max(iv[k].lo), hi: self.iv[k].hi.min(iv[k].hi) };
        }
        self
    }

    /// Exact homogeneous coordinates, computed on first use.
    pub fn hom(&self) -> &Hom {
        self.hom.get_or_init(|| {
            stats::bump(&stats::EXACT_POINTS);
            Box::new(match &self.def {
                Def::Explicit => Hom {
                    x: [
                        Big::from_f64(self.iv[0].lo),
                        Big::from_f64(self.iv[1].lo),
                        Big::from_f64(self.iv[2].lo),
                    ],
                    w: Big::one(),
                },
                Def::Lpi(d) => {
                    let [e0, e1, t0, t1, t2] = **d;
                    let n = big_cross(&big_diff(&t1, &t0), &big_diff(&t2, &t0));
                    let dir = big_diff(&e1, &e0);
                    let mut den = big_dot(&n, &dir);
                    let mut num = big_dot(&n, &big_diff(&t0, &e0));
                    assert!(!den.is_zero(), "edge parallel to plane in LPI");
                    if den.sign() < 0 {
                        den.negate();
                        num.negate();
                    }
                    let b0 = big3(&e0);
                    let x = [
                        b0[0].mul(&den).add(&num.mul(&dir[0])),
                        b0[1].mul(&den).add(&num.mul(&dir[1])),
                        b0[2].mul(&den).add(&num.mul(&dir[2])),
                    ];
                    Hom { x, w: den }
                }
                Def::Exact => unreachable!("exact points are created with coordinates"),
            })
        })
    }

    /// The exact position rounded to `f64`: each coordinate to within one
    /// unit in the last place (not always the nearest of the two
    /// neighbours), and to zero if smaller than the smallest normal number.
    pub fn round(&self) -> P3 {
        if let Some(p) = self.as_explicit() {
            return p;
        }
        let mut out = [0.0; 3];
        let mut need_exact = false;
        for k in 0..3 {
            let c = self.iv[k];
            if c.lo == c.hi {
                out[k] = c.lo;
            } else {
                need_exact = true;
            }
        }
        if need_exact {
            let h = self.hom();
            for k in 0..3 {
                if self.iv[k].lo != self.iv[k].hi {
                    out[k] = Big::ratio_to_f64(&h.x[k], &h.w).1;
                }
            }
        }
        for c in &mut out {
            if !c.is_normal() {
                *c = 0.0; // no subnormal numbers
            }
            *c += 0.0; // no negative zero
        }
        out
    }

    /// Centre of the interval enclosure; for heuristics only.
    pub fn approx(&self) -> P3 {
        [self.iv[0].mid(), self.iv[1].mid(), self.iv[2].mid()]
    }
}

fn hom_iv(h: &Hom) -> [Iv; 3] {
    let mut iv = [Iv::ZERO; 3];
    for k in 0..3 {
        let (lo, _, hi) = Big::ratio_to_f64(&h.x[k], &h.w);
        iv[k] = Iv { lo, hi };
    }
    iv
}

/// Exact centroid of three points.
pub fn centroid(p: &Pt, q: &Pt, r: &Pt) -> Pt {
    let (a, b, c) = (p.hom(), q.hom(), r.hom());
    let bc = b.w.mul(&c.w);
    let ac = a.w.mul(&c.w);
    let ab = a.w.mul(&b.w);
    let x = [0, 1, 2].map(|k| a.x[k].mul(&bc).add(&b.x[k].mul(&ac)).add(&c.x[k].mul(&ab)));
    let w = ab.mul(&c.w).mul(&Big::from_i64(3));
    Pt::from_hom(x, w)
}

/// Compares coordinate `axis` of two points.
pub fn cmp_coord(p: &Pt, q: &Pt, axis: usize) -> Ordering {
    let (a, b) = (p.iv[axis], q.iv[axis]);
    if a.hi < b.lo {
        return Ordering::Less;
    }
    if a.lo > b.hi {
        return Ordering::Greater;
    }
    if a.lo == a.hi && b.lo == b.hi {
        return Ordering::Equal; // both exact and overlapping
    }
    stats::bump(&stats::EXACT_PREDICATES);
    let (hp, hq) = (p.hom(), q.hom());
    hp.x[axis].mul(&hq.w).cmp(&hq.x[axis].mul(&hp.w))
}

/// True if the two points are the same point.
pub fn same_point(p: &Pt, q: &Pt) -> bool {
    for k in 0..3 {
        if !p.iv[k].overlaps(&q.iv[k]) {
            return false;
        }
    }
    (0..3).all(|k| cmp_coord(p, q, k) == Ordering::Equal)
}

/// Lexicographic order by x, then y, then z.
pub fn cmp_lex(p: &Pt, q: &Pt) -> Ordering {
    for k in 0..3 {
        match cmp_coord(p, q, k) {
            Ordering::Equal => {}
            o => return o,
        }
    }
    Ordering::Equal
}

/// `orient2d` of three points after dropping `axis`.
pub fn orient2d_pt(p: &Pt, q: &Pt, r: &Pt, axis: usize) -> i32 {
    let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
    if p.iv[i].is_point()
        && p.iv[j].is_point()
        && q.iv[i].is_point()
        && q.iv[j].is_point()
        && r.iv[i].is_point()
        && r.iv[j].is_point()
    {
        return orient2d(
            &[p.iv[i].lo, p.iv[j].lo],
            &[q.iv[i].lo, q.iv[j].lo],
            &[r.iv[i].lo, r.iv[j].lo],
        );
    }
    let det = q.iv[i]
        .sub(p.iv[i])
        .mul(r.iv[j].sub(p.iv[j]))
        .sub(q.iv[j].sub(p.iv[j]).mul(r.iv[i].sub(p.iv[i])));
    if let Some(s) = det.sign() {
        return s;
    }
    stats::bump(&stats::EXACT_PREDICATES);
    let (a, b, c) = (p.hom(), q.hom(), r.hom());
    // det [[xa, ya, wa], [xb, yb, wb], [xc, yc, wc]], all w > 0.
    let m = |u: &Big, v: &Big, s: &Big, t: &Big| u.mul(v).sub(&s.mul(t));
    let t0 = m(&b.x[i], &c.x[j], &b.x[j], &c.x[i]).mul(&a.w);
    let t1 = m(&c.x[i], &a.x[j], &c.x[j], &a.x[i]).mul(&b.w);
    let t2 = m(&a.x[i], &b.x[j], &a.x[j], &b.x[i]).mul(&c.w);
    t0.add(&t1).add(&t2).sign()
}

/// Which side of triangle `t`'s plane the point is on (positive: normal side).
pub fn orient3d_plane(t: &[P3; 3], p: &Pt) -> i32 {
    if let Some(e) = p.as_explicit() {
        return orient3d(&t[0], &t[1], &t[2], &e);
    }
    let it0 = ivp(&t[0]);
    let n = iv_cross(&iv_sub3(&ivp(&t[1]), &it0), &iv_sub3(&ivp(&t[2]), &it0));
    let d = iv_sub3(&p.iv, &it0);
    let det = n[0].mul(d[0]).add(n[1].mul(d[1])).add(n[2].mul(d[2]));
    if let Some(s) = det.sign() {
        return s;
    }
    stats::bump(&stats::EXACT_PREDICATES);
    let n = big_cross(&big_diff(&t[1], &t[0]), &big_diff(&t[2], &t[0]));
    let h = p.hom();
    let a = big3(&t[0]);
    let d = [0, 1, 2].map(|k| h.x[k].sub(&a[k].mul(&h.w)));
    big_dot(&n, &d).sign()
}

/// Sign of `det[dir, a - o, b - o]`: on which side of the directed edge
/// `a -> b` the ray from `o` along `dir` passes.
pub fn ray_edge_sign(o: &Pt, dir: &P3, a: &P3, b: &P3) -> i32 {
    let u = iv_sub3(&ivp(a), &o.iv);
    let v = iv_sub3(&ivp(b), &o.iv);
    if let Some(s) = iv_det3(&ivp(dir), &u, &v).sign() {
        return s;
    }
    stats::bump(&stats::EXACT_PREDICATES);
    let h = o.hom();
    let (ba, bb) = (big3(a), big3(b));
    let u = [0, 1, 2].map(|k| ba[k].mul(&h.w).sub(&h.x[k]));
    let v = [0, 1, 2].map(|k| bb[k].mul(&h.w).sub(&h.x[k]));
    big_det3(&big3(dir), &u, &v).sign()
}

/// Sign of `dir · normal(t)`: positive if `dir` leaves through the front.
pub fn dir_vs_normal(t: &[P3; 3], dir: &P3) -> i32 {
    let it0 = ivp(&t[0]);
    let det = iv_det3(&iv_sub3(&ivp(&t[1]), &it0), &iv_sub3(&ivp(&t[2]), &it0), &ivp(dir));
    if let Some(s) = det.sign() {
        return s;
    }
    big_det3(&big_diff(&t[1], &t[0]), &big_diff(&t[2], &t[0]), &big3(dir)).sign()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_signs() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(orient3d(&a, &b, &c, &[0.2, 0.2, 1.0]), 1);
        assert_eq!(orient3d(&a, &b, &c, &[0.2, 0.2, -1.0]), -1);
        assert_eq!(orient3d(&a, &b, &c, &[5.0, -3.0, 0.0]), 0);
        assert_eq!(orient2d(&[0.0, 0.0], &[1.0, 0.0], &[0.0, 1.0]), 1);
        // A classic near-degenerate case: points almost on a line.
        let p = [0.5, 0.5];
        let q = [12.0, 12.0];
        let r = [24.0, 24.0];
        assert_eq!(orient2d(&p, &q, &r), 0);
        assert_eq!(orient2d(&[0.5 + f64::EPSILON, 0.5], &q, &r), -1);
        assert!(collinear(&[0.1, 0.2, 0.3], &[0.2, 0.4, 0.6], &[0.4, 0.8, 1.2]));
        assert!(!collinear(&[0.1, 0.2, 0.3], &[0.2, 0.4, 0.6], &[0.4, 0.8, 1.2000000000000002]));
    }

    #[test]
    fn tiny_offsets_are_seen() {
        // d is one ulp above a tilted plane through non-representable points.
        let a = [0.1, 0.7, 0.3];
        let b = [1.3, 0.2, 0.9];
        let c = [0.4, 1.9, 0.6];
        // A point on the plane cannot be written exactly; check consistency
        // of the three stages instead: the slow path must agree with itself
        // under cyclic permutation.
        let d = [0.6, 0.9333333333333333, 0.6];
        let s = orient3d(&a, &b, &c, &d);
        assert_eq!(s, orient3d(&b, &c, &a, &d));
        assert_eq!(s, -orient3d(&b, &a, &c, &d));
        assert_eq!(s, orient3d_slow(&a, &b, &c, &d));
        let up = [d[0], d[1], d[2].next_up()];
        let down = [d[0], d[1], d[2].next_down()];
        let (su, sd) = (orient3d(&a, &b, &c, &up), orient3d(&a, &b, &c, &down));
        assert!(su != sd, "one ulp must change the sign or reach zero");
    }

    #[test]
    fn lpi_points() {
        let t = [[0.0, 0.0, 0.5], [1.0, 0.0, 0.5], [0.0, 1.0, 0.5]];
        let p = Pt::lpi(&[0.25, 0.25, 0.0], &[0.25, 0.25, 1.0], &t[0], &t[1], &t[2]);
        assert_eq!(p.round(), [0.25, 0.25, 0.5]);
        assert_eq!(orient3d_plane(&t, &p), 0);
        // A slanted edge and plane: the point is on the plane exactly.
        let t = [[0.1, 0.2, 0.3], [1.7, 0.4, 0.1], [0.3, 1.9, 0.7]];
        let (e0, e1) = ([0.5, 0.6, -1.0], [0.9, 0.8, 2.0]);
        let p = Pt::lpi(&e0, &e1, &t[0], &t[1], &t[2]);
        assert_eq!(orient3d_plane(&t, &p), 0);
        let above = [[0.1, 0.2, 0.3000001], [1.7, 0.4, 0.1000001], [0.3, 1.9, 0.7000001]];
        assert_eq!(orient3d_plane(&above, &p), -1);
        // The same point defined through a different triangle in the plane.
        let q = Pt::lpi(&e1, &e0, &t[1], &t[2], &t[0]);
        assert!(same_point(&p, &q));
        assert_eq!(cmp_lex(&p, &q), Ordering::Equal);
        // Collinear with the edge's endpoints in every projection.
        let (a, b) = (Pt::explicit(e0), Pt::explicit(e1));
        for axis in 0..3 {
            assert_eq!(orient2d_pt(&a, &p, &b, axis), 0);
        }
        let c = centroid(&a, &b, &p);
        for axis in 0..3 {
            assert_eq!(orient2d_pt(&a, &c, &b, axis), 0);
        }
    }
}

#[cfg(test)]
mod range_tests {
    use super::*;

    fn exact3(a: &P3, b: &P3, c: &P3, d: &P3) -> i32 {
        big_det3(&big_diff(b, a), &big_diff(c, a), &big_diff(d, a)).sign()
    }

    /// Cases an independent review found wrong: a product of two
    /// differences underflows and is then multiplied by a large one; and
    /// intermediate values overflow.
    #[test]
    fn orient3d_is_right_where_products_underflow_or_overflow() {
        let p = |e: i32| 2f64.powi(e);
        let a = [0.0; 3];
        let (b, c, d) = ([p(500), 1.0, 0.0], [0.0, 1.4 * p(-537), p(-537)], [p(-38), 1.6 * p(-537), p(-537)]);
        assert_eq!(orient3d(&a, &b, &c, &d), exact3(&a, &b, &c, &d));
        let (b, c, d) = ([1e-10, 1.0, 0.0], [0.0, 1e154, 1e154], [-1e146, -1.5e154, 1.5e154]);
        assert_eq!(orient3d(&a, &b, &c, &d), exact3(&a, &b, &c, &d));
        assert_eq!(det3_sign(&b, &c, &d), exact3(&a, &b, &c, &d));
    }

    /// Against exact arithmetic over the whole supported range of sizes,
    /// with points made nearly coplanar so that the filters are in doubt.
    #[test]
    fn predicates_agree_with_exact_arithmetic_at_extreme_sizes() {
        let mut rng = crate::testkit::Rng::new(99);
        for round in 0..40_000 {
            let scale = match round % 5 {
                0 => 1e90,
                1 => 1e-290,
                2 => 1e-150,
                3 => 1e40,
                _ => 1.0,
            };
            let point = |rng: &mut crate::testkit::Rng| -> P3 { [0, 1, 2].map(|_| rng.range(-1.0, 1.0) * scale) };
            let (a, b, c) = (point(&mut rng), point(&mut rng), point(&mut rng));
            // A point in the plane of a, b, c, as near as rounding allows,
            // then perhaps a neighbouring number.
            let (s, t) = (rng.range(-1.0, 2.0), rng.range(-1.0, 2.0));
            let mut d = [0, 1, 2].map(|k| a[k] + s * (b[k] - a[k]) + t * (c[k] - a[k]));
            match round % 3 {
                0 => d[round % 3] = d[round % 3].next_up(),
                1 => d = point(&mut rng),
                _ => {}
            }
            assert_eq!(orient3d(&a, &b, &c, &d), exact3(&a, &b, &c, &d), "{a:?} {b:?} {c:?} {d:?}");
            if let Some(q) = orient3d_quick(&a, &b, &c, &d) {
                assert_eq!(q, exact3(&a, &b, &c, &d));
            }
            // In the plane: orient2d and incircle against exact arithmetic.
            let f = |p: &P3| [p[0], p[1]];
            let (a2, b2, c2, d2) = (f(&a), f(&b), f(&c), f(&d));
            let big = |x: f64, y: f64| Big::from_f64(x).sub(&Big::from_f64(y));
            let o = big(b2[0], a2[0]).mul(&big(c2[1], a2[1])).sub(&big(b2[1], a2[1]).mul(&big(c2[0], a2[0]))).sign();
            assert_eq!(orient2d(&a2, &b2, &c2), o);
            // incircle is antisymmetric under a swap of two points.
            if o != 0 {
                let (p, q) = if o > 0 { (b2, c2) } else { (c2, b2) };
                let i = incircle(&a2, &p, &q, &d2);
                assert_eq!(incircle(&p, &q, &a2, &d2), i);
                assert_eq!(incircle(&a2, &p, &q, &a2), 0);
            }
        }
        // Four points on a circle, and one just inside.
        let sq = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert_eq!(incircle(&sq[0], &sq[1], &sq[2], &sq[3]), 0);
        assert_eq!(incircle(&sq[0], &sq[1], &sq[2], &[0.0, 1.0f64.next_down()]), 1);
        assert_eq!(incircle(&sq[0], &sq[1], &sq[2], &[0.0, 1.0f64.next_up()]), -1);
    }
}
