//! `travel`: how far a part moves before it hits another.
//!
//! "Hit" means the two solids start to overlap. Touching is not a hit: a lid may slide along a
//! wall it touches, and lift off a rim it rests on. Because posed parts carry rounding noise,
//! "overlap" is measured against a stated contact tolerance (`contact_tol`, default 1e-6 mm): a
//! triangle pair is a hit once the two triangles cross deeper than that, or once two opposed
//! parallel faces pass through each other by more than that. Nothing shallower counts.
//!
//! Straight paths are solved in closed form per triangle pair (no stepping at all). Rotation and
//! screw motion use conservative advancement per triangle pair: each step is no longer than a
//! proven bound on how far the pair can approach, so no obstacle, however thin, is stepped over.

use crate::gap::piece_inside;
use crate::index::{Aabb, MeshIndex};
use crate::tritri::{separation, sweep_pair, tri_tri_closest};
use crate::v::*;
use crate::Unknown;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TravelOptions {
    /// Overlap depth in mm below which contact is touching, not a hit.
    pub contact_tol: f64,
    /// Worker threads; 0 picks the machine's parallelism.
    pub threads: usize,
}

impl Default for TravelOptions {
    fn default() -> Self {
        TravelOptions { contact_tol: 1e-6, threads: 0 }
    }
}

/// What stopped the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blocker {
    /// Index into the `others` slice.
    pub mesh: usize,
    /// Contact point in mm (in the pose where the part stops).
    pub point: V3,
    pub part_tri: u32,
    pub other_tri: u32,
    pub part_src: u32,
    pub other_src: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TravelMethod {
    /// Closed-form continuous collision detection per triangle pair; no stepping.
    ExactLinear,
    /// Conservative advancement per triangle pair; steps are bounded so nothing is skipped.
    ConservativeAdvancement,
}

/// Result of a travel query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travel {
    /// How far the part got: mm along the path, or degrees for a rotation (always >= 0).
    pub reached: f64,
    /// The length of the requested motion in the same unit.
    pub requested: f64,
    /// `None` when the whole motion is free.
    pub blocker: Option<Blocker>,
    /// True when the part already overlaps another before moving (then `reached` is 0).
    pub starts_overlapping: bool,
    /// The part's pose at `reached`.
    pub pose: Rigid,
    pub method: TravelMethod,
    pub contact_tol: f64,
    /// Largest overlap in mm the blocking pair can have at `reached`: 0 for a straight path (the
    /// pose of first touch is reported); for rotation and screw motion `contact_tol / 1000`
    /// (1e-9 mm) when the pair was seen apart during the search, `contact_tol` otherwise.
    /// Floating-point rounding (about 1e-12 relative) comes on top.
    pub overlap_at_stop: f64,
}

impl Travel {
    pub fn is_free(&self) -> bool {
        self.blocker.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cand {
    t: f64,
    mesh: usize,
    ta: u32,
    tb: u32,
    stalled: bool,
    deep: bool,
}

fn better(a: &Cand, b: &Cand) -> bool {
    a.t.total_cmp(&b.t).then(a.mesh.cmp(&b.mesh)).then(a.ta.cmp(&b.ta)).then(a.tb.cmp(&b.tb)).is_lt()
}

fn keep(best: &mut Option<Cand>, c: Cand) {
    if best.as_ref().map_or(true, |b| better(&c, b)) {
        *best = Some(c);
    }
}

/// Runs `f` over `0..n` in contiguous chunks on several threads and keeps the best candidate.
/// The winner is the least under a total order, so the result does not depend on scheduling.
fn par_best(n: usize, threads: usize, f: impl Fn(std::ops::Range<usize>) -> Option<Cand> + Sync) -> Option<Cand> {
    let threads = if threads == 0 { std::thread::available_parallelism().map_or(1, |x| x.get()) } else { threads };
    let threads = threads.min(n / 512).max(1);
    if threads == 1 {
        return f(0..n);
    }
    let chunk = n.div_ceil(threads);
    let mut best = None;
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..threads)
            .map(|k| {
                let f = &f;
                s.spawn(move || f((k * chunk).min(n)..((k + 1) * chunk).min(n)))
            })
            .collect();
        for h in hs {
            if let Some(c) = h.join().expect("travel worker panicked") {
                keep(&mut best, c);
            }
        }
    });
    best
}

fn check_inputs(part: &MeshIndex, others: &[&MeshIndex]) -> Result<(), Unknown> {
    if part.is_empty() {
        return Err(Unknown::Empty("moving part"));
    }
    if others.iter().any(|o| o.is_empty()) {
        return Err(Unknown::Empty("one of the other parts"));
    }
    Ok(())
}

/// A blocker for a part that starts wholly inside another (or around it) without touching.
fn nested(part: &MeshIndex, others: &[&MeshIndex]) -> Option<Blocker> {
    for (mesh, o) in others.iter().enumerate() {
        if let Some(point) = piece_inside(part, o).or_else(|| piece_inside(o, part)) {
            return Some(Blocker { mesh, point, part_tri: 0, other_tri: 0, part_src: 0, other_src: 0 });
        }
    }
    None
}

fn blocker(part: &MeshIndex, others: &[&MeshIndex], c: &Cand, pose: &Rigid) -> Blocker {
    let t = part.tri(c.ta);
    let a = [pose.apply(t[0]), pose.apply(t[1]), pose.apply(t[2])];
    let b = others[c.mesh].tri(c.tb);
    let (_, p, q) = tri_tri_closest(&a, &b);
    Blocker { mesh: c.mesh, point: mid(p, q), part_tri: c.ta, other_tri: c.tb, part_src: part.source(c.ta), other_src: others[c.mesh].source(c.tb) }
}

