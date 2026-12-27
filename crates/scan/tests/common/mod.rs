//! A hand-built scan with known truth: a rounded-rectangle tub with drafted walls.
#![allow(dead_code)]
use reopenscad_analysis::{MeshIndex, Rigid};
use reopenscad_scan::linalg::Rng;
use reopenscad_scan::{import, index_mesh, RawMesh};

pub type V3 = [f64; 3];
pub type Tri = [V3; 3];

pub const SIZE: [f64; 2] = [120.0, 80.0];
pub const R: f64 = 12.0;
pub const H: f64 = 40.0;
pub const WALL: f64 = 2.5;
pub const FLOOR: f64 = 3.0;
pub const DRAFT_DEG: f64 = 2.0;
pub const POST: (f64, f64, f64, f64) = (25.0, 10.0, 10.0, 15.0); // x, y, d, height above the floor
pub const RIB: ([f64; 2], [f64; 2], f64) = ([-35.0, -6.0], [-5.0, -4.0], 10.0); // lo, hi, height
/// The window cut out of the +y wall.
pub const CUT: (V3, V3) = ([-15.0, 20.0, 10.0], [15.0, 60.0, 60.0]);

pub fn grow(z: f64) -> f64 {
    z * DRAFT_DEG.to_radians().tan()
}

