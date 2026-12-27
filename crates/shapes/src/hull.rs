//! Convex hulls in 2D and 3D, decided with exact predicates.

use crate::bool2d::FxMap;
use crate::error::{Result, ShapeError};
use crate::predicates::{orient2d, P2};
use crate::shape2d::Shape2D;
use crate::transform::V3;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::predicates::{collinear, orient3d};
use reopenscad_geom::Mesh;

/// Convex hull of a point set as a counter-clockwise polygon without
/// collinear points. Fewer than three non-collinear points give an empty
/// list.
pub fn hull_points(points: &[P2]) -> Vec<P2> {
    let mut p: Vec<P2> = points.iter().map(|q| [q[0] + 0.0, q[1] + 0.0]).collect();
    p.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    p.dedup();
    if p.len() < 3 {
        return Vec::new();
    }
    let mut h: Vec<P2> = Vec::with_capacity(p.len() + 1);
    for &q in &p {
        while h.len() >= 2 && orient2d(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
            h.pop();
        }
        h.push(q);
    }
    let lower = h.len() + 1;
    for &q in p.iter().rev().skip(1) {
        while h.len() >= lower && orient2d(h[h.len() - 2], h[h.len() - 1], q) <= 0.0 {
            h.pop();
        }
        h.push(q);
    }
    h.pop();
    if h.len() < 3 {
        return Vec::new();
    }
    h
}

/// `hull()` of 2D shapes: the convex outline around all of them.
pub fn hull2d(shapes: &[&Shape2D]) -> Result<Shape2D> {
    let mut pts: Vec<P2> = Vec::new();
    for s in shapes {
        for c in s.contours() {
            pts.extend_from_slice(c);
        }
    }
    if pts.is_empty() {
        return Ok(Shape2D::default());
    }
    let h = hull_points(&pts);
    if h.is_empty() {
        return Err(ShapeError::geometry("hull: the points lie on one line, so the hull has no area"));
    }
    Ok(Shape2D::from_valid(vec![h]))
}

struct Face {
    v: [u32; 3],
    /// adj[i] is the face across the edge v[i] -> v[(i + 1) % 3]
    adj: [u32; 3],
    alive: bool,
    /// points strictly outside this face, with the farthest first
    outside: Vec<u32>,
}

fn dist_est(p: &[V3], f: &[u32; 3], q: V3) -> f64 {
    let (a, b, c) = (p[f[0] as usize], p[f[1] as usize], p[f[2] as usize]);
    let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    ((q[0] - a[0]) * n[0] + (q[1] - a[1]) * n[1] + (q[2] - a[2]) * n[2]) / len
}

/// `hull()` of 3D solids: the convex hull of all their vertices.
///
/// The result is closed and outward. Flat sides of the hull are single
/// convex polygons triangulated as a fan: points inside a flat side or on a
/// straight edge of the hull are not vertices of the result.
pub fn hull3d(meshes: &[&Mesh], src: SourceId) -> Result<Mesh> {
    let mut pts: Vec<V3> = Vec::new();
    for m in meshes {
        pts.extend_from_slice(&m.verts);
    }
    hull3d_points(&pts, src)
}