fn diag(part: &MeshIndex) -> f64 {
    part.bounds().map_or(1.0, |(lo, hi)| dist(lo, hi)).max(1e-9)
}

/// How far `part` moves along a straight path, or a polyline, before it hits one of `others`.
///
/// `path` lists displacements from the start pose: `[[0, 0, 20]]` is a straight lift of 20 mm,
/// `[[0, 0, 5], [10, 0, 5]]` lifts 5 mm and then slides 10 mm.
///
/// Method: continuous and exact per triangle pair (see [`sweep_pair`]): for a translation the
/// set of offsets at which two triangles intersect is a convex polytope, and the path either
/// enters it deeper than `contact_tol` or it does not. No time stepping, so nothing can be
/// tunnelled through. `reached` is the distance at which the blocking pair first touches.
pub fn travel_path(part: &MeshIndex, others: &[&MeshIndex], path: &[V3], opts: &TravelOptions) -> Result<Travel, Unknown> {
    check_inputs(part, others)?;
    let tol = opts.contact_tol;
    let mut requested = 0.0;
    let mut prev = [0.0; 3];
    for p in path {
        if p.iter().any(|x| !x.is_finite()) {
            return Err(Unknown::Unsupported("the path has a non-finite coordinate".into()));
        }
        requested += dist(prev, *p);
        prev = *p;
    }
    let done = |reached: f64, blocker: Option<Blocker>, start: bool, at: V3| Travel {
        reached,
        requested,
        blocker,
        starts_overlapping: start,
        pose: Rigid::translation(at),
        method: TravelMethod::ExactLinear,
        contact_tol: tol,
        overlap_at_stop: 0.0,
    };
    if let Some(b) = nested(part, others) {
        return Ok(done(0.0, Some(b), true, [0.0; 3]));
    }
    let size = diag(part);
    let mut base = [0.0; 3];
    let mut gone = 0.0;
    for target in path {
        let seg = sub(*target, base);
        let len = norm(seg);
        if len <= 0.0 {
            continue;
        }
        let u = scale(seg, 1.0 / len);
        // Slabs let an early hit end the search before the far end of the path is examined.
        let slabs = ((len / (0.25 * size)).ceil() as usize).clamp(1, 16);
        let mut best: Option<Cand> = None;
        for k in 0..slabs {
            let s0 = len * k as f64 / slabs as f64;
            let s1 = len * (k + 1) as f64 / slabs as f64;
            let found = par_best(part.len(), opts.threads, |range| {
                let mut best: Option<Cand> = None;
                for ia in range {
                    let t = part.tri(ia as u32);
                    let a = [add(t[0], base), add(t[1], base), add(t[2], base)];
                    let q = swept_box(&a, scale(u, s0), scale(u, s1), tol);
                    for (mesh, o) in others.iter().enumerate() {
                        o.in_box(&q, |ib| {
                            if let Some((t, deep)) = sweep_pair(&a, &o.tri(ib), &u, len, tol) {
                                keep(&mut best, Cand { t, mesh, ta: ia as u32, tb: ib, stalled: false, deep });
                            }
                        });
                    }
                }
                best
            });
            if let Some(c) = found {
                keep(&mut best, c);
            }
            if best.map_or(false, |c| c.t <= s1) {
                break;
            }
        }
        if let Some(c) = best {
            let at = add(base, scale(u, c.t));
            let b = blocker(part, others, &c, &Rigid::translation(at));
            let reached = gone + c.t;
            return Ok(done(reached, Some(b), reached == 0.0 && c.deep, at));
        }
        gone += len;
        base = *target;
    }
    Ok(done(requested, None, false, base))
}

fn swept_box(a: &[V3; 3], d0: V3, d1: V3, pad: f64) -> Aabb {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in a {
        for d in [d0, d1] {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k] + d[k]);
                hi[k] = hi[k].max(p[k] + d[k]);
            }
        }
    }
    for k in 0..3 {
        lo[k] -= pad;
        hi[k] += pad;
    }
    (lo, hi)
}

/// A screw motion: rotation about the line through `c` along unit `w` by `kappa * s` radians
/// together with a shift of `tau * s` along `w`.
#[derive(Clone, Copy, Debug)]
struct Screw {
    c: V3,
    w: V3,
    kappa: f64,
    tau: f64,
}

impl Screw {
    fn pose(&self, s: f64) -> Rigid {
        let r = Rigid::rotation_about(self.c, self.w, self.kappa * s);
        Rigid { m: r.m, t: add(r.t, scale(self.w, self.tau * s)) }
    }
}