/// Counter-clockwise rounded rectangle with a fixed number of points.
pub fn outline(hw: f64, hh: f64, r: f64) -> Vec<[f64; 2]> {
    let (nx, ny, nc) = (60, 40, 24);
    let mut p = Vec::new();
    let corner = |p: &mut Vec<[f64; 2]>, cx: f64, cy: f64, a0: f64| {
        for k in 0..nc {
            let a = (a0 + 90.0 * k as f64 / nc as f64).to_radians();
            p.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    };
    for k in 0..ny {
        p.push([hw, -(hh - r) + 2.0 * (hh - r) * k as f64 / ny as f64]);
    }
    corner(&mut p, hw - r, hh - r, 0.0);
    for k in 0..nx {
        p.push([(hw - r) - 2.0 * (hw - r) * k as f64 / nx as f64, hh]);
    }
    corner(&mut p, -(hw - r), hh - r, 90.0);
    for k in 0..ny {
        p.push([-hw, (hh - r) - 2.0 * (hh - r) * k as f64 / ny as f64]);
    }
    corner(&mut p, -(hw - r), -(hh - r), 180.0);
    for k in 0..nx {
        p.push([-(hw - r) + 2.0 * (hw - r) * k as f64 / nx as f64, -hh]);
    }
    corner(&mut p, hw - r, -(hh - r), 270.0);
    p
}

fn outer_at(z: f64) -> Vec<[f64; 2]> {
    let g = grow(z);
    outline(SIZE[0] / 2.0 + g, SIZE[1] / 2.0 + g, R + g)
}

fn inner_at(z: f64) -> Vec<[f64; 2]> {
    let g = grow(z) - WALL;
    outline(SIZE[0] / 2.0 + g, SIZE[1] / 2.0 + g, R + g)
}

/// Quads between two rings; `up` rings give outward normals when `flip` is false.
fn band(out: &mut Vec<Tri>, a: &[V3], b: &[V3], flip: bool) {
    let n = a.len();
    for i in 0..n {
        let j = (i + 1) % n;
        let (t1, t2) = ([a[i], a[j], b[j]], [a[i], b[j], b[i]]);
        if flip {
            out.push([t1[0], t1[2], t1[1]]);
            out.push([t2[0], t2[2], t2[1]]);
        } else {
            out.push(t1);
            out.push(t2);
        }
    }
}

fn ring(o: &[[f64; 2]], z: f64, s: f64) -> Vec<V3> {
    o.iter().map(|p| [p[0] * s, p[1] * s, z]).collect()
}

/// A disc made of shrinking copies of an outline; normal +z unless `flip`.
fn disc(out: &mut Vec<Tri>, o: &[[f64; 2]], z: f64, flip: bool) {
    let rings = 24;
    for j in 0..rings {
        let (s0, s1) = (1.0 - j as f64 / rings as f64, 1.0 - (j + 1) as f64 / rings as f64);
        if j + 1 < rings {
            // Outer ring first then the inner one: counter-clockwise seen from above.
            let (a, b) = (ring(o, z, s0), ring(o, z, s1));
            let n = a.len();
            for i in 0..n {
                let k = (i + 1) % n;
                for t in [[a[i], a[k], b[k]], [a[i], b[k], b[i]]] {
                    out.push(if flip { [t[0], t[2], t[1]] } else { t });
                }
            }
        } else {
            let a = ring(o, z, s0);
            let n = a.len();
            for i in 0..n {
                let t = [a[i], a[(i + 1) % n], [0.0, 0.0, z]];
                out.push(if flip { [t[0], t[2], t[1]] } else { t });
            }
        }
    }
}

/// The closed tub.
pub fn tub() -> Vec<Tri> {
    let mut t = Vec::new();
    let layers = 40;
    for k in 0..layers {
        let (z0, z1) = (H * k as f64 / layers as f64, H * (k + 1) as f64 / layers as f64);
        band(&mut t, &ring(&outer_at(z0), z0, 1.0), &ring(&outer_at(z1), z1, 1.0), false);
        let (w0, w1) = (FLOOR + (H - FLOOR) * k as f64 / layers as f64, FLOOR + (H - FLOOR) * (k + 1) as f64 / layers as f64);
        band(&mut t, &ring(&inner_at(w0), w0, 1.0), &ring(&inner_at(w1), w1, 1.0), true);
    }
    // Rim: outer ring, then inner ring, counter-clockwise from above.
    let (o, i) = (ring(&outer_at(H), H, 1.0), ring(&inner_at(H), H, 1.0));
    let n = o.len();
    for a in 0..n {
        let b = (a + 1) % n;
        t.push([o[a], o[b], i[b]]);
        t.push([o[a], i[b], i[a]]);
    }
    disc(&mut t, &outer_at(0.0), 0.0, true);
    disc(&mut t, &inner_at(FLOOR), FLOOR, false);
    t
}

/// Side and top of a round post standing on the floor.
pub fn post() -> Vec<Tri> {
    let (x, y, d, h) = POST;
    let n = 64;
    let circle = |z: f64| -> Vec<V3> { (0..n).map(|k| (360.0 * k as f64 / n as f64).to_radians()).map(|a| [x + 0.5 * d * a.cos(), y + 0.5 * d * a.sin(), z]).collect() };
    let mut t = Vec::new();
    let layers = 30;
    for k in 0..layers {
        let (z0, z1) = (FLOOR + h * k as f64 / layers as f64, FLOOR + h * (k + 1) as f64 / layers as f64);
        band(&mut t, &circle(z0), &circle(z1), false);
    }
    let top = circle(FLOOR + h);
    for k in 0..n {
        t.push([top[k], top[(k + 1) % n], [x, y, FLOOR + h]]);
    }
    t
}

/// A flat rectangle split into cells about 1 mm wide; `u x v` is its normal.
fn sheet(out: &mut Vec<Tri>, o: V3, u: V3, v: V3) {
    let len = |a: V3| (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    let (nu, nv) = (len(u).ceil().max(1.0) as usize, len(v).ceil().max(1.0) as usize);
    let at = |i: usize, j: usize| -> V3 {
        let (s, t) = (i as f64 / nu as f64, j as f64 / nv as f64);
        [o[0] + u[0] * s + v[0] * t, o[1] + u[1] * s + v[1] * t, o[2] + u[2] * s + v[2] * t]
    };
    for i in 0..nu {
        for j in 0..nv {
            out.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            out.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
}

/// Four sides and the top of a straight rib standing on the floor.
pub fn rib() -> Vec<Tri> {
    let (lo, hi, h) = RIB;
    let (dx, dy) = (hi[0] - lo[0], hi[1] - lo[1]);
    let mut t = Vec::new();
    sheet(&mut t, [lo[0], lo[1], FLOOR], [dx, 0.0, 0.0], [0.0, 0.0, h]); // faces -y
    sheet(&mut t, [hi[0], hi[1], FLOOR], [-dx, 0.0, 0.0], [0.0, 0.0, h]); // faces +y
    sheet(&mut t, [hi[0], lo[1], FLOOR], [0.0, dy, 0.0], [0.0, 0.0, h]); // faces +x
    sheet(&mut t, [lo[0], hi[1], FLOOR], [0.0, -dy, 0.0], [0.0, 0.0, h]); // faces -x
    sheet(&mut t, [lo[0], lo[1], FLOOR + h], [dx, 0.0, 0.0], [0.0, dy, 0.0]); // top
    t
}

pub fn stl_bytes(tris: &[Tri]) -> Vec<u8> {
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        b.extend_from_slice(&[0u8; 12]);
        for p in t {
            for x in p {
                b.extend_from_slice(&(*x as f32).to_le_bytes());
            }
        }
        b.extend_from_slice(&[0u8; 2]);
    }
    b
}

pub fn clean(tris: &[Tri]) -> RawMesh {
    import::read(&stl_bytes(tris), "test.stl").unwrap().0
}

pub fn index(tris: &[Tri]) -> MeshIndex {
    index_mesh(clean(tris))
}

pub struct Synthetic {
    /// The scan as the scanner gave it: noisy, with strays, a window cut out, in a random pose.
    pub scan: MeshIndex,
    /// The pose it was given (canonical to scanned).
    pub pose: Rigid,
    /// The same scan back in canonical coordinates.
    pub canonical: MeshIndex,
}

pub fn in_cut(p: V3) -> bool {
    (0..3).all(|k| p[k] >= CUT.0[k] && p[k] <= CUT.1[k])
}

/// The tub with post and rib, a window cut out of one wall, noise on every vertex, stray specks,
/// and a random pose.
pub fn synthetic(seed: u64, noise: f64) -> Synthetic {
    let mut rng = Rng(seed);
    let mut tris = tub();
    tris.extend(post());
    tris.extend(rib());
    tris.retain(|t| !in_cut([(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0]));
    let mut mesh = clean(&tris);
    for v in &mut mesh.verts {
        for x in v.iter_mut() {
            *x += (noise * rng.gauss()) as f32;
        }
    }
    // Strays: small triangles floating around the part.
    for _ in 0..300 {
        let c = [rng.f() * 180.0 - 90.0, rng.f() * 140.0 - 70.0, rng.f() * 80.0 - 20.0];
        let base = mesh.verts.len() as u32;
        for _ in 0..3 {
            mesh.verts.push([(c[0] + 0.3 * rng.f()) as f32, (c[1] + 0.3 * rng.f()) as f32, (c[2] + 0.3 * rng.f()) as f32]);
        }
        mesh.tris.push([base, base + 1, base + 2]);
    }
    let pose = Rigid::move_rotate([rng.f() * 400.0 - 200.0, rng.f() * 400.0 - 200.0, rng.f() * 400.0 - 200.0], [rng.f() * 360.0, rng.f() * 180.0 - 90.0, rng.f() * 360.0], [0.0; 3]);
    let canonical = index_mesh(mesh.clone());
    let mut posed = mesh;
    for v in &mut posed.verts {
        let p = pose.apply([v[0] as f64, v[1] as f64, v[2] as f64]);
        *v = [p[0] as f32, p[1] as f32, p[2] as f32];
    }
    Synthetic { scan: index_mesh(posed), pose, canonical }
}
