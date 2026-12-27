mod common;
use common::*;
use reopenscad_geom::{boolean, Op};
use reopenscad_shapes::*;
use std::time::Instant;

const SRC: u32 = 11;

#[test]
fn profile_and_sizes() {
    let t = Tess::with_fn(64);
    // M8 x 1.25, exact fit: major 8, minor 8 - 1.0825 * 1.25
    let p = ThreadParams::new(8.0, 1.25, 10.0).fit(0.0);
    close(p.depth(), 0.541265877 * 1.25, 1e-8);
    let m = thread(&p, &t, SRC).unwrap();
    let s = valid(&m, SRC);
    assert_eq!((s.min[2], s.max[2]), (0.0, 10.0));
    // between the ends every point is a corner of the profile: exactly on the major or the minor radius
    let rmin = 4.0 - p.depth();
    let skin: Vec<&[f64; 3]> = m.verts.iter().filter(|v| v[2] > 0.0 && v[2] < 10.0).collect();
    assert!(skin.len() > 64 * 4 * 7);
    assert!(skin.iter().all(|v| (v[0].hypot(v[1]) - 4.0).abs() < 1e-14 || (v[0].hypot(v[1]) - rmin).abs() < 1e-14));
    // the crests are the very points of a cylinder of the same diameter and tessellation
    let cyl = cylinder(&CylinderParams::new(10.0, 4.0), &t, 1).unwrap();
    let on_cyl: std::collections::HashSet<[u64; 2]> = cyl.verts.iter().map(|v| [v[0].to_bits(), v[1].to_bits()]).collect();
    let crests: Vec<&&[f64; 3]> = skin.iter().filter(|v| (v[0].hypot(v[1]) - 4.0).abs() < 1e-9).collect();
    assert!(crests.len() > 64 * 2 * 7 && crests.iter().all(|v| on_cyl.contains(&[v[0].to_bits(), v[1].to_bits()])));
    // and a threaded hole's largest radius likewise, with its fit
    let hole_p = ThreadParams::new(8.0, 1.25, 10.0).internal(true);
    let hole_m = thread(&hole_p, &Tess::default(), SRC).unwrap();
    let cyl = cylinder(&CylinderParams::new(10.0, hole_p.major_radius()), &Tess::default(), 1).unwrap();
    let on_cyl: std::collections::HashSet<[u64; 2]> = cyl.verts.iter().map(|v| [v[0].to_bits(), v[1].to_bits()]).collect();
    let roots = hole_m.verts.iter().filter(|v| (v[0].hypot(v[1]) - hole_p.major_radius()).abs() < 1e-9).count();
    assert!(roots > 100 && hole_m.verts.iter().filter(|v| (v[0].hypot(v[1]) - hole_p.major_radius()).abs() < 1e-9).all(|v| on_cyl.contains(&[v[0].to_bits(), v[1].to_bits()])));
    // fit moves every radius: rod in, hole out
    let rod = ThreadParams::new(8.0, 1.25, 10.0);
    let hole = rod.internal(true);
    let f = default_thread_fit(1.25);
    assert_eq!((rod.fit, f), (f, 0.135 * 1.25));
    close(rod.major_radius(), 4.0 - f, 1e-12);
    close(hole.major_radius(), 4.0 + f, 1e-12);
    close(hole.minor_radius() - rod.minor_radius(), 2.0 * f, 1e-12);
    // crest flat pitch / 8, root flat pitch / 4, and the crest climbs counter-clockwise seen from above:
    // on the meridian at `turn` of a turn the crest corners are at (k +- 1/16 + turn) pitches
    let phase = |v: &[f64; 3], hand: f64| {
        let turn = v[1].atan2(v[0]).rem_euclid(std::f64::consts::TAU) / std::f64::consts::TAU;
        (v[2] / 1.25 - hand * turn).rem_euclid(1.0)
    };
    for v in &crests {
        let u = phase(v, 1.0);
        assert!((u - 1.0 / 16.0).abs() < 1e-9 || (u - 15.0 / 16.0).abs() < 1e-9, "{u}");
    }
    for v in skin.iter().filter(|v| v[0].hypot(v[1]) < 3.9) {
        let u = phase(v, 1.0);
        assert!((u - 6.0 / 16.0).abs() < 1e-9 || (u - 10.0 / 16.0).abs() < 1e-9, "{u}");
    }
    let l = thread(&p.left(true), &t, SRC).unwrap();
    valid(&l, SRC);
    // a left-hand thread is the mirror image
    close(l.volume(), m.volume(), 1e-12);
    assert!(l.verts.iter().zip(&m.verts).any(|(a, b)| a != b));
    for v in l.verts.iter().filter(|v| v[2] > 0.0 && v[2] < 10.0 && v[0].hypot(v[1]) > 3.99) {
        let u = phase(v, -1.0);
        assert!((u - 1.0 / 16.0).abs() < 1e-9 || (u - 15.0 / 16.0).abs() < 1e-9, "{u}");
    }

    // errors
    assert!(thread(&ThreadParams::new(0.0, 1.0, 5.0), &t, SRC).is_err());
    assert!(thread(&ThreadParams::new(8.0, 0.0, 5.0), &t, SRC).is_err());
    assert!(thread(&ThreadParams::new(8.0, 1.0, -5.0), &t, SRC).is_err());
    assert!(thread(&ThreadParams::new(8.0, 1.0, 5.0).fit(f64::NAN), &t, SRC).is_err());
    let e = thread(&ThreadParams::new(4.0, 4.0, 5.0), &t, SRC).unwrap_err();
    assert!(e.message.contains("too coarse"), "{e}");
    assert!(thread(&ThreadParams::new(8.0, 1.0, 5.0).starts(0), &t, SRC).is_err());
    assert!(thread(&ThreadParams::new(8.0, 1.0, 5.0).lead_in(3.0, 3.0), &t, SRC).unwrap_err().message.contains("does not fit"));
}

