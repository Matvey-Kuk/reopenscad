//! Exact plane sections of triangle meshes.
//!
//! A vertex lying exactly on the plane is treated as infinitesimally to one
//! side, so every triangle contributes zero or one segment and a closed mesh
//! always gives closed loops. Points on a shared mesh edge are computed the
//! same way from both triangles, so loops chain by exact coordinates.

use crate::par;

type V3 = [f64; 3];

/// One oriented piece of a section. Following `a -> b` keeps a consistent
/// side of the solid on the left for every segment of a mesh.
pub type Segment = [V3; 2];

#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pub points: Vec<V3>,
    /// The last point connects back to the first.
    pub closed: bool,
}

/// Intersects the mesh with the plane `coordinate[axis] == value`.
///
/// `nudge_up` decides ties: when true the plane is treated as infinitesimally
/// above `value`, so a face lying exactly in the plane counts as below it.
/// Pick it so the plane leans towards the middle of the part; then a cut at
/// the very bottom or top still shows that face's outline.
pub fn section_segments(verts: &[V3], tris: &[[u32; 3]], axis: usize, value: f64, nudge_up: bool) -> Vec<Segment> {
    const CH: usize = 1 << 16;
    let above = |v: f64| if nudge_up { v > value } else { v >= value };
    let point = |i: u32, j: u32| -> V3 {
        let (i, j) = if i < j { (i, j) } else { (j, i) };
        let (p, q) = (verts[i as usize], verts[j as usize]);
        // An end lying exactly in the plane is the crossing itself, so every
        // edge around that vertex agrees on the point.
        if p[axis] == value {
            return p;
        }
        if q[axis] == value {
            return q;
        }
        let t = (value - p[axis]) / (q[axis] - p[axis]);
        let mut r = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t];
        r[axis] = value;
        r
    };
    let parts = par::par_map(tris.len().div_ceil(CH), |j| {
        let mut out = Vec::new();
        for t in &tris[j * CH..((j + 1) * CH).min(tris.len())] {
            if t.iter().any(|i| *i as usize >= verts.len()) {
                continue;
            }
            let s = [above(verts[t[0] as usize][axis]), above(verts[t[1] as usize][axis]), above(verts[t[2] as usize][axis])];
            if s[0] == s[1] && s[1] == s[2] {
                continue;
            }
            let (mut up, mut down) = ([0.0; 3], [0.0; 3]);
            for k in 0..3 {
                let n = (k + 1) % 3;
                if !s[k] && s[n] {
                    up = point(t[k], t[n]);
                } else if s[k] && !s[n] {
                    down = point(t[k], t[n]);
                }
            }
            if up != down && up.iter().chain(down.iter()).all(|c| c.is_finite()) {
                out.push([up, down]);
            }
        }
        out
    });
    let mut all = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
    for p in parts {
        all.extend_from_slice(&p);
    }
    all
}

fn key(p: V3) -> [u64; 3] {
    p.map(|c| (c + 0.0).to_bits())
}

/// Joins segments end to start into polylines. Closed loops come out closed;
/// anything else (an open mesh, a non-manifold spot) comes out open.
pub fn chain(segs: &[Segment]) -> Vec<Polyline> {
    let n = segs.len();
    let mut starts: Vec<([u64; 3], u32)> = segs.iter().enumerate().map(|(i, s)| (key(s[0]), i as u32)).collect();
    starts.sort_unstable();
    let mut ends: Vec<[u64; 3]> = segs.iter().map(|s| key(s[1])).collect();
    ends.sort_unstable();
    let mut used = vec![false; n];
    let next = |k: [u64; 3], used: &[bool]| -> Option<usize> {
        let mut i = starts.partition_point(|s| s.0 < k);
        while i < n && starts[i].0 == k {
            if !used[starts[i].1 as usize] {
                return Some(starts[i].1 as usize);
            }
            i += 1;
        }
        None
    };
    let mut out = Vec::new();
    let walk = |first: usize, used: &mut Vec<bool>, out: &mut Vec<Polyline>| {
        let mut pts = vec![segs[first][0]];
        let mut cur = first;
        loop {
            used[cur] = true;
            let end = segs[cur][1];
            if key(end) == key(pts[0]) {
                out.push(Polyline { points: pts, closed: true });
                return;
            }
            pts.push(end);
            match next(key(end), used) {
                Some(nx) => cur = nx,
                None => {
                    out.push(Polyline { points: pts, closed: false });
                    return;
                }
            }
        }
    };
    // Open chains first, from segments nothing leads into.
    for i in 0..n {
        if !used[i] && ends.binary_search(&key(segs[i][0])).is_err() {
            walk(i, &mut used, &mut out);
        }
    }
    for i in 0..n {
        if !used[i] {
            walk(i, &mut used, &mut out);
        }
    }
    out
}

/// Signed area of a closed polyline projected along `axis` (shoelace).
pub fn loop_area(p: &Polyline, axis: usize) -> f64 {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let n = p.points.len();
    let mut a = 0.0;
    for i in 0..n {
        let (p0, p1) = (p.points[i], p.points[(i + 1) % n]);
        a += p0[u] * p1[v] - p1[u] * p0[v];
    }
    a / 2.0
}

/// Accumulates non-zero-winding coverage of pixel-space segments
/// `[x0, y0, x1, y1]` into `cov` (`w * h`, values 0..=1).
pub(crate) fn fill_coverage(segs: &[[f64; 4]], w: usize, h: usize, cov: &mut [f32]) {
    const SUB: usize = 4;
    let mut rows: Vec<Vec<u32>> = vec![Vec::new(); h];
    for (i, s) in segs.iter().enumerate() {
        let (y0, y1) = (s[1].min(s[3]), s[1].max(s[3]));
        if !(y0.is_finite() && y1.is_finite()) || y1 < 0.0 || y0 >= h as f64 {
            continue;
        }
        for r in rows.iter_mut().take((y1.floor() as usize).min(h - 1) + 1).skip(y0.floor().max(0.0) as usize) {
            r.push(i as u32);
        }
    }
    let lines = par::par_map(h, |y| {
        let mut line = vec![0f32; w];
        let mut xs: Vec<(f64, i32)> = Vec::new();
        for k in 0..SUB {
            let ys = y as f64 + (k as f64 + 0.5) / SUB as f64;
            xs.clear();
            for i in &rows[y] {
                let s = segs[*i as usize];
                if (s[1] <= ys) != (s[3] <= ys) {
                    let x = s[0] + (s[2] - s[0]) * (ys - s[1]) / (s[3] - s[1]);
                    xs.push((x, if s[3] > s[1] { 1 } else { -1 }));
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for j in 0..xs.len().saturating_sub(1) {
                wind += xs[j].1;
                if wind == 0 {
                    continue;
                }
                let (xa, xb) = (xs[j].0.max(0.0), xs[j + 1].0.min(w as f64));
                if xb <= xa {
                    continue;
                }
                let (ia, ib) = (xa.floor() as usize, (xb.ceil() as usize).min(w));
                for (px, c) in line.iter_mut().enumerate().take(ib).skip(ia) {
                    let o = (px as f64 + 1.0).min(xb) - (px as f64).max(xa);
                    if o > 0.0 {
                        *c += o as f32 / SUB as f32;
                    }
                }
            }
        }
        line
    });
    for (y, line) in lines.iter().enumerate() {
        for (x, c) in line.iter().enumerate() {
            let d = &mut cov[y * w + x];
            *d = (*d + c).min(1.0);
        }
    }
}
