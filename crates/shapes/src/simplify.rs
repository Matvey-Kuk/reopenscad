//! Merging the triangles of flat faces.
//!
//! The exact mesh boolean cuts faces where solids meet and leaves the
//! pieces as they fall: after a few unions a flat side can consist of
//! hundreds of slivers. [`merge_coplanar`] puts every flat face back
//! together and triangulates it afresh with as few triangles as its outline
//! needs.

use crate::bool2d::FxMap;
use crate::predicates::P2;
use crate::shape2d::Shape2D;
use crate::transform::V3;
use crate::triangulate::triangulate;
use reopenscad_geom::predicates::{collinear, orient3d};
use reopenscad_geom::Mesh;

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

/// Re-triangulates every flat face of a closed mesh.
///
/// Triangles belong to one face when they are neighbours, lie exactly in
/// one plane facing the same way and carry the same source id. Vertices
/// inside a face, and vertices in the middle of a straight edge between two
/// faces, are dropped. The solid itself does not change by a single point.
/// A mesh that cannot be improved, or is not closed, is returned as it is.
pub fn merge_coplanar(mesh: &Mesh) -> Mesh {
    try_merge(mesh).unwrap_or_else(|| mesh.clone())
}

fn try_merge(mesh: &Mesh) -> Option<Mesh> {
    let nt = mesh.tris.len();
    if nt < 4 {
        return None;
    }
    let p = |v: u32| -> &V3 { &mesh.verts[v as usize] };
    let mut twin: FxMap<(u32, u32), u32> = FxMap::with_capacity_and_hasher(nt * 3, Default::default());
    for (ti, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            if twin.insert((t[k], t[(k + 1) % 3]), ti as u32).is_some() {
                return None;
            }
        }
    }
    // plane of every triangle: the axis to drop and the sign of the normal there
    let axis: Vec<(usize, f64)> = mesh
        .tris
        .iter()
        .map(|t| {
            let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
            let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let mut k = 0;
            for i in 1..3 {
                if n[i].abs() > n[k].abs() {
                    k = i;
                }
            }
            (k, n[k])
        })
        .collect();
    let flat = |q: &V3, k: usize| -> P2 { [q[(k + 1) % 3], q[(k + 2) % 3]] };
    // ---- faces ----
    let mut parent: Vec<u32> = (0..nt as u32).collect();
    for (ti, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            let o = *twin.get(&(v, u))?;
            if (o as usize) <= ti || mesh.src[o as usize] != mesh.src[ti] {
                continue;
            }
            let ot = mesh.tris[o as usize];
            let far = *ot.iter().find(|x| **x != u && **x != v)?;
            if orient3d(p(t[0]), p(t[1]), p(t[2]), p(far)) != 0 {
                continue;
            }
            // in one plane; but not folded back onto itself
            let (ax, sign) = axis[ti];
            if !(sign != 0.0) {
                continue;
            }
            let near = t[(k + 2) % 3];
            let s1 = crate::predicates::orient2d(flat(p(u), ax), flat(p(v), ax), flat(p(near), ax));
            let s2 = crate::predicates::orient2d(flat(p(u), ax), flat(p(v), ax), flat(p(far), ax));
            if !(s1 * s2 < 0.0) {
                continue;
            }
            let (x, y) = (find(&mut parent, ti as u32), find(&mut parent, o));
            if x != y {
                parent[x.max(y) as usize] = x.min(y);
            }
        }
    }
    let group: Vec<u32> = (0..nt as u32).map(|t| find(&mut parent, t)).collect();
    if (0..nt).all(|t| group[t] == t as u32) {
        return None;
    }
    // ---- which vertices stay ----
    // edges between two faces, per vertex (up to two remembered)
    let nv = mesh.verts.len();
    let mut feat: Vec<(u32, [u32; 2])> = vec![(0, [u32::MAX; 2]); nv];
    for (ti, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            let o = twin[&(v, u)];
            if group[o as usize] != group[ti] && u < v {
                for (a, b) in [(u, v), (v, u)] {
                    let f = &mut feat[a as usize];
                    if f.0 < 2 {
                        f.1[f.0 as usize] = b;
                    }
                    f.0 += 1;
                }
            }
        }
    }
    let mut keep = vec![true; nv];
    for v in 0..nv {
        let (count, ends) = feat[v];
        if count == 0 {
            keep[v] = false;
        } else if count == 2 {
            let (a, b, c) = (p(ends[0]), &mesh.verts[v], p(ends[1]));
            // straight through, not doubling back
            let dot = (a[0] - b[0]) * (c[0] - b[0]) + (a[1] - b[1]) * (c[1] - b[1]) + (a[2] - b[2]) * (c[2] - b[2]);
            if collinear(a, b, c) && dot < 0.0 {
                keep[v] = false;
            }
        }
    }
    // ---- outline loops of every face ----
    let mut tri_of_group: FxMap<u32, Vec<u32>> = FxMap::default();
    let mut roots: Vec<u32> = Vec::new();
    for t in 0..nt as u32 {
        let e = tri_of_group.entry(group[t as usize]).or_default();
        if e.is_empty() {
            roots.push(group[t as usize]);
        }
        e.push(t);
    }
    let boundary = |ti: u32, k: usize| -> bool {
        let t = mesh.tris[ti as usize];
        group[twin[&(t[(k + 1) % 3], t[k])] as usize] != group[ti as usize]
    };
    let mut out_tris: Vec<[u32; 3]> = Vec::with_capacity(nt / 2);
    let mut out_src = Vec::with_capacity(nt / 2);
    let mut done: FxMap<(u32, u32), ()> = FxMap::default();
    for r in roots {
        let members = &tri_of_group[&r];
        let src = mesh.src[r as usize];
        if members.len() == 1 {
            let t = mesh.tris[r as usize];
            if !(keep[t[0] as usize] && keep[t[1] as usize] && keep[t[2] as usize]) {
                return None;
            }
            out_tris.push(t);
            out_src.push(src);
            continue;
        }
        let (ax, sign) = axis[r as usize];
        let mut loops: Vec<Vec<u32>> = Vec::new();
        for &ti in members {
            for k in 0..3 {
                if !boundary(ti, k) {
                    continue;
                }
                let t = mesh.tris[ti as usize];
                if done.contains_key(&(t[k], t[(k + 1) % 3])) {
                    continue;
                }
                // walk the outline, turning around each vertex inside the face
                let mut ring: Vec<u32> = Vec::new();
                let (mut ct, mut ck) = (ti, k);
                let mut guard = 0usize;
                loop {
                    let tt = mesh.tris[ct as usize];
                    done.insert((tt[ck], tt[(ck + 1) % 3]), ());
                    ring.push(tt[ck]);
                    // next edge out of the head vertex
                    let (mut nt_, mut nk) = (ct, (ck + 1) % 3);
                    while !boundary(nt_, nk) {
                        let t2 = mesh.tris[nt_ as usize];
                        let (a, b) = (t2[nk], t2[(nk + 1) % 3]);
                        let o = twin[&(b, a)];
                        let ot = mesh.tris[o as usize];
                        let pos = (0..3).find(|&i| ot[i] == b && ot[(i + 1) % 3] == a)?;
                        nt_ = o;
                        nk = (pos + 1) % 3;
                        guard += 1;
                        if guard > 4 * nt {
                            return None;
                        }
                    }
                    ct = nt_;
                    ck = nk;
                    if ct == ti && ck == k {
                        break;
                    }
                    guard += 1;
                    if guard > 4 * nt {
                        return None;
                    }
                }
                ring.retain(|v| keep[*v as usize]);
                if ring.len() < 3 {
                    return None;
                }
                loops.push(ring);
            }
        }
        // triangulate in the face's own plane
        let mut ids: Vec<u32> = Vec::new();
        let mut contours: Vec<Vec<P2>> = Vec::with_capacity(loops.len());
        for l in &loops {
            let it: Box<dyn Iterator<Item = &u32>> = if sign > 0.0 { Box::new(l.iter()) } else { Box::new(l.iter().rev()) };
            let mut c = Vec::with_capacity(l.len());
            for &v in it {
                ids.push(v);
                c.push(flat(p(v), ax));
            }
            contours.push(c);
        }
        let shape = Shape2D::from_valid(contours);
        if shape.validate().is_err() {
            return None;
        }
        let tris = triangulate(&shape).ok()?;
        for t in tris {
            let (a, b, c) = (ids[t[0] as usize], ids[t[1] as usize], ids[t[2] as usize]);
            out_tris.push(if sign > 0.0 { [a, b, c] } else { [a, c, b] });
            out_src.push(src);
        }
    }
    if out_tris.len() >= nt {
        return None;
    }
    // ---- drop unused vertices ----
    let mut remap = vec![u32::MAX; nv];
    let mut verts: Vec<V3> = Vec::new();
    for t in out_tris.iter_mut() {
        for v in t.iter_mut() {
            if remap[*v as usize] == u32::MAX {
                remap[*v as usize] = verts.len() as u32;
                verts.push(mesh.verts[*v as usize]);
            }
            *v = remap[*v as usize];
        }
    }
    let merged = Mesh { verts, tris: out_tris, src: out_src };
    merged.validate().ok()?;
    Some(merged)
}