/// How far `part` rotates about the line through `origin` along `axis` before it hits one of
/// `others`. `angle_deg` is the requested rotation (its sign gives the direction, right-handed
/// about `axis`); `reached` is in degrees and never negative.
///
/// Method: conservative advancement per triangle pair. At each pose the pair's best separating
/// direction and gap are found over all 17 separating axes; every vertex's motion along that
/// direction is bounded by its speed and the curvature of its circle, and the pair advances by
/// the largest rotation that cannot close the gap plus `contact_tol`. Steps therefore never skip
/// a contact. A pair is a hit when its overlap reaches `contact_tol`; the pose reported is then
/// found by bisection back to where that pair's overlap began (1e-9 mm).
pub fn travel_rotate(part: &MeshIndex, others: &[&MeshIndex], origin: V3, axis: V3, angle_deg: f64, opts: &TravelOptions) -> Result<Travel, Unknown> {
    let w = unit(axis);
    if w == [0.0; 3] || !angle_deg.is_finite() {
        return Err(Unknown::Unsupported("the rotation axis has no direction".into()));
    }
    let w = if angle_deg < 0.0 { scale(w, -1.0) } else { w };
    let screw = Screw { c: origin, w, kappa: 1.0, tau: 0.0 };
    let total = angle_deg.abs().to_radians();
    let mut r = advance(part, others, &screw, total, opts)?;
    r.reached = r.reached.to_degrees();
    r.requested = angle_deg.abs();
    Ok(r)
}

/// How far `part` moves along `vector` while turning `turn_deg_per_mm` about the line through
/// `axis_origin` along `vector` (a thread) before it hits one of `others`. `reached` is in mm
/// along the axis. Same method and guarantees as [`travel_rotate`].
pub fn travel_helix(part: &MeshIndex, others: &[&MeshIndex], axis_origin: V3, vector: V3, turn_deg_per_mm: f64, opts: &TravelOptions) -> Result<Travel, Unknown> {
    let w = unit(vector);
    if w == [0.0; 3] || !turn_deg_per_mm.is_finite() {
        return Err(Unknown::Unsupported("the path has no direction".into()));
    }
    let screw = Screw { c: axis_origin, w, kappa: turn_deg_per_mm.to_radians(), tau: 1.0 };
    advance(part, others, &screw, norm(vector), opts)
}

/// [`travel_helix`] by the plain solver, which looks up every triangle's swept box slab by slab
/// and knows nothing of what a screw motion keeps. Slow; kept to check the fast path against.
#[doc(hidden)]
pub fn travel_helix_reference(part: &MeshIndex, others: &[&MeshIndex], axis_origin: V3, vector: V3, turn_deg_per_mm: f64, opts: &TravelOptions) -> Result<Travel, Unknown> {
    let w = unit(vector);
    if w == [0.0; 3] || !turn_deg_per_mm.is_finite() {
        return Err(Unknown::Unsupported("the path has no direction".into()));
    }
    let screw = Screw { c: axis_origin, w, kappa: turn_deg_per_mm.to_radians(), tau: 1.0 };
    advance_slabs(part, others, &screw, norm(vector), opts)
}

const MAX_STEPS: usize = 400;

enum Ca {
    Free,
    Hit(f64),
    /// Too many steps: no contact before this point, nothing known after it.
    Stalled(f64),
}

/// Conservative advancement of one triangle pair from `s0` to at most `s1`.
fn advance_pair(a0: &[V3; 3], b: &[V3; 3], sc: &Screw, s0: f64, s1: f64, tol: f64) -> Ca {
    let at = |s: f64| {
        let pose = sc.pose(s);
        [pose.apply(a0[0]), pose.apply(a0[1]), pose.apply(a0[2])]
    };
    let touch = 1e-3 * tol;
    let mut s = s0;
    // The last pose known to overlap by no more than `touch`.
    let mut clear: Option<f64> = None;
    for _ in 0..MAX_STEPS {
        let a = at(s);
        let Some((n, slack, gap)) = separation(&a, b, tol) else { return Ca::Free };
        if gap + tol <= touch {
            // Overlap has reached tol. Report where it began: bisect back to an overlap of `touch`.
            let Some(mut lo) = clear else { return Ca::Hit(s) };
            let mut hi = s;
            for _ in 0..80 {
                let m = 0.5 * (lo + hi);
                if !(m > lo && m < hi) {
                    break;
                }
                match separation(&at(m), b, tol) {
                    Some((_, _, g)) if g < -touch => hi = m,
                    _ => lo = m,
                }
            }
            return Ca::Hit(lo);
        }
        if gap >= -touch {
            clear = Some(s);
        }
        let mut ds = f64::INFINITY;
        // Only the part of n across the axis feels the curvature of the vertices' circles.
        let n_across = norm(sub(n, scale(sc.w, dot(n, sc.w))));
        for v in 0..3 {
            let r = sub(a[v], sc.c);
            let rperp = sub(r, scale(sc.w, dot(r, sc.w)));
            // Velocity along n now, and a bound on how fast it can grow.
            let v0 = dot(n, add(scale(sc.w, sc.tau), scale(cross(sc.w, r), sc.kappa)));
            let acc = sc.kappa * sc.kappa * norm(rperp) * n_across;
            let room = slack[v] + tol;
            // Smallest ds with v0 ds + acc ds^2 / 2 = room.
            let root = if acc > 0.0 {
                let disc = (v0 * v0 + 2.0 * acc * room).sqrt();
                if v0 >= 0.0 {
                    2.0 * room / (v0 + disc)
                } else {
                    (disc - v0) / acc
                }
            } else if v0 > 0.0 {
                room / v0
            } else {
                f64::INFINITY
            };
            ds = ds.min(root);
        }
        s += ds;
        if !(s < s1) {
            return Ca::Free;
        }
    }
    Ca::Stalled(s)
}

