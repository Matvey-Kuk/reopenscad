//! `projection(mesh, cut=)`: a solid flattened onto the XY plane.
//!
//! * `cut = false`: the shadow of the solid seen along Z, as the exact
//!   union of its upward-facing triangles. Triangles are merged in small
//!   neighbouring groups and the groups pairwise, so each step only has to
//!   arrange outlines, not every triangle against every other.
//! * `cut = true`: the cross-section in the plane `z = 0`.
//!
//! # Faces lying in the cutting plane
//!
//! The section is the one just above the plane: a vertex with `z` exactly 0
//! counts as below it. So a solid standing on the plane shows its footprint,
//! a solid hanging under the plane with its top face in it shows nothing,
//! and two solids touching in the plane show only the upper one. Points on
//! an edge that ends in the plane are that end point exactly; other points
//! are interpolated once per mesh edge, so the loops close exactly.

use crate::bool2d::{resolve, union, FillRule, FxMap};
use crate::error::Result;
use crate::predicates::{orient2d, P2};
use crate::shape2d::Shape2D;
use reopenscad_geom::Mesh;

/// `projection(cut = false)` / `projection(cut = true)`.
pub fn projection(mesh: &Mesh, cut: bool) -> Result<Shape2D> {
    if cut {
        section(mesh)
    } else {
        shadow(mesh)
    }
}

fn shadow(mesh: &Mesh) -> Result<Shape2D> {
    let Some((lo, hi)) = mesh.bounds() else { return Ok(Shape2D::default()) };
    let (w, h) = ((hi[0] - lo[0]).max(f64::MIN_POSITIVE), (hi[1] - lo[1]).max(f64::MIN_POSITIVE));
    // upward-facing triangles, keyed by the Z-order of their centres so
    // that neighbours in the list are neighbours in the plane
    let mut items: Vec<(u32, [P2; 3])> = Vec::with_capacity(mesh.tris.len() / 2);
    for t in &mesh.tris {
        let p = [mesh.verts[t[0] as usize], mesh.verts[t[1] as usize], mesh.verts[t[2] as usize]];
        let q: [P2; 3] = [[p[0][0] + 0.0, p[0][1] + 0.0], [p[1][0] + 0.0, p[1][1] + 0.0], [p[2][0] + 0.0, p[2][1] + 0.0]];
        if !(orient2d(q[0], q[1], q[2]) > 0.0) {
            continue;
        }
        let cx = (((q[0][0] + q[1][0] + q[2][0]) / 3.0 - lo[0]) / w * 65535.0) as u32;
        let cy = (((q[0][1] + q[1][1] + q[2][1]) / 3.0 - lo[1]) / h * 65535.0) as u32;
        let spread = |v: u32| {
            let mut v = v & 0xffff;
            v = (v | (v << 8)) & 0x00ff_00ff;
            v = (v | (v << 4)) & 0x0f0f_0f0f;
            v = (v | (v << 2)) & 0x3333_3333;
            (v | (v << 1)) & 0x5555_5555
        };
        items.push((spread(cx) | (spread(cy) << 1), q));
    }
    if items.is_empty() {
        return Ok(Shape2D::default());
    }
    items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)));
    const LEAF: usize = 64;
    let mut level: Vec<Shape2D> = Vec::with_capacity(items.len() / LEAF + 1);
    for chunk in items.chunks(LEAF) {
        let loops: Vec<Vec<P2>> = chunk.iter().map(|(_, q)| q.to_vec()).collect();
        level.push(resolve(&loops, FillRule::NonZero)?);
    }
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2 + 1);
        for pair in level.chunks(2) {
            next.push(if pair.len() == 2 { union(&pair[0], &pair[1])? } else { pair[0].clone() });
        }
        level = next;
    }
    Ok(level.pop().unwrap_or_default())
}

fn section(mesh: &Mesh) -> Result<Shape2D> {
    // a vertex exactly in the plane counts as below
    let above = |v: u32| mesh.verts[v as usize][2] > 0.0;
    // where a mesh edge meets the plane; `up` is above, `down` is not
    let mut ids: FxMap<(u32, u32), u32> = FxMap::default();
    let mut pts: Vec<P2> = Vec::new();
    let mut point = |up: u32, down: u32| -> u32 {
        *ids.entry((up, down)).or_insert_with(|| {
            let (a, b) = (mesh.verts[up as usize], mesh.verts[down as usize]);
            let p = if b[2] == 0.0 {
                [b[0] + 0.0, b[1] + 0.0]
            } else {
                // a.z > 0 > b.z
                let t = a[2] / (a[2] - b[2]);
                if t <= 0.5 {
                    [a[0] + t * (b[0] - a[0]) + 0.0, a[1] + t * (b[1] - a[1]) + 0.0]
                } else {
                    [b[0] - (1.0 - t) * (b[0] - a[0]) + 0.0, b[1] - (1.0 - t) * (b[1] - a[1]) + 0.0]
                }
            };
            pts.push(p);
            pts.len() as u32 - 1
        })
    };
    // every crossed triangle gives one piece of outline, material on its left
    let mut next: FxMap<u32, Vec<u32>> = FxMap::default();
    let mut starts: Vec<u32> = Vec::new();
    for t in &mesh.tris {
        let up = [above(t[0]), above(t[1]), above(t[2])];
        let n = up.iter().filter(|u| **u).count();
        if n == 0 || n == 3 {
            continue;
        }
        // rotate so that `a` is the odd one out
        let k = (0..3).find(|&k| up[k] == (n == 1)).unwrap_or(0);
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        let (from, to) = if n == 1 {
            // a above: from the edge a-b to the edge c-a
            (point(a, b), point(a, c))
        } else {
            // a below: from the edge b-a ... the mirror case runs the other way
            (point(c, a), point(b, a))
        };
        if from != to {
            next.entry(from).or_default().push(to);
            starts.push(from);
        }
    }
    let mut loops: Vec<Vec<P2>> = Vec::new();
    for s in starts {
        let mut cur = s;
        let mut ring: Vec<P2> = Vec::new();
        loop {
            let Some(to) = next.get_mut(&cur).and_then(|v| v.pop()) else { break };
            let p = pts[cur as usize];
            if ring.last() != Some(&p) {
                ring.push(p);
            }
            cur = to;
            if cur == s {
                break;
            }
        }
        while ring.len() > 1 && ring[0] == ring[ring.len() - 1] {
            ring.pop();
        }
        if ring.len() >= 3 {
            loops.push(ring);
        }
    }
    if loops.is_empty() {
        return Ok(Shape2D::default());
    }
    // outlines run counter-clockwise around material, clockwise around holes
    resolve(&loops, FillRule::Positive)
}