#[test]
fn sweep_sizes() {
    // ISO coarse and a fine pitch for each size
    let sizes = [
        (2.0, 0.4, 0.25), (3.0, 0.5, 0.35), (4.0, 0.7, 0.5), (5.0, 0.8, 0.5), (6.0, 1.0, 0.75), (8.0, 1.25, 1.0),
        (10.0, 1.5, 1.0), (12.0, 1.75, 1.25), (16.0, 2.0, 1.5), (20.0, 2.5, 1.5), (24.0, 3.0, 2.0), (30.0, 3.5, 2.0),
        (36.0, 4.0, 3.0), (42.0, 4.5, 3.0), (48.0, 5.0, 3.0), (56.0, 5.5, 4.0), (60.0, 5.5, 4.0),
    ];
    let mut rng = Rng::new(31);
    let (mut count, mut tris, mut worst) = (0, 0usize, 1.0f64);
    let started = Instant::now();
    for (d, coarse, fine) in sizes {
        for pitch in [coarse, fine] {
            // shorter than one pitch, a non-integer number of turns, a hair over a whole ring, a few turns
            for h in [pitch * 0.3, pitch * 2.37, pitch * 3.0 + 1e-7, pitch * (1.0 + 3.0 * rng.f())] {
                for variant in 0..6 {
                    let mut p = ThreadParams::new(d, pitch, h);
                    let mut tess = Tess::default();
                    match variant {
                        0 => p.fit = 0.0,
                        1 => p.internal = true,
                        2 => p.left = true,
                        3 => {
                            p.starts = 2;
                            tess = Tess::with_fn(24);
                        }
                        4 => {
                            let c = (p.depth() * rng.range(0.3, 1.0)).min(h * 0.45);
                            p.lead_in = [c, c * rng.f()];
                        }
                        _ => {
                            p.internal = true;
                            p.fit = rng.range(-0.05, 0.3);
                            let c = (p.depth() * rng.range(0.3, 1.0)).min(h * 0.45);
                            p.lead_in = [c * rng.f(), c];
                        }
                    }
                    if p.minor_radius() <= 0.05 {
                        continue;
                    }
                    let what = format!("{p:?}");
                    let m = thread(&p, &tess, SRC).unwrap_or_else(|e| panic!("{what}: {e}"));
                    let s = check_mesh(&m, SRC).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert_eq!((s.min[2], s.max[2]), (0.0, h), "{what}");
                    count += 1;
                    tris += s.tris;
                    if p.lead_in == [0.0; 2] {
                        // inscribed facets: a little under the true volume, never over
                        let ratio = s.volume / p.volume();
                        let floor = if variant == 3 { 0.93 } else { 0.96 };
                        assert!(ratio <= 1.0 + 1e-9 && ratio > floor, "{what}: volume {} vs {}", s.volume, p.volume());
                        if variant != 3 {
                            worst = worst.min(ratio);
                        }
                    } else if p.internal {
                        assert!(s.volume > p.volume() * 0.96, "{what}");
                    } else {
                        assert!(s.volume < p.volume(), "{what}");
                    }
                }
            }
        }
    }
    println!("thread sweep: {count} threads M2 to M60, {tris} triangles, {:?}; lowest mesh/true volume at default $fe {worst:.4}", started.elapsed());
    // finer $fe converges on the analytic volume
    let p = ThreadParams::new(16.0, 2.0, 7.3).fit(0.0);
    let v = |fe: f64| thread(&p, &Tess::with_fe(fe), SRC).unwrap().volume() / p.volume();
    let (a, b) = (v(0.05), v(0.002));
    assert!(a < b && b > 0.9995 && b <= 1.0, "{a} {b}");
}