// ------------------------------------------------------------ what a screw motion keeps
//
// A point turning about an axis while it moves along it keeps two numbers: its distance `r`
// from the axis, and `h = z - (tau / kappa) * theta` (its height less what the turn accounts
// for; plain `z` for a rotation), the latter up to whole turns, that is modulo the pitch
// `P = 2 pi |tau / kappa|`. A moving triangle can only ever meet a fixed one that shares a
// point (r, h mod P) with it. So both meshes are drawn once in the (r, h) plane and pairs whose
// drawings are apart are never looked at again, for any length of motion: the two flanks of a
// thread that clear each other are dismissed here, without a single step. Pairs that remain
// are examined only while they are at the same angle and height (their "windows").

const KD: usize = 12;
/// Intervals along 12 directions of the (r, h) plane, 15 degrees apart: `[min, max]` each.
type Dop = [[f64; 2]; KD];

fn dop_dirs() -> [[f64; 2]; KD] {
    let mut d = [[0.0; 2]; KD];
    for (j, x) in d.iter_mut().enumerate() {
        let a = j as f64 * std::f64::consts::PI / KD as f64;
        *x = [a.cos(), a.sin()];
    }
    // exact at the two axes
    d[0] = [1.0, 0.0];
    d[KD / 2] = [0.0, 1.0];
    d
}

const EMPTY_DOP: Dop = [[f64::INFINITY, f64::NEG_INFINITY]; KD];

fn dop_overlap(a: &Dop, b: &Dop) -> bool {
    (0..KD).all(|j| a[j][0] <= b[j][1] && b[j][0] <= a[j][1])
}

fn dop_join(a: &mut Dop, b: &Dop) {
    for j in 0..KD {
        a[j][0] = a[j][0].min(b[j][0]);
        a[j][1] = a[j][1].max(b[j][1]);
    }
}

fn dop_shift(a: &Dop, dh: f64, dirs: &[[f64; 2]; KD]) -> Dop {
    let mut o = *a;
    for j in 0..KD {
        o[j][0] += dirs[j][1] * dh;
        o[j][1] += dirs[j][1] * dh;
    }
    o
}

/// A triangle as the screw sees it.
#[derive(Clone, Copy)]
struct Inv {
    /// Its drawing in the (r, h) plane, with `h` brought into `[0, P)` at its low end.
    dop: Dop,
    /// It touches the axis, or its `h` spans a whole pitch: only `r` and `z` say anything.
    wild: bool,
    r: [f64; 2],
    /// Angle about the axis, unwrapped, radians.
    th: [f64; 2],
    /// Height along the axis.
    z: [f64; 2],
    /// Out of the moving part's reach (too far from the axis, or beyond where it gets to).
    skip: bool,
}

