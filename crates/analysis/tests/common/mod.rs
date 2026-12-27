//! Shapes for the tests.
#![allow(dead_code)]

use reopenscad_geom::testkit::{cuboid, prism, sphere, translate};
use reopenscad_geom::{boolean, Mesh, Op};
use std::f64::consts::{PI, TAU};

pub fn diff(a: &Mesh, b: &Mesh) -> Mesh {
    let m = boolean(a, b, Op::Difference).expect("difference");
    m.validate().expect("valid difference");
    m
}

pub fn union(a: &Mesh, b: &Mesh) -> Mesh {
    let m = boolean(a, b, Op::Union).expect("union");
    m.validate().expect("valid union");
    m
}

pub fn boxm(lo: [f64; 3], hi: [f64; 3]) -> Mesh {
    cuboid(lo, hi, 1)
}

/// Faceted cylinder around z through the origin, from `z0` to `z1`.
pub fn cyl(n: usize, r: f64, z0: f64, z1: f64) -> Mesh {
    translate(&prism(n, r, z1 - z0, 1), [0.0, 0.0, z0])
}

/// Faceted tube around z.
pub fn tube(n: usize, r_out: f64, r_in: f64, z0: f64, z1: f64) -> Mesh {
    diff(&cyl(n, r_out, z0, z1), &cyl(n, r_in, z0 - 1.0, z1 + 1.0))
}

/// Two meshes as one (they must not overlap).
pub fn concat(a: &Mesh, b: &Mesh) -> Mesh {
    let mut m = a.clone();
    let off = m.verts.len() as u32;
    m.verts.extend_from_slice(&b.verts);
    m.tris.extend(b.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    m.src.extend_from_slice(&b.src);
    m
}

pub fn flipped(a: &Mesh) -> Mesh {
    let mut m = a.clone();
    for t in &mut m.tris {
        t.swap(1, 2);
    }
    m
}

/// Hollow ball: outer radius `r_out`, a spherical void of radius `r_in`.
pub fn shell(r_out: f64, r_in: f64, nu: usize, nv: usize) -> Mesh {
    concat(&sphere(r_out, nu, nv, 1), &flipped(&sphere(r_in, nu, nv, 2)))
}

/// Cube of half-size `h + r` with every edge and corner rounded to radius `r`.
pub fn rounded_cube(h: f64, r: f64, nu: usize, nv: usize) -> Mesh {
    let mut m = sphere(r, nu, nv, 1);
    for v in &mut m.verts {
        for k in 0..3 {
            if v[k].abs() < 1e-9 * r {
                v[k] = 0.0;
            } else {
                v[k] += h * v[k].signum();
            }
        }
    }
    m
}

/// Convex polygon in the xz plane extruded from `y0` to `y1`.
pub fn extrude_xz(poly: &[[f64; 2]], y0: f64, y1: f64) -> Mesh {
    let n = poly.len() as u32;
    let mut verts = Vec::new();
    for y in [y0, y1] {
        for p in poly {
            verts.push([p[0], y, p[1]]);
        }
    }
    let mut tris = Vec::new();
    for k in 1..n - 1 {
        tris.push([0, k, k + 1]);
        tris.push([n, n + k + 1, n + k]);
    }
    for k in 0..n {
        let j = (k + 1) % n;
        tris.push([k, n + j, j]);
        tris.push([k, n + k, n + j]);
    }
    let mut m = Mesh { verts, src: vec![1; tris.len()], tris };
    if m.volume() < 0.0 {
        m = flipped(&m);
    }
    m.validate().expect("valid extrusion");
    m
}

/// A helical bar around z: a trapezoid cross-section (root half-width `w_root` at `r_in`, tip
/// half-width `w_tip` at `r_out`) swept from angle `a0` to `a1` (radians), rising `pitch` per turn;
/// its centre line is at height `pitch * angle / TAU`.
pub fn helix_bar(r_in: f64, r_out: f64, w_root: f64, w_tip: f64, pitch: f64, a0: f64, a1: f64, seg_per_turn: usize) -> Mesh {
    let prof = [[r_in, -w_root], [r_out, -w_tip], [r_out, w_tip], [r_in, w_root]];
    let steps = (((a1 - a0) / TAU * seg_per_turn as f64).round() as usize).max(1);
    let mut verts = Vec::new();
    for i in 0..=steps {
        let a = a0 + (a1 - a0) * i as f64 / steps as f64;
        // Snap angles to the facet grid so equal angles give equal coordinates.
        let k = (a / TAU * seg_per_turn as f64).round();
        let a = k * TAU / seg_per_turn as f64;
        for p in &prof {
            verts.push([p[0] * a.cos(), p[0] * a.sin(), p[1] + pitch * a / TAU]);
        }
    }
    let mut tris = Vec::new();
    let id = |i: usize, k: usize| (i * 4 + k % 4) as u32;
    for i in 0..steps {
        for k in 0..4 {
            tris.push([id(i, k), id(i + 1, k), id(i + 1, k + 1)]);
            tris.push([id(i, k), id(i + 1, k + 1), id(i, k + 1)]);
        }
    }
    tris.push([id(0, 0), id(0, 1), id(0, 2)]);
    tris.push([id(0, 0), id(0, 2), id(0, 3)]);
    tris.push([id(steps, 0), id(steps, 2), id(steps, 1)]);
    tris.push([id(steps, 0), id(steps, 3), id(steps, 2)]);
    let mut m = Mesh { verts, src: vec![3; tris.len()], tris };
    if m.volume() < 0.0 {
        m = flipped(&m);
    }
    m.validate().expect("valid helix");
    m
}

pub const _PI: f64 = PI;

/// A box whose faces are each cut into `n` by `n` squares (12 n^2 triangles), sharing vertices.
pub fn grid_box(lo: [f64; 3], hi: [f64; 3], n: usize) -> Mesh {
    use std::collections::HashMap;
    let mut ids: HashMap<[usize; 3], u32> = HashMap::new();
    let mut verts = Vec::new();
    let mut tris = Vec::new();
    let mut vid = |c: [usize; 3], verts: &mut Vec<[f64; 3]>| -> u32 {
        *ids.entry(c).or_insert_with(|| {
            let p = [0, 1, 2].map(|k| if c[k] == n { hi[k] } else { lo[k] + (hi[k] - lo[k]) * c[k] as f64 / n as f64 });
            verts.push(p);
            (verts.len() - 1) as u32
        })
    };
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for side in [0, n] {
            for i in 0..n {
                for j in 0..n {
                    let c = |di: usize, dj: usize| {
                        let mut c = [0; 3];
                        c[axis] = side;
                        c[u] = i + di;
                        c[v] = j + dj;
                        c
                    };
                    let q = [vid(c(0, 0), &mut verts), vid(c(1, 0), &mut verts), vid(c(1, 1), &mut verts), vid(c(0, 1), &mut verts)];
                    if side == n {
                        tris.push([q[0], q[1], q[2]]);
                        tris.push([q[0], q[2], q[3]]);
                    } else {
                        tris.push([q[0], q[2], q[1]]);
                        tris.push([q[0], q[3], q[2]]);
                    }
                }
            }
        }
    }
    let m = Mesh { verts, src: vec![1; tris.len()], tris };
    m.validate().expect("valid grid box");
    m
}
