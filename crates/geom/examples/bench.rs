//! Timings for the workloads named in the spec. Run in release mode:
//! `cargo run --release -p reopenscad-geom --example bench`.
//!
//! - two overlapping spheres of about 100k triangles each;
//! - a body of about 50k triangles minus about 20k triangles of extruded
//!   lettering, once engraved into a finely tessellated curved body and once
//!   into the large flat triangles of a box;
//! - a small "engraved case": a few dozen booleans in sequence.
use reopenscad_geom::testkit::{cuboid, rotation, sphere, torus, transform, translate};
use reopenscad_geom::{boolean, difference_all, union_all, Mesh, Op};
use std::time::Instant;

/// A letter-like prism: a "C" (an arc-shaped band) from z = 0 to z = h.
fn glyph(r_out: f64, r_in: f64, open: f64, n: usize, h: f64, src: u32) -> Mesh {
    let mut m = Mesh::new();
    // Ring k: outer bottom, inner bottom, outer top, inner top.
    for k in 0..=n {
        let a = open + (std::f64::consts::TAU - 2.0 * open) * k as f64 / n as f64;
        let (s, c) = a.sin_cos();
        m.verts.push([r_out * c, r_out * s, 0.0]);
        m.verts.push([r_in * c, r_in * s, 0.0]);
        m.verts.push([r_out * c, r_out * s, h]);
        m.verts.push([r_in * c, r_in * s, h]);
    }
    let quad = |m: &mut Mesh, a: u32, b: u32, c: u32, d: u32| {
        m.tris.push([a, b, c]);
        m.tris.push([a, c, d]);
        m.src.push(src);
        m.src.push(src);
    };
    for k in 0..n as u32 {
        let (p, q) = (4 * k, 4 * k + 4);
        quad(&mut m, p, p + 1, q + 1, q); // bottom, facing down
        quad(&mut m, p + 2, q + 2, q + 3, p + 3); // top
        quad(&mut m, p, q, q + 2, p + 2); // outer wall
        quad(&mut m, p + 1, p + 3, q + 3, q + 1); // inner wall
    }
    let e = 4 * n as u32;
    quad(&mut m, 0, 2, 3, 1); // start cap
    quad(&mut m, e, e + 1, e + 3, e + 2); // end cap
    m
}

/// Rows of glyphs on the plane z = 0, centred on the origin.
fn lettering(cols: usize, rows: usize, pitch: f64, n: usize, h: f64) -> Mesh {
    let mut out = Mesh::new();
    for j in 0..rows {
        for i in 0..cols {
            let g = glyph(0.38 * pitch, 0.22 * pitch, 0.5 + 0.1 * ((i + j) % 3) as f64, n, h, 100 + (j * cols + i) as u32);
            let rot = rotation([0.0, 0.0, 1.0], 0.37 * (i * 7 + j * 3) as f64);
            let g = transform(&g, &rot, [0.0; 3]);
            let g = translate(&g, [(i as f64 - (cols as f64 - 1.0) / 2.0) * pitch, (j as f64 - (rows as f64 - 1.0) / 2.0) * pitch, 0.0]);
            let base = out.verts.len() as u32;
            out.verts.extend(g.verts);
            out.tris.extend(g.tris.iter().map(|t| t.map(|v| v + base)));
            out.src.extend(g.src);
        }
    }
    out
}

fn time(label: &str, a: &Mesh, b: &Mesh, op: Op) -> Mesh {
    let mut best = f64::INFINITY;
    let mut out = Mesh::new();
    for _ in 0..3 {
        let t = Instant::now();
        out = boolean(a, b, op).unwrap_or_else(|e| panic!("{label}: {e}"));
        best = best.min(t.elapsed().as_secs_f64());
    }
    out.validate().unwrap_or_else(|e| panic!("{label}: {e}"));
    println!(
        "{label:<46} {:>7} {:>7} -> {:>7} triangles  {:>9.1} ms   volume {:.6}",
        a.tris.len(),
        b.tris.len(),
        out.tris.len(),
        best * 1e3,
        out.volume()
    );
    out
}