/// Distance from the origin to a triangle in the plane.
fn origin_to_tri(t: &[[f64; 2]; 3]) -> f64 {
    let cr = |a: [f64; 2], b: [f64; 2]| a[0] * b[1] - a[1] * b[0];
    let (s0, s1, s2) = (cr(t[0], t[1]), cr(t[1], t[2]), cr(t[2], t[0]));
    if (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0) {
        // inside, or the triangle is flat and the origin on its line: check the segments below
        if s0 != 0.0 || s1 != 0.0 || s2 != 0.0 {
            return 0.0;
        }
    }
    let mut best = f64::INFINITY;
    for k in 0..3 {
        let (a, b) = (t[k], t[(k + 1) % 3]);
        let d = [b[0] - a[0], b[1] - a[1]];
        let l2 = d[0] * d[0] + d[1] * d[1];
        let u = if l2 > 0.0 { (-(a[0] * d[0] + a[1] * d[1]) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let q = [a[0] + u * d[0], a[1] + u * d[1]];
        best = best.min((q[0] * q[0] + q[1] * q[1]).sqrt());
    }
    best
}

struct ScrewFrame {
    c: V3,
    e1: V3,
    e2: V3,
    w: V3,
    /// tau / kappa: height gained per radian of turn.
    ch: f64,
    /// The pitch, or 0 for a plain rotation.
    period: f64,
    dirs: [[f64; 2]; KD],
}

impl ScrewFrame {
    fn new(sc: &Screw) -> ScrewFrame {
        let w = sc.w;
        let seed = if w[0].abs() <= w[1].abs() && w[0].abs() <= w[2].abs() {
            [1.0, 0.0, 0.0]
        } else if w[1].abs() <= w[2].abs() {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let e1 = unit(cross(w, seed));
        let e2 = cross(w, e1);
        let ch = sc.tau / sc.kappa;
        ScrewFrame { c: sc.c, e1, e2, w, ch, period: std::f64::consts::TAU * ch.abs(), dirs: dop_dirs() }
    }

    fn local(&self, p: V3) -> V3 {
        let d = sub(p, self.c);
        [dot(d, self.e1), dot(d, self.e2), dot(d, self.w)]
    }

    /// The drawing of one triangle. Between its corners `r` and `h` are not linear, so the
    /// triangle is cut up (at most 32 pieces) and each piece's corners are padded by a proven
    /// bound on the difference: for a function with second derivatives up to `M` on a triangle
    /// inside a circle of radius `rho`, linear interpolation is off by at most `M rho^2 / 2`;
    /// here `M` is `1 / r` for `r` and `|ch| / r^2` for `h`, with the smallest `r` of the piece.
    fn invariant(&self, t: &[V3; 3], reach: Option<&([f64; 2], [f64; 2])>) -> Inv {
        let l = [self.local(t[0]), self.local(t[1]), self.local(t[2])];
        let flat = |t: &[V3; 3]| [[t[0][0], t[0][1]], [t[1][0], t[1][1]], [t[2][0], t[2][1]]];
        let rad = |p: &V3| (p[0] * p[0] + p[1] * p[1]).sqrt();
        let rmax = rad(&l[0]).max(rad(&l[1])).max(rad(&l[2]));
        let rmin = origin_to_tri(&flat(&l));
        let z = [l[0][2].min(l[1][2]).min(l[2][2]), l[0][2].max(l[1][2]).max(l[2][2])];
        let mut inv = Inv { dop: EMPTY_DOP, wild: true, r: [rmin, rmax], th: [0.0; 2], z, skip: false };
        if let Some((r, zz)) = reach {
            if rmin > r[1] || rmax < r[0] || z[0] > zz[1] || z[1] < zz[0] {
                inv.skip = true;
                return inv;
            }
        }
        if !(rmin > 1e-9 * (1.0 + rmax)) {
            return inv;
        }
        // Angles relative to the first corner: a triangle clear of the axis spans less than pi.
        let th_ref = l[0][1].atan2(l[0][0]);
        let angle = |p: &V3| {
            let mut d = p[1].atan2(p[0]) - th_ref;
            if d > std::f64::consts::PI {
                d -= std::f64::consts::TAU;
            } else if d <= -std::f64::consts::PI {
                d += std::f64::consts::TAU;
            }
            th_ref + d
        };
        let ths = [angle(&l[0]), angle(&l[1]), angle(&l[2])];
        inv.th = [ths[0].min(ths[1]).min(ths[2]), ths[0].max(ths[1]).max(ths[2])];
        let fine = 1e-3 * rmax;
        let mut stack: Vec<([V3; 3], u32)> = vec![(l, 0)];
        while let Some((p, depth)) = stack.pop() {
            let e = |a: usize, b: usize| ((p[a][0] - p[b][0]).powi(2) + (p[a][1] - p[b][1]).powi(2)).sqrt();
            let len = [e(0, 1), e(1, 2), e(2, 0)];
            let k = if len[0] >= len[1] && len[0] >= len[2] {
                0
            } else if len[1] >= len[2] {
                1
            } else {
                2
            };
            let rho2 = len[k] * len[k] / 3.0;
            let rm = origin_to_tri(&flat(&p)).max(rmin);
            let (dr, dh) = (0.5 * rho2 / rm, 0.5 * self.ch.abs() * rho2 / (rm * rm));
            if dr + dh > fine && depth < 5 {
                let (a, b, c) = (p[k], p[(k + 1) % 3], p[(k + 2) % 3]);
                let m = mid(a, b);
                stack.push(([a, m, c], depth + 1));
                stack.push(([m, b, c], depth + 1));
                continue;
            }
            // rounding in the corners themselves
            let (dr, dh) = (dr + 1e-12 * (1.0 + rmax), dh + 1e-12 * (1.0 + rmax + z[0].abs().max(z[1].abs())));
            for q in &p {
                let (r, h) = (rad(q), q[2] - self.ch * angle(q));
                for j in 0..KD {
                    let v = self.dirs[j][0] * r + self.dirs[j][1] * h;
                    let pad = self.dirs[j][0].abs() * dr + self.dirs[j][1].abs() * dh;
                    inv.dop[j][0] = inv.dop[j][0].min(v - pad);
                    inv.dop[j][1] = inv.dop[j][1].max(v + pad);
                }
            }
        }
        inv.wild = false;
        if self.period > 0.0 {
            let hj = KD / 2;
            if inv.dop[hj][1] - inv.dop[hj][0] >= self.period {
                inv.wild = true;
            } else {
                let turns = (inv.dop[hj][0] / self.period).floor();
                inv.dop = dop_shift(&inv.dop, -turns * self.period, &self.dirs);
            }
        }
        inv
    }
}

struct DopNode {
    dop: Dop,
    /// Leaf: `count` items from `start` in `order`. Inner: left child is the next node.
    start: u32,
    count: u32,
    right: u32,
}

/// The drawings of one mesh, in a tree.
struct DopTree {
    nodes: Vec<DopNode>,
    order: Vec<u32>,
    /// Triangles without a drawing.
    wild: Vec<u32>,
}

impl DopTree {
    fn build(inv: &[Inv]) -> DopTree {
        let mut items: Vec<u32> = (0..inv.len() as u32).filter(|&i| !inv[i as usize].wild && !inv[i as usize].skip).collect();
        let wild: Vec<u32> = (0..inv.len() as u32).filter(|&i| inv[i as usize].wild && !inv[i as usize].skip).collect();
        let mut nodes = Vec::new();
        if !items.is_empty() {
            Self::split(&mut items, 0, inv, &mut nodes);
        }
        DopTree { nodes, order: items, wild }
    }

    fn split(items: &mut [u32], offset: u32, inv: &[Inv], nodes: &mut Vec<DopNode>) -> u32 {
        let mut dop = EMPTY_DOP;
        for &i in items.iter() {
            dop_join(&mut dop, &inv[i as usize].dop);
        }
        let me = nodes.len() as u32;
        nodes.push(DopNode { dop, start: offset, count: items.len() as u32, right: 0 });
        if items.len() <= 4 {
            return me;
        }
        // Split across the direction in which the drawings spread most.
        let mut axis = 0;
        let mut spread = -1.0;
        for j in 0..KD {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &i in items.iter() {
                let c = inv[i as usize].dop[j][0] + inv[i as usize].dop[j][1];
                lo = lo.min(c);
                hi = hi.max(c);
            }
            if hi - lo > spread {
                spread = hi - lo;
                axis = j;
            }
        }
        let key = |i: &u32| inv[*i as usize].dop[axis][0] + inv[*i as usize].dop[axis][1];
        let half = items.len() / 2;
        items.select_nth_unstable_by(half, |a, b| key(a).total_cmp(&key(b)).then(a.cmp(b)));
        let (l, r) = items.split_at_mut(half);
        nodes[me as usize].count = 0;
        Self::split(l, offset, inv, nodes);
        let right = Self::split(r, offset + half as u32, inv, nodes);
        nodes[me as usize].right = right;
        me
    }

    fn query(&self, q: &Dop, inv: &[Inv], out: &mut Vec<u32>) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack: Vec<u32> = vec![0];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            if !dop_overlap(&n.dop, q) {
                continue;
            }
            if n.right == 0 {
                for &it in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    if dop_overlap(&inv[it as usize].dop, q) {
                        out.push(it);
                    }
                }
            } else {
                stack.push(n.right);
                stack.push(i + 1);
            }
        }
    }
}