#[test]
fn bolt_and_hole_fit() {
    let tess = Tess::with_fn(32);
    for (d, pitch, starts, left) in [(8.0, 1.25, 1, false), (16.0, 4.0, 1, false), (12.0, 1.75, 2, true)] {
        // a nut 5 mm thick; bolt and cutter are longer and start at the same height, so they are in phase
        let block = cylinder(&CylinderParams::new(5.0, d), &tess, 1).unwrap();
        let mut times = Vec::new();
        for (fit, lead) in [(0.1, 0.0), (0.02, 0.0), (THREAD_FIT, 0.5), (-0.1, 0.0)] {
            let base = ThreadParams::new(d, pitch, 9.0).fit(fit).starts(starts).left(left).lead_in(lead, lead);
            let bolt = translate(&thread(&base, &tess, 2).unwrap(), [0.0, 0.0, -2.0]).unwrap();
            let cutter = translate(&thread(&base.internal(true), &tess, 3).unwrap(), [0.0, 0.0, -2.0]).unwrap();
            let t0 = Instant::now();
            let nut = boolean(&block, &cutter, Op::Difference).unwrap();
            nut.validate().unwrap();
            assert!(nut.volume() > 0.0 && nut.volume() < block.volume());
            let clash = boolean(&bolt, &nut, Op::Intersection).unwrap();
            times.push(t0.elapsed());
            if fit > 0.0 {
                assert!(clash.is_empty(), "M{d}x{pitch} fit {fit}: bolt and nut share {} mm3", clash.volume());
                // and the bolt is wholly inside the hole
                let outside = boolean(&bolt, &cutter, Op::Difference).unwrap();
                assert!(outside.is_empty(), "fit {fit}: {} mm3 of the bolt is outside the cutter", outside.volume());
            } else {
                clash.validate().unwrap();
                assert!(clash.volume() > 0.5, "fit {fit}: {}", clash.volume());
            }
        }
        println!("M{d}x{pitch} starts {starts}: nut cut + clash test {:?}", times);
    }
    // out of phase, the same pair collides: the clearance is real thread geometry, not just a smaller rod
    let base = ThreadParams::new(8.0, 1.25, 9.0).fit(0.1);
    let block = cylinder(&CylinderParams::new(5.0, 8.0), &tess, 1).unwrap();
    let bolt = translate(&thread(&base, &tess, 2).unwrap(), [0.0, 0.0, -2.0 + 0.625]).unwrap();
    let cutter = translate(&thread(&base.internal(true), &tess, 3).unwrap(), [0.0, 0.0, -2.0]).unwrap();
    let nut = boolean(&block, &cutter, Op::Difference).unwrap();
    assert!(boolean(&bolt, &nut, Op::Intersection).unwrap().volume() > 0.5);
}

