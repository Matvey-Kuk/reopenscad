//! Test support: a tiny random generator, simple solids and independent
//! checks. Used by the unit tests and by the fuzz harness in `examples/`.
//! Not part of the kernel's API; real shapes live in the shapes crate.

use crate::boolean::{boolean, BoolError, Op};
use crate::mesh::{Mesh, SourceId};
use crate::predicates::{orient2d, orient3d};

/// SplitMix64: small, fast, reproducible.
#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    pub fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f()
    }
    /// Uniform integer in [0, n).
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn int(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
    pub fn unit(&mut self) -> [f64; 3] {
        loop {
            let v = [self.range(-1.0, 1.0), self.range(-1.0, 1.0), self.range(-1.0, 1.0)];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if l > 0.1 && l <= 1.0 {
                return [v[0] / l, v[1] / l, v[2] / l];
            }
        }
    }
}

/// Axis-aligned box.
pub fn cuboid(lo: [f64; 3], hi: [f64; 3], src: SourceId) -> Mesh {
    let v = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
    let verts = vec![
        v(0, 0, 0),
        v(1, 0, 0),
        v(1, 1, 0),
        v(0, 1, 0),
        v(0, 0, 1),
        v(1, 0, 1),
        v(1, 1, 1),
        v(0, 1, 1),
    ];
    let tris = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// Regular `n`-gon prism of radius `r`, from z = 0 to z = `h`.
pub fn prism(n: usize, r: f64, h: f64, src: SourceId) -> Mesh {
    let mut verts = Vec::with_capacity(2 * n);
    for z in [0.0, h] {
        for k in 0..n {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            verts.push([r * a.cos(), r * a.sin(), z]);
        }
    }
    let n32 = n as u32;
    let mut tris = Vec::new();
    for k in 1..n32 - 1 {
        tris.push([0, k + 1, k]);
        tris.push([n32, n32 + k, n32 + k + 1]);
    }
    for k in 0..n32 {
        let j = (k + 1) % n32;
        tris.push([k, j, n32 + j]);
        tris.push([k, n32 + j, n32 + k]);
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// Latitude-longitude sphere with `nu` segments around and `nv` rings.
pub fn sphere(r: f64, nu: usize, nv: usize, src: SourceId) -> Mesh {
    let mut verts = vec![[0.0, 0.0, -r]];
    for j in 1..nv {
        let phi = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * j as f64 / nv as f64;
        for i in 0..nu {
            let th = std::f64::consts::TAU * i as f64 / nu as f64;
            verts.push([r * phi.cos() * th.cos(), r * phi.cos() * th.sin(), r * phi.sin()]);
        }
    }
    verts.push([0.0, 0.0, r]);
    let top = (verts.len() - 1) as u32;
    let ring = |j: usize, i: usize| -> u32 { (1 + (j - 1) * nu + i % nu) as u32 };
    let mut tris = Vec::new();
    for i in 0..nu {
        tris.push([0, ring(1, i + 1), ring(1, i)]);
        tris.push([top, ring(nv - 1, i), ring(nv - 1, i + 1)]);
    }
    for j in 1..nv - 1 {
        for i in 0..nu {
            let (a, b, c, d) = (ring(j, i), ring(j, i + 1), ring(j + 1, i + 1), ring(j + 1, i));
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        }
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// Torus around the z axis: ring radius `big`, tube radius `small`.
pub fn torus(big: f64, small: f64, nu: usize, nv: usize, src: SourceId) -> Mesh {
    let mut verts = Vec::with_capacity(nu * nv);
    for i in 0..nu {
        let th = std::f64::consts::TAU * i as f64 / nu as f64;
        for j in 0..nv {
            let ph = std::f64::consts::TAU * j as f64 / nv as f64;
            let d = big + small * ph.cos();
            verts.push([d * th.cos(), d * th.sin(), small * ph.sin()]);
        }
    }
    let id = |i: usize, j: usize| -> u32 { ((i % nu) * nv + j % nv) as u32 };
    let mut tris = Vec::new();
    for i in 0..nu {
        for j in 0..nv {
            let (a, b, c, d) = (id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1));
            tris.push([a, b, c]);
            tris.push([a, c, d]);
        }
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// Convex hull of `n` random points in the unit ball, by exhaustive search.
/// Retries until the points are in general position.
pub fn blob(rng: &mut Rng, n: usize, src: SourceId) -> Mesh {
    'again: loop {
        let pts: Vec<[f64; 3]> = (0..n)
            .map(|_| {
                let d = rng.unit();
                let r = rng.range(0.5, 1.0);
                [d[0] * r, d[1] * r, d[2] * r]
            })
            .collect();
        let mut tris = Vec::new();
        for i in 0..n {
            for j in i + 1..n {
                for k in j + 1..n {
                    let (mut pos, mut neg) = (0, 0);
                    for l in 0..n {
                        if l == i || l == j || l == k {
                            continue;
                        }
                        match orient3d(&pts[i], &pts[j], &pts[k], &pts[l]) {
                            0 => continue 'again,
                            s if s > 0 => pos += 1,
                            _ => neg += 1,
                        }
                        if pos > 0 && neg > 0 {
                            break;
                        }
                    }
                    if pos == 0 {
                        tris.push([i as u32, j as u32, k as u32]);
                    } else if neg == 0 {
                        tris.push([i as u32, k as u32, j as u32]);
                    }
                }
            }
        }
        // Drop points that are not hull vertices.
        let mut map = vec![u32::MAX; n];
        let mut verts = Vec::new();
        for t in &mut tris {
            for v in t.iter_mut() {
                if map[*v as usize] == u32::MAX {
                    map[*v as usize] = verts.len() as u32;
                    verts.push(pts[*v as usize]);
                }
                *v = map[*v as usize];
            }
        }
        let src = vec![src; tris.len()];
        let m = Mesh { verts, tris, src };
        if m.validate().is_ok() {
            return m;
        }
    }
}

pub type Mat = [[f64; 3]; 3];

pub fn rotation(axis: [f64; 3], angle: f64) -> Mat {
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = axis;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

pub fn random_rotation(rng: &mut Rng) -> Mat {
    let axis = rng.unit();
    rotation(axis, rng.range(0.0, std::f64::consts::TAU))
}

/// `m * v + t` for every vertex.
pub fn transform(mesh: &Mesh, m: &Mat, t: [f64; 3]) -> Mesh {
    let mut out = mesh.clone();
    for v in &mut out.verts {
        let p = *v;
        for k in 0..3 {
            v[k] = normal(m[k][0] * p[0] + m[k][1] * p[1] + m[k][2] * p[2] + t[k]);
        }
    }
    out
}

/// A coordinate as the kernel takes it: a number smaller than the
/// smallest normal number becomes zero (see `mesh::supported`).
fn normal(x: f64) -> f64 {
    if x.is_normal() {
        x
    } else {
        0.0
    }
}

pub fn translate(mesh: &Mesh, t: [f64; 3]) -> Mesh {
    let mut out = mesh.clone();
    for v in &mut out.verts {
        for k in 0..3 {
            v[k] = normal(v[k] + t[k]);
        }
    }
    out
}

pub fn scale(mesh: &Mesh, s: [f64; 3]) -> Mesh {
    let mut out = mesh.clone();
    for v in &mut out.verts {
        for k in 0..3 {
            v[k] = normal(v[k] * s[k]);
        }
    }
    out
}

/// Whether `p` is farther than `d` from every triangle of the mesh (in
/// floating point; `d` is far above its rounding).
pub fn clear_of(mesh: &Mesh, p: &[f64; 3], d: f64) -> bool {
    let sub = |a: &[f64; 3], b: &[f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    (0..mesh.tris.len()).all(|ti| {
        let [a, b, c] = mesh.tri(ti);
        // Closest point of the triangle to p (Ericson's regions).
        let (ab, ac, ap) = (sub(&b, &a), sub(&c, &a), sub(p, &a));
        let (d1, d2) = (dot(&ab, &ap), dot(&ac, &ap));
        let at = |u: f64, v: f64| [a[0] + ab[0] * u + ac[0] * v, a[1] + ab[1] * u + ac[1] * v, a[2] + ab[2] * u + ac[2] * v];
        let bp = sub(p, &b);
        let (d3, d4) = (dot(&ab, &bp), dot(&ac, &bp));
        let cp = sub(p, &c);
        let (d5, d6) = (dot(&ab, &cp), dot(&ac, &cp));
        let (vc, vb, va) = (d1 * d4 - d3 * d2, d5 * d2 - d1 * d6, d3 * d6 - d5 * d4);
        let q = if d1 <= 0.0 && d2 <= 0.0 {
            a
        } else if d3 >= 0.0 && d4 <= d3 {
            b
        } else if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            at(d1 / (d1 - d3), 0.0)
        } else if d6 >= 0.0 && d5 <= d6 {
            c
        } else if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            at(0.0, d2 / (d2 - d6))
        } else if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
            at(1.0 - w, w)
        } else {
            let denom = 1.0 / (va + vb + vc);
            at(vb * denom, vc * denom)
        };
        let e = sub(p, &q);
        // (Lengths in units of d, so that nothing under- or overflows.)
        let e = [e[0] / d, e[1] / d, e[2] / d];
        !(dot(&e, &e) <= 1.0)
    })
}

/// Where a point is relative to a closed mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    Inside,
    Outside,
    /// On the surface, or the test could not avoid a degenerate ray.
    Unclear,
}

/// Exact point-in-solid test, written independently of the kernel's ray
/// casting: brute force over all triangles using only `orient3d`.
pub fn locate(mesh: &Mesh, p: [f64; 3]) -> Where {
    let Some((lo, hi)) = mesh.bounds() else { return Where::Outside };
    let reach = (0..3).fold(0.0f64, |m, k| m.max((hi[k] - lo[k]).abs()).max((p[k] - lo[k]).abs()).max((p[k] - hi[k]).abs()));
    let dirs = [[0.371, 0.523, 0.767], [-0.613, 0.291, 0.734], [0.433, -0.817, 0.381], [0.123, 0.456, -0.881]];
    'dir: for d in dirs {
        let far = 4.0 * reach + 1.0;
        let q = [p[0] + d[0] * far, p[1] + d[1] * far, p[2] + d[2] * far];
        let mut wind = 0i32;
        for ti in 0..mesh.tris.len() {
            let [a, b, c] = mesh.tri(ti);
            let sp = orient3d(&a, &b, &c, &p);
            let sq = orient3d(&a, &b, &c, &q);
            if sp == 0 {
                // In the triangle's plane: on the surface if inside it.
                let e = [orient3d(&a, &b, &q, &p), orient3d(&b, &c, &q, &p), orient3d(&c, &a, &q, &p)];
                if sq == 0 {
                    continue 'dir;
                }
                if e.iter().all(|&x| x >= 0) || e.iter().all(|&x| x <= 0) {
                    return Where::Unclear;
                }
                continue;
            }
            if sq == 0 {
                continue 'dir;
            }
            if sp == sq {
                continue;
            }
            let e = [orient3d(&p, &q, &a, &b), orient3d(&p, &q, &b, &c), orient3d(&p, &q, &c, &a)];
            let pos = e.iter().any(|&x| x > 0);
            let neg = e.iter().any(|&x| x < 0);
            if pos && neg {
                continue;
            }
            if e.contains(&0) {
                continue 'dir;
            }
            // p outside (sp > 0) going in: -1; p inside going out: +1.
            wind += if sp < 0 { 1 } else { -1 };
        }
        return if wind != 0 { Where::Inside } else { Where::Outside };
    }
    Where::Unclear
}

/// The three results for one pair and the measurements checked on them.
pub struct PairReport {
    pub union: Mesh,
    pub inter: Mesh,
    pub diff: Mesh,
    /// |vol(A) + vol(B) − vol(A∪B) − vol(A∩B)|
    pub err_sum: f64,
    /// |vol(A−B) − (vol(A) − vol(A∩B))|
    pub err_diff: f64,
    /// Allowed error: what rounding of vertices and of the volume sums can cause.
    pub tol: f64,
}

#[derive(Debug)]
pub enum PairFailure {
    Bool(Op, BoolError),
    Invalid(Op, String),
    Volume { what: &'static str, err: f64, tol: f64 },
    Membership { point: [f64; 3], op: Op, expected: bool },
    /// Moving a valid solid (operand `a`) gave an error or an invalid solid.
    Moved(String),
    /// A result crosses or folds onto itself though the operands did not.
    Defect(Op, String),
    /// An operation took far too long or gave far too many triangles.
    Blowup(String),
    /// Cutting a solid in two and joining the halves did not give it back.
    Rejoin(String),
    /// A design whose result is known in advance did not give it.
    Design(String),
}

/// Volume tolerance for results built from `a` and `b`.
///
/// A new vertex is at most half a unit in the last place from its exact
/// position, so a face can sweep at most `area × ulp(size)`; the volume sums
/// themselves carry a relative error of a few ulps of `size³` per term. The
/// factor leaves two orders of magnitude of headroom over that bound.
pub fn volume_tolerance(a: &Mesh, b: &Mesh) -> f64 {
    let mut size = 0.0f64;
    for m in [a, b] {
        if let Some((lo, hi)) = m.bounds() {
            for k in 0..3 {
                size = size.max(lo[k].abs()).max(hi[k].abs());
            }
        }
    }
    // And a vertex may be moved by the welding tolerance before the
    // operation (see `weld`): a face then sweeps up to its area times that.
    64.0 * f64::EPSILON * ((a.area() + b.area()) * size + size * size * size) + pair_tolerance(a, b) * (a.area() + b.area())
}

/// The kernel's tolerance for a pair of solids, as a length.
pub fn pair_tolerance(a: &Mesh, b: &Mesh) -> f64 {
    match (a.bounds(), b.bounds()) {
        (Some(x), Some(y)) => crate::tolerance(&x, &y),
        (Some(x), None) | (None, Some(x)) => crate::tolerance(&x, &x),
        _ => 0.0,
    }
}

/// Runs the three operations on a pair and checks validity and the volume
/// identities.
pub fn check_pair(a: &Mesh, b: &Mesh) -> Result<PairReport, PairFailure> {
    let run = |op: Op| -> Result<Mesh, PairFailure> {
        let m = boolean(a, b, op).map_err(|e| PairFailure::Bool(op, e))?;
        m.validate().map_err(|e| PairFailure::Invalid(op, e.to_string()))?;
        Ok(m)
    };
    let union = run(Op::Union)?;
    let inter = run(Op::Intersection)?;
    let diff = run(Op::Difference)?;
    let (va, vb) = (a.volume(), b.volume());
    let (vu, vi, vd) = (union.volume(), inter.volume(), diff.volume());
    let tol = volume_tolerance(a, b);
    let err_sum = (va + vb - vu - vi).abs();
    let err_diff = (vd - (va - vi)).abs();
    if !(err_sum <= tol) {
        return Err(PairFailure::Volume { what: "vol(A)+vol(B) = vol(A∪B)+vol(A∩B)", err: err_sum, tol });
    }
    if !(err_diff <= tol) {
        return Err(PairFailure::Volume { what: "vol(A−B) = vol(A)−vol(A∩B)", err: err_diff, tol });
    }
    Ok(PairReport { union, inter, diff, err_sum, err_diff, tol })
}

/// Compares point membership of the results with that of the inputs at
/// `n` random points. Points on or indistinguishably near a surface are
/// skipped. Returns the number of points compared.
pub fn check_membership(a: &Mesh, b: &Mesh, r: &PairReport, rng: &mut Rng, n: usize) -> Result<usize, PairFailure> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for m in [a, b] {
        if let Some((l, h)) = m.bounds() {
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(h[k]);
            }
        }
    }
    let size = (0..3).fold(0.0f64, |m, k| m.max(hi[k] - lo[k]));
    let accuracy = 2.0 * (crate::tidy_tolerance(a).max(crate::tidy_tolerance(b))) + 2.0 * pair_tolerance(a, b);
    let results = [&r.union, &r.inter, &r.diff];
    let mut compared = 0;
    for i in 0..n {
        // Half the points anywhere in the box, half close to a vertex of a
        // result (where the two surfaces meet, more often than not), at
        // distances from a thousandth to a billionth of the size.
        let near = results[i % 3];
        let p = if i % 2 == 1 && !near.verts.is_empty() {
            let v = near.verts[rng.below(near.verts.len() as u64) as usize];
            let (d, far) = (rng.unit(), size * 10f64.powi(-(rng.int(3, 9) as i32)));
            [v[0] + d[0] * far, v[1] + d[1] * far, v[2] + d[2] * far]
        } else {
            [rng.range(lo[0], hi[0]), rng.range(lo[1], hi[1]), rng.range(lo[2], hi[2])]
        };
        let (wa, wb) = (locate(a, p), locate(b, p));
        if wa == Where::Unclear || wb == Where::Unclear {
            continue;
        }
        // The kernel places a surface to within its stated accuracy and no
        // better (new vertices are rounded, and tidying may move a face by
        // `tidy_tolerance`): a point closer than that to a surface of an
        // operand counts as on it.
        if !clear_of(a, &p, accuracy) || !clear_of(b, &p, accuracy) {
            continue;
        }
        let (ia, ib) = (wa == Where::Inside, wb == Where::Inside);
        for (op, mesh, expected) in [
            (Op::Union, &r.union, ia || ib),
            (Op::Intersection, &r.inter, ia && ib),
            (Op::Difference, &r.diff, ia && !ib),
        ] {
            match locate(mesh, p) {
                Where::Unclear => {}
                w => {
                    if (w == Where::Inside) != expected {
                        return Err(PairFailure::Membership { point: p, op, expected });
                    }
                }
            }
        }
        compared += 1;
    }
    Ok(compared)
}

// ---------------------------------------------------------------------------
// Fuzzing

/// A random solid of size about one, at the origin.
pub fn random_shape(rng: &mut Rng, src: SourceId) -> Mesh {
    match rng.below(5) {
        0 => {
            let h = [rng.range(0.15, 0.75), rng.range(0.15, 0.75), rng.range(0.15, 0.75)];
            cuboid([-h[0], -h[1], -h[2]], h, src)
        }
        1 => {
            let h = rng.range(0.3, 1.5);
            translate(&prism(rng.int(3, 12) as usize, rng.range(0.3, 0.8), h, src), [0.0, 0.0, -0.5 * h])
        }
        2 => sphere(rng.range(0.3, 0.8), rng.int(5, 20) as usize, rng.int(3, 10) as usize, src),
        3 => {
            let big = rng.range(0.4, 0.8);
            torus(big, rng.range(0.1, 0.9) * big, rng.int(5, 16) as usize, rng.int(4, 10) as usize, src)
        }
        _ => {
            let n = rng.int(5, 18) as usize;
            scale(&blob(rng, n, src), [0.8; 3])
        }
    }
}

fn quarter_turn(rng: &mut Rng) -> Mat {
    let mut m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..rng.below(4) {
        let axis = rng.below(3) as usize;
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        // Exact 90° rotation: swap two rows, negate one.
        let (ri, rj) = (m[i], m[j]);
        m[i] = [-rj[0], -rj[1], -rj[2]];
        m[j] = ri;
    }
    m
}

/// Random pose: free rotation, quarter turns, or none; free or snapped offset.
pub fn random_pose(rng: &mut Rng, mesh: &Mesh, spread: f64) -> Mesh {
    let m = match rng.below(4) {
        0 | 1 => random_rotation(rng),
        2 => quarter_turn(rng),
        _ => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    let mut t = [rng.range(-spread, spread), rng.range(-spread, spread), rng.range(-spread, spread)];
    if rng.below(3) == 0 {
        for c in &mut t {
            *c = (*c * 4.0).round() / 4.0;
        }
    }
    transform(mesh, &m, t)
}

/// A tiny amount: a few units in the last place of 1, or 1e-9 .. 1e-15.
fn tiny(rng: &mut Rng) -> f64 {
    let s = if rng.below(2) == 0 { 1.0 } else { -1.0 };
    if rng.below(2) == 0 {
        s * rng.int(1, 4) as f64 * f64::EPSILON
    } else {
        s * 10f64.powi(-(rng.int(9, 15) as i32))
    }
}

/// Moves a solid by an amount far below any design tolerance, so its faces
/// nearly coincide with the original's.
pub fn nudge(rng: &mut Rng, mesh: &Mesh) -> Mesh {
    match rng.below(5) {
        0 => {
            let mut t = [0.0; 3];
            for c in &mut t {
                if rng.below(3) != 0 {
                    *c = tiny(rng);
                }
            }
            translate(mesh, t)
        }
        1 => scale(mesh, [1.0 + tiny(rng), 1.0 + tiny(rng), 1.0 + tiny(rng)]),
        2 => transform(mesh, &rotation(rng.unit(), tiny(rng)), [0.0; 3]),
        3 => {
            // Every coordinate moves by up to two units in its last place.
            let mut out = mesh.clone();
            for v in &mut out.verts {
                for c in v.iter_mut() {
                    for _ in 0..rng.below(3) {
                        // The next number the kernel works with: zero's
                        // neighbours are the smallest normal numbers.
                        let up = rng.below(2) == 0;
                        let next = if up { c.next_up() } else { c.next_down() };
                        *c = if next == 0.0 || next.is_normal() {
                            next + 0.0
                        } else if *c == 0.0 {
                            if up { f64::MIN_POSITIVE } else { -f64::MIN_POSITIVE }
                        } else {
                            0.0
                        };
                    }
                }
            }
            out
        }
        _ => transform(mesh, &rotation(rng.unit(), tiny(rng)), [tiny(rng), tiny(rng), tiny(rng)]),
    }
}

fn grid_box(rng: &mut Rng, src: SourceId, n: i64) -> Mesh {
    let mut lo = [0.0; 3];
    let mut hi = [0.0; 3];
    for k in 0..3 {
        let a = rng.int(0, n - 1);
        let b = rng.int(a + 1, n);
        lo[k] = a as f64;
        hi[k] = b as f64;
    }
    cuboid(lo, hi, src)
}

/// One pair of operands and the family it was drawn from.
pub fn random_pair(rng: &mut Rng) -> (&'static str, Mesh, Mesh) {
    let valid = |a: &Mesh, b: &Mesh| a.validate().is_ok() && b.validate().is_ok();
    match rng.below(100) {
        0..=5 => {
            // Any pair, far from the origin and at another size: both
            // operands scaled and shifted alike.
            let (_, a, b) = basic_pair(rng);
            let s = 10f64.powi(match rng.below(4) {
                0 => rng.int(-60, 60) as i32,
                _ => rng.int(-6, 6) as i32,
            });
            let far = s * 10f64.powi(rng.int(0, 9) as i32);
            let t = [rng.range(-far, far), rng.range(-far, far), rng.range(-far, far)];
            let (a2, b2) = (translate(&scale(&a, [s; 3]), t), translate(&scale(&b, [s; 3]), t));
            // Far out, rounding may press a thin triangle flat.
            if valid(&a2, &b2) {
                ("scaled", a2, b2)
            } else {
                ("random", a, b)
            }
        }
        6..=8 => {
            // Operands of very different sizes.
            let a = random_shape(rng, 1);
            let a = random_pose(rng, &a, 0.3);
            let s = 10f64.powi(-(rng.int(3, 9) as i32));
            let b = random_shape(rng, 2);
            let at = a.verts[rng.below(a.verts.len() as u64) as usize];
            let b = translate(&scale(&random_pose(rng, &b, 0.0), [s; 3]), at);
            if valid(&a, &b) {
                ("mixed-size", a, b)
            } else {
                ("random", a, random_shape(rng, 2))
            }
        }
        9..=14 => {
            // Operands made of several bodies: apart, touching, or one
            // inside a hollow of another.
            let a = several(rng, 1);
            let b = if rng.below(2) == 0 { several(rng, 2) } else { let s = random_shape(rng, 2); random_pose(rng, &s, 1.0) };
            ("several-bodies", a, b)
        }
        _ => basic_pair(rng),
    }
}

/// Two solids that coincide in faces, edges or vertices by design, with
/// the coordinates of one (or both) computed along another path, as
/// designs do: moved there and back, turned and turned back, `a - (a -
/// x)`, `x * k / k`, sums taken in another order; or set a few units in
/// the last place (1 to 64) off, as a whole or vertex by vertex.
fn same_by_design(rng: &mut Rng) -> (Mesh, Mesh) {
    let a = match rng.below(3) {
        0 => grid_box(rng, 1, 3),
        _ => {
            let s = random_shape(rng, 1);
            random_pose(rng, &s, 0.5)
        }
    };
    let (lo, hi) = a.bounds().unwrap_or(([0.0; 3], [1.0; 3]));
    let mut b = match rng.below(5) {
        // The same solid.
        0 => a.clone(),
        // The same, one bounding box further along an axis: boxes then
        // stand face to face.
        1 => {
            let k = rng.below(3) as usize;
            let mut t = [0.0; 3];
            t[k] = hi[k] - lo[k];
            translate(&a, t)
        }
        // Another solid with a vertex at one of the first's.
        2 => {
            let s = random_shape(rng, 2);
            let s = random_pose(rng, &s, 0.0);
            let (p, q) = (a.verts[rng.below(a.verts.len() as u64) as usize], s.verts[rng.below(s.verts.len() as u64) as usize]);
            translate(&s, [p[0] - q[0], p[1] - q[1], p[2] - q[2]])
        }
        // A box standing on, or sunk into, the first's bounding box.
        3 => {
            let k = rng.below(3) as usize;
            let (mut l, mut h) = (lo, hi);
            for j in 0..3 {
                if j != k {
                    let w = hi[j] - lo[j];
                    l[j] = lo[j] + w * (rng.int(0, 2) as f64) / 4.0;
                    h[j] = hi[j] - w * (rng.int(0, 2) as f64) / 4.0;
                }
            }
            l[k] = if rng.below(2) == 0 { hi[k] } else { lo[k] + (hi[k] - lo[k]) / 2.0 };
            h[k] = hi[k] + (hi[k] - lo[k]) / 2.0;
            cuboid(l, h, 2)
        }
        // A grid box (shares planes, edges and corners with a grid box).
        _ => grid_box(rng, 2, 3),
    };
    for s in &mut b.src {
        *s = 2;
    }
    let ulps = |x: f64, k: i64| -> f64 {
        let mut x = x;
        for _ in 0..k.unsigned_abs() {
            let next = if k > 0 { x.next_up() } else { x.next_down() };
            if next == 0.0 || next.is_normal() {
                x = next + 0.0;
            }
        }
        x
    };
    let path = |rng: &mut Rng, m: &Mesh| -> Mesh {
        let size = 1.0 + rng.range(0.0, 100.0);
        match rng.below(8) {
            // There and back.
            0 => {
                let t = [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
                translate(&translate(m, t), [-t[0], -t[1], -t[2]])
            }
            // Turned and turned back.
            1 => {
                let (axis, angle) = (rng.unit(), rng.range(-3.0, 3.0));
                transform(&transform(m, &rotation(axis, angle), [0.0; 3]), &rotation(axis, -angle), [0.0; 3])
            }
            // a - (a - x)
            2 => {
                let c = [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
                let mut out = m.clone();
                for v in &mut out.verts {
                    for k in 0..3 {
                        v[k] = normal(c[k] - (c[k] - v[k]));
                    }
                }
                out
            }
            // x * k / k
            3 => {
                let c = rng.range(0.1, 10.0);
                let mut out = m.clone();
                for v in &mut out.verts {
                    for x in v.iter_mut() {
                        *x = normal(*x * c / c);
                    }
                }
                out
            }
            // Sums in another order: by u, by w, back by u + w.
            4 => {
                let u = [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
                let w = [rng.range(-size, size), rng.range(-size, size), rng.range(-size, size)];
                translate(&translate(&translate(m, u), w), [-(u[0] + w[0]), -(u[1] + w[1]), -(u[2] + w[2])])
            }
            // A few units in the last place along each axis, as a whole.
            5 => {
                let k = [rng.int(-64, 64), rng.int(-64, 64), rng.int(-64, 64)];
                let mut out = m.clone();
                for v in &mut out.verts {
                    for j in 0..3 {
                        v[j] = ulps(v[j], k[j]);
                    }
                }
                out
            }
            // A few units in the last place, each coordinate its own.
            6 => {
                let most = [1, 2, 4, 16, 64][rng.below(5) as usize];
                let mut out = m.clone();
                for v in &mut out.verts {
                    for x in v.iter_mut() {
                        *x = ulps(*x, rng.int(-most, most));
                    }
                }
                out
            }
            // Turned a quarter, four times.
            _ => {
                let r = rotation([0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2);
                let mut out = m.clone();
                for _ in 0..4 {
                    out = transform(&out, &r, [0.0; 3]);
                }
                out
            }
        }
    };
    let b = path(rng, &b);
    let a = if rng.below(3) == 0 { path(rng, &a) } else { a };
    if rng.below(2) == 0 {
        (a, b)
    } else {
        (b, a)
    }
}

/// A solid of two or three bodies in one mesh.
fn several(rng: &mut Rng, src: SourceId) -> Mesh {
    let join = |a: &Mesh, b: &Mesh| -> Mesh {
        let n = a.verts.len() as u32;
        let mut m = a.clone();
        m.verts.extend_from_slice(&b.verts);
        m.tris.extend(b.tris.iter().map(|t| t.map(|v| v + n)));
        m.src.extend_from_slice(&b.src);
        m
    };
    match rng.below(4) {
        0 => {
            // Boxes on a grid that touch in a face, an edge or a corner, or
            // stand apart.
            let a = cuboid([0.0; 3], [1.0; 3], src);
            let d = [rng.int(-1, 1) as f64, rng.int(-1, 1) as f64, rng.int(1, 2) as f64];
            let b = cuboid(d, [d[0] + 1.0, d[1] + 1.0, d[2] + 1.0], src);
            let m = join(&a, &b);
            if rng.below(2) == 0 {
                transform(&m, &random_rotation(rng), [rng.range(-0.5, 0.5); 3])
            } else {
                m
            }
        }
        1 => {
            // A hollow solid: an outer skin and an inner one, reversed.
            let outer = match rng.below(3) {
                0 => cuboid([-0.7, -0.5, -0.6], [0.7, 0.5, 0.6], src),
                1 => sphere(rng.range(0.4, 0.8), rng.int(5, 16) as usize, rng.int(3, 8) as usize, src),
                _ => translate(&prism(rng.int(3, 12) as usize, 0.7, 1.0, src), [0.0, 0.0, -0.5]),
            };
            let mut inner = scale(&outer, [rng.range(0.3, 0.6); 3]);
            for t in &mut inner.tris {
                t.swap(1, 2);
            }
            let m = join(&outer, &inner);
            random_pose(rng, &m, 0.3)
        }
        2 => {
            // A hollow solid with another body inside the hollow.
            let outer = cuboid([-1.0; 3], [1.0; 3], src);
            let mut inner = cuboid([-0.75; 3], [0.75; 3], src);
            for t in &mut inner.tris {
                t.swap(1, 2);
            }
            let core = scale(&random_shape(rng, src), [0.4; 3]);
            random_pose(rng, &join(&join(&outer, &inner), &core), 0.3)
        }
        _ => {
            // Two or three bodies apart.
            let mut m = random_shape(rng, src);
            for k in 1..rng.int(2, 3) {
                let s = random_shape(rng, src);
                m = join(&m, &translate(&random_pose(rng, &s, 0.0), [3.5 * k as f64, 0.0, 0.0]));
            }
            random_pose(rng, &m, 0.3)
        }
    }
}

/// The families of single pairs that every run draws most of its pairs
/// from.
fn basic_pair(rng: &mut Rng) -> (&'static str, Mesh, Mesh) {
    match rng.below(100) {
        0..=29 => {
            let a = random_shape(rng, 1);
            let b = random_shape(rng, 2);
            ("random", random_pose(rng, &a, 0.3), random_pose(rng, &b, 0.7))
        }
        30..=44 => ("grid", grid_box(rng, 1, 3), grid_box(rng, 2, 3)),
        45..=54 => {
            // Touching and coincident boxes at coordinates that are not
            // exactly representable.
            let (a, b) = (grid_box(rng, 1, 3), grid_box(rng, 2, 3));
            let m = random_rotation(rng);
            let t = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
            let s = [rng.range(0.1, 3.0); 3];
            ("grid-rotated", transform(&scale(&a, s), &m, t), transform(&scale(&b, s), &m, t))
        }
        55..=69 => {
            let a = if rng.below(2) == 0 { grid_box(rng, 1, 3) } else { let s = random_shape(rng, 1); random_pose(rng, &s, 0.5) };
            let mut b = nudge(rng, &a);
            for s in &mut b.src {
                *s = 2;
            }
            if rng.below(2) == 0 {
                ("near", a, b)
            } else {
                ("near", b, a)
            }
        }
        70..=74 => {
            let s = random_shape(rng, 1);
            let a = random_pose(rng, &s, 0.5);
            let mut b = a.clone();
            for s in &mut b.src {
                *s = 2;
            }
            ("same", a, b)
        }
        75..=86 => {
            // One solid inside or against another, flush on some faces.
            let a = grid_box(rng, 1, 4);
            let (lo, hi) = a.bounds().unwrap();
            let mut blo = [0.0; 3];
            let mut bhi = [0.0; 3];
            for k in 0..3 {
                let w = hi[k] - lo[k];
                match rng.below(5) {
                    0 => (blo[k], bhi[k]) = (lo[k], hi[k]),
                    1 => (blo[k], bhi[k]) = (lo[k], lo[k] + w * rng.range(0.2, 0.8)),
                    2 => (blo[k], bhi[k]) = (lo[k] + w * rng.range(0.2, 0.8), hi[k]),
                    3 => (blo[k], bhi[k]) = (hi[k], hi[k] + rng.range(0.2, 1.0)),
                    _ => (blo[k], bhi[k]) = (lo[k] + w * 0.25, lo[k] + w * 0.75),
                }
            }
            let b = match rng.below(3) {
                0 => {
                    // A prism standing in the box, flush with its top.
                    let h = bhi[2] - blo[2];
                    let p = prism(rng.int(3, 16) as usize, 0.4 * (bhi[0] - blo[0]).min(bhi[1] - blo[1]), h, 2);
                    translate(&p, [0.5 * (blo[0] + bhi[0]), 0.5 * (blo[1] + bhi[1]), blo[2]])
                }
                _ => cuboid(blo, bhi, 2),
            };
            if rng.below(3) == 0 {
                let m = random_rotation(rng);
                let t = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
                ("flush", transform(&a, &m, t), transform(&b, &m, t))
            } else {
                ("flush", a, b)
            }
        }
        87..=92 => {
            // A round solid resting exactly on a face, an edge or a corner.
            let a = cuboid([-1.0; 3], [1.0, 1.0, 0.0], 1);
            let r = [0.25, 0.5, 1.0][rng.below(3) as usize];
            let s = if rng.below(2) == 0 {
                sphere(r, rng.int(4, 12) as usize * 2, rng.int(2, 6) as usize * 2, 2)
            } else {
                translate(&prism(rng.int(3, 12) as usize, r, 2.0 * r, 2), [0.0, 0.0, -r])
            };
            let at = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, -1.0]][rng.below(4) as usize];
            let z = [r, 0.0, -r][rng.below(3) as usize];
            ("resting", a, translate(&s, [at[0], at[1], z]))
        }
        _ => {
            // Shapes sharing one vertex position or one whole triangle.
            let a = random_shape(rng, 1);
            let b = random_shape(rng, 2);
            let a = random_pose(rng, &a, 0.3);
            let b = random_pose(rng, &b, 0.3);
            let va = a.verts[rng.below(a.verts.len() as u64) as usize];
            let vb = b.verts[rng.below(b.verts.len() as u64) as usize];
            // Not exactly representable in general; snap the chosen vertex.
            let mut b = translate(&b, [va[0] - vb[0], va[1] - vb[1], va[2] - vb[2]]);
            let moved = [vb[0] + (va[0] - vb[0]), vb[1] + (va[1] - vb[1]), vb[2] + (va[2] - vb[2])];
            for v in &mut b.verts {
                if *v == moved {
                    *v = va;
                }
            }
            if b.validate().is_err() {
                return ("random", a, random_pose(rng, &random_shape(&mut rng.clone(), 2), 0.5));
            }
            ("shared-vertex", a, b)
        }
    }
}

/// Totals collected over a fuzz run.
#[derive(Default, Clone, Debug)]
pub struct FuzzStats {
    pub pairs: u64,
    pub chain_pairs: u64,
    pub membership_points: u64,
    /// Largest observed volume error divided by its tolerance.
    pub worst_ratio: f64,
    pub by_family: std::collections::BTreeMap<&'static str, u64>,
    /// (seconds, case seed, family, input triangles) of the slowest pair.
    pub slowest: (f64, u64, &'static str, usize),
    pub seconds: f64,
    pub out_tris: u64,
    pub in_tris: u64,
    pub longest_chain: u64,
    /// Whole solids moved inside chains.
    pub moved: u64,
    /// Pairs the kernel refused as nearly coincident over a large area.
    pub refused: u64,
    /// Solids cut in two and joined again, and the largest number of
    /// triangles such a result had relative to the solid before the cut.
    pub rejoined: u64,
    pub worst_rejoin: f64,
    /// Results checked for crossing or folding onto themselves.
    pub checked_clean: u64,
    /// Pairs with faces of the two operands within rounding of each other
    /// without coinciding; and all pairs left out of the check for that
    /// reason (these, and the pairs after them in a chain).
    pub near_miss: u64,
    /// Pairs refused because a result would pass through itself.
    pub crossing_refused: u64,
    /// Pairs refused because an operand passes through itself.
    pub unclean_refused: u64,
    pub refused_by_family: std::collections::BTreeMap<&'static str, u64>,
    pub unsound: u64,
    /// Chains ended because such a solid took too long or grew too large.
    pub overgrown: u64,
    /// The most output triangles per input triangle of any pair.
    pub worst_growth: f64,
    /// Designs whose result is known in advance (`fuzz_design`), their
    /// operations, and the operations among them that were refused.
    pub designs: u64,
    pub design_ops: u64,
    pub design_refused: u64,
    pub designs_by_kind: std::collections::BTreeMap<&'static str, u64>,
}

impl FuzzStats {
    pub fn merge(&mut self, o: &FuzzStats) {
        self.pairs += o.pairs;
        self.chain_pairs += o.chain_pairs;
        self.membership_points += o.membership_points;
        self.worst_ratio = self.worst_ratio.max(o.worst_ratio);
        for (k, v) in &o.by_family {
            *self.by_family.entry(k).or_default() += v;
        }
        if o.slowest.0 > self.slowest.0 {
            self.slowest = o.slowest;
        }
        self.seconds += o.seconds;
        self.out_tris += o.out_tris;
        self.in_tris += o.in_tris;
        self.longest_chain = self.longest_chain.max(o.longest_chain);
        self.moved += o.moved;
        self.refused += o.refused;
        self.rejoined += o.rejoined;
        self.worst_rejoin = self.worst_rejoin.max(o.worst_rejoin);
        self.checked_clean += o.checked_clean;
        self.near_miss += o.near_miss;
        self.crossing_refused += o.crossing_refused;
        self.unclean_refused += o.unclean_refused;
        for (k, v) in &o.refused_by_family {
            *self.refused_by_family.entry(k).or_default() += v;
        }
        self.unsound += o.unsound;
        self.overgrown += o.overgrown;
        self.worst_growth = self.worst_growth.max(o.worst_growth);
        self.designs += o.designs;
        self.design_ops += o.design_ops;
        self.design_refused += o.design_refused;
        for (k, v) in &o.designs_by_kind {
            *self.designs_by_kind.entry(k).or_default() += v;
        }
    }
}

pub struct FuzzFailure {
    pub seed: u64,
    pub family: &'static str,
    pub step: usize,
    pub a: Mesh,
    pub b: Mesh,
    pub failure: PairFailure,
}

fn fuzz_pair(
    seed: u64,
    family: &'static str,
    step: usize,
    a: &Mesh,
    b: &Mesh,
    rng: &mut Rng,
    stats: &mut FuzzStats,
    sound: &mut bool,
) -> Result<Option<PairReport>, FuzzFailure> {
    let fail = |failure| FuzzFailure { seed, family, step, a: a.clone(), b: b.clone(), failure };
    let t0 = std::time::Instant::now();
    let r = match check_pair(a, b) {
        Ok(r) => r,
        // Refused with an explanation: counted, and reported apart.
        Err(PairFailure::Bool(_, e)) if e.nearly_coincident() => {
            stats.refused += 1;
            stats.seconds += t0.elapsed().as_secs_f64();
            return Ok(None);
        }
        // Refused because the rounded result would pass through itself.
        Err(PairFailure::Bool(_, e)) if e.self_crossing() => {
            stats.crossing_refused += 1;
            *stats.refused_by_family.entry(family).or_default() += 1;
            stats.seconds += t0.elapsed().as_secs_f64();
            return Ok(None);
        }
        // Refused because an operand passes through itself (and it does).
        Err(PairFailure::Bool(_, e)) if e.operand_crosses_itself().is_some_and(|k| !self_intersections([a, b][k]).is_empty()) => {
            stats.unclean_refused += 1;
            stats.seconds += t0.elapsed().as_secs_f64();
            return Ok(None);
        }
        Err(e) => return Err(fail(e)),
    };
    let dt = t0.elapsed().as_secs_f64();
    stats.pairs += 1;
    stats.seconds += dt;
    // Counted only (nothing is left out of any check for it): pairs with
    // faces of the two within a millionth of their size of each other
    // without coinciding (see `near_miss`), and the pairs after them in
    // their chains.
    if *sound && near_miss(a, b) {
        *sound = false;
        stats.near_miss += 1;
    }
    if !*sound {
        stats.unsound += 1;
    }
    // No blow-up: bounded time, and a bounded number of triangles for what
    // went in.
    let n_in = a.tris.len() + b.tris.len();
    let n_out = r.union.tris.len().max(r.inter.tris.len()).max(r.diff.tris.len());
    let blowup = if n_out > MAX_GROWTH * n_in + 2000 {
        Some(format!("{n_in} triangles in, {n_out} out"))
    } else if dt > max_seconds() {
        Some(format!("{dt:.1} s for {n_in} triangles"))
    } else {
        None
    };
    if let Some(what) = blowup {
        return Err(fail(PairFailure::Blowup(what)));
    }
    stats.worst_growth = stats.worst_growth.max(n_out as f64 / n_in.max(1) as f64);
    // Operands that do not pass through or touch themselves give results
    // that do not, whatever lies near what. (Operands that touch
    // themselves, like two boxes face to face in one mesh, keep their
    // inner walls: the kernel never cuts an operand against itself. So the
    // premise is the strict one.)
    if n_in < 4000 && self_intersections(a).is_empty() && self_intersections(b).is_empty() {
        for (op, m) in [(Op::Union, &r.union), (Op::Intersection, &r.inter), (Op::Difference, &r.diff)] {
            let n = self_intersections(m).len();
            if n > 0 {
                return Err(fail(PairFailure::Defect(op, format!("{n} pair(s) of triangles cross or touch each other"))));
            }
        }
        stats.checked_clean += 1;
    }
    *stats.by_family.entry(family).or_default() += 1;
    stats.in_tris += n_in as u64;
    stats.out_tris += (r.union.tris.len() + r.inter.tris.len() + r.diff.tris.len()) as u64;
    if r.tol > 0.0 {
        stats.worst_ratio = stats.worst_ratio.max(r.err_sum.max(r.err_diff) / r.tol);
    }
    if dt > stats.slowest.0 {
        stats.slowest = (dt, seed, family, n_in);
    }
    // Membership is brute force, so sample: every pair when small, else 1 in 16.
    if a.tris.len() + b.tris.len() < 200 || rng.below(16) == 0 {
        let n = if a.tris.len() + b.tris.len() < 200 { 24 } else { 60 };
        stats.membership_points += check_membership(a, b, &r, rng, n).map_err(fail)? as u64;
    }
    Ok(Some(r))
}

/// Runs one fuzz case: a single pair, or a chain in which each result is
/// an operand of the next operation. Everything derives from `seed`.
pub fn fuzz_case(seed: u64, stats: &mut FuzzStats) -> Result<(), FuzzFailure> {
    let mut rng = Rng::new(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) ^ 0x1234_5678_9abc_def0);
    // One case in ten: solids that coincide by design, their coordinates
    // computed along different paths. (Chosen by the case number, so that
    // the other cases are what they were before this family was added.)
    if seed % 10 == 1 {
        let (a, b) = same_by_design(&mut rng);
        if a.validate().is_ok() && b.validate().is_ok() {
            fuzz_pair(seed, "same-by-design", 0, &a, &b, &mut rng, stats, &mut true)?;
            return Ok(());
        }
    }
    // One case in ten begins with a design whose result is known in
    // advance (with numbers of its own, so that the rest of the case is
    // what it was before designs were added).
    if seed % 10 == 3 {
        fuzz_design(seed, stats)?;
    }
    if rng.below(100) < 3 {
        // A chain of 60 operations.
        let (_, mut cur, _) = random_pair(&mut rng);
        let mut len = 0u64;
        let mut sound = true;
        for step in 0..60 {
            let (lo, hi) = match cur.bounds() {
                Some(b) => b,
                None => break,
            };
            // The next operand: a fresh shape placed on the current solid, or
            // a nudged or identical copy of it.
            let other = match rng.below(10) {
                0 => nudge(&mut rng, &cur),
                1 => {
                    let m = quarter_turn(&mut rng);
                    transform(&cur, &m, [0.0; 3])
                }
                _ => {
                    let s = random_shape(&mut rng, 10 + step as u32);
                    let s = random_pose(&mut rng, &s, 0.0);
                    let at = [rng.range(lo[0], hi[0]), rng.range(lo[1], hi[1]), rng.range(lo[2], hi[2])];
                    let at = if rng.below(4) == 0 { at.map(|c| (c * 2.0).round() / 2.0) } else { at };
                    translate(&s, at)
                }
            };
            // Moving a solid may press a sliver flat; it is then taken out.
            let moved_fail = |m: String| FuzzFailure {
                seed,
                family: "chain",
                step,
                a: cur.clone(),
                b: other.clone(),
                failure: PairFailure::Moved(m),
            };
            let other = match crate::transform::remove_flat_triangles(&other) {
                Ok(Some(fixed)) => fixed,
                Ok(None) => other.clone(),
                Err(e) => return Err(moved_fail(e.to_string())),
            };
            if let Err(e) = other.validate() {
                return Err(moved_fail(e.to_string()));
            }
            let overgrown = stats.overgrown;
            let Some(r) = fuzz_pair(seed, "chain", step, &cur, &other, &mut rng, stats, &mut sound)? else {
                if stats.overgrown > overgrown {
                    break;
                }
                continue;
            };
            stats.chain_pairs += 1;
            len += 1;
            let pick = match rng.below(5) {
                0 | 1 => r.union.clone(),
                2 | 3 => r.diff,
                _ => r.inter,
            };
            if !pick.is_empty() {
                cur = pick;
            } else if !r.union.is_empty() {
                cur = r.union;
            } else {
                break;
            }
            // A solid that has grown large makes every further step slow:
            // counted, and the chain ends.
            if cur.tris.len() > 20_000 {
                stats.overgrown += 1;
                break;
            }
            // Now and then the solid is moved as a whole, as a design would.
            if rng.below(4) == 0 {
                let r = random_rotation(&mut rng);
                let t = [rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)];
                let m = [0, 1, 2].map(|k| [r[k][0], r[k][1], r[k][2], t[k]]);
                let fail = |m: String| FuzzFailure {
                    seed,
                    family: "chain",
                    step,
                    a: cur.clone(),
                    b: Mesh::new(),
                    failure: PairFailure::Moved(m),
                };
                let moved = crate::transform::transform(&cur, &m).map_err(|e| fail(e.to_string()))?;
                moved.validate().map_err(|e| fail(e.to_string()))?;
                // (The tolerance of the volume sums themselves: a solid
                // whose bodies lie far apart has a large one.)
                let (v0, v1) = (cur.volume(), moved.volume());
                if (v0 - v1).abs() > 1e-9 * (1.0 + v0.abs()) + volume_tolerance(&cur, &moved) {
                    return Err(fail(format!("volume changed from {v0} to {v1}")));
                }
                stats.moved += 1;
                cur = moved;
            }
        }
        stats.longest_chain = stats.longest_chain.max(len);
        return Ok(());
    }
    if rng.below(100) < 2 {
        return rejoin_case(seed, &mut rng, stats);
    }
    let (family, a, b) = random_pair(&mut rng);
    fuzz_pair(seed, family, 0, &a, &b, &mut rng, stats, &mut true)?;
    Ok(())
}

/// A right prism over a convex polygon (counter-clockwise), from `z0` to
/// `z1`.
pub fn extrude(poly: &[[f64; 2]], z0: f64, z1: f64, src: SourceId) -> Mesh {
    let n = poly.len() as u32;
    let mut verts = Vec::new();
    for z in [z0, z1] {
        verts.extend(poly.iter().map(|p| [p[0], p[1], z]));
    }
    let mut tris = Vec::new();
    for k in 1..n - 1 {
        tris.push([0, k + 1, k]);
        tris.push([n, n + k, n + k + 1]);
    }
    for k in 0..n {
        let j = (k + 1) % n;
        tris.push([k, j, n + j]);
        tris.push([k, n + j, n + k]);
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// A cone over a regular `n`-gon of radius `r` in z = 0, apex at z = `h`.
pub fn cone(n: usize, r: f64, h: f64, src: SourceId) -> Mesh {
    let mut verts: Vec<[f64; 3]> = (0..n)
        .map(|k| {
            let a = k as f64 / n as f64 * std::f64::consts::TAU;
            [r * a.cos(), r * a.sin(), 0.0]
        })
        .collect();
    verts.push([0.0, 0.0, h]);
    let n32 = n as u32;
    let mut tris = Vec::new();
    for k in 1..n32 - 1 {
        tris.push([0, k + 1, k]);
    }
    for k in 0..n32 {
        tris.push([k, (k + 1) % n32, n32]);
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// The number of bodies of a mesh: parts of the surface connected through
/// shared vertices.
pub fn bodies(m: &Mesh) -> usize {
    let mut root: Vec<u32> = (0..m.verts.len() as u32).collect();
    fn find(root: &mut [u32], mut v: u32) -> u32 {
        while root[v as usize] != v {
            root[v as usize] = root[root[v as usize] as usize];
            v = root[v as usize];
        }
        v
    }
    for t in &m.tris {
        let r = find(&mut root, t[0]);
        for &v in &t[1..] {
            let q = find(&mut root, v);
            root[q as usize] = r;
        }
    }
    let mut used: Vec<u32> = m.tris.iter().map(|t| find(&mut root, t[0])).collect();
    used.sort_unstable();
    used.dedup();
    used.len()
}

fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j]))
}

/// Rotation by the angles `d` (degrees) about x, then y, then z.
pub fn turned(d: [f64; 3]) -> Mat {
    let r = |axis: usize, deg: f64| {
        let mut a = [0.0; 3];
        a[axis] = 1.0;
        rotation(a, deg.to_radians())
    };
    mat_mul(&r(2, d[2]), &mat_mul(&r(1, d[1]), &r(0, d[0])))
}

/// The orientations every design is tried in (besides random ones).
pub const POSES: [[f64; 3]; 14] = [
    [0.0, 0.0, 0.0],
    [17.0, 29.0, 41.0],
    [33.0, -71.0, 123.0],
    [-29.0, 47.0, 5.0],
    [1e-7, 0.0, 0.0],
    [3.0, 7.0, 11.0],
    [77.0, 77.0, 77.0],
    [90.0, 0.0, 0.0],
    [45.0, 45.0, 0.0],
    [0.0, 0.0, 30.0],
    [10.0, 20.0, 30.0],
    [123.0, -45.0, 67.0],
    [0.0, 90.0, 180.0],
    [0.0, 1e-9, 45.0],
];

/// Where a solid of a design is put: turned, then moved. `two` moves it
/// along another path of computation (the turn in two steps, the shift
/// after rounding in between), as a design that nests its transformations
/// differently for two parts would; the results differ in the last places.
#[derive(Clone, Copy)]
struct Pose {
    deg: [f64; 3],
    shift: [f64; 3],
}

impl Pose {
    fn pick(rng: &mut Rng) -> Pose {
        let deg = if rng.below(8) == 0 {
            [rng.range(-180.0, 180.0), rng.range(-180.0, 180.0), rng.range(-180.0, 180.0)]
        } else {
            POSES[rng.below(POSES.len() as u64) as usize]
        };
        let far = [0.0, 0.0, 1e6, 1e7][rng.below(4) as usize];
        let shift = [far, if rng.below(2) == 0 { far } else { 0.0 }, if rng.below(3) == 0 { -far } else { 0.0 }];
        Pose { deg, shift }
    }

    fn put(&self, m: &Mesh, two: bool) -> Mesh {
        if !two {
            return transform(m, &turned(self.deg), self.shift);
        }
        let first = transform(m, &turned([self.deg[0], self.deg[1], 0.0]), [0.0; 3]);
        let second = transform(&first, &turned([0.0, 0.0, self.deg[2]]), [0.0; 3]);
        translate(&second, self.shift)
    }

    /// How far rounding can put a coordinate off, relative to a solid of
    /// extent `extent`.
    fn slack(&self, extent: f64) -> f64 {
        let far = self.shift.iter().fold(extent, |m, x| m.max(x.abs()));
        1e-7 + 1e3 * f64::EPSILON * far / extent
    }
}

/// A design whose result is known in advance: built from parts that fit
/// together by design (cut out and put back; segments of a ring; slabs of
/// a stack; teeth on the flats of a prism), in some orientation, near the
/// origin or far from it, the parts placed along two paths of computation.
/// No operation may be refused, and the result must be one body with the
/// volume and the surface area derived by hand (the area is what shows a
/// membrane or a doubled face: the volume does not).
pub fn fuzz_design(seed: u64, stats: &mut FuzzStats) -> Result<(), FuzzFailure> {
    use std::f64::consts::{PI, TAU};
    let rng = &mut Rng::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x0d15_ea5e_0d15_ea5e);
    let pose = Pose::pick(rng);
    let two = rng.below(2) == 0;
    let nice = |rng: &mut Rng, lo: f64, hi: f64| -> f64 {
        match rng.below(3) {
            0 => rng.range(lo, hi).round().max(1.0),
            1 => (rng.range(lo, hi) * 4.0).round().max(1.0) / 4.0,
            _ => rng.range(lo, hi),
        }
    };
    // The parts in order, each with what it does to what there is; then
    // the volume, the area and the extent expected.
    let mut parts: Vec<(Op, Mesh)> = Vec::new();
    let kind: &'static str;
    let (volume, area, extent): (f64, f64, f64);
    match rng.below(5) {
        0 | 1 => {
            // Cut out and put back: a block, a cutter flush with or
            // tangent to its faces, and the cut-out piece joined on again.
            kind = "put-back";
            let size = [nice(rng, 4.0, 30.0), nice(rng, 4.0, 30.0), nice(rng, 4.0, 30.0)];
            let block = cuboid([0.0; 3], size, 1);
            let small = size[0].min(size[1]).min(size[2]);
            let cutter = match rng.below(6) {
                0 => cuboid([0.0; 3], [nice(rng, 1.0, small), nice(rng, 1.0, small), nice(rng, 1.0, small)], 2),
                1 => prism(3 + rng.below(30) as usize, nice(rng, 0.5, 0.5 * small), nice(rng, 1.0, small), 2),
                2 => sphere(nice(rng, 0.5, 0.5 * small), 4 + 2 * rng.below(10) as usize, 2 + rng.below(12) as usize, 2),
                3 => {
                    let big = nice(rng, 1.0, 0.4 * small);
                    torus(big, big * rng.range(0.2, 0.8), 4 + rng.below(20) as usize, 3 + rng.below(10) as usize, 2)
                }
                4 => cone(3 + rng.below(30) as usize, nice(rng, 0.5, 0.5 * small), nice(rng, 1.0, small), 2),
                _ => {
                    // A capsule: a prism with rounded ends.
                    let (n, r, h) = (4 * (1 + rng.below(6) as usize), nice(rng, 0.5, 0.3 * small), nice(rng, 1.0, 0.5 * small));
                    let body = prism(n, r, h, 2);
                    let ball = sphere(r, n, n / 2, 2);
                    let one = boolean(&body, &ball, Op::Union).unwrap_or(body);
                    boolean(&one, &translate(&ball, [0.0, 0.0, h]), Op::Union).unwrap_or(one)
                }
            };
            // Turned by quarter turns, or freely; then placed against the
            // block's faces: per axis flush with the low face, flush with
            // the high one, through a face, or inside.
            let cutter = match rng.below(3) {
                0 => cutter,
                1 => transform(&cutter, &quarter_turn(rng), [0.0; 3]),
                _ => transform(&cutter, &random_rotation(rng), [0.0; 3]),
            };
            let (lo, hi) = cutter.bounds().unwrap();
            let mut shift = [0.0; 3];
            for k in 0..3 {
                let room = size[k] - (hi[k] - lo[k]);
                shift[k] = match rng.below(5) {
                    0 | 1 => -lo[k],
                    2 => size[k] - hi[k],
                    3 => -lo[k] - 0.5 * (hi[k] - lo[k]),
                    _ => -lo[k] + rng.range(0.0, 1.0) * room,
                };
            }
            let cutter = translate(&cutter, shift);
            if cutter.validate().is_err() {
                return Ok(());
            }
            // The piece put back is the cutter as placed along the other
            // path, cut to the block.
            parts.push((Op::Union, pose.put(&block, false)));
            parts.push((Op::Difference, pose.put(&cutter, false)));
            let again = pose.put(&cutter, two);
            let piece = boolean(&pose.put(&block, two), &again, Op::Intersection);
            stats.design_ops += 1;
            match piece {
                Ok(piece) => parts.push((Op::Union, piece)),
                Err(e) => {
                    stats.design_refused += 1;
                    return Err(FuzzFailure { seed, family: "design put-back", step: 0, a: pose.put(&block, two), b: again, failure: PairFailure::Bool(Op::Intersection, e) });
                }
            }
            volume = size[0] * size[1] * size[2];
            area = 2.0 * (size[0] * size[1] + size[1] * size[2] + size[0] * size[2]);
            extent = size[0].max(size[1]).max(size[2]);
        }
        2 => {
            // A ring of `n` segments, each the first one turned about z:
            // the seams lie on the axis planes among others, at angles
            // whose sines are 1e-16 instead of 0.
            kind = "ring";
            let n = 3 + rng.below(38) as usize;
            let (r1, r2, h) = (if rng.below(3) == 0 { 0.0 } else { nice(rng, 1.0, 10.0) }, nice(rng, 11.0, 30.0), nice(rng, 1.0, 20.0));
            let w = TAU / n as f64;
            let outer = [[r2, 0.0], [r2 * w.cos(), r2 * w.sin()]];
            let poly: Vec<[f64; 2]> = if r1 > 0.0 {
                vec![[r1, 0.0], outer[0], outer[1], [r1 * w.cos(), r1 * w.sin()]]
            } else {
                vec![[0.0, 0.0], outer[0], outer[1]]
            };
            let segment = extrude(&poly, 0.0, h, 1);
            // In the order around, or every other one first.
            let mut order: Vec<usize> = (0..n).collect();
            if rng.below(2) == 0 {
                order = (0..n).step_by(2).chain((1..n).step_by(2)).collect();
            }
            for i in order {
                let s = transform(&segment, &rotation([0.0, 0.0, 1.0], i as f64 * w), [0.0; 3]);
                let mut s = pose.put(&s, two && i % 2 == 1);
                s.src.iter_mut().for_each(|x| *x = 1 + i as u32);
                parts.push((Op::Union, s));
            }
            let sector = 0.5 * (r2 * r2 - r1 * r1) * w.sin();
            let chord = 2.0 * (PI / n as f64).sin();
            volume = n as f64 * sector * h;
            area = 2.0 * n as f64 * sector + n as f64 * chord * (r1 + r2) * h;
            extent = 2.0 * r2;
        }
        3 => {
            // A stack of `k` slabs of one prism, slab `i` from i h / k to
            // (i + 1) h / k, the heights computed in two ways.
            kind = "stack";
            let k = 2 + rng.below(23) as usize;
            let n = 3 + rng.below(30) as usize;
            let (r, h) = (nice(rng, 2.0, 20.0), nice(rng, 2.0, 40.0));
            let poly: Vec<[f64; 2]> = (0..n)
                .map(|j| {
                    let a = j as f64 / n as f64 * TAU;
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            let step = h / k as f64;
            // (Slab `i` by one rule, its neighbours by the other.)
            let level = |i: usize, rule: usize| if rule == 0 { i as f64 * h / k as f64 } else { i as f64 * step };
            for i in 0..k {
                let (z0, z1) = (level(i, i % 2), level(i + 1, i % 2));
                let mut s = pose.put(&extrude(&poly, z0, z1, 1 + i as u32), two && i % 2 == 1);
                s.src.iter_mut().for_each(|x| *x = 1 + i as u32);
                parts.push((Op::Union, s));
            }
            let base = 0.5 * n as f64 * r * r * (TAU / n as f64).sin();
            volume = base * h;
            area = 2.0 * base + n as f64 * 2.0 * r * (PI / n as f64).sin() * h;
            extent = (2.0 * r).max(h);
        }
        _ => {
            // Teeth on the flats of an `n`-gon prism: one tooth, on the
            // flat that faces +x, turned to every flat.
            kind = "teeth";
            let n = 3 + rng.below(58) as usize;
            let (r, h) = (nice(rng, 5.0, 40.0), nice(rng, 1.0, 20.0));
            let w = TAU / n as f64;
            let poly: Vec<[f64; 2]> = (0..n)
                .map(|j| {
                    let a = (j as f64 - 0.5) * w;
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            let apothem = r * (0.5 * w).cos();
            let flat = 2.0 * r * (0.5 * w).sin();
            // Narrower than the flat, and short enough to stay clear of
            // the neighbours.
            let width = flat * [0.2, 0.5, 0.9][rng.below(3) as usize];
            let depth = (0.4 * flat).min(nice(rng, 0.5, 5.0));
            let (z0, z1) = if rng.below(2) == 0 { (0.0, h) } else { (0.25 * h, 0.75 * h) };
            let tooth = cuboid([apothem, -0.5 * width, z0], [apothem + depth, 0.5 * width, z1], 2);
            parts.push((Op::Union, pose.put(&extrude(&poly, 0.0, h, 1), false)));
            for i in 0..n {
                let t = transform(&tooth, &rotation([0.0, 0.0, 1.0], i as f64 * w), [0.0; 3]);
                parts.push((Op::Union, pose.put(&t, two)));
            }
            let base = 0.5 * n as f64 * r * r * w.sin();
            let tall = z1 - z0;
            volume = base * h + n as f64 * width * depth * tall;
            area = 2.0 * base + n as f64 * flat * h + n as f64 * (2.0 * depth * tall + 2.0 * width * depth);
            extent = 2.0 * (r + depth);
        }
    }
    stats.designs += 1;
    *stats.designs_by_kind.entry(kind).or_default() += 1;
    if std::env::var_os("FUZZ_SHOW").is_some() {
        eprintln!("design {kind}: {} parts, pose {:?} + {:?}, two paths: {two}, extent {extent}", parts.len(), pose.deg, pose.shift);
    }
    let family: &'static str = match kind {
        "put-back" => "design put-back",
        "ring" => "design ring",
        "stack" => "design stack",
        _ => "design teeth",
    };
    let mut cur = Mesh::new();
    for (step, (op, part)) in parts.iter().enumerate() {
        if let Err(e) = part.validate() {
            // (A segment pressed flat by its own narrowness: no design.)
            let _ = e;
            return Ok(());
        }
        stats.design_ops += 1;
        cur = match boolean(&cur, part, *op) {
            Ok(m) => m,
            Err(e) => {
                stats.design_refused += 1;
                return Err(FuzzFailure { seed, family, step, a: cur, b: part.clone(), failure: PairFailure::Bool(*op, e) });
            }
        };
    }
    let fail = |text: String| FuzzFailure { seed, family, step: parts.len(), a: cur.clone(), b: Mesh::new(), failure: PairFailure::Design(text) };
    cur.validate().map_err(|e| fail(format!("invalid: {e}")))?;
    let slack = pose.slack(extent);
    let (v, a, n) = (cur.volume(), cur.area(), bodies(&cur));
    if n != 1 {
        return Err(fail(format!("{n} bodies instead of 1")));
    }
    if (v - volume).abs() > slack * volume {
        return Err(fail(format!("volume {v} instead of {volume}")));
    }
    if (a - area).abs() > slack * area {
        return Err(fail(format!("area {a} instead of {area} (pose {:?} + {:?}, two paths: {two})", pose.deg, pose.shift)));
    }
    if !crate::selfx::self_intersections(&cur).is_empty() {
        return Err(fail("the result touches or passes through itself".to_string()));
    }
    Ok(())
}

/// The most triangles a result may have per input triangle (plus 2000)
/// before the harness calls it a blow-up. A union of a solid with a copy
/// moved by a billionth legitimately has some ten times the triangles.
pub const MAX_GROWTH: usize = 40;

/// The most triangles a solid may have after being cut in two and joined
/// again, per triangle before (plus 8).
pub const MAX_REJOIN: f64 = 1.5;

/// Seconds one pair (three operations) may take: `FUZZ_MAX_SECONDS`, or 300
/// (generous, for machines busy with other work).
fn max_seconds() -> f64 {
    static S: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("FUZZ_MAX_SECONDS").ok().and_then(|s| s.parse().ok()).unwrap_or(300.0))
}

/// A solid is cut in two by a plane and the halves are joined again, a
/// dozen times over: with the same plane as before, one turned by a hair,
/// or a new one. Each time the joined solid must have the volume it had,
/// must not cross itself, and must not have grown in triangles.
fn rejoin_case(seed: u64, rng: &mut Rng, stats: &mut FuzzStats) -> Result<(), FuzzFailure> {
    let start = match rng.below(4) {
        0 => cuboid([-1.0; 3], [1.0; 3], 1),
        1 => sphere(1.0, rng.int(4, 8) as usize * 2, rng.int(2, 6) as usize * 2, 1),
        _ => random_shape(rng, 1),
    };
    let mut cur = random_pose(rng, &start, 0.2);
    let clean = self_intersections(&cur).is_empty();
    let (mut axis, mut angle, mut shift) = (rng.unit(), rng.range(0.0, 6.0), [rng.range(-0.2, 0.2), rng.range(-0.2, 0.2), rng.range(-0.2, 0.2)]);
    for step in 0..12 {
        match rng.below(6) {
            0 => {} // the same plane again
            1 | 2 => angle += [1e-12, 1e-9, 1e-6][rng.below(3) as usize],
            3 => angle += std::f64::consts::SQRT_2,
            _ => (axis, angle, shift) = (rng.unit(), rng.range(0.0, 6.0), [rng.range(-0.2, 0.2), rng.range(-0.2, 0.2), rng.range(-0.2, 0.2)]),
        }
        let half = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 2), &rotation(axis, angle), shift);
        let Some(cut) = fuzz_pair(seed, "rejoin", step, &cur, &half, rng, stats, &mut true)? else { continue };
        if cut.inter.is_empty() || cut.diff.is_empty() {
            continue;
        }
        let fail = |what: String| FuzzFailure {
            seed,
            family: "rejoin",
            step,
            a: cut.inter.clone(),
            b: cut.diff.clone(),
            failure: PairFailure::Rejoin(what),
        };
        if clean {
            for (name, m) in [("lower", &cut.inter), ("upper", &cut.diff)] {
                let x = self_intersections(m);
                if !x.is_empty() {
                    return Err(fail(format!("the {name} half touches or crosses itself in {} pair(s) of triangles, first {:?}", x.len(), x[0])));
                }
            }
        }
        // (The halves share the cut exactly; what is checked of the joined
        // solid below is stricter than the check in `fuzz_pair`.)
        let Some(joined) = fuzz_pair(seed, "rejoin", step, &cut.inter, &cut.diff, rng, stats, &mut false)? else { continue };
        let joined = joined.union;
        let (v0, v1) = (cur.volume(), joined.volume());
        if !((v0 - v1).abs() <= volume_tolerance(&cur, &half)) {
            return Err(fail(format!("volume {v0} before, {v1} after")));
        }
        let growth = joined.tris.len() as f64 / cur.tris.len() as f64;
        stats.rejoined += 1;
        stats.worst_rejoin = stats.worst_rejoin.max(joined.tris.len() as f64 / start.tris.len() as f64);
        if joined.tris.len() as f64 > MAX_REJOIN * start.tris.len() as f64 + 8.0 {
            return Err(fail(format!(
                "{} triangles to begin with, {} before this cut, {} after joining ({growth:.2} times)",
                start.tris.len(),
                cur.tris.len(),
                joined.tris.len()
            )));
        }
        if clean {
            let x = self_intersections(&joined);
            if !x.is_empty() {
                return Err(fail(format!("the joined solid touches or crosses itself in {} pair(s) of triangles", x.len())));
            }
        }
        cur = joined;
    }
    Ok(())
}

/// Writes a mesh as text, with every coordinate as exact bits, so a failing
/// case can be reloaded and replayed.
pub fn dump(mesh: &Mesh) -> String {
    let mut s = format!("{} {}\n", mesh.verts.len(), mesh.tris.len());
    for v in &mesh.verts {
        s += &format!("{:016x} {:016x} {:016x}\n", v[0].to_bits(), v[1].to_bits(), v[2].to_bits());
    }
    for (t, src) in mesh.tris.iter().zip(&mesh.src) {
        s += &format!("{} {} {} {}\n", t[0], t[1], t[2], src);
    }
    s
}

pub fn undump(text: &str) -> Mesh {
    let mut it = text.split_whitespace();
    let nv: usize = it.next().unwrap().parse().unwrap();
    let nt: usize = it.next().unwrap().parse().unwrap();
    let mut m = Mesh::new();
    for _ in 0..nv {
        let mut v = [0.0; 3];
        for c in &mut v {
            *c = f64::from_bits(u64::from_str_radix(it.next().unwrap(), 16).unwrap());
        }
        m.verts.push(v);
    }
    for _ in 0..nt {
        let mut t = [0u32; 3];
        for c in &mut t {
            *c = it.next().unwrap().parse().unwrap();
        }
        m.tris.push(t);
        m.src.push(it.next().unwrap().parse().unwrap());
    }
    m
}

/// Counts pairs of triangles of one mesh that pierce each other: an edge of
/// one passes strictly through the interior of the other. Brute force.
pub fn self_piercings(mesh: &Mesh) -> Vec<(usize, usize)> {
    let boxes: Vec<_> = (0..mesh.tris.len()).map(|t| crate::bvh::tri_box(&mesh.tri(t))).collect();
    let bvh = crate::bvh::Bvh::build(&boxes);
    let mut out = Vec::new();
    for i in 0..mesh.tris.len() {
        let ti = mesh.tri(i);
        let mut cands = Vec::new();
        bvh.query(&boxes[i], |j| cands.push(j as usize));
        for j in cands {
            if j == i {
                continue;
            }
            let tj = mesh.tri(j);
            for k in 0..3 {
                let (p, q) = (ti[k], ti[(k + 1) % 3]);
                let (sp, sq) = (orient3d(&tj[0], &tj[1], &tj[2], &p), orient3d(&tj[0], &tj[1], &tj[2], &q));
                if sp * sq >= 0 {
                    continue;
                }
                let e = [orient3d(&p, &q, &tj[0], &tj[1]), orient3d(&p, &q, &tj[1], &tj[2]), orient3d(&p, &q, &tj[2], &tj[0])];
                if e.iter().all(|&x| x > 0) || e.iter().all(|&x| x < 0) {
                    out.push((i, j));
                    break;
                }
            }
        }
    }
    out
}

/// How many pairs of triangles of a mesh pass through each other
/// (`self_piercings`) or are folded flat onto each other (`folds`).
pub fn crossings(mesh: &Mesh) -> usize {
    self_piercings(mesh).len() + folds(mesh)
}

/// Counts pairs of triangles that share an edge and lie in one plane on
/// the same side of it: one folded back flat onto the other.
pub fn folds(mesh: &Mesh) -> usize {
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(3 * mesh.tris.len());
    for (i, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            edges.push((u.min(v), u.max(v), t[(k + 2) % 3]));
            let _ = i;
        }
    }
    edges.sort_unstable();
    let mut n = 0;
    for w in edges.windows(2) {
        if (w[0].0, w[0].1) == (w[1].0, w[1].1) && folded(&mesh.verts[w[0].0 as usize], &mesh.verts[w[0].1 as usize], &mesh.verts[w[0].2 as usize], &mesh.verts[w[1].2 as usize]) {
            n += 1;
        }
    }
    n
}

use crate::selfx::folded;

/// Every pair of triangles `(i, j)`, `i < j`, of a mesh that have a point
/// in common beyond what they share by construction; empty for a mesh that
/// neither crosses nor touches itself. Exact. The rules (those of the
/// shapes crate's check, written anew here):
///
/// - no common corner (by position): any common point, touching included;
/// - one common corner: any common point besides it;
/// - a common edge: only when folded flat onto each other;
/// - all three corners common: always.
pub fn self_intersections(mesh: &Mesh) -> Vec<(u32, u32)> {
    crate::selfx::self_intersections(mesh)
}

/// Whether some vertex of one mesh lies within a millionth of the size of
/// a triangle of the other without lying exactly in its plane, or two of
/// their faces or edges pass that close without meeting: surfaces that
/// all but coincide, or cuts a hair apart. The exact result for such a pair has skins and
/// steps of that thickness (the operands really are a hair apart there),
/// and rounding their vertices can make them cross.
pub fn near_miss(a: &Mesh, b: &Mesh) -> bool {
    let mut size = 0.0f64;
    for m in [a, b] {
        for p in &m.verts {
            size = size.max(p[0].abs()).max(p[1].abs()).max(p[2].abs());
        }
    }
    let d = 1e-6 * size;
    let one = |m: &Mesh, o: &Mesh| -> bool {
        let boxes: Vec<_> = (0..o.tris.len()).map(|t| crate::bvh::tri_box(&o.tri(t))).collect();
        let bvh = crate::bvh::Bvh::build(&boxes);
        let mut found = false;
        for p in &m.verts {
            let q = ([p[0] - d, p[1] - d, p[2] - d], [p[0] + d, p[1] + d, p[2] + d]);
            bvh.query(&q, |j| {
                if found {
                    return;
                }
                let t = o.tri(j as usize);
                let (u, v, w) = ([0, 1, 2].map(|k| t[1][k] - t[0][k]), [0, 1, 2].map(|k| t[2][k] - t[0][k]), [0, 1, 2].map(|k| p[k] - t[0][k]));
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                let dist = (n[0] * w[0] + n[1] * w[1] + n[2] * w[2]).abs() / len;
                if dist <= d && orient3d(&t[0], &t[1], &t[2], p) != 0 {
                    found = true;
                }
            });
            if found {
                return true;
            }
        }
        false
    };
    one(a, b) || one(b, a) || near_faces(a, b, d) || near_edges(a, b, d)
}

/// Whether an edge of `a` passes within `d` of an edge of `b` without
/// meeting it (the two lines are skew): two cuts a hair apart, with
/// triangles between them that are as thin.
fn near_edges(a: &Mesh, b: &Mesh, d: f64) -> bool {
    let boxes: Vec<_> = (0..b.tris.len()).map(|t| crate::bvh::tri_box(&b.tri(t))).collect();
    let bvh = crate::bvh::Bvh::build(&boxes);
    let sub = |p: &[f64; 3], q: &[f64; 3]| [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    let dot = |p: &[f64; 3], q: &[f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    // Distance between two segments (Ericson), in floating point.
    let apart = |p1: &[f64; 3], q1: &[f64; 3], p2: &[f64; 3], q2: &[f64; 3]| -> f64 {
        let (d1, d2, r) = (sub(q1, p1), sub(q2, p2), sub(p1, p2));
        let (aa, e, f) = (dot(&d1, &d1), dot(&d2, &d2), dot(&d2, &r));
        let (c, bb) = (dot(&d1, &r), dot(&d1, &d2));
        let denom = aa * e - bb * bb;
        let mut s = if denom > 0.0 { ((bb * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
        let mut t = if e > 0.0 { (bb * s + f) / e } else { 0.0 };
        if t < 0.0 {
            t = 0.0;
            s = if aa > 0.0 { (-c / aa).clamp(0.0, 1.0) } else { 0.0 };
        } else if t > 1.0 {
            t = 1.0;
            s = if aa > 0.0 { ((bb - c) / aa).clamp(0.0, 1.0) } else { 0.0 };
        }
        let w = [0, 1, 2].map(|k| p1[k] + d1[k] * s - p2[k] - d2[k] * t);
        dot(&w, &w).sqrt()
    };
    let mut found = false;
    for (i, c) in a.tris.iter().enumerate() {
        let t = a.tri(i);
        for k in 0..3 {
            if c[k] > c[(k + 1) % 3] {
                continue; // each edge once
            }
            let (p1, q1) = (t[k], t[(k + 1) % 3]);
            let q = ([0, 1, 2].map(|x| p1[x].min(q1[x]) - d), [0, 1, 2].map(|x| p1[x].max(q1[x]) + d));
            bvh.query(&q, |j| {
                if found {
                    return;
                }
                let o = b.tri(j as usize);
                for m in 0..3 {
                    let (p2, q2) = (o[m], o[(m + 1) % 3]);
                    if orient3d(&p1, &q1, &p2, &q2) != 0 && apart(&p1, &q1, &p2, &q2) <= d {
                        found = true;
                    }
                }
            });
            if found {
                return true;
            }
        }
    }
    false
}

/// Whether a triangle of `a` and one of `b` overlap, seen from across, and
/// lie within `d` of one plane without lying exactly in one: two faces a
/// hair apart, also when no corner of either is over the other.
fn near_faces(a: &Mesh, b: &Mesh, d: f64) -> bool {
    let boxes: Vec<_> = (0..b.tris.len()).map(|t| crate::bvh::tri_box(&b.tri(t))).collect();
    let bvh = crate::bvh::Bvh::build(&boxes);
    let mut found = false;
    for i in 0..a.tris.len() {
        let t = a.tri(i);
        let (lo, hi) = crate::bvh::tri_box(&t);
        let q = ([lo[0] - d, lo[1] - d, lo[2] - d], [hi[0] + d, hi[1] + d, hi[2] + d]);
        let (u, v) = ([0, 1, 2].map(|k| t[1][k] - t[0][k]), [0, 1, 2].map(|k| t[2][k] - t[0][k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !(len > 0.0) {
            continue;
        }
        let axis = (0..3).fold(0, |m, k| if n[k].abs() > n[m].abs() { k } else { m });
        let flat = |p: &[f64; 3]| [p[(axis + 1) % 3], p[(axis + 2) % 3]];
        bvh.query(&q, |j| {
            if found {
                return;
            }
            let o = b.tri(j as usize);
            let near = o.iter().all(|p| {
                let w = [0, 1, 2].map(|k| p[k] - t[0][k]);
                (n[0] * w[0] + n[1] * w[1] + n[2] * w[2]).abs() <= d * len
            });
            if !near || o.iter().all(|p| orient3d(&t[0], &t[1], &t[2], p) == 0) {
                return;
            }
            // Overlapping, not merely touching: two sides cross properly,
            // or a corner of one is strictly inside the other.
            let (ft, fo) = (t.map(|p| flat(&p)), o.map(|p| flat(&p)));
            let cross = (0..3).any(|x| {
                (0..3).any(|y| {
                    let (p0, p1, q0, q1) = (&ft[x], &ft[(x + 1) % 3], &fo[y], &fo[(y + 1) % 3]);
                    orient2d(q0, q1, p0) * orient2d(q0, q1, p1) < 0 && orient2d(p0, p1, q0) * orient2d(p0, p1, q1) < 0
                })
            });
            let inside = |tri: &[[f64; 2]; 3], p: &[f64; 2]| {
                let s = [orient2d(&tri[0], &tri[1], p), orient2d(&tri[1], &tri[2], p), orient2d(&tri[2], &tri[0], p)];
                s.iter().all(|&x| x > 0) || s.iter().all(|&x| x < 0)
            };
            if cross || fo.iter().any(|p| inside(&ft, p)) || ft.iter().any(|p| inside(&fo, p)) {
                found = true;
            }
        });
        if found {
            return true;
        }
    }
    false
}

/// The two solids as the kernel welds them before an operation (see
/// `weld`), or `None` when it changes nothing.
pub fn welded(a: &Mesh, b: &Mesh) -> Option<(Mesh, Mesh)> {
    let size = crate::tidy::largest(a).max(crate::tidy::largest(b));
    let frac = pair_tolerance(a, b) / size;
    crate::weld::weld(a, b, size, frac).map(|w| (w.a, w.b))
}

/// A screw thread as a solid of its own: a section with a straight flank
/// that has `cuts` vertices along it, swept round the axis `z` in a
/// helix, `per_turn` steps to the turn, with flat ends. The section goes
/// from radius `r0` out to `r1`, `width` high at the root and half that
/// at the crest. Every step's section lies in a plane through the axis,
/// and the vertices along a flank lie in one line: a cut through the
/// axis runs along whole rows of them.
pub fn screw(r0: f64, r1: f64, pitch: f64, width: f64, per_turn: usize, steps: usize, cuts: usize, src: SourceId) -> Mesh {
    // The section, counter-clockwise in (radius, height); the first
    // corner is the one the ends are fanned from, with no flank through
    // it that has vertices along it.
    let mut section: Vec<[f64; 2]> = vec![[r0, 0.0], [r1, 0.25 * width]];
    for c in 1..=cuts {
        let u = c as f64 / (cuts + 1) as f64;
        section.push([r1 + u * (r0 - r1) * 0.5, 0.25 * width + u * 0.5 * width * 0.5]);
    }
    section.push([r1 + (r0 - r1) * 0.5, 0.5 * width]);
    section.push([r0, width]);
    let m = section.len();
    let mut verts = Vec::with_capacity((steps + 1) * m);
    for i in 0..=steps {
        let turn = i as f64 / per_turn as f64;
        let (s, c) = (std::f64::consts::TAU * turn).sin_cos();
        for p in &section {
            verts.push([p[0] * c, p[0] * s, p[1] + pitch * turn]);
        }
    }
    let at = |i: usize, j: usize| (i * m + j % m) as u32;
    let mut tris = Vec::new();
    for i in 0..steps {
        for j in 0..m {
            tris.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            tris.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    for j in 1..m - 1 {
        tris.push([at(0, 0), at(0, j), at(0, j + 1)]);
        tris.push([at(steps, 0), at(steps, j + 1), at(steps, j)]);
    }
    let mut mesh = Mesh { verts, src: vec![src; tris.len()], tris };
    if mesh.volume() < 0.0 {
        for t in &mut mesh.tris {
            t.swap(1, 2);
        }
    }
    mesh
}

/// For every triangle of a mesh, its shell: what hangs together through
/// shared edges, named by its first triangle.
fn shell_of(m: &Mesh) -> Vec<u32> {
    let mut root: Vec<u32> = (0..m.tris.len() as u32).collect();
    fn find(root: &mut [u32], mut v: u32) -> u32 {
        while root[v as usize] != v {
            root[v as usize] = root[root[v as usize] as usize];
            v = root[v as usize];
        }
        v
    }
    let mut edge: std::collections::HashMap<(u32, u32), u32> = Default::default();
    for (i, t) in m.tris.iter().enumerate() {
        for k in 0..3 {
            let (x, y) = (t[k], t[(k + 1) % 3]);
            match edge.entry((x.min(y), x.max(y))) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    let (a, b) = (find(&mut root, i as u32), find(&mut root, *e.get()));
                    root[a.max(b) as usize] = a.min(b);
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(i as u32);
                }
            }
        }
    }
    (0..m.tris.len() as u32).map(|i| find(&mut root, i)).collect()
}

/// The volumes of the shells of a mesh, each measured from a corner of
/// its own, in the order of their first triangles.
pub fn shells(m: &Mesh) -> Vec<f64> {
    let root = shell_of(m);
    let mut volume: std::collections::BTreeMap<u32, f64> = Default::default();
    for (i, t) in m.tris.iter().enumerate() {
        let r = root[i];
        let o = m.verts[m.tris[r as usize][0] as usize];
        let p = t.map(|v| [0, 1, 2].map(|k| m.verts[v as usize][k] - o[k]));
        let d = p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1]) - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0]) + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0]);
        *volume.entry(r).or_insert(0.0) += d / 6.0;
    }
    volume.into_values().collect()
}

/// The volume of a shell of the mesh that is no solid and no hollow in
/// one, if there is such a shell: one without volume, or inside out with
/// nothing around it (seen from the middle of its largest triangle the
/// other shells do not go round it).
pub fn bad_shell(m: &Mesh) -> Option<f64> {
    let root = shell_of(m);
    let mut roots: Vec<u32> = root.clone();
    roots.sort_unstable();
    roots.dedup();
    for (&r, v) in roots.iter().zip(shells(m)) {
        if v > 0.0 {
            continue;
        }
        if v == 0.0 {
            return Some(v);
        }
        let area = |i: usize| {
            let [a, b, c] = m.tri(i);
            let (u, w) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
            x[0] * x[0] + x[1] * x[1] + x[2] * x[2]
        };
        let big = (0..m.tris.len()).filter(|&i| root[i] == r).fold(r as usize, |best, i| if area(i) > area(best) { i } else { best });
        let [pa, pb, pc] = m.tri(big);
        let o = [0, 1, 2].map(|k| (pa[k] + pb[k] + pc[k]) / 3.0);
        let mut turns = 0.0f64;
        for i in 0..m.tris.len() {
            if root[i] == r {
                continue;
            }
            let [a, b, c] = m.tri(i).map(|q| [q[0] - o[0], q[1] - o[1], q[2] - o[2]]);
            let len = |q: &[f64; 3]| (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
            let dot = |p: &[f64; 3], q: &[f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
            let (la, lb, lc) = (len(&a), len(&b), len(&c));
            let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
            turns += 2.0 * det.atan2(la * lb * lc + dot(&a, &b) * lc + dot(&b, &c) * la + dot(&c, &a) * lb);
        }
        if !((turns / (4.0 * std::f64::consts::PI)).abs() > 0.5) {
            return Some(v);
        }
    }
    None
}

/// One screw against one cutter (a half space through the axis and along
/// a row of the screw's vertices, a tilted slab, a box, a prism), the two
/// turned together by whole degrees, or not at all, or freely; placed
/// along two paths of computation. No operation may be refused; every
/// result is a valid mesh that does not pass through itself and has no
/// shell that is inside out with nothing around it; and union and intersection have the volume
/// of the two between them, the difference that of the screw less the
/// intersection.
pub fn fuzz_screw(seed: u64, stats: &mut FuzzStats) -> Result<(), FuzzFailure> {
    let rng = &mut Rng::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5c4e_e45c_4e77_0001);
    let per_turn = [8, 12, 16, 24, 30, 36, 48][rng.below(7) as usize];
    let pitch = [1.0, 1.25, 1.5, 2.0, 0.8][rng.below(5) as usize];
    let r1 = [3.0, 4.0, 5.0, 7.0, 2.5][rng.below(5) as usize];
    let r0 = r1 - 0.5412658773652741 * pitch * rng.range(0.6, 1.4);
    let steps = per_turn * (1 + rng.below(3) as usize) + rng.below(per_turn as u64) as usize;
    let a0 = screw(r0.max(0.3 * r1), r1, pitch, pitch * rng.range(0.5, 0.875), per_turn, steps, rng.below(4) as usize, 1);
    let (lo, hi) = a0.bounds().unwrap();
    let mid = 0.5 * (lo[2] + hi[2]);
    let (kind, b0): (&'static str, Mesh) = match rng.below(4) {
        0 => {
            // Half of everything, the cut through the axis and along a
            // row of vertices: turned to it by a rotation worked out, so
            // only within rounding.
            let step = rng.below(per_turn as u64) as f64;
            let turn = turned([0.0, 0.0, 360.0 * step / per_turn as f64]);
            ("screw-half", transform(&cuboid([0.0, -50.0, -50.0], [100.0, 50.0, 50.0], 2), &turn, [0.0; 3]))
        }
        1 => {
            let tilt = turned([[0.0, 30.0, 45.0, 60.0, 90.0][rng.below(5) as usize] + if rng.below(2) == 0 { 0.0 } else { rng.range(-3.0, 3.0) }, 0.0, 0.0]);
            let slab = cuboid([-2.0 * r1 * rng.range(0.0, 1.0) - 0.5, -3.0 * r1, -1.0], [4.0 * r1, 3.0 * r1, 1.0], 2);
            ("screw-slab", transform(&slab, &tilt, [0.0, 0.0, mid]))
        }
        2 => {
            let h = [rng.range(0.3, 1.2) * r1, rng.range(0.3, 1.2) * r1, rng.range(0.2, 0.6) * (hi[2] - lo[2])];
            let c = [rng.range(-0.5, 0.5) * r1, rng.range(-0.5, 0.5) * r1, mid + rng.range(-0.3, 0.3) * (hi[2] - lo[2])];
            let b = cuboid([c[0] - h[0], c[1] - h[1], c[2] - h[2]], [c[0] + h[0], c[1] + h[1], c[2] + h[2]], 2);
            ("screw-box", if rng.below(2) == 0 { b } else { transform(&b, &turned([rng.range(0.0, 360.0), rng.range(0.0, 360.0), 0.0]), [0.0; 3]) })
        }
        _ => {
            // A bar across, or along the axis (the same number of sides
            // to the turn, or another).
            let n = if rng.below(2) == 0 { per_turn } else { 5 + rng.below(40) as usize };
            let bar = translate(&prism(n, rng.range(0.2, 0.9) * r1, 6.0 * r1 + hi[2] - lo[2], 2), [0.0, 0.0, -3.0 * r1]);
            ("screw-bar", if rng.below(2) == 0 { bar } else { transform(&bar, &turned([90.0, 0.0, rng.range(0.0, 360.0)]), [rng.range(-0.3, 0.3) * r1, 0.0, mid]) })
        }
    };
    // Turned together: about the axis by whole degrees (all 360 come up),
    // and tilted or not.
    let about = turned([0.0, 0.0, rng.below(360) as f64]);
    let tilt = match rng.below(4) {
        0 => turned([0.0, 0.0, 0.0]),
        1 => turned([33.0, -71.0, 0.0]),
        2 => turned([POSES[rng.below(POSES.len() as u64) as usize][0], POSES[rng.below(POSES.len() as u64) as usize][1], 0.0]),
        _ => random_rotation(rng),
    };
    let pose = Pose::pick(rng);
    let two = rng.below(2) == 0;
    let place = |m: &Mesh, two: bool| pose.put(&transform(&transform(m, &about, [0.0; 3]), &tilt, [0.0; 3]), two);
    let (a, b) = (place(&a0, false), place(&b0, two));
    stats.designs += 1;
    *stats.designs_by_kind.entry(kind).or_default() += 1;
    if std::env::var_os("FUZZ_SHOW").is_some() {
        eprintln!("{kind}: {} + {} triangles, {per_turn} to the turn, two paths: {two}", a.tris.len(), b.tris.len());
    }
    let fail = |step: usize, text: String| FuzzFailure { seed, family: kind, step, a: a.clone(), b: b.clone(), failure: PairFailure::Design(text) };
    if a.validate().is_err() || b.validate().is_err() || !self_intersections(&a).is_empty() {
        return Err(fail(0, "the fuzz made a bad operand".to_string()));
    }
    let mut volumes = [0.0f64; 3];
    for (step, op) in [Op::Union, Op::Intersection, Op::Difference].into_iter().enumerate() {
        stats.design_ops += 1;
        let r = match boolean(&a, &b, op) {
            Ok(r) => r,
            Err(e) => {
                stats.design_refused += 1;
                return Err(fail(step, e.to_string()));
            }
        };
        if let Err(e) = r.validate() {
            return Err(fail(step, format!("{}: invalid result: {e}", op.name())));
        }
        if let Some(v) = bad_shell(&r) {
            return Err(fail(step, format!("{}: a shell of the result, of volume {v:e}, is no solid and no hollow in one", op.name())));
        }
        if let Some(&(i, j)) = self_intersections(&r).first() {
            return Err(fail(step, format!("{}: the result passes through itself: {:?} and {:?}", op.name(), r.tri(i as usize), r.tri(j as usize))));
        }
        volumes[step] = r.volume_about(&a.verts[0], 1.0);
    }
    let (va, vb) = (a.volume_about(&a.verts[0], 1.0), b.volume_about(&a.verts[0], 1.0));
    let slack = volume_tolerance(&a, &b) + 1e-9 * (va.abs() + vb.abs().min(va.abs()));
    if (volumes[0] + volumes[1] - va - vb).abs() > slack.max(1e-9 * vb.abs()) {
        return Err(fail(3, format!("union {} + intersection {} is not {} + {}", volumes[0], volumes[1], va, vb)));
    }
    if (volumes[2] - (va - volumes[1])).abs() > slack {
        return Err(fail(3, format!("difference {} is not {} - {}", volumes[2], va, volumes[1])));
    }
    // A nut cut the same way: a block round the screw, less screw and
    // cutter, taken away one after the other and both at once. Results
    // feed operations here, and the two ways must agree.
    let h = hi[2] - lo[2];
    let w = r1 * rng.range(1.2, 2.0);
    let block = place(&cuboid([-w, -w, lo[2] + rng.range(0.1, 0.4) * h], [w, w, hi[2] - rng.range(0.1, 0.4) * h], 3), two);
    let check = |step: usize, what: &str, x: &Mesh, y: &Mesh, op: Op, stats: &mut FuzzStats| -> Result<Mesh, FuzzFailure> {
        stats.design_ops += 1;
        let nut_fail = |text: String| FuzzFailure { seed, family: kind, step, a: x.clone(), b: y.clone(), failure: PairFailure::Design(text) };
        let r = match boolean(x, y, op) {
            Ok(r) => r,
            Err(e) => {
                stats.design_refused += 1;
                return Err(nut_fail(format!("{what}: {e}")));
            }
        };
        if let Err(e) = r.validate() {
            return Err(nut_fail(format!("{what}: invalid result: {e}")));
        }
        if let Some(v) = bad_shell(&r) {
            return Err(nut_fail(format!("{what}: a shell of the result, of volume {v:e}, is no solid and no hollow in one")));
        }
        if let Some(&(i, j)) = self_intersections(&r).first() {
            return Err(nut_fail(format!("{what}: the result passes through itself: {:?} and {:?}", r.tri(i as usize), r.tri(j as usize))));
        }
        Ok(r)
    };
    let nut = check(4, "block less screw", &block, &a, Op::Difference, stats)?;
    let one = check(5, "nut less cutter", &nut, &b, Op::Difference, stats)?;
    let both = check(6, "screw and cutter", &a, &b, Op::Union, stats)?;
    let other = check(7, "block less screw and cutter", &block, &both, Op::Difference, stats)?;
    let part = check(8, "nut within cutter", &nut, &b, Op::Intersection, stats)?;
    let o = a.verts[0];
    let (v1, v2, v3, vn) = (one.volume_about(&o, 1.0), other.volume_about(&o, 1.0), part.volume_about(&o, 1.0), nut.volume_about(&o, 1.0));
    let slack = volume_tolerance(&block, &b) + volume_tolerance(&a, &b) + 1e-9 * vn.abs();
    if (v1 - v2).abs() > slack {
        return Err(fail(9, format!("the nut less the cutter is {v1} one way and {v2} the other")));
    }
    if (v1 + v3 - vn).abs() > slack {
        return Err(fail(9, format!("the nut's two parts {v1} + {v3} are not the nut {vn}")));
    }
    Ok(())
}