/// The stretches of `[0, total]` in which two triangles are at the same height and the same
/// angle about the axis: outside them they cannot touch. Two faces that meet flush share an
/// angle (or a height) for one instant only and count as a hit once they have passed through
/// each other by `tol`, so each window is widened by the motion that takes ten times `tol`.
fn windows(a: &Inv, b: &Inv, sc: &Screw, total: f64, scale: f64, tol: f64, out: &mut Vec<[f64; 2]>) {
    out.clear();
    let (mut s0, mut s1) = (0.0f64, total);
    if sc.tau != 0.0 {
        // a.z + tau s must reach b.z
        let pad = 1e-9 * (1.0 + scale) + 10.0 * tol;
        let (x, y) = ((b.z[0] - a.z[1] - pad) / sc.tau, (b.z[1] - a.z[0] + pad) / sc.tau);
        s0 = s0.max(x.min(y));
        s1 = s1.min(x.max(y));
    }
    if !(s0 <= s1) {
        return;
    }
    if a.wild || b.wild || sc.kappa == 0.0 {
        out.push([s0, s1]);
        return;
    }
    // a.th + kappa s must meet b.th, modulo whole turns
    let pad = 1e-9 + 10.0 * tol / a.r[0].max(b.r[0]);
    let (lo, hi) = (b.th[0] - a.th[1] - pad, b.th[1] - a.th[0] + pad);
    let tau = std::f64::consts::TAU;
    if hi - lo >= tau {
        out.push([s0, s1]);
        return;
    }
    let k = sc.kappa;
    // turns m with [lo + m tau, hi + m tau] / k meeting [s0, s1]
    let (t0, t1) = if k > 0.0 { (k * s0, k * s1) } else { (k * s1, k * s0) };
    let m0 = ((t0 - hi) / tau).ceil() as i64;
    let m1 = ((t1 - lo) / tau).floor() as i64;
    let mut m = m0;
    while m <= m1 {
        let (x, y) = ((lo + m as f64 * tau) / k, (hi + m as f64 * tau) / k);
        let w = [x.min(y).max(s0), x.max(y).min(s1)];
        if w[0] <= w[1] {
            out.push(w);
        }
        m += 1;
    }
    out.sort_by(|p, q| p[0].total_cmp(&q[0]));
}

