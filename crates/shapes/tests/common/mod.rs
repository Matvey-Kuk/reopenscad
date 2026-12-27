#![allow(dead_code)]
//! Shared test helpers: a strict mesh checker and a small PRNG.

use reopenscad_shapes::{Mesh, Shape2D};
use std::collections::{HashMap, HashSet};

pub struct Stats {
    pub volume: f64,
    pub area: f64,
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub tris: usize,
    pub verts: usize,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Checks everything the crate promises about a mesh and returns an error
/// string describing the first violation.
pub fn check_mesh(m: &Mesh, src: u32) -> Result<Stats, String> {
    if m.tris.is_empty() {
        return Err("no triangles".into());
    }
    // The shared definition of a valid closed mesh ...
    m.validate().map_err(|e| format!("geom validate: {e}"))?;
    // ... and the stricter promises of this crate, checked independently.
    let s = check_strict(m, src)?;
    let (gv, ga) = (m.volume(), m.area());
    if (gv - s.volume).abs() > s.volume.abs() * 1e-9 || (ga - s.area).abs() > s.area * 1e-9 {
        return Err(format!("volume/area disagree with geom: {gv} vs {}, {ga} vs {}", s.volume, s.area));
    }
    match m.bounds() {
        Some((lo, hi)) if lo == s.min && hi == s.max => {}
        other => return Err(format!("bounds disagree with geom: {other:?} vs {:?} {:?}", s.min, s.max)),
    }
    Ok(s)
}

fn check_strict(m: &Mesh, src: u32) -> Result<Stats, String> {
    if m.src.len() != m.tris.len() {
        return Err(format!("src has {} entries for {} triangles", m.src.len(), m.tris.len()));
    }
    if m.src.iter().any(|s| *s != src) {
        return Err("a triangle has the wrong source id".into());
    }
    let mut seen: HashSet<[u64; 3]> = HashSet::with_capacity(m.verts.len());
    for (i, v) in m.verts.iter().enumerate() {
        if !(v[0].is_finite() && v[1].is_finite() && v[2].is_finite()) {
            return Err(format!("vertex {i} is not finite: {v:?}"));
        }
        if !seen.insert([(v[0] + 0.0).to_bits(), (v[1] + 0.0).to_bits(), (v[2] + 0.0).to_bits()]) {
            return Err(format!("duplicate vertex {i} at {v:?}"));
        }
    }
    let mut used = vec![false; m.verts.len()];
    let mut edges: HashMap<(u32, u32), u32> = HashMap::with_capacity(m.tris.len() * 3);
    let o = m.verts[0];
    let mut vol6 = 0.0;
    let mut area2 = 0.0;
    let mut scale2: f64 = 0.0;
    for (ti, t) in m.tris.iter().enumerate() {
        for &i in t {
            if i as usize >= m.verts.len() {
                return Err(format!("triangle {ti} uses vertex {i} out of range"));
            }
            used[i as usize] = true;
        }
        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
            return Err(format!("triangle {ti} repeats a vertex: {t:?}"));
        }
        let (a, b, c) = (m.verts[t[0] as usize], m.verts[t[1] as usize], m.verts[t[2] as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let nn = dot(n, n).sqrt();
        let longest = dot(sub(b, a), sub(b, a)).max(dot(sub(c, a), sub(c, a))).max(dot(sub(c, b), sub(c, b)));
        scale2 = scale2.max(longest);
        // zero area, or a needle so thin it is numerically collinear
        if !(nn > 0.0) || nn < longest * 1e-13 {
            return Err(format!("triangle {ti} has no area: {a:?} {b:?} {c:?}"));
        }
        area2 += nn;
        vol6 += dot(sub(a, o), cross(sub(b, o), sub(c, o)));
        for k in 0..3 {
            let e = (t[k], t[(k + 1) % 3]);
            let count = edges.entry(e).or_insert(0);
            *count += 1;
            if *count > 1 {
                return Err(format!("directed edge {e:?} is used twice"));
            }
        }
    }
    for (&(a, b), _) in &edges {
        if !edges.contains_key(&(b, a)) {
            return Err(format!(
                "open edge {a}-{b}: {:?} to {:?}",
                m.verts[a as usize], m.verts[b as usize]
            ));
        }
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return Err(format!("vertex {i} is not used by any triangle"));
    }
    if !(vol6 > 0.0) {
        return Err(format!("volume is not positive: {}", vol6 / 6.0));
    }
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for v in &m.verts {
        for k in 0..3 {
            min[k] = min[k].min(v[k]);
            max[k] = max[k].max(v[k]);
        }
    }
    Ok(Stats { volume: vol6 / 6.0, area: area2 / 2.0, min, max, tris: m.tris.len(), verts: m.verts.len() })
}

#[track_caller]
pub fn valid(m: &Mesh, src: u32) -> Stats {
    match check_mesh(m, src) {
        Ok(s) => s,
        Err(e) => panic!("invalid mesh: {e}"),
    }
}

/// Checks a triangulation of a shape: every triangle strictly CCW, the
/// count matches, areas add up, and every outline edge is used exactly once
/// while every inner edge is used once in each direction.
pub fn check_triangulation(shape: &Shape2D, tris: &[[u32; 3]]) -> Result<(), String> {
    let pts: Vec<[f64; 2]> = shape.contours().iter().flatten().copied().collect();
    let n = pts.len();
    let holes_and_outers = shape.contours().len();
    let outers = {
        // outer contours are CCW
        shape
            .contours()
            .iter()
            .filter(|c| reopenscad_shapes::shape2d::contour_is_ccw(c))
            .count()
    };
    let holes = holes_and_outers - outers;
    let expect = n + 2 * holes - 2 * outers;
    if tris.len() != expect {
        return Err(format!("{} triangles, expected {}", tris.len(), expect));
    }
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    let mut area = 0.0;
    for t in tris {
        let (a, b, c) = (pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize]);
        let o = reopenscad_shapes::orient2d(a, b, c);
        if !(o > 0.0) {
            return Err(format!("triangle {t:?} is not counter-clockwise: {a:?} {b:?} {c:?}"));
        }
        area += ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * 0.5;
        for k in 0..3 {
            let e = (t[k], t[(k + 1) % 3]);
            if edges.insert(e, 1).is_some() {
                return Err(format!("edge {e:?} used twice"));
            }
        }
    }
    let mut boundary: HashSet<(u32, u32)> = HashSet::new();
    let mut base = 0u32;
    for c in shape.contours() {
        let m = c.len() as u32;
        for i in 0..m {
            boundary.insert((base + i, base + (i + 1) % m));
        }
        base += m;
    }
    for e in &boundary {
        if !edges.contains_key(e) {
            return Err(format!("outline edge {e:?} is missing"));
        }
        if edges.contains_key(&(e.1, e.0)) {
            return Err(format!("outline edge {e:?} has a triangle on its outside"));
        }
    }
    for (&(a, b), _) in &edges {
        if !boundary.contains(&(a, b)) && !edges.contains_key(&(b, a)) {
            return Err(format!("inner edge {a}-{b} has no twin"));
        }
    }
    let want = shape.area();
    if (area - want).abs() > want.abs() * 1e-9 + 1e-12 {
        return Err(format!("triangle area {area} differs from shape area {want}"));
    }
    Ok(())
}

/// xorshift64*: small, fast, deterministic.
pub struct Rng(pub u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    /// Uniform in [0, 1).
    pub fn f(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.f()
    }
    /// Log-uniform in [lo, hi).
    pub fn log(&mut self, lo: f64, hi: f64) -> f64 {
        (lo.ln() + (hi.ln() - lo.ln()) * self.f()).exp()
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    pub fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }
}

/// Area of a regular polygon with `n` corners on a circle of radius `r`.
pub fn ngon_area(r: f64, n: u32) -> f64 {
    0.5 * n as f64 * r * r * (std::f64::consts::TAU / n as f64).sin()
}

#[track_caller]
pub fn close(got: f64, want: f64, rel: f64) {
    assert!(
        (got - want).abs() <= want.abs() * rel,
        "got {got}, want {want} (relative error {:.3e}, allowed {rel:.1e})",
        ((got - want) / want).abs()
    );
}

/// `want * (1 - rel_under) <= got <= want * (1 + tiny)`: inscribed facets
/// only ever lose volume.
#[track_caller]
pub fn under(got: f64, want: f64, rel_under: f64) {
    assert!(
        got <= want * (1.0 + 1e-12) && got >= want * (1.0 - rel_under),
        "got {got}, want {want} minus at most {:.3e} relative; deficit is {:.3e}",
        rel_under,
        (want - got) / want
    );
}
