//! Hand-built meshes for tests and samples. No shapes crate involved.
#![allow(dead_code)]

use reopenscad_geom::Mesh;
use std::f64::consts::TAU;

pub fn mesh(verts: Vec<[f64; 3]>, tris: Vec<[u32; 3]>) -> Mesh {
    let src = vec![0; tris.len()];
    Mesh { verts, tris, src }
}

fn quad(t: &mut Vec<[u32; 3]>, a: u32, b: u32, c: u32, d: u32) {
    t.push([a, b, c]);
    t.push([a, c, d]);
}

/// Strip between two closed loops of equal length (vertex index ranges).
/// With `flip == false` the faces see loop `a` on the left walking forwards.
fn ring(t: &mut Vec<[u32; 3]>, a: u32, b: u32, n: u32, flip: bool) {
    for i in 0..n {
        let j = (i + 1) % n;
        if flip {
            quad(t, a + i, b + i, b + j, a + j);
        } else {
            quad(t, a + i, a + j, b + j, b + i);
        }
    }
}

pub fn boxm(lo: [f64; 3], hi: [f64; 3]) -> Mesh {
    let v = (0..8).map(|i| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]).collect();
    let mut t = Vec::new();
    quad(&mut t, 0, 2, 3, 1); // bottom
    quad(&mut t, 4, 5, 7, 6); // top
    quad(&mut t, 0, 1, 5, 4); // front (-Y)
    quad(&mut t, 2, 6, 7, 3); // back
    quad(&mut t, 0, 4, 6, 2); // left
    quad(&mut t, 1, 3, 7, 5); // right
    mesh(v, t)
}

fn square_loop(lo: [f64; 2], hi: [f64; 2], z: f64) -> Vec<[f64; 3]> {
    vec![[lo[0], lo[1], z], [hi[0], lo[1], z], [hi[0], hi[1], z], [lo[0], hi[1], z]]
}

/// Open-topped box: outer `size`, walls and floor `wall` thick, at the origin.
pub fn open_box(size: [f64; 3], wall: f64) -> Mesh {
    let mut v = Vec::new();
    v.extend(square_loop([0.0, 0.0], [size[0], size[1]], 0.0)); // 0 outer bottom
    v.extend(square_loop([0.0, 0.0], [size[0], size[1]], size[2])); // 4 outer top
    v.extend(square_loop([wall, wall], [size[0] - wall, size[1] - wall], size[2])); // 8 inner top
    v.extend(square_loop([wall, wall], [size[0] - wall, size[1] - wall], wall)); // 12 inner floor
    let mut t = Vec::new();
    quad(&mut t, 0, 3, 2, 1); // bottom, facing down
    ring(&mut t, 0, 4, 4, false); // outer walls
    ring(&mut t, 4, 8, 4, false); // rim
    ring(&mut t, 8, 12, 4, false); // inner walls
    quad(&mut t, 12, 13, 14, 15); // floor, facing up
    mesh(v, t)
}

/// Lid: a plate `[0..sx, 0..sy, z..z+t]` with a plug hanging `depth` below
/// it, inset by `inset` on every side.
pub fn lid(sx: f64, sy: f64, z: f64, t: f64, inset: f64, depth: f64) -> Mesh {
    let mut v = Vec::new();
    v.extend(square_loop([inset, inset], [sx - inset, sy - inset], z - depth)); // 0 plug bottom
    v.extend(square_loop([inset, inset], [sx - inset, sy - inset], z)); // 4 plug top
    v.extend(square_loop([0.0, 0.0], [sx, sy], z)); // 8 plate bottom
    v.extend(square_loop([0.0, 0.0], [sx, sy], z + t)); // 12 plate top
    let mut tr = Vec::new();
    quad(&mut tr, 0, 3, 2, 1);
    ring(&mut tr, 0, 4, 4, false);
    ring(&mut tr, 4, 8, 4, false);
    ring(&mut tr, 8, 12, 4, false);
    quad(&mut tr, 12, 13, 14, 15);
    mesh(v, tr)
}

