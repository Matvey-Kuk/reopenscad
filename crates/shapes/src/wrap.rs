//! `wrap(d)`: bends flat geometry around a cylinder.
//!
//! # The mapping
//!
//! The cylinder stands on the Z axis and has diameter `d`. Of the flat
//! input,
//!
//! * X becomes the distance around the cylinder, `x = 0` at the front
//!   (the -Y side) and +X to the right as seen from outside;
//! * Y becomes the height along the axis (world Z);
//! * Z becomes the distance from the cylinder's surface, + outward.
//!
//! So a label made as `linear_extrude(1) text("...")` (lying on XY, 1 mm
//! thick in Z) ends up readable on the outside of the cylinder, standing
//! 1 mm proud. Move it down in Z first to sink it into the surface.
//!
//! In formulas: `(x, y, z) -> ((r + z) sin a, -(r + z) cos a, y)` with
//! `r = d / 2`, `a = x / r`.
//!
//! # Curving
//!
//! The input is first cut along planes `x = k w`, `w` being one facet of a
//! circle of the outermost radius under `$fe` / `$fn`. No triangle then
//! spans more than one facet, and a long flat face becomes a curved one.
//! The cuts are at the same places for every part wrapped on the same
//! diameter.
//!
//! # Limits
//!
//! * More than one full turn is an error, and so is exactly one: the two
//!   ends would lie face on face. Leave a gap, or build a ring another way.
//! * Geometry that reaches the axis (`z <= -d/2`) is an error.
//! * Vertices closer to a cutting plane than a ten-millionth of a facet
//!   width are moved onto it.
//! * The result goes through the exact self-intersection test, like every
//!   other shape.
//! * Volume changes by the factor `1 + zc / r`, `zc` being the height of
//!   the centre of gravity over the surface, minus the usual facet loss.