fn advance(part: &MeshIndex, others: &[&MeshIndex], sc: &Screw, total: f64, opts: &TravelOptions) -> Result<Travel, Unknown> {
    if sc.kappa == 0.0 {
        return advance_slabs(part, others, sc, total, opts);
    }
    check_inputs(part, others)?;
    let tol = opts.contact_tol;
    let done = |reached: f64, blocker: Option<Blocker>, start: bool| Travel {
        reached,
        requested: total,
        blocker,
        starts_overlapping: start,
        pose: sc.pose(reached),
        method: TravelMethod::ConservativeAdvancement,
        contact_tol: tol,
        overlap_at_stop: 0.0,
    };
    if let Some(b) = nested(part, others) {
        return Ok(done(0.0, Some(b), true));
    }
    if !(total > 0.0) {
        return Ok(done(0.0, None, false));
    }
    let frame = ScrewFrame::new(sc);
    // Where the part can get to: its distances from the axis, and its heights over the motion.
    let scale_len = diag(part) + others.iter().map(|o| diag(o)).fold(0.0, f64::max) + norm(sub(part.bounds().map_or(sc.c, |b| b.0), sc.c));
    let reach = {
        let (mut r, mut z) = ([f64::INFINITY, 0.0f64], [f64::INFINITY, f64::NEG_INFINITY]);
        for i in 0..part.len() as u32 {
            let t = part.tri(i);
            let l = [frame.local(t[0]), frame.local(t[1]), frame.local(t[2])];
            r[0] = r[0].min(origin_to_tri(&[[l[0][0], l[0][1]], [l[1][0], l[1][1]], [l[2][0], l[2][1]]]));
            for p in &l {
                r[1] = r[1].max((p[0] * p[0] + p[1] * p[1]).sqrt());
                z[0] = z[0].min(p[2]);
                z[1] = z[1].max(p[2]);
            }
        }
        let pad = 1e-9 * (1.0 + scale_len) + 10.0 * tol;
        let shift = sc.tau * total;
        ([r[0] - pad, r[1] + pad], [z[0] + shift.min(0.0) - pad, z[1] + shift.max(0.0) + pad])
    };
    let inv_of = |m: &MeshIndex| -> Vec<Inv> {
        let n = m.len();
        let threads = if opts.threads == 0 { std::thread::available_parallelism().map_or(1, |x| x.get()) } else { opts.threads }.min(n / 2048).max(1);
        let mut out = vec![Inv { dop: EMPTY_DOP, wild: false, r: [0.0; 2], th: [0.0; 2], z: [0.0; 2], skip: true }; n];
        let chunk = n.div_ceil(threads).max(1);
        std::thread::scope(|s| {
            for (k, part) in out.chunks_mut(chunk).enumerate() {
                let frame = &frame;
                let reach = &reach;
                s.spawn(move || {
                    for (j, o) in part.iter_mut().enumerate() {
                        *o = frame.invariant(&m.tri((k * chunk + j) as u32), Some(reach));
                    }
                });
            }
        });
        out
    };
    let inv_others: Vec<Vec<Inv>> = others.iter().map(|o| inv_of(o)).collect();
    let trees: Vec<DopTree> = inv_others.iter().map(|i| DopTree::build(i)).collect();
    // The earliest stop found so far, shared by the workers: later windows are not examined.
    let best_s = std::sync::atomic::AtomicU64::new(f64::INFINITY.to_bits());
    let chunk = 10f64.to_radians() / sc.kappa.abs();
    let found = par_best(part.len(), opts.threads, |range| {
        let mut best: Option<Cand> = None;
        let mut cands: Vec<u32> = Vec::new();
        let mut wins: Vec<[f64; 2]> = Vec::new();
        for ia in range {
            let a0 = part.tri(ia as u32);
            let ia_inv = frame.invariant(&a0, None);
            let radius = {
                let l = [frame.local(a0[0]), frame.local(a0[1]), frame.local(a0[2])];
                [(l[0][0] * l[0][0] + l[0][1] * l[0][1]).sqrt(), (l[1][0] * l[1][0] + l[1][1] * l[1][1]).sqrt(), (l[2][0] * l[2][0] + l[2][1] * l[2][1]).sqrt()]
            };
            for (mesh, o) in others.iter().enumerate() {
                let inv = &inv_others[mesh];
                cands.clear();
                if ia_inv.wild {
                    // only r says anything
                    cands.extend((0..inv.len() as u32).filter(|&i| !inv[i as usize].skip && inv[i as usize].r[0] <= ia_inv.r[1] && ia_inv.r[0] <= inv[i as usize].r[1]));
                } else {
                    if frame.period > 0.0 {
                        for k in [-1.0, 0.0, 1.0] {
                            trees[mesh].query(&dop_shift(&ia_inv.dop, k * frame.period, &frame.dirs), inv, &mut cands);
                        }
                        cands.sort_unstable();
                        cands.dedup();
                    } else {
                        trees[mesh].query(&ia_inv.dop, inv, &mut cands);
                    }
                    cands.extend(trees[mesh].wild.iter().copied().filter(|&i| inv[i as usize].r[0] <= ia_inv.r[1] && ia_inv.r[0] <= inv[i as usize].r[1]));
                }
                for &ib in &cands {
                    windows(&ia_inv, &inv[ib as usize], sc, total, scale_len, tol, &mut wins);
                    if wins.is_empty() {
                        continue;
                    }
                    let b = o.tri(ib);
                    let bb = crate::index::tri_box(&b);
                    'pair: for w in &wins {
                        let limit = f64::from_bits(best_s.load(std::sync::atomic::Ordering::Relaxed));
                        if w[0] > limit {
                            break;
                        }
                        // Pieces of at most 10 degrees of turn; a piece whose swept box misses
                        // the other triangle's box is passed over.
                        let pieces = (((w[1] - w[0]) / chunk).ceil() as usize).max(1);
                        for k in 0..pieces {
                            let c0 = w[0] + (w[1] - w[0]) * k as f64 / pieces as f64;
                            let c1 = if k + 1 == pieces { w[1] } else { w[0] + (w[1] - w[0]) * (k + 1) as f64 / pieces as f64 };
                            if c0 > f64::from_bits(best_s.load(std::sync::atomic::Ordering::Relaxed)) {
                                break 'pair;
                            }
                            let (p0, p1) = (sc.pose(c0), sc.pose(c1));
                            let sag = 1.0 - (0.5 * sc.kappa.abs() * (c1 - c0)).cos();
                            let mut lo = [f64::INFINITY; 3];
                            let mut hi = [f64::NEG_INFINITY; 3];
                            let mut pad = 0.0f64;
                            for v in 0..3 {
                                pad = pad.max(radius[v] * sag);
                                for p in [p0.apply(a0[v]), p1.apply(a0[v])] {
                                    for j in 0..3 {
                                        lo[j] = lo[j].min(p[j]);
                                        hi[j] = hi[j].max(p[j]);
                                    }
                                }
                            }
                            let pad = pad * (1.0 + 1e-9) + tol + 1e-9 * (1.0 + scale_len);
                            if (0..3).any(|j| lo[j] - pad > bb.1[j] || hi[j] + pad < bb.0[j]) {
                                continue;
                            }
                            let hit = match advance_pair(&a0, &b, sc, c0, c1, tol) {
                                Ca::Free => None,
                                Ca::Hit(t) => Some(Cand { t, mesh, ta: ia as u32, tb: ib, stalled: false, deep: false }),
                                Ca::Stalled(t) => Some(Cand { t, mesh, ta: ia as u32, tb: ib, stalled: true, deep: false }),
                            };
                            if let Some(c) = hit {
                                keep(&mut best, c);
                                best_s.fetch_min(c.t.max(0.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
                                break 'pair;
                            }
                        }
                    }
                }
            }
        }
        best
    });
    match found {
        None => Ok(done(total, None, false)),
        Some(c) if c.stalled => Err(Unknown::NotConverged(format!(
            "contact search did not converge after {MAX_STEPS} steps; the part moves at least {:.6} without hitting anything",
            if sc.tau == 0.0 { c.t.to_degrees() } else { c.t }
        ))),
        Some(c) => {
            let pose = sc.pose(c.t);
            let b = blocker(part, others, &c, &pose);
            let mut r = done(c.t, Some(b), c.t == 0.0);
            r.overlap_at_stop = tol;
            Ok(r)
        }
    }
}

/// The plain solver: the motion is cut into slabs and every triangle's swept box is looked up
/// in the others. Used when the motion has no turn; [`advance`] is the fast path.
fn advance_slabs(part: &MeshIndex, others: &[&MeshIndex], sc: &Screw, total: f64, opts: &TravelOptions) -> Result<Travel, Unknown> {
    check_inputs(part, others)?;
    let tol = opts.contact_tol;
    let done = |reached: f64, blocker: Option<Blocker>, start: bool| Travel {
        reached,
        requested: total,
        blocker,
        starts_overlapping: start,
        pose: sc.pose(reached),
        method: TravelMethod::ConservativeAdvancement,
        contact_tol: tol,
        overlap_at_stop: 0.0,
    };
    if let Some(b) = nested(part, others) {
        return Ok(done(0.0, Some(b), true));
    }
    if !(total > 0.0) {
        return Ok(done(0.0, None, false));
    }
    // Distance of every vertex from the axis: the radius of its circle.
    let radius: Vec<f64> = part
        .verts
        .iter()
        .map(|&p| {
            let r = sub(p, sc.c);
            norm(sub(r, scale(sc.w, dot(r, sc.w))))
        })
        .collect();
    let rmax = radius.iter().fold(0.0f64, |m, &r| m.max(r));
    // Slabs of at most 10 degrees of turn and a quarter of the part's size of travel.
    let by_turn = sc.kappa.abs() * total / 10f64.to_radians();
    let by_shift = (sc.tau * total + sc.kappa.abs() * total * rmax).abs() / (0.25 * diag(part));
    let slabs = (by_turn.max(by_shift).ceil() as usize).clamp(1, 100_000);
    let mut v0: Vec<V3> = part.verts.clone();
    let mut best: Option<Cand> = None;
    for k in 0..slabs {
        let s0 = total * k as f64 / slabs as f64;
        let s1 = total * (k + 1) as f64 / slabs as f64;
        let pose1 = sc.pose(s1);
        let v1: Vec<V3> = part.verts.iter().map(|&p| pose1.apply(p)).collect();
        // A vertex stays within its chord's box grown by the arc's sagitta.
        let half = 0.5 * sc.kappa.abs() * (s1 - s0);
        let sag = 1.0 - half.cos();
        let found = par_best(part.len(), opts.threads, |range| {
            let mut best: Option<Cand> = None;
            for ia in range {
                let t = part.tris[ia];
                let mut lo = [f64::INFINITY; 3];
                let mut hi = [f64::NEG_INFINITY; 3];
                let mut pad = 0.0f64;
                for &vi in &t {
                    pad = pad.max(radius[vi as usize] * sag);
                    for p in [v0[vi as usize], v1[vi as usize]] {
                        for j in 0..3 {
                            lo[j] = lo[j].min(p[j]);
                            hi[j] = hi[j].max(p[j]);
                        }
                    }
                }
                let pad = pad * (1.0 + 1e-9) + tol + 1e-9 * (1.0 + rmax);
                for j in 0..3 {
                    lo[j] -= pad;
                    hi[j] += pad;
                }
                let a0 = part.tri(ia as u32);
                for (mesh, o) in others.iter().enumerate() {
                    o.in_box(&(lo, hi), |ib| match advance_pair(&a0, &o.tri(ib), sc, s0, s1, tol) {
                        Ca::Free => {}
                        Ca::Hit(t) => keep(&mut best, Cand { t, mesh, ta: ia as u32, tb: ib, stalled: false, deep: false }),
                        Ca::Stalled(t) => keep(&mut best, Cand { t, mesh, ta: ia as u32, tb: ib, stalled: true, deep: false }),
                    });
                }
            }
            best
        });
        if let Some(c) = found {
            keep(&mut best, c);
            break;
        }
        v0 = v1;
    }
    match best {
        None => Ok(done(total, None, false)),
        Some(c) if c.stalled => Err(Unknown::NotConverged(format!(
            "contact search did not converge after {MAX_STEPS} steps; the part moves at least {:.6} without hitting anything",
            if sc.tau == 0.0 { c.t.to_degrees() } else { c.t }
        ))),
        Some(c) => {
            let pose = sc.pose(c.t);
            let b = blocker(part, others, &c, &pose);
            let mut r = done(c.t, Some(b), c.t == 0.0);
            r.overlap_at_stop = tol;
            Ok(r)
        }
    }
}