/// Bolt and hole with the default fit, M2 to M60, coarse and fine: they do
/// not touch, and the bolt cannot be pulled straight out.
#[test]
fn default_fit_engages() {
    use reopenscad_geom::{boolean, Op};
    let t = Tess::default();
    assert_eq!((default_thread_fit(1.5), default_thread_fit(2.0), default_thread_fit(4.0)), (THREAD_FIT, THREAD_FIT, THREAD_FIT));
    close(default_thread_fit(0.5), 0.0675, 1e-12);
    let sizes: [(f64, f64); 30] = [
        (2.0, 0.4), (2.0, 0.25), (2.5, 0.45), (2.5, 0.35), (3.0, 0.5), (3.0, 0.35), (4.0, 0.7), (4.0, 0.5), (5.0, 0.8), (5.0, 0.5),
        (6.0, 1.0), (6.0, 0.75), (8.0, 1.25), (8.0, 1.0), (10.0, 1.5), (10.0, 1.0), (12.0, 1.75), (12.0, 1.25), (16.0, 2.0), (16.0, 1.5),
        (20.0, 2.5), (20.0, 1.5), (24.0, 3.0), (24.0, 2.0), (30.0, 3.5), (36.0, 4.0), (42.0, 4.5), (48.0, 5.0), (56.0, 5.5), (60.0, 4.0),
    ];
    let t0 = std::time::Instant::now();
    let (mut least, mut tris) = (f64::INFINITY, 0usize);
    for (d, pitch) in sizes {
        let bolt_p = ThreadParams::new(d, pitch, 5.0 * pitch);
        let hole_p = ThreadParams::new(d, pitch, 3.0 * pitch).internal(true);
        let overlap = bolt_p.engagement_with(&hole_p);
        close(overlap, bolt_p.depth() - 2.0 * bolt_p.fit, 1e-12);
        assert_eq!(overlap, hole_p.engagement_with(&bolt_p));
        let share = overlap / bolt_p.depth();
        assert!(share >= 0.5 && bolt_p.fit <= THREAD_FIT, "M{d}x{pitch}: {share}");
        least = least.min(share);
        // a nut: a block with the hole cut out, the bolt through it
        let bolt = translate(&thread(&bolt_p, &t, 1).unwrap(), [0.0, 0.0, -pitch]).unwrap();
        let block = translate(&cube(&CubeParams::new([2.0 * d, 2.0 * d, 3.0 * pitch]), &t, 2).unwrap(), [-d, -d, 0.0]).unwrap();
        // the cutter is longer than the block so that nothing coincides at the faces
        let cutter = translate(&thread(&ThreadParams { h: 5.0 * pitch, ..hole_p }, &t, 3).unwrap(), [0.0, 0.0, -pitch]).unwrap();
        let nut = boolean(&block, &cutter, Op::Difference).unwrap();
        nut.validate().unwrap();
        tris += bolt.tris.len() + nut.tris.len();
        assert!(boolean(&bolt, &nut, Op::Intersection).unwrap().is_empty(), "M{d}x{pitch}: bolt and nut touch");
        // pulled straight by half a pitch, and by a whole thread depth sideways it would be worse: it hits
        for pull in [0.5 * pitch, -0.5 * pitch] {
            let hit = boolean(&translate(&bolt, [0.0, 0.0, pull]).unwrap(), &nut, Op::Intersection).unwrap();
            assert!(hit.volume() > 1e-6 * pitch * pitch * d, "M{d}x{pitch}: pulls straight out ({})", hit.volume());
        }
    }
    println!("default fit, {} sizes M2..M60: least overlap {:.1} % of the depth, {tris} triangles, {:?}", sizes.len(), least * 100.0, t0.elapsed());
    // the old fixed 0.2 on a fine thread: no engagement, and the method says so
    let (b, h) = (ThreadParams::new(3.0, 0.5, 4.0).fit(0.2), ThreadParams::new(3.0, 0.5, 4.0).fit(0.2).internal(true));
    assert!(b.engagement_with(&h) < 0.0);
    close(b.engagement_with(&h), 0.625 * 0.5 * 3f64.sqrt() / 2.0 - 0.4, 1e-12);
    assert_eq!(b.engagement_with(&b), f64::NEG_INFINITY);
    // a bolt too small for the hole
    assert!(ThreadParams::new(5.0, 0.8, 4.0).engagement_with(&ThreadParams::new(6.0, 1.0, 4.0).internal(true)) < 0.0);
}

struct Shape {
    least_edge: f64,
    least_height: f64,
    least_angle: f64,
    least_gap: f64,
}