/// Convex hull of a 3D point set. See [`hull3d`].
pub fn hull3d_points(points: &[V3], src: SourceId) -> Result<Mesh> {
    // unique points
    let mut p: Vec<V3> = Vec::with_capacity(points.len());
    {
        let mut seen: FxMap<[u64; 3], ()> = FxMap::default();
        for q in points {
            if !(q[0].is_finite() && q[1].is_finite() && q[2].is_finite()) {
                return Err(ShapeError::geometry("hull: a point is not a finite number"));
            }
            let q = [q[0] + 0.0, q[1] + 0.0, q[2] + 0.0];
            if seen.insert([q[0].to_bits(), q[1].to_bits(), q[2].to_bits()], ()).is_none() {
                p.push(q);
            }
        }
    }
    let flat = || ShapeError::geometry("hull: the points lie in one plane, so the hull has no volume");
    if p.len() < 4 {
        return Err(flat());
    }
    // ---- a first tetrahedron ----
    let mut i0 = 0;
    for (i, q) in p.iter().enumerate() {
        if (q[0], q[1], q[2]) < (p[i0][0], p[i0][1], p[i0][2]) {
            i0 = i;
        }
    }
    let d2 = |a: V3, b: V3| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
    let mut i1 = usize::MAX;
    let mut best = -1.0;
    for (i, q) in p.iter().enumerate() {
        let d = d2(*q, p[i0]);
        if i != i0 && d > best {
            best = d;
            i1 = i;
        }
    }
    let mut i2 = usize::MAX;
    best = -1.0;
    for (i, q) in p.iter().enumerate() {
        if i == i0 || i == i1 {
            continue;
        }
        let (u, v) = ([p[i1][0] - p[i0][0], p[i1][1] - p[i0][1], p[i1][2] - p[i0][2]], [q[0] - p[i0][0], q[1] - p[i0][1], q[2] - p[i0][2]]);
        let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let a = c[0] * c[0] + c[1] * c[1] + c[2] * c[2];
        if a > best && !collinear(&p[i0], &p[i1], q) {
            best = a;
            i2 = i;
        }
    }
    if i2 == usize::MAX {
        return Err(ShapeError::geometry("hull: the points lie on one line, so the hull has no volume"));
    }
    let mut i3 = usize::MAX;
    best = -1.0;
    let base = [i0 as u32, i1 as u32, i2 as u32];
    for (i, q) in p.iter().enumerate() {
        let d = dist_est(&p, &base, *q).abs();
        if d > best && orient3d(&p[i0], &p[i1], &p[i2], q) != 0 {
            best = d;
            i3 = i;
        }
    }
    if i3 == usize::MAX {
        return Err(flat());
    }
    let (a, b, c, d) = if orient3d(&p[i0], &p[i1], &p[i2], &p[i3]) < 0 {
        (i0 as u32, i1 as u32, i2 as u32, i3 as u32)
    } else {
        (i0 as u32, i2 as u32, i1 as u32, i3 as u32)
    };
    // d is below abc: faces abc, and the three sides, all outward
    let mut faces: Vec<Face> = Vec::new();
    let tet = [[a, b, c], [a, d, b], [b, d, c], [c, d, a]];
    // adjacency of the tetrahedron by edge lookup
    {
        let mut edge: FxMap<(u32, u32), (u32, u8)> = FxMap::default();
        for (fi, f) in tet.iter().enumerate() {
            faces.push(Face { v: *f, adj: [u32::MAX; 3], alive: true, outside: Vec::new() });
            for k in 0..3 {
                edge.insert((f[k], f[(k + 1) % 3]), (fi as u32, k as u8));
            }
        }
        for fi in 0..4 {
            for k in 0..3 {
                let f = faces[fi].v;
                let (g, _) = edge[&(f[(k + 1) % 3], f[k])];
                faces[fi].adj[k] = g;
            }
        }
    }
    // ---- outside sets ----
    let assign = |faces: &mut Vec<Face>, p: &[V3], candidates: &[u32], range: std::ops::Range<usize>| {
        for &q in candidates {
            for fi in range.clone() {
                let f = faces[fi].v;
                if orient3d(&p[f[0] as usize], &p[f[1] as usize], &p[f[2] as usize], &p[q as usize]) > 0 {
                    let far = match faces[fi].outside.first() {
                        Some(&o) => dist_est(p, &f, p[q as usize]) > dist_est(p, &f, p[o as usize]),
                        None => false,
                    };
                    faces[fi].outside.push(q);
                    if far {
                        let last = faces[fi].outside.len() - 1;
                        faces[fi].outside.swap(0, last);
                    }
                    break;
                }
            }
        }
    };
    let all: Vec<u32> = (0..p.len() as u32).filter(|i| ![a, b, c, d].contains(i)).collect();
    assign(&mut faces, &p, &all, 0..4);

    let mut pending: Vec<u32> = (0..4).collect();
    let mut visible: Vec<u32> = Vec::new();
    let mut mark: Vec<u32> = vec![0; 4]; // visit stamp per face
    let mut stamp = 0u32;
    let mut orphans: Vec<u32> = Vec::new();
    let mut horizon: Vec<(u32, u32, u32)> = Vec::new(); // (from, to, face beyond)
    while let Some(fi) = pending.pop() {
        if !faces[fi as usize].alive || faces[fi as usize].outside.is_empty() {
            continue;
        }
        let q = faces[fi as usize].outside[0];
        let qp = p[q as usize];
        // every face that sees q, or has q in its plane
        stamp += 1;
        visible.clear();
        horizon.clear();
        mark.resize(faces.len(), 0);
        mark[fi as usize] = stamp;
        visible.push(fi);
        let mut k = 0;
        while k < visible.len() {
            let f = visible[k] as usize;
            k += 1;
            for e in 0..3 {
                let g = faces[f].adj[e];
                if mark[g as usize] == stamp {
                    continue;
                }
                let gv = faces[g as usize].v;
                if orient3d(&p[gv[0] as usize], &p[gv[1] as usize], &p[gv[2] as usize], &qp) >= 0 {
                    mark[g as usize] = stamp;
                    visible.push(g);
                } else {
                    horizon.push((faces[f].v[e], faces[f].v[(e + 1) % 3], g));
                }
            }
        }
        // a horizon edge may have been recorded before its far face turned
        // out to be visible through another edge
        horizon.retain(|h| mark[h.2 as usize] != stamp);
        orphans.clear();
        for &f in &visible {
            faces[f as usize].alive = false;
            orphans.append(&mut faces[f as usize].outside);
        }
        // a cone of new faces from the horizon to q
        let first_new = faces.len();
        let mut by_from: FxMap<u32, u32> = FxMap::default();
        for &(u, v, g) in &horizon {
            let id = faces.len() as u32;
            // new face (u, v, q): edge 0 = u->v borders g
            faces.push(Face { v: [u, v, q], adj: [g, u32::MAX, u32::MAX], alive: true, outside: Vec::new() });
            // fix g's link back
            let gf = &mut faces[g as usize];
            for e in 0..3 {
                if gf.v[e] == v && gf.v[(e + 1) % 3] == u {
                    gf.adj[e] = id;
                }
            }
            by_from.insert(u, id);
        }
        for id in first_new..faces.len() {
            let [u, v, _] = faces[id].v;
            // edge 1 = v->q borders the new face that starts at v; edge 2 = q->u borders the one ending at u
            let next = *by_from.get(&v).ok_or_else(|| ShapeError::geometry("hull: horizon is not a closed loop (internal error)"))?;
            faces[id].adj[1] = next;
            faces[next as usize].adj[2] = id as u32;
            let _ = u;
        }
        mark.resize(faces.len(), 0);
        let cand: Vec<u32> = orphans.iter().copied().filter(|&o| o != q).collect();
        let end = faces.len();
        assign(&mut faces, &p, &cand, first_new..end);
        for id in first_new..faces.len() {
            pending.push(id as u32);
        }
    }

    // ---- merge coplanar neighbours into flat sides ----
    let alive: Vec<u32> = (0..faces.len() as u32).filter(|&f| faces[f as usize].alive).collect();
    let mut parent: Vec<u32> = (0..faces.len() as u32).collect();
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    }
    for &f in &alive {
        let fv = faces[f as usize].v;
        for e in 0..3 {
            let g = faces[f as usize].adj[e];
            if g < f {
                continue;
            }
            let gv = faces[g as usize].v;
            // the vertex of g that is not on the shared edge
            let opp = gv.iter().copied().find(|x| *x != fv[e] && *x != fv[(e + 1) % 3]).unwrap();
            if orient3d(&p[fv[0] as usize], &p[fv[1] as usize], &p[fv[2] as usize], &p[opp as usize]) == 0 {
                let (x, y) = (find(&mut parent, f), find(&mut parent, g));
                if x != y {
                    parent[x.max(y) as usize] = x.min(y);
                }
            }
        }
    }
    let mut groups: FxMap<u32, Vec<u32>> = FxMap::default();
    let mut roots: Vec<u32> = Vec::new();
    for &f in &alive {
        let r = find(&mut parent, f);
        let e = groups.entry(r).or_default();
        if e.is_empty() {
            roots.push(r);
        }
        e.push(f);
    }
    let mut remap: Vec<u32> = vec![u32::MAX; p.len()];
    let mut verts: Vec<V3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut flat2: Vec<(P2, u32)> = Vec::new();
    for r in roots {
        let group = &groups[&r];
        let f0 = faces[group[0] as usize].v;
        let (pa, pb, pc) = (p[f0[0] as usize], p[f0[1] as usize], p[f0[2] as usize]);
        // Dropping one coordinate is an exact map, so 2D orientation tests
        // on the projection are exact. Drop the axis the normal leans to.
        let n = {
            let (u, v) = ([pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]], [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]]);
            [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
        };
        let mut ax = 0;
        for k in 1..3 {
            if n[k].abs() > n[ax].abs() {
                ax = k;
            }
        }
        let proj = |q: V3| -> P2 { [q[(ax + 1) % 3], q[(ax + 2) % 3]] };
        let mut o = orient2d(proj(pa), proj(pb), proj(pc));
        if o == 0.0 {
            // rounding hid the true dominant axis: try the others
            for k in 0..3 {
                let pr = |q: V3| -> P2 { [q[(k + 1) % 3], q[(k + 2) % 3]] };
                if orient2d(pr(pa), pr(pb), pr(pc)) != 0.0 {
                    ax = k;
                    break;
                }
            }
            let pr = |q: V3| -> P2 { [q[(ax + 1) % 3], q[(ax + 2) % 3]] };
            o = orient2d(pr(pa), pr(pb), pr(pc));
        }
        let proj = |q: V3| -> P2 { [q[(ax + 1) % 3], q[(ax + 2) % 3]] };
        flat2.clear();
        for &f in group {
            for &v in &faces[f as usize].v {
                flat2.push((proj(p[v as usize]), v));
            }
        }
        flat2.sort_unstable_by(|x, y| x.0[0].total_cmp(&y.0[0]).then(x.0[1].total_cmp(&y.0[1])));
        flat2.dedup_by(|x, y| x.1 == y.1);
        // monotone chain on (point, id)
        let mut h: Vec<(P2, u32)> = Vec::with_capacity(flat2.len() + 1);
        for &q in flat2.iter() {
            while h.len() >= 2 && orient2d(h[h.len() - 2].0, h[h.len() - 1].0, q.0) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        let lower = h.len() + 1;
        for &q in flat2.iter().rev().skip(1) {
            while h.len() >= lower && orient2d(h[h.len() - 2].0, h[h.len() - 1].0, q.0) <= 0.0 {
                h.pop();
            }
            h.push(q);
        }
        h.pop();
        if h.len() < 3 {
            return Err(ShapeError::geometry("hull: a flat side has no area (internal error)"));
        }
        if o < 0.0 {
            h.reverse();
        }
        let mut id = |v: u32, verts: &mut Vec<V3>| -> u32 {
            if remap[v as usize] == u32::MAX {
                remap[v as usize] = verts.len() as u32;
                verts.push(p[v as usize]);
            }
            remap[v as usize]
        };
        let v0 = id(h[0].1, &mut verts);
        for k in 1..h.len() - 1 {
            let (v1, v2) = (id(h[k].1, &mut verts), id(h[k + 1].1, &mut verts));
            tris.push([v0, v1, v2]);
        }
    }
    Ok(Mesh { verts, src: vec![src; tris.len()], tris })
}