/// Rectangular plate with a round through hole, as one explicit prism.
/// `k` is the number of segments per side of the plate (4k around the hole).
pub fn plate_with_hole(lo: [f64; 3], hi: [f64; 3], hole: [f64; 2], r: f64, k: usize) -> Mesh {
    let corners = [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]];
    let mut outer = Vec::new();
    for c in 0..4 {
        let (a, b) = (corners[c], corners[(c + 1) % 4]);
        for i in 0..k {
            let f = i as f64 / k as f64;
            outer.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
        }
    }
    let n = outer.len() as u32;
    let inner: Vec<[f64; 2]> = outer
        .iter()
        .map(|p| {
            let d = [p[0] - hole[0], p[1] - hole[1]];
            let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
            [hole[0] + d[0] / l * r, hole[1] + d[1] / l * r]
        })
        .collect();
    let mut v = Vec::new();
    for (lp, z) in [(&outer, lo[2]), (&outer, hi[2]), (&inner, hi[2]), (&inner, lo[2])] {
        v.extend(lp.iter().map(|p| [p[0], p[1], z]));
    }
    let mut t = Vec::new();
    ring(&mut t, 0, n, n, false); // outer walls
    ring(&mut t, n, 2 * n, n, false); // top
    ring(&mut t, 2 * n, 3 * n, n, false); // hole wall
    ring(&mut t, 3 * n, 0, n, false); // bottom
    mesh(v, t)
}

/// Tube along Z from `z0` to `z1`, centred on the Z axis.
pub fn tube(r_in: f64, r_out: f64, z0: f64, z1: f64, n: usize) -> Mesh {
    let circle = |r: f64, z: f64| (0..n).map(move |i| [r * (TAU * i as f64 / n as f64).cos(), r * (TAU * i as f64 / n as f64).sin(), z]);
    let mut v = Vec::new();
    v.extend(circle(r_out, z0));
    v.extend(circle(r_out, z1));
    v.extend(circle(r_in, z1));
    v.extend(circle(r_in, z0));
    let n = n as u32;
    let mut t = Vec::new();
    ring(&mut t, 0, n, n, false);
    ring(&mut t, n, 2 * n, n, false);
    ring(&mut t, 2 * n, 3 * n, n, false);
    ring(&mut t, 3 * n, 0, n, false);
    mesh(v, t)
}

pub fn sphere(c: [f64; 3], r: f64, n: usize) -> Mesh {
    let (lat, lon) = (n, 2 * n);
    let mut v = vec![[c[0], c[1], c[2] - r]];
    for i in 1..lat {
        let th = std::f64::consts::PI * i as f64 / lat as f64;
        for j in 0..lon {
            let ph = TAU * j as f64 / lon as f64;
            v.push([c[0] + r * th.sin() * ph.cos(), c[1] + r * th.sin() * ph.sin(), c[2] - r * th.cos()]);
        }
    }
    v.push([c[0], c[1], c[2] + r]);
    let top = (v.len() - 1) as u32;
    let lon = lon as u32;
    let mut t = Vec::new();
    for j in 0..lon {
        let k = (j + 1) % lon;
        t.push([0, 1 + k, 1 + j]);
        let b = 1 + (lat as u32 - 2) * lon;
        t.push([top, b + j, b + k]);
    }
    for i in 0..lat as u32 - 2 {
        ring(&mut t, 1 + i * lon, 1 + (i + 1) * lon, lon, false);
    }
    mesh(v, t)
}

/// Stair profile in XZ extruded along Y: `steps` steps of `run` x `rise`,
/// rising towards -X (the tallest step is at x = 0).
pub fn stairs(steps: usize, run: f64, rise: f64, depth: f64) -> Mesh {
    let l = steps as f64 * run;
    // Counter-clockwise seen from -Y, starting at the corner every vertex is visible from.
    let mut prof = vec![[0.0, 0.0], [l, 0.0]];
    for s in 0..steps {
        prof.push([l - s as f64 * run, (s + 1) as f64 * rise]);
        prof.push([l - (s + 1) as f64 * run, (s + 1) as f64 * rise]);
    }
    let n = prof.len() as u32;
    let mut v: Vec<[f64; 3]> = prof.iter().map(|p| [p[0], 0.0, p[1]]).collect();
    v.extend(prof.iter().map(|p| [p[0], depth, p[1]]));
    let mut t = Vec::new();
    for i in 1..n - 1 {
        t.push([0, i, i + 1]);
        t.push([n, n + i + 1, n + i]);
    }
    ring(&mut t, 0, n, n, true);
    mesh(v, t)
}