/// How well-conditioned a mesh is: shortest edge, lowest triangle, smallest
/// corner angle (degrees), and the least distance from a corner to a
/// triangle it is not a corner of.
fn shape_of(m: &Mesh) -> Shape {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let len = |a: [f64; 3]| dot(a, a).sqrt();
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let mut s = Shape { least_edge: f64::INFINITY, least_height: f64::INFINITY, least_angle: f64::INFINITY, least_gap: f64::INFINITY };
    let mut boxes = Vec::with_capacity(m.tris.len());
    for t in 0..m.tris.len() {
        let p = m.tri(t);
        let e = [len(sub(p[1], p[0])), len(sub(p[2], p[1])), len(sub(p[0], p[2]))];
        let area2 = len(cross(sub(p[1], p[0]), sub(p[2], p[0])));
        let longest = e[0].max(e[1]).max(e[2]);
        s.least_edge = s.least_edge.min(e[0]).min(e[1]).min(e[2]);
        s.least_height = s.least_height.min(area2 / longest);
        for k in 0..3 {
            let (u, v) = (sub(p[(k + 1) % 3], p[k]), sub(p[(k + 2) % 3], p[k]));
            s.least_angle = s.least_angle.min(len(cross(u, v)).atan2(dot(u, v)).to_degrees());
        }
        let lo = [0, 1, 2].map(|k| p[0][k].min(p[1][k]).min(p[2][k]));
        let hi = [0, 1, 2].map(|k| p[0][k].max(p[1][k]).max(p[2][k]));
        boxes.push((lo, hi));
    }
    // corner against triangle: only pairs whose boxes come within 0.01
    let reach = 0.01;
    for (t, (lo, hi)) in boxes.iter().enumerate() {
        let p = m.tri(t);
        for (vi, v) in m.verts.iter().enumerate() {
            if m.tris[t].contains(&(vi as u32)) || (0..3).any(|k| v[k] < lo[k] - reach || v[k] > hi[k] + reach) {
                continue;
            }
            s.least_gap = s.least_gap.min(tri_distance(*v, p));
        }
    }
    s
}

fn tri_distance(p: [f64; 3], t: [[f64; 3]; 3]) -> f64 {
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let seg = |a: [f64; 3], b: [f64; 3]| {
        let d = sub(b, a);
        let u = (dot(sub(p, a), d) / dot(d, d)).clamp(0.0, 1.0);
        let q = [a[0] + d[0] * u, a[1] + d[1] * u, a[2] + d[2] * u];
        dot(sub(p, q), sub(p, q)).sqrt()
    };
    let (e1, e2) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
    let nn = dot(n, n);
    let w = sub(p, t[0]);
    // foot of the perpendicular in barycentric coordinates
    let c = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let (g, b) = (dot(c(e1, w), n) / nn, dot(c(w, e2), n) / nn);
    if g >= 0.0 && b >= 0.0 && g + b <= 1.0 {
        return (dot(w, n) / nn.sqrt()).abs();
    }
    seg(t[0], t[1]).min(seg(t[1], t[2])).min(seg(t[2], t[0]))
}