use crate::bool2d::FxMap;
use crate::error::{positive, Result, ShapeError};
use crate::shape2d::fmt_num;
use crate::tess::Tess;
use crate::transform::V3;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// `wrap(d)` applied to a solid. See the module documentation.
pub fn wrap(mesh: &Mesh, d: f64, tess: &Tess) -> Result<Mesh> {
    positive("wrap d", d)?;
    let r = d / 2.0;
    let Some((lo, hi)) = mesh.bounds() else { return Ok(Mesh::default()) };
    if !(r + lo[2] > 0.0) {
        return Err(ShapeError::param(format!(
            "wrap(d = {}): the geometry reaches {} below the surface, to the axis of the cylinder or beyond; keep it above z = {}",
            fmt_num(d),
            fmt_num(-lo[2]),
            fmt_num(-r)
        )));
    }
    let around = 2.0 * std::f64::consts::PI * r;
    let width = hi[0] - lo[0];
    if !(width < around * (1.0 - 1e-9)) {
        return Err(ShapeError::param(format!(
            "wrap(d = {}): the geometry is {} wide but the cylinder is only {} around; \
             it would {}. Make it narrower and leave a gap, or use a larger d",
            fmt_num(d),
            fmt_num((width * 1000.0).round() / 1000.0),
            fmt_num((around * 1000.0).round() / 1000.0),
            if width > around * (1.0 + 1e-9) { "overlap itself" } else { "meet itself face on face" }
        )));
    }
    let n = tess.segments(r + hi[2].max(0.0)) as f64;
    let w = around / n;
    let plane_x = |k: i64| k as f64 * w;
    let first = (lo[0] / w).floor() as i64;
    let planes = ((hi[0] / w).ceil() as i64 - first + 1).max(1) as usize;
    if mesh.tris.len().saturating_mul(2) > 20_000_000 {
        return Err(ShapeError::limit("wrap: the mesh is too large"));
    }

    // A vertex a hair away from a cutting plane would leave a sliver too
    // thin to have area: such vertices (within a ten-millionth of a facet)
    // are put on the plane.
    let mut verts: Vec<V3> = mesh.verts.clone();
    for p in verts.iter_mut() {
        let k = (p[0] / w).round();
        if (p[0] - k * w).abs() <= 1e-7 * w {
            p[0] = plane_x(k as i64);
        }
    }
    let mut done: Vec<([u32; 3], SourceId)> = Vec::with_capacity(mesh.tris.len() * 2);
    let mut buckets: Vec<Vec<([u32; 3], SourceId)>> = vec![Vec::new(); planes + 1];
    // the first plane strictly inside the triangle's extent in x, from `from` on
    let first_cut = |verts: &Vec<V3>, t: &[u32; 3], from: i64| -> Option<i64> {
        let xs = [verts[t[0] as usize][0], verts[t[1] as usize][0], verts[t[2] as usize][0]];
        let (a, b) = (xs[0].min(xs[1]).min(xs[2]), xs[0].max(xs[1]).max(xs[2]));
        let mut k = ((a / w).floor() as i64).max(from);
        while plane_x(k) <= a {
            k += 1;
        }
        (plane_x(k) < b).then_some(k)
    };
    for (t, s) in mesh.tris.iter().zip(&mesh.src) {
        match first_cut(&verts, t, first) {
            Some(k) => buckets[(k - first) as usize].push((*t, *s)),
            None => done.push((*t, *s)),
        }
    }
    let mut on_edge: FxMap<(u32, u32), u32> = FxMap::default();
    for bi in 0..buckets.len() {
        let k = first + bi as i64;
        let c = plane_x(k);
        on_edge.clear();
        let list = std::mem::take(&mut buckets[bi]);
        for (t, s) in list {
            let mut left: Vec<u32> = Vec::with_capacity(4);
            let mut right: Vec<u32> = Vec::with_capacity(4);
            for e in 0..3 {
                let (a, b) = (t[e], t[(e + 1) % 3]);
                let (xa, xb) = (verts[a as usize][0], verts[b as usize][0]);
                if xa <= c {
                    left.push(a);
                }
                if xa >= c {
                    right.push(a);
                }
                if (xa < c && xb > c) || (xa > c && xb < c) {
                    let key = (a.min(b), a.max(b));
                    let id = *on_edge.entry(key).or_insert_with(|| {
                        // always from the same end, so both neighbours get the same point
                        let (p, q) = (verts[key.0 as usize], verts[key.1 as usize]);
                        let f = (c - p[0]) / (q[0] - p[0]);
                        verts.push([c, p[1] + (q[1] - p[1]) * f, p[2] + (q[2] - p[2]) * f]);
                        verts.len() as u32 - 1
                    });
                    left.push(id);
                    right.push(id);
                }
            }
            for i in 1..left.len().saturating_sub(1) {
                done.push(([left[0], left[i], left[i + 1]], s));
            }
            for i in 1..right.len().saturating_sub(1) {
                let piece = [right[0], right[i], right[i + 1]];
                match first_cut(&verts, &piece, k + 1) {
                    Some(k2) if ((k2 - first) as usize) < buckets.len() => buckets[(k2 - first) as usize].push((piece, s)),
                    _ => done.push((piece, s)),
                }
            }
        }
    }
    let bent: Vec<V3> = verts
        .iter()
        .map(|p| {
            let (sin, cos) = (p[0] / r).sin_cos();
            let rho = r + p[2];
            [rho * sin + 0.0, -rho * cos + 0.0, p[1] + 0.0]
        })
        .collect();
    let out = Mesh { verts: bent, tris: done.iter().map(|d| d.0).collect(), src: done.iter().map(|d| d.1).collect() };
    out.validate().map_err(|e| ShapeError::geometry(format!("wrap: the bent geometry is not a valid solid ({e}); was the input one?")))?;
    crate::selfx::refuse_crossing(out, "wrap: the bent geometry", "features closer together than the facet error can run into each other when bent; use a finer $fe or move them apart")
}