fn main() {
    println!("{:<46} {:>7} {:>7}    {:>7}", "case (best of 3)", "A", "B", "result");

    // Two spheres of about 100k triangles.
    let s1 = sphere(1.0, 318, 158, 1);
    let rot = rotation([0.3, 0.5, 0.8], 0.4);
    let s2 = translate(&transform(&sphere(1.0, 318, 158, 2), &rot, [0.0; 3]), [0.6, 0.2, 0.1]);
    time("spheres 100k: union", &s1, &s2, Op::Union);
    time("spheres 100k: difference", &s1, &s2, Op::Difference);
    time("spheres 100k: intersection", &s1, &s2, Op::Intersection);
    let s3 = translate(&sphere(1.0, 318, 158, 2), [0.6, 0.0, 0.0]);
    time("spheres 100k, same axis (aligned rings): union", &s1, &s3, Op::Union);

    // Lettering: 12 x 12 glyphs of 140 triangles, about 20k triangles.
    let text = lettering(12, 12, 1.0, 34, 1.0);
    assert!(text.validate().is_ok());

    // Curved body of about 50k triangles: a flattened sphere; the text sinks
    // 0.3 into its top.
    let body = reopenscad_geom::testkit::scale(&sphere(1.0, 224, 112, 1), [9.0, 9.0, 2.0]);
    let cut = translate(&text, [0.0, 0.0, 1.2]);
    time("engrave: curved 50k body - 20k lettering", &body, &cut, Op::Difference);
    time("emboss:  curved 50k body + 20k lettering", &body, &cut, Op::Union);

    // A torus body, lettering through its top.
    let ring = torus(5.0, 2.0, 250, 100, 1);
    let cut = translate(&text, [0.0, 0.0, 1.5]);
    time("engrave: torus 50k body - 20k lettering", &ring, &cut, Op::Difference);

    // Flat body: a box of 12 triangles; all lettering lands in two triangles.
    let slab = cuboid([-7.0, -7.0, -1.0], [7.0, 7.0, 0.5], 1);
    let cut = translate(&text, [0.0, 0.0, 0.2]);
    time("engrave: flat box (12 tris) - 20k lettering", &slab, &cut, Op::Difference);
    let flush = translate(&text, [0.0, 0.0, 0.5]);
    time("emboss:  flat box + lettering standing on it", &slab, &flush, Op::Union);

    // A small engraved case: a shell, holes, standoffs, a lid lip, lettering.
    let t = Instant::now();
    let mut count = 0;
    let outer = cuboid([-40.0, -25.0, 0.0], [40.0, 25.0, 20.0], 1);
    let inner = cuboid([-38.0, -23.0, 2.0], [38.0, 23.0, 21.0], 2);
    let mut case = boolean(&outer, &inner, Op::Difference).unwrap();
    count += 1;
    let mut standoffs = Vec::new();
    for (i, (x, y)) in [(-30.0, -17.0), (30.0, -17.0), (-30.0, 17.0), (30.0, 17.0)].into_iter().enumerate() {
        let post = translate(&reopenscad_geom::testkit::prism(32, 3.0, 8.0, 10 + i as u32), [x, y, 2.0]);
        let hole = translate(&reopenscad_geom::testkit::prism(24, 1.2, 9.0, 20 + i as u32), [x, y, 3.0]);
        standoffs.push(boolean(&post, &hole, Op::Difference).unwrap());
        count += 1;
    }
    let mut parts = vec![case];
    parts.extend(standoffs);
    case = union_all(&parts).unwrap();
    count += 4;
    // Ventilation slots and connector cut-outs through the walls.
    let mut cuts = Vec::new();
    for i in 0..12 {
        cuts.push(cuboid([-33.0 + 6.0 * i as f64, -26.0, 8.0], [-30.0 + 6.0 * i as f64, -22.0, 16.0], 30 + i));
    }
    for i in 0..6 {
        let c = translate(&transform(&reopenscad_geom::testkit::prism(40, 2.5, 6.0, 50 + i), &rotation([0.0, 1.0, 0.0], std::f64::consts::FRAC_PI_2), [0.0; 3]), [37.0, -15.0 + 6.0 * i as f64, 10.0]);
        cuts.push(c);
    }
    count += cuts.len();
    case = difference_all(&case, &cuts).unwrap();
    // Lettering engraved 0.6 deep into the floor from below: 3 x 8 glyphs.
    let label = lettering(8, 3, 6.0, 34, 1.2);
    let label = translate(&label, [0.0, 0.0, -0.6]);
    case = boolean(&case, &label, Op::Difference).unwrap();
    count += 1;
    // Rounded corners: intersect with a big rounded outline.
    let outline = translate(&reopenscad_geom::testkit::scale(&reopenscad_geom::testkit::prism(96, 1.0, 30.0, 90), [46.0, 30.0, 1.0]), [0.0, 0.0, -5.0]);
    case = boolean(&case, &outline, Op::Intersection).unwrap();
    count += 1;
    case.validate().unwrap();
    println!(
        "engraved case: {count} booleans in sequence          -> {:>7} triangles  {:>9.1} ms   volume {:.3}",
        case.tris.len(),
        t.elapsed().as_secs_f64() * 1e3,
        case.volume()
    );

    // A long chain on one body: 60 features added and removed in turn, many
    // of them flush with existing faces. Triangle counts should follow the
    // number of features.
    let t = Instant::now();
    let mut rng = reopenscad_geom::testkit::Rng::new(7);
    let mut body = cuboid([0.0, 0.0, 0.0], [20.0, 20.0, 4.0], 1);
    let mut line = String::new();
    for step in 0..60u32 {
        let at = [rng.int(1, 17) as f64, rng.int(1, 17) as f64];
        let tool = match step % 4 {
            // A pocket from the top, flush with the top face.
            0 => cuboid([at[0], at[1], 2.0], [at[0] + 2.0, at[1] + 1.5, 4.0], 100 + step),
            // A boss standing on the top face.
            1 => translate(&reopenscad_geom::testkit::prism(16, 0.8, 1.5, 100 + step), [at[0], at[1], 4.0]),
            // A through hole at an arbitrary angle.
            2 => {
                let rot = rotation([0.3, 1.0, 0.2], 0.1 + 0.05 * step as f64);
                translate(&transform(&reopenscad_geom::testkit::prism(12, 0.5, 12.0, 100 + step), &rot, [0.0; 3]), [at[0], at[1], -4.0])
            }
            // A rounded bump.
            _ => translate(&sphere(1.0, 16, 8, 100 + step), [at[0], at[1], 4.0]),
        };
        let op = if step % 4 == 0 || step % 4 == 2 { Op::Difference } else { Op::Union };
        body = boolean(&body, &tool, op).unwrap_or_else(|e| panic!("chain step {step}: {e}"));
        if step % 10 == 9 {
            line += &format!(" {}", body.tris.len());
        }
    }
    body.validate().unwrap();
    println!("chain of 60 features on a box: triangles after every 10 steps:{line}; {:.1} ms in all", t.elapsed().as_secs_f64() * 1e3);

    // Cut a pocket and fill it again with the same tool, ten times over.
    let mut body = cuboid([0.0, 0.0, 0.0], [10.0, 10.0, 4.0], 1);
    let tool = cuboid([3.0, 3.0, 2.0], [6.0, 6.0, 4.0], 2);
    let mut line = String::new();
    for _ in 0..10 {
        body = boolean(&body, &tool, Op::Difference).unwrap();
        line += &format!(" {}", body.tris.len());
        body = boolean(&body, &tool, Op::Union).unwrap();
        line += &format!("/{}", body.tris.len());
    }
    println!("cut a pocket / fill it again, ten times: triangles{line}; volume {}", body.volume());
}