/// Nothing in a thread mesh is near the scale of the kernel's tolerance:
/// no short edge, no flat triangle beyond what the helix angle itself
/// makes, no corner next to a face it does not belong to, no touching.
#[test]
fn well_conditioned() {
    let sizes = [(2.0, 0.4), (2.5, 0.45), (3.0, 0.5), (4.0, 0.7), (5.0, 0.8), (6.0, 1.0), (8.0, 1.25), (10.0, 1.5), (12.0, 1.75), (14.0, 2.0), (14.0, 1.0)];
    let mut worst = Shape { least_edge: f64::INFINITY, least_height: f64::INFINITY, least_angle: f64::INFINITY, least_gap: f64::INFINITY };
    let (mut count, mut tris, mut angle_share) = (0, 0usize, f64::INFINITY);
    let t0 = Instant::now();
    for (d, pitch) in sizes {
        for fe in [0.02, 0.1] {
            let tess = Tess::with_fe(fe);
            for internal in [false, true] {
                for (fit, lead, h) in [(0.0, 0.0, 3.3 * pitch), (f64::NAN, 0.0, 4.0 * pitch), (0.0, 0.5, 5.17 * pitch), (f64::NAN, 1.0, 3.0 * pitch + 1e-7), (0.0, 0.31, 0.4 * pitch)] {
                    for (starts, left) in [(1, false), (2, true)] {
                        let mut p = ThreadParams::new(d, pitch, h).internal(internal).starts(starts).left(left);
                        if !fit.is_nan() {
                            p.fit = fit;
                        }
                        let c = (p.depth() * lead).min(h * 0.45);
                        p.lead_in = [c, c * 0.6];
                        let what = format!("{p:?} $fe {fe}");
                        let m = thread(&p, &tess, SRC).unwrap_or_else(|e| panic!("{what}: {e}"));
                        valid(&m, SRC);
                        let s = shape_of(&m);
                        // the thread runs out through the end planes at its helix angle: no triangle can be blunter there
                        let n = tess.segments(p.major_radius()) as f64;
                        let helix = (pitch * starts as f64 / (std::f64::consts::TAU * p.major_radius())).atan().to_degrees();
                        let rise = pitch * starts as f64 / n;
                        assert!(s.least_edge >= 0.49 * rise.min(pitch / 16.0) && s.least_edge > 1e-3, "{what}: edge {}", s.least_edge);
                        assert!(s.least_height > 1e-3, "{what}: height {}", s.least_height);
                        assert!(s.least_gap > 1e-3, "{what}: gap {}", s.least_gap);
                        assert!(s.least_angle > 0.05 * helix.min(20.0), "{what}: angle {} helix {helix}", s.least_angle);
                        angle_share = angle_share.min(s.least_angle / helix);
                        // the kernel's own test, with a skin thickness a thousand times its tolerance
                        let size = (d * d * 2.0 + h * h).sqrt();
                        let all = vec![true; m.tris.len()];
                        assert!(reopenscad_geom::selfx::hits_or_skins(&m, &all, 1, 1e-6 * size).is_empty(), "{what}");
                        assert!(self_intersections(&m).is_empty(), "{what}");
                        worst.least_edge = worst.least_edge.min(s.least_edge);
                        worst.least_height = worst.least_height.min(s.least_height);
                        worst.least_angle = worst.least_angle.min(s.least_angle);
                        worst.least_gap = worst.least_gap.min(s.least_gap);
                        count += 1;
                        tris += m.tris.len();
                    }
                }
            }
        }
    }
    println!(
        "well-conditioned: {count} threads M2..M14, {tris} triangles, {:?}: shortest edge {:.4}, lowest triangle {:.4}, smallest angle {:.2} deg ({:.2} of the helix angle), nearest corner to a foreign face {:.4}",
        t0.elapsed(), worst.least_edge, worst.least_height, worst.least_angle, angle_share, worst.least_gap
    );
}

/// Odd proportions: hardly any core, many starts, coarse facets, long
/// lead-ins. Still valid and free of crossings, or refused.
#[test]
fn odd_proportions() {
    let mut rng = Rng::new(77);
    let (mut built, mut refused) = (0, 0);
    for round in 0..1500 {
        let d = rng.log(1.0, 80.0);
        let pitch = d * rng.log(0.02, 0.9);
        let mut p = ThreadParams::new(d, pitch, pitch * rng.log(0.2, 6.0));
        p.fit = if round % 3 == 0 { 0.0 } else { rng.range(-0.1, 0.3) };
        p.internal = round % 2 == 0;
        p.left = round % 5 == 0;
        p.starts = [1, 1, 2, 3, 8][rng.below(5) as usize];
        if round % 4 != 0 {
            p.lead_in = [rng.f() * p.depth().min(p.h * 0.5), rng.f() * p.depth().min(p.h * 0.5)];
        }
        let tess = if round % 7 == 0 { Tess::with_fn([3, 5, 8, 13, 16, 50][rng.below(6) as usize]) } else { Tess::with_fe(rng.log(0.005, 0.5)) };
        let what = format!("{p:?} {tess:?}");
        match thread(&p, &tess, SRC) {
            Ok(m) => {
                check_mesh(&m, SRC).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(self_intersections(&m).is_empty(), "{what}");
                built += 1;
            }
            Err(_) => refused += 1,
        }
    }
    println!("odd proportions: {built} built, {refused} refused");
    assert!(built > 800);
}