fn noise(i: u64, j: u64) -> f64 {
    let mut x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ j.wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    x ^= x >> 31;
    x = x.wrapping_mul(0xd6e8_feb8_6659_fd93);
    x ^= x >> 32;
    (x & 0xffff) as f64 / 65535.0 - 0.5
}

/// A tub ("vat") with a rounded-rectangle plan, draft on the walls and an
/// open top. `scan == true` gives the scanner's view of it: noisy, with the
/// underside missing (an open mesh). `na` segments around, `ns` along each
/// profile span.
pub fn vat(half: [f64; 2], corner: f64, height: f64, wall: f64, draft_deg: f64, na: usize, ns: usize, scan: bool, noise_mm: f64) -> Mesh {
    // Radius of the rounded rectangle along direction `a`.
    let plan = |a: f64, grow: f64| -> [f64; 2] {
        let (hx, hy, r) = (half[0] + grow, half[1] + grow, (corner + grow).max(0.5));
        let (c, s) = (a.cos(), a.sin());
        // Ray against the box, then round the corner.
        let t = (hx / c.abs().max(1e-12)).min(hy / s.abs().max(1e-12));
        let (x, y) = (c * t, s * t);
        let (cx, cy) = (hx - r, hy - r);
        if x.abs() > cx && y.abs() > cy {
            // Solve |t*d - corner_centre| = r for the outer root.
            let (ox, oy) = (cx * c.signum(), cy * s.signum());
            let b = c * ox + s * oy;
            let disc = b * b - (ox * ox + oy * oy - r * r);
            let t2 = b + disc.max(0.0).sqrt();
            [c * t2, s * t2]
        } else {
            [x, y]
        }
    };
    let k = draft_deg.to_radians().tan();
    // Profile: (grow, z, scale) with scale 0 collapsing to the axis.
    let mut prof: Vec<(f64, f64, f64)> = Vec::new();
    let span = |prof: &mut Vec<(f64, f64, f64)>, a: (f64, f64, f64), b: (f64, f64, f64), n: usize| {
        for i in 0..n {
            let f = i as f64 / n as f64;
            prof.push((a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f));
        }
    };
    let inner_floor = (-wall, wall, 1.0);
    let inner_rim = (-wall + k * (height - wall), height, 1.0);
    let outer_rim = (k * height, height, 1.0);
    let outer_base = (0.0, 0.0, 1.0);
    span(&mut prof, (-wall, wall, 0.0), inner_floor, ns);
    span(&mut prof, inner_floor, inner_rim, ns);
    span(&mut prof, inner_rim, outer_rim, (ns / 8).max(1));
    span(&mut prof, outer_rim, outer_base, ns);
    if scan {
        prof.push(outer_base);
    } else {
        span(&mut prof, outer_base, (0.0, 0.0, 0.0), ns);
        prof.push((0.0, 0.0, 0.0));
    }
    let mut v = Vec::new();
    let mut starts = Vec::new();
    for (pi, (grow, z, scale)) in prof.iter().enumerate() {
        starts.push(v.len() as u32);
        if *scale == 0.0 {
            v.push([0.0, 0.0, *z]);
            continue;
        }
        for j in 0..na {
            let a = TAU * j as f64 / na as f64;
            let p = plan(a, *grow);
            let nz = if scan { noise(pi as u64, j as u64) * noise_mm } else { 0.0 };
            let nr = if scan { 1.0 + noise(j as u64 + 7919, pi as u64) * noise_mm / half[0] } else { 1.0 };
            v.push([p[0] * scale * nr, p[1] * scale * nr, z + nz]);
        }
    }
    let na = na as u32;
    let mut t = Vec::new();
    for i in 0..prof.len() - 1 {
        let (a, b) = (starts[i], starts[i + 1]);
        match (prof[i].2 == 0.0, prof[i + 1].2 == 0.0) {
            (true, false) => (0..na).for_each(|j| t.push([a, b + j, b + (j + 1) % na])),
            (false, true) => (0..na).for_each(|j| t.push([b, a + (j + 1) % na, a + j])),
            (false, false) => ring(&mut t, a, b, na, true),
            _ => {}
        }
    }
    mesh(v, t)
}
