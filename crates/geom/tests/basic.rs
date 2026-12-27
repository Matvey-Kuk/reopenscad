//! Hand-written boolean cases, including the touching and coincident ones
//! that must work without any offset.

use reopenscad_geom::testkit::*;
use reopenscad_geom::{boolean, Mesh, Op};

fn vols(a: &Mesh, b: &Mesh) -> (f64, f64, f64) {
    let r = check_pair(a, b).unwrap_or_else(|e| panic!("{e:?}"));
    let mut rng = Rng::new(1);
    check_membership(a, b, &r, &mut rng, 200).unwrap_or_else(|e| panic!("{e:?}"));
    (r.union.volume(), r.inter.volume(), r.diff.volume())
}

fn close(x: f64, y: f64) {
    assert!((x - y).abs() < 1e-9, "{x} vs {y}");
}

#[test]
fn overlapping_cubes() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let b = cuboid([0.5; 3], [1.5; 3], 2);
    let (u, i, d) = vols(&a, &b);
    close(u, 1.875);
    close(i, 0.125);
    close(d, 0.875);
}

#[test]
fn sources_are_kept() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let b = cuboid([0.5; 3], [1.5; 3], 2);
    let d = boolean(&a, &b, Op::Difference).unwrap();
    assert!(d.src.contains(&1) && d.src.contains(&2));
    assert!(d.src.iter().all(|&s| s == 1 || s == 2));
}

#[test]
fn disjoint_and_nested() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let b = cuboid([5.0; 3], [6.0; 3], 2);
    let (u, i, d) = vols(&a, &b);
    close(u, 2.0);
    close(i, 0.0);
    close(d, 1.0);
    // Boxes overlap but the solids do not: a sphere beside a cube corner.
    let inner = cuboid([0.25; 3], [0.75; 3], 2);
    let (u, i, d) = vols(&a, &inner);
    close(u, 1.0);
    close(i, 0.125);
    close(d, 0.875);
    let (u, i, d) = vols(&inner, &a);
    close(u, 1.0);
    close(i, 0.125);
    close(d, 0.0);
}

#[test]
fn shared_face_union_has_no_wall() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let b = cuboid([1.0, 0.0, 0.0], [2.0, 1.0, 1.0], 2);
    let (u, i, d) = vols(&a, &b);
    close(u, 2.0);
    close(i, 0.0);
    close(d, 1.0);
    let m = boolean(&a, &b, Op::Union).unwrap();
    // No triangle may lie in the plane x = 1.
    for t in 0..m.tris.len() {
        let c = m.tri(t);
        assert!(!c.iter().all(|p| p[0] == 1.0), "internal wall left in the union");
    }
    close(m.area(), 10.0);
}

#[test]
fn coincident_faces() {
    let a = cuboid([0.0; 3], [2.0; 3], 1);
    // Shares three face planes with a.
    let b = cuboid([0.0; 3], [1.0; 3], 2);
    let (u, i, d) = vols(&a, &b);
    close(u, 8.0);
    close(i, 1.0);
    close(d, 7.0);
    // A hole cut exactly flush with the top face.
    let hole = cuboid([0.5, 0.5, 1.0], [1.5, 1.5, 2.0], 2);
    let (u, i, d) = vols(&a, &hole);
    close(u, 8.0);
    close(i, 1.0);
    close(d, 7.0);
    // A cutter that ends exactly on the far face.
    let through = cuboid([0.5, 0.5, 0.0], [1.5, 1.5, 2.0], 2);
    let (_, i, d) = vols(&a, &through);
    close(i, 2.0);
    close(d, 6.0);
}

#[test]
fn identical_operands() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let (u, i, d) = vols(&a, &a.clone());
    close(u, 1.0);
    close(i, 1.0);
    close(d, 0.0);
    assert!(boolean(&a, &a, Op::Difference).unwrap().is_empty());
    let s = sphere(1.0, 16, 8, 1);
    let (u, i, d) = vols(&s, &s.clone());
    close(u, s.volume());
    close(i, s.volume());
    close(d, 0.0);
}

#[test]
fn shared_edge_and_vertex() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let edge = cuboid([1.0, 1.0, 0.0], [2.0, 2.0, 1.0], 2);
    let (u, i, d) = vols(&a, &edge);
    close(u, 2.0);
    close(i, 0.0);
    close(d, 1.0);
    let vertex = cuboid([1.0; 3], [2.0; 3], 2);
    let (u, i, d) = vols(&a, &vertex);
    close(u, 2.0);
    close(i, 0.0);
    close(d, 1.0);
    // Partial edge contact.
    let part = cuboid([1.0, 1.0, 0.5], [2.0, 2.0, 1.5], 2);
    let (u, _, _) = vols(&a, &part);
    close(u, 2.0);
}

#[test]
fn rotated_and_round() {
    let mut rng = Rng::new(7);
    let a = sphere(1.0, 24, 12, 1);
    let b = transform(&cuboid([-0.6; 3], [0.6; 3], 2), &random_rotation(&mut rng), [0.3, 0.2, 0.1]);
    vols(&a, &b);
    let t = transform(&torus(1.0, 0.4, 24, 12, 3), &random_rotation(&mut rng), [0.1, 0.0, 0.2]);
    vols(&a, &t);
    vols(&t, &b);
    let p = prism(7, 0.8, 3.0, 4);
    vols(&translate(&p, [0.0, 0.0, -1.5]), &a);
    let h = blob(&mut rng, 14, 5);
    vols(&h, &b);
}

/// A tetrahedron with one more vertex `m` next to its edge from the origin
/// along x, which makes a sliver triangle in the bottom face.
fn tetra_with_sliver(m: [f64; 3]) -> Mesh {
    let (p, q, r, s) = (0, 1, 2, 3);
    Mesh {
        verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], m],
        tris: vec![[p, r, q], [p, q, 4], [p, 4, s], [4, q, s], [q, r, s], [r, p, s]],
        src: vec![1, 1, 2, 2, 3, 4],
    }
}

#[test]
fn transform_takes_out_triangles_pressed_flat() {
    use reopenscad_geom::{remove_flat_triangles, transform, TransformError};
    let shift = [[1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0]];
    // The sliver's middle corner lands exactly on the edge.
    let m = tetra_with_sliver([0.5, -1e-300, 0.0]);
    m.validate().unwrap();
    assert!(remove_flat_triangles(&m).unwrap().is_none());
    let moved = transform(&m, &shift).unwrap();
    moved.validate().unwrap();
    assert_eq!(moved.tris.len(), 6, "the sliver is gone, its neighbour is split in two");
    assert!((moved.volume() - 1.0 / 6.0).abs() < 1e-12);
    assert!(moved.src.iter().filter(|&&s| s == 1).count() == 2 && moved.src.iter().filter(|&&s| s == 2).count() == 2);
    // The sliver's corner lands on another corner.
    let m = tetra_with_sliver([1e-300, -1e-300, 0.0]);
    m.validate().unwrap();
    let moved = transform(&m, &shift).unwrap();
    moved.validate().unwrap();
    assert_eq!((moved.tris.len(), moved.verts.len()), (4, 4));
    assert!((moved.volume() - 1.0 / 6.0).abs() < 1e-12);
    // Nothing flat: triangles and vertices one for one. A mirror reverses.
    let cube = cuboid([0.0; 3], [1.0, 2.0, 3.0], 5);
    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let moved = transform(&cube, &mirror).unwrap();
    moved.validate().unwrap();
    assert_eq!((moved.tris.len(), moved.verts.len(), &moved.src), (cube.tris.len(), cube.verts.len(), &cube.src));
    assert!((moved.volume() - 6.0).abs() < 1e-12);
    let flat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.0]];
    assert_eq!(transform(&cube, &flat), Err(TransformError::Flattens));
    let nan = [[f64::NAN, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    assert_eq!(transform(&cube, &nan), Err(TransformError::NonFinite));
}

#[test]
fn many_operands_by_reference() {
    use reopenscad_geom::{difference_all, intersection_all, union_all};
    let body = cuboid([0.0; 3], [10.0, 10.0, 2.0], 1);
    let cutters: Vec<Mesh> =
        (0..4).map(|i| cuboid([1.0 + 2.0 * i as f64, 1.0, 1.0], [2.0 + 2.0 * i as f64, 9.0, 3.0], 10 + i)).collect();
    let refs: Vec<&Mesh> = cutters.iter().collect();
    let cut = difference_all(&body, &refs).unwrap();
    cut.validate().unwrap();
    assert!((cut.volume() - (200.0 - 4.0 * 8.0)).abs() < 1e-9);
    assert_eq!(cut, difference_all(&body, &cutters).unwrap());
    let mut step = body.clone();
    for c in &cutters {
        step = boolean(&step, c, Op::Difference).unwrap();
    }
    assert!((step.volume() - cut.volume()).abs() < 1e-9);
    let all = union_all(&refs).unwrap();
    all.validate().unwrap();
    assert!((all.volume() - 4.0 * 16.0).abs() < 1e-9);
    assert!(intersection_all(&refs).unwrap().is_empty());
    assert!(union_all::<Mesh>(&[]).unwrap().is_empty());
}

fn cone(n: u32, r: f64, h: f64, src: u32) -> Mesh {
    let mut verts: Vec<[f64; 3]> =
        (0..n).map(|k| (k as f64 / n as f64 * std::f64::consts::TAU).sin_cos()).map(|(s, c)| [r * c, r * s, 0.0]).collect();
    verts.push([0.0, 0.0, 0.0]);
    verts.push([0.0, 0.0, h]);
    let mut tris = Vec::new();
    for k in 0..n {
        let k1 = (k + 1) % n;
        tris.push([n, k1, k]);
        tris.push([k, k1, n + 1]);
    }
    let src = vec![src; tris.len()];
    Mesh { verts, tris, src }
}

/// Cutting slanted edges puts new points on them that rounding moves a
/// hair off the edge. Vertices that carry no shape are taken out again
/// (`tidy`), so the pieces must not overlap themselves, and must stay good
/// operands: each is fed through 50 further booleans, every one checked
/// for validity, the volume identities and point membership.
#[test]
fn tilted_cuts_feed_fifty_booleans() {
    let mut rng = Rng::new(2024);
    let bar = transform(&cuboid([-3.0, -0.4, -0.3], [3.0, 0.4, 0.3], 1), &rotation(unit([1.0, 2.0, 0.5]), 0.7), [0.1, 0.2, 0.3]);
    let cone = transform(&cone(24, 1.5, 3.0, 2), &rotation(unit([0.3, -1.0, 0.2]), 0.4), [0.0; 3]);
    let half = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 3), &rotation(unit([1.0, 0.3, 0.2]), 0.9), [0.05, 0.02, 0.4]);
    // Unoptimised builds are some twenty times slower: a shorter chain there.
    let steps = if cfg!(debug_assertions) { 12 } else { 50 };
    let mut pierced = 0;
    for solid in [bar, cone] {
        let first = check_pair(&solid, &half).unwrap_or_else(|e| panic!("{e:?}"));
        for mut cur in [first.inter, first.diff] {
            assert!(!cur.is_empty());
            let mut done = 0;
            for step in 0..steps {
                pierced += self_piercings(&cur).len();
                let (lo, hi) = cur.bounds().unwrap();
                let at = [rng.range(lo[0], hi[0]), rng.range(lo[1], hi[1]), rng.range(lo[2], hi[2])];
                let size = rng.range(0.15, 0.6);
                let tool = match step % 3 {
                    0 => cuboid([-size; 3], [size; 3], 10 + step),
                    1 => prism(7, size, 2.0 * size, 10 + step),
                    _ => self::cone(9, size, 3.0 * size, 10 + step),
                };
                let tool = transform(&tool, &rotation(rng.unit(), rng.range(0.0, 6.0)), at);
                let r = check_pair(&cur, &tool).unwrap_or_else(|e| panic!("step {step}: {e:?}"));
                check_membership(&cur, &tool, &r, &mut rng, 40).unwrap_or_else(|e| panic!("step {step}: {e:?}"));
                done += 1;
                cur = if step % 2 == 0 && !r.diff.is_empty() { r.diff } else { r.union };
            }
            assert_eq!(done, steps);
            cur.validate().unwrap();
        }
    }
    assert_eq!(pierced, 0, "triangles of a result pierce each other");
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// A chain solid and a copy of it moved by about one unit in the last
/// place (found by the fuzz harness, case 2000005653): a corner of the copy
/// lies exactly on an edge of the solid. See
/// `corner_touching_an_edge_from_its_plane_splits_the_edge` in `arrange`.
#[test]
fn union_with_a_copy_one_ulp_off() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/repro");
    let load = |name: &str| undump(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap());
    let a = load("nudged-self-union-open-edge-A.mesh");
    let b = load("nudged-self-union-open-edge-B.mesh");
    pair_or_refusal(&a, &b, "copy one ulp off");
}

/// The three operations with all checks; or, for operands that pass
/// through or touch themselves (results of earlier versions of the
/// kernel), a refusal that says so of an operand that does.
fn pair_or_refusal(a: &Mesh, b: &Mesh, name: &str) {
    match check_pair(a, b) {
        Ok(_) => {}
        Err(PairFailure::Bool(_, e)) if e.operand_crosses_itself().is_some_and(|k| !self_intersections([a, b][k]).is_empty()) => {}
        Err(e) => panic!("{name}: {e:?}"),
    }
}

fn repro(name: &str) -> Mesh {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/repro");
    undump(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap())
}

/// Two pairs for which a release build once returned a mesh with an edge
/// shared by four triangles (found by an independent review).
#[test]
fn results_that_once_had_an_edge_with_four_triangles() {
    for (name, op) in [("seed15-step10-mode1-pq-inter", Op::Intersection), ("seed5-step19-mode2-diff", Op::Difference)] {
        let (a, b) = (repro(&format!("{name}-a.mesh")), repro(&format!("{name}-b.mesh")));
        // A closed mesh or an error, never anything else.
        if let Ok(m) = boolean(&a, &b, op) {
            m.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        if a.validate().is_ok() && b.validate().is_ok() {
            pair_or_refusal(&a, &b, name);
        }
    }
}

/// Two solids whose edges cross each other within a hair (rounding): the
/// cut makes two vertices at what is one place, and the triangles between
/// them once crossed each other in the result. They are now made one.
#[test]
fn edges_crossing_within_a_hair() {
    let (a, b) = (repro("edges-crossing-within-a-hair-a.mesh"), repro("edges-crossing-within-a-hair-b.mesh"));
    assert!(self_intersections(&a).is_empty() && self_intersections(&b).is_empty());
    for op in [Op::Union, Op::Difference, Op::Intersection] {
        let m = boolean(&a, &b, op).unwrap();
        m.validate().unwrap();
        assert_eq!(crossings(&m), 0, "{op:?}");
        assert!(self_intersections(&m).is_empty(), "{op:?}");
    }
    check_pair(&a, &b).unwrap();
}

/// A solid with a face at 45 degrees to two axes, cut and joined again.
/// The triangles of that face were looked at now along one axis, now along
/// the other, the swapping of their edges went round in circles until it
/// gave up, and the cut face never got the same triangles in both halves.
#[test]
fn cut_and_rejoin_with_a_face_at_45_degrees() {
    let (solid, block) = (repro("rejoin-face-at-45-degrees-solid.mesh"), repro("rejoin-face-at-45-degrees-block.mesh"));
    let lower = boolean(&solid, &block, Op::Intersection).unwrap();
    let upper = boolean(&solid, &block, Op::Difference).unwrap();
    let joined = boolean(&lower, &upper, Op::Union).unwrap();
    joined.validate().unwrap();
    assert!(joined.tris.len() <= solid.tris.len(), "{} from {}", joined.tris.len(), solid.tris.len());
    assert!(self_intersections(&joined).is_empty());
    assert!((joined.volume() - solid.volume()).abs() < 1e-12);
}

/// Two halves of one cut of which one has a vertex on the line of the cut
/// that the other lacks (made by an earlier version, which took such a
/// vertex out of one half only; see `tidy`). The cut faces no longer fit
/// exactly. Joining them must still give a valid solid of the right
/// volume; it is allowed to keep a few triangles of the cut face, flat on
/// each other.
#[test]
fn halves_that_do_not_share_a_vertex_still_join() {
    for name in ["rejoin-empty-pocket", "rejoin-empty-pocket-2"] {
        let (a, b) = (repro(&format!("{name}-a.mesh")), repro(&format!("{name}-b.mesh")));
        let joined = boolean(&a, &b, Op::Union).unwrap();
        joined.validate().unwrap();
        assert!((joined.volume() - a.volume() - b.volume()).abs() < 1e-12, "{name}");
        assert!(joined.tris.len() <= a.tris.len() + b.tris.len(), "{name}");
    }
}

#[test]
fn broken_operands_are_refused_without_panic() {
    use reopenscad_geom::BoolErrorKind;
    let good = cuboid([0.0; 3], [1.0; 3], 1);
    let far = cuboid([0.2, 0.2, 0.5], [0.8, 0.8, 3.0], 2);
    let refused = |bad: &Mesh| {
        for op in [Op::Union, Op::Difference, Op::Intersection] {
            match boolean(bad, &far, op) {
                Err(e) => assert!(matches!(e.kind, BoolErrorKind::InvalidOperand { operand: 0, .. }), "{e}"),
                Ok(_) => panic!("accepted a broken operand"),
            }
            match boolean(&far, bad, op) {
                Err(e) => assert!(matches!(e.kind, BoolErrorKind::InvalidOperand { operand: 1, .. }), "{e}"),
                Ok(_) => panic!("accepted a broken operand"),
            }
        }
    };
    // A triangle missing (away from where the solids meet).
    let mut open = good.clone();
    open.tris.remove(0);
    open.src.remove(0);
    refused(&open);
    // A triangle facing the wrong way.
    let mut flipped = good.clone();
    flipped.tris[0].swap(1, 2);
    refused(&flipped);
    // An index out of range, a source list that is too short, a NaN.
    let mut index = good.clone();
    index.tris[3][1] = 99;
    refused(&index);
    let mut short = good.clone();
    short.src.pop();
    refused(&short);
    let mut nan = good.clone();
    nan.verts[2][1] = f64::NAN;
    refused(&nan);
}

/// A solid is cut in two along a tilted plane and the halves are joined
/// again, fifty times, with the plane turned by a hair or by a lot each
/// time (loops in which an independent review saw the triangle count
/// explode: 48 to 3,734 in four steps). The cut leaves vertices on the
/// solid's edges that carry no shape once the halves are joined; they are
/// taken out, so the solid comes back with the triangles it had.
#[test]
fn cut_and_rejoin_does_not_grow() {
    let axis = unit([0.3, 0.5, 0.8]);
    let steps = if cfg!(debug_assertions) { 8 } else { 50 };
    for start in [sphere(1.0, 8, 4, 1), cuboid([-1.0; 3], [1.0; 3], 1)] {
        for turn in [1e-12, std::f64::consts::SQRT_2] {
            let mut m = start.clone();
            for k in 0..steps {
                let half = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 2), &rotation(axis, 0.4 + k as f64 * turn), [0.1, 0.05, 0.02]);
                let lower = boolean(&m, &half, Op::Intersection).unwrap();
                let upper = boolean(&m, &half, Op::Difference).unwrap();
                assert!(!lower.is_empty() && !upper.is_empty());
                assert!(self_intersections(&lower).is_empty() && self_intersections(&upper).is_empty(), "step {k}");
                let joined = boolean(&lower, &upper, Op::Union).unwrap();
                joined.validate().unwrap();
                assert!((joined.volume() - m.volume()).abs() < 1e-12, "step {k}");
                assert!(joined.tris.len() <= start.tris.len(), "step {k}: {} triangles from {}", joined.tris.len(), start.tris.len());
                assert!(self_intersections(&joined).is_empty(), "step {k}");
                m = joined;
            }
        }
    }
}

/// The same for a sphere of 300,000 triangles, cut by a block sixteen
/// times its size. The cut face has 632 corners and is as flat as the
/// block's face, no flatter; the two halves must get the same triangles
/// for it, or it does not cancel when they are joined (it once did not:
/// 300,300 triangles came back as 308,570, and the next round took 45 s).
#[test]
fn cut_and_rejoin_a_fine_sphere() {
    let (n, k) = if cfg!(debug_assertions) { (140, 70) } else { (550, 274) };
    let start = sphere(1.0, n, k, 1);
    let mut m = start.clone();
    for step in 0..2 {
        let half = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 2), &rotation(unit([0.3, 0.5, 0.8]), 0.4 + step as f64 * 1e-12), [0.1, 0.05, 0.02]);
        let lower = boolean(&m, &half, Op::Intersection).unwrap();
        let upper = boolean(&m, &half, Op::Difference).unwrap();
        let joined = boolean(&lower, &upper, Op::Union).unwrap();
        joined.validate().unwrap();
        assert_eq!(joined.tris.len(), start.tris.len(), "step {step}");
        assert!((joined.volume() - start.volume()).abs() < 1e-12);
        m = joined;
    }
}

/// One tilted cut through a round solid: neither half touches or crosses
/// itself anywhere (the strict check: any contact between triangles
/// beyond a shared corner or edge counts).
#[test]
fn tilted_cuts_do_not_touch_themselves() {
    let mut rng = Rng::new(77);
    let solids = [sphere(1.0, 12, 6, 1), torus(1.0, 0.4, 16, 8, 1), cone(24, 1.0, 2.0, 1)];
    let rounds = if cfg!(debug_assertions) { 6 } else { 100 };
    for solid in &solids {
        assert!(self_intersections(solid).is_empty());
        for round in 0..rounds {
            let shift = [rng.range(-0.3, 0.3), rng.range(-0.3, 0.3), rng.range(-0.3, 0.3)];
            let half = transform(&cuboid([-8.0, -8.0, 0.0], [8.0, 8.0, 8.0], 2), &rotation(rng.unit(), rng.range(0.0, 6.0)), shift);
            for op in [Op::Intersection, Op::Difference] {
                let part = boolean(solid, &half, op).unwrap();
                part.validate().unwrap();
                let x = self_intersections(&part);
                assert!(x.is_empty(), "round {round} {op:?}: {} pair(s), first {:?}", x.len(), x[0]);
            }
        }
    }
}

/// Coordinates the kernel does not work with are refused with an error;
/// within the supported range the size of the numbers does not matter.
#[test]
fn coordinate_range() {
    use reopenscad_geom::BoolErrorKind;
    let a = cuboid([0.0; 3], [2.0; 3], 1);
    let b = cuboid([1.0; 3], [3.0; 3], 2);
    let scaled = |m: &Mesh, s: f64| Mesh { verts: m.verts.iter().map(|p| p.map(|c| c * s)).collect(), tris: m.tris.clone(), src: m.src.clone() };
    for s in [1e-300, 1e-150, 1e-30, 1e30, 1e80] {
        let (sa, sb) = (scaled(&a, s), scaled(&b, s));
        for (op, volume) in [(Op::Union, 15.0), (Op::Intersection, 1.0), (Op::Difference, 7.0)] {
            let r = boolean(&sa, &sb, op).unwrap_or_else(|e| panic!("scale {s:e}: {e}"));
            r.validate().unwrap();
            // Compared in units of the scale, so that nothing overflows.
            let unit = scaled(&r, 1.0 / s);
            assert!((unit.volume() - volume).abs() < 1e-9, "scale {s:e} {op:?}: {}", unit.volume());
        }
    }
    // Too large, and smaller than the smallest normal number.
    for bad in [scaled(&a, 1e95), { let mut m = a.clone(); m.verts[6][0] = 5e-324; m }] {
        for op in [Op::Union, Op::Intersection, Op::Difference] {
            match boolean(&bad, &b, op) {
                Err(e) => assert!(matches!(e.kind, BoolErrorKind::InvalidOperand { operand: 0, .. }), "{e}"),
                Ok(_) => panic!("accepted a coordinate out of range"),
            }
        }
    }
}

/// Two solids from real designs in which the analysis of wall thickness
/// found slivers: vertices in the middle of straight edges that the
/// triangle across the edge did not use, the triangle on them a hair wide
/// or turned over (area 1.8e-18 in the first). Tidying takes them out.
#[test]
fn slivers_on_straight_edges_are_taken_out() {
    for (name, slivers) in [("analysis-thickness-fold.mesh", 10), ("analysis-thickness-seam.mesh", 6)] {
        let m = repro(name);
        m.validate().unwrap();
        // Height of a triangle over its longest edge.
        let height = |m: &Mesh, t: usize| -> f64 {
            let c = m.tri(t);
            let e = |i: usize| -> [f64; 3] { [0, 1, 2].map(|k| c[(i + 1) % 3][k] - c[i][k]) };
            let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let (u, v) = (e(0), e(1));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            len(n) / len(e(0)).max(len(e(1))).max(len(e(2)))
        };
        let thin = |m: &Mesh| (0..m.tris.len()).filter(|&t| height(m, t) < 1e-9).count();
        assert!(thin(&m) >= slivers.min(3), "{name}: the premise, {} slivers", thin(&m));
        let t = reopenscad_geom::tidy(&m);
        t.validate().unwrap();
        assert_eq!(thin(&t), 0, "{name}");
        assert_eq!(folds(&t), 0, "{name}");
        assert!(self_piercings(&t).is_empty(), "{name}");
        assert!((t.volume() - m.volume()).abs() < 1e-9, "{name}");
        assert!(t.tris.len() < m.tris.len(), "{name}");
        assert_eq!(t.source_ids(), m.source_ids(), "{name}");
    }
}

/// A round post standing in a pocket, its foot 13 units in the last place
/// above the pocket's floor (`70.4 - (70.4 - 2.4)` for `2.4`). Tidying
/// across that gap once folded the result through itself, and it went
/// out; exported, no program would take it back.
#[test]
fn a_post_a_hair_above_the_floor() {
    let outer = cuboid([0.0; 3], [30.0, 30.0, 70.4], 1);
    let inner = cuboid([2.4; 3], [2.4 + 25.2, 2.4 + 25.2, 2.4 + 70.4], 1);
    let pocket = boolean(&outer, &inner, Op::Difference).unwrap();
    let z = 70.4 - (70.4 - 2.4);
    assert!(z > 2.4 && z - 2.4 < 1e-13);
    for n in [16, 30, 48] {
        let post = translate(&prism(n, 4.5, 68.0, 2), [6.4, 23.6, z]);
        let m = boolean(&pocket, &post, Op::Union).unwrap();
        m.validate().unwrap();
        assert!(self_intersections(&m).is_empty(), "{n} sides");
        // (The post also runs into the wall beside it.)
        let both = boolean(&pocket, &post, Op::Intersection).unwrap().volume();
        close(m.volume() / (pocket.volume() + post.volume() - both), 1.0);
        // The post stands on the floor: one body, no gap under it.
        assert_eq!(bodies(&m), 1, "{n} sides");
        check_pair(&pocket, &post).unwrap();
    }
}

/// How many bodies (parts connected through shared vertices) a mesh has.
/// A wedge of a disc: the sector from angle 0 to 2 pi / n, as a prism.
fn wedge(n: usize, r: f64, h: f64, src: u32) -> Mesh {
    let w = std::f64::consts::TAU / n as f64;
    let p = [[0.0, 0.0], [r, 0.0], [r * w.cos(), r * w.sin()]];
    let mut verts = Vec::new();
    for z in [0.0, h] {
        for q in p {
            verts.push([q[0], q[1], z]);
        }
    }
    let tris = vec![[0, 2, 1], [3, 4, 5], [0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4], [2, 0, 3], [2, 3, 5]];
    Mesh { verts, src: vec![src; tris.len()], tris }
}

/// Wedges turned into a ring, face to face: the faces that meet were
/// computed by different rotations and differ in the last places. They
/// must fuse all the same: one body, the volume of the wedges, and no
/// wall left between any two.
#[test]
fn wedges_turned_face_to_face() {
    for n in [5usize, 6, 7, 8, 9, 12, 37] {
        let (r, h) = (20.0, 6.0);
        let one = wedge(n, r, h, 1);
        let mut ring = one.clone();
        for k in 1..n {
            let turned = transform(&one, &rotation([0.0, 0.0, 1.0], k as f64 * std::f64::consts::TAU / n as f64), [0.0; 3]);
            ring = boolean(&ring, &turned, Op::Union).unwrap_or_else(|e| panic!("{n} wedges, wedge {k}: {e}"));
            ring.validate().unwrap();
        }
        assert_eq!(bodies(&ring), 1, "{n} wedges");
        assert!(self_intersections(&ring).is_empty(), "{n} wedges");
        close(ring.volume() / (n as f64 * one.volume()), 1.0);
        // Top, bottom and the outer wall, and nothing inside.
        let w = std::f64::consts::TAU / n as f64;
        let area = n as f64 * (r * r * w.sin() + 2.0 * r * (w / 2.0).sin() * h);
        close(ring.area() / area, 1.0);
        assert_eq!(ring.tris.len(), 4 * n - 4, "{n} wedges");
    }
}

/// A bar built from a hundred pieces end to end, their ends at
/// coordinates computed in different ways, is a plain bar: twelve
/// triangles, however many pieces.
#[test]
fn a_bar_of_a_hundred_pieces_is_a_bar() {
    for n in [10usize, 100] {
        let step = 0.7;
        let mut bar = Mesh::new();
        let mut at = 0.0f64;
        for k in 0..n {
            // One end by summing, the other by multiplying.
            let to = (k + 1) as f64 * step;
            let piece = cuboid([at, 0.0, 0.0], [to, 3.0, 2.0], k as u32 + 1);
            bar = boolean(&bar, &piece, Op::Union).unwrap();
            at += step;
            if k % 7 == 3 {
                at = to * 3.0 / 3.0;
            }
        }
        bar.validate().unwrap();
        assert_eq!(bar.tris.len(), 12, "{n} pieces");
        close(bar.volume() / (n as f64 * step * 6.0), 1.0);
    }
}

/// A piece cut out of a round solid and put back: the solid again, with
/// no membrane where the cut was and no more triangles than it had.
#[test]
fn cut_out_and_put_back() {
    let ball = sphere(10.0, 24, 12, 1);
    let tool = transform(&cuboid([-4.0, -30.0, -30.0], [3.0, 30.0, 30.0], 2), &rotation(unit([1.0, 2.0, 3.0]), 0.4), [0.3, 0.2, 0.1]);
    let rest = boolean(&ball, &tool, Op::Difference).unwrap();
    let piece = boolean(&ball, &tool, Op::Intersection).unwrap();
    let back = boolean(&rest, &piece, Op::Union).unwrap();
    back.validate().unwrap();
    assert!(self_intersections(&back).is_empty());
    assert_eq!(bodies(&back), 1);
    close(back.volume() / ball.volume(), 1.0);
    close(back.area() / ball.area(), 1.0);
    assert!(back.tris.len() <= ball.tris.len() * 3 / 2 + 8, "{} triangles from {}", back.tris.len(), ball.tris.len());
}

/// A solid resting with one corner on a face of another, exactly. No
/// vertex of the union is new, nothing is rounded, and yet the face and
/// the corner touch: the face gets the corner as a vertex, so that the
/// result does not touch itself.
#[test]
fn a_corner_resting_on_a_face() {
    let a = cuboid([0.0; 3], [1.0; 3], 1);
    let verts = vec![[1.0, 0.5, 0.5], [2.0, 0.0, 0.0], [2.0, 1.0, 0.0], [2.0, 0.5, 1.0]];
    let tris = vec![[1, 2, 3], [0, 2, 1], [0, 3, 2], [0, 1, 3]];
    let b = Mesh { verts, src: vec![2; tris.len()], tris };
    b.validate().unwrap();
    for (a, b) in [(&a, &b), (&b, &a)] {
        let m = boolean(a, b, Op::Union).unwrap();
        m.validate().unwrap();
        assert!(self_intersections(&m).is_empty());
        close(m.volume(), a.volume() + b.volume());
        check_pair(a, b).unwrap();
    }
}

/// What a design is checked against: one body, and the volume and the
/// surface area derived by hand (the area shows a membrane or a face
/// that is there twice; the volume does not).
fn expect(m: &Mesh, volume: f64, area: f64, name: &str) {
    m.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(bodies(m), 1, "{name}: bodies");
    assert!((m.volume() - volume).abs() < 1e-7 * volume, "{name}: volume {} instead of {volume}", m.volume());
    assert!((m.area() - area).abs() < 1e-7 * area, "{name}: area {} instead of {area}", m.area());
    assert!(self_intersections(m).is_empty(), "{name}: touches itself");
}

fn about_z(m: &Mesh, angle: f64) -> Mesh {
    transform(m, &rotation([0.0, 0.0, 1.0], angle), [0.0; 3])
}

/// Segments of a ring, each the first one turned about z: the seams lie
/// on the axis planes among others, where the sine of a multiple of a
/// quarter turn is 1e-16 instead of 0. In every orientation the union is
/// one ring.
#[test]
fn segments_turned_into_a_ring() {
    use std::f64::consts::{PI, TAU};
    for n in [4usize, 8, 12, 17] {
        let (r1, r2, h) = (10.0, 20.0, 5.0);
        let w = TAU / n as f64;
        let poly = [[r1, 0.0], [r2, 0.0], [r2 * w.cos(), r2 * w.sin()], [r1 * w.cos(), r1 * w.sin()]];
        let segment = extrude(&poly, 0.0, h, 1);
        let sector = 0.5 * (r2 * r2 - r1 * r1) * w.sin();
        let (volume, area) = (n as f64 * sector * h, 2.0 * n as f64 * sector + n as f64 * 2.0 * (PI / n as f64).sin() * (r1 + r2) * h);
        for pose in POSES {
            for far in [0.0, 1e6, 1e7] {
                let mut ring = Mesh::new();
                for i in 0..n {
                    let s = transform(&about_z(&segment, i as f64 * w), &turned(pose), [far, 0.0, -far]);
                    ring = boolean(&ring, &s, Op::Union).unwrap_or_else(|e| panic!("n {n} pose {pose:?} far {far}: {e}"));
                }
                let slack = 1.0 + 1e10 * f64::EPSILON * far;
                assert_eq!(bodies(&ring), 1, "n {n} pose {pose:?} far {far}");
                assert!((ring.area() - area).abs() < 1e-7 * slack * area, "n {n} pose {pose:?} far {far}: area {} instead of {area}", ring.area());
                assert!((ring.volume() - volume).abs() < 1e-7 * slack * volume, "n {n} pose {pose:?} far {far}");
            }
        }
    }
}

/// Slabs of one prism stacked at z = i h / k, the levels computed in two
/// ways (i * h / k and i * (h / k)): one prism.
#[test]
fn slabs_stacked_into_a_prism() {
    use std::f64::consts::{PI, TAU};
    for (k, n) in [(7usize, 6usize), (10, 24), (3, 5)] {
        let (r, h) = (8.0, 21.0);
        let poly: Vec<[f64; 2]> = (0..n).map(|j| [r * (j as f64 / n as f64 * TAU).cos(), r * (j as f64 / n as f64 * TAU).sin()]).collect();
        let step = h / k as f64;
        let level = |i: usize, rule: usize| if rule == 0 { i as f64 * h / k as f64 } else { i as f64 * step };
        let base = 0.5 * n as f64 * r * r * (TAU / n as f64).sin();
        for pose in POSES {
            let mut stack = Mesh::new();
            for i in 0..k {
                let s = transform(&extrude(&poly, level(i, i % 2), level(i + 1, i % 2), 1 + i as u32), &turned(pose), [0.0; 3]);
                stack = boolean(&stack, &s, Op::Union).unwrap_or_else(|e| panic!("k {k} pose {pose:?}: {e}"));
            }
            expect(&stack, base * h, 2.0 * base + n as f64 * 2.0 * r * (PI / n as f64).sin() * h, &format!("k {k} n {n} pose {pose:?}"));
        }
    }
}

/// A tooth on every flat of a prism, each the first one turned about z:
/// its inner face lies in the flat to within rounding, and vanishes.
#[test]
fn teeth_on_the_flats_of_a_prism() {
    use std::f64::consts::TAU;
    for n in [5usize, 26, 34, 60] {
        let (r, h) = (20.0, 6.0);
        let w = TAU / n as f64;
        let poly: Vec<[f64; 2]> = (0..n).map(|j| [r * ((j as f64 - 0.5) * w).cos(), r * ((j as f64 - 0.5) * w).sin()]).collect();
        let (apothem, flat) = (r * (0.5 * w).cos(), 2.0 * r * (0.5 * w).sin());
        let base = 0.5 * n as f64 * r * r * w.sin();
        for (width, depth, z0, z1) in [(0.5 * flat, 0.3 * flat, 0.0, h), (0.9 * flat, 0.2 * flat, 1.5, 4.5)] {
            let tooth = cuboid([apothem, -0.5 * width, z0], [apothem + depth, 0.5 * width, z1], 2);
            for pose in [POSES[0], POSES[1], POSES[4], POSES[6]] {
                let m = turned(pose);
                let mut gear = transform(&extrude(&poly, 0.0, h, 1), &m, [0.0; 3]);
                for i in 0..n {
                    let t = transform(&about_z(&tooth, i as f64 * w), &m, [0.0; 3]);
                    gear = boolean(&gear, &t, Op::Union).unwrap_or_else(|e| panic!("n {n} pose {pose:?} tooth {i}: {e}"));
                }
                let tall = z1 - z0;
                expect(
                    &gear,
                    base * h + n as f64 * width * depth * tall,
                    2.0 * base + n as f64 * flat * h + n as f64 * 2.0 * depth * (tall + width),
                    &format!("n {n} width {width} pose {pose:?}"),
                );
            }
        }
    }
}

/// A piece cut out of a block by a cutter that is flush with or tangent
/// to its faces, and put back: the block, in every orientation, whichever
/// way the piece was moved there.
#[test]
fn cut_out_flush_or_tangent_and_put_back() {
    let block = cuboid([0.0; 3], [20.0, 16.0, 12.0], 1);
    let (volume, area) = (20.0 * 16.0 * 12.0, 2.0 * (20.0 * 16.0 + 16.0 * 12.0 + 20.0 * 12.0));
    let cutters = [
        // A pocket in a corner, flush with three faces.
        ("corner pocket", cuboid([0.0; 3], [5.0, 4.0, 3.0], 2)),
        // A round hole from the top, tangent to a side face.
        ("tangent cylinder", translate(&prism(24, 3.0, 12.0, 2), [3.0, 8.0, 0.0])),
        // A cone standing on the floor, its apex in the top face.
        ("cone", translate(&cone(16, 4.0, 12.0, 2), [10.0, 8.0, 0.0])),
        // A ball resting on the floor.
        ("ball", translate(&sphere(4.0, 16, 8, 2), [10.0, 8.0, 4.0])),
        // A ring lying on the floor.
        ("torus", translate(&torus(4.0, 1.5, 16, 8, 2), [10.0, 8.0, 1.5])),
        // A cylinder through a side face, half in.
        ("half out", translate(&prism(12, 3.0, 12.0, 2), [0.0, 8.0, 0.0])),
    ];
    let split = |deg: [f64; 3], m: &Mesh| transform(&transform(m, &turned([deg[0], deg[1], 0.0]), [0.0; 3]), &turned([0.0, 0.0, deg[2]]), [0.0; 3]);
    for (name, cutter) in &cutters {
        for pose in POSES {
            let name = format!("{name} pose {pose:?}");
            let (b, c) = (transform(&block, &turned(pose), [0.0; 3]), transform(cutter, &turned(pose), [0.0; 3]));
            let cut = boolean(&b, &c, Op::Difference).unwrap_or_else(|e| panic!("{name}: {e}"));
            // The piece, moved there along the other path.
            let piece = boolean(&split(pose, &block), &split(pose, cutter), Op::Intersection).unwrap_or_else(|e| panic!("{name}: {e}"));
            let back = boolean(&cut, &piece, Op::Union).unwrap_or_else(|e| panic!("{name}: {e}"));
            expect(&back, volume, area, &name);
            // And the very same cutter.
            let whole = boolean(&cut, &boolean(&b, &c, Op::Intersection).unwrap(), Op::Union).unwrap_or_else(|e| panic!("{name}: {e}"));
            expect(&whole, volume, area, &name);
        }
    }
}

/// The tolerance follows the size of the solids, not how far from the
/// origin they are: a gap of a micron between two 10 mm cubes is a gap
/// at 1e7 mm as it is at the origin, and faces a rounding apart are one
/// face there as they are here.
#[test]
fn far_from_the_origin_a_gap_is_a_gap() {
    for far in [0.0, 1e6, 1e7] {
        let m = turned([17.0, 29.0, 41.0]);
        let at = |lo: [f64; 3]| transform(&cuboid(lo, [lo[0] + 10.0, lo[1] + 10.0, lo[2] + 10.0], 1), &m, [far, 0.5 * far, 0.25 * far]);
        let (a, gap, flush) = (at([0.0; 3]), at([10.001, 0.0, 0.0]), at([10.0, 0.0, 0.0]));
        assert!(reopenscad_geom::tolerance(&a.bounds().unwrap(), &gap.bounds().unwrap()) < 1e-6, "far {far}");
        assert!(reopenscad_geom::bounds_near(&a.bounds().unwrap(), &flush.bounds().unwrap()));
        let two = boolean(&a, &gap, Op::Union).unwrap();
        assert_eq!(bodies(&two), 2, "far {far}");
        assert!((two.area() - 1200.0).abs() < 1e-3, "far {far}: {}", two.area());
        let one = boolean(&a, &flush, Op::Union).unwrap();
        assert_eq!(bodies(&one), 1, "far {far}");
        assert!((one.area() - 1000.0).abs() < 1e-3, "far {far}: {}", one.area());
        assert_eq!(one.tris.len(), 12, "far {far}");
    }
}

/// Two solids a hair apart along an axis (boxes whose faces differ in the
/// last places, at coordinates near zero as elsewhere) are one solid.
#[test]
fn a_hair_apart_along_an_axis() {
    for hair in [0.0, 1e-16, -1e-16, 3e-15, 1e-12, 1e-10] {
        for at in [0.0, 1e-17, 5.0] {
            let a = cuboid([-10.0, -5.0, at - 4.0], [10.0, 5.0, at], 1);
            let b = cuboid([-10.0, -5.0, at + hair], [10.0, 5.0, at + 6.0], 2);
            let u = boolean(&a, &b, Op::Union).unwrap_or_else(|e| panic!("hair {hair} at {at}: {e}"));
            assert_eq!(bodies(&u), 1, "hair {hair} at {at}");
            assert!((u.area() - 2.0 * (200.0 + 200.0 + 100.0)).abs() < 1e-6, "hair {hair} at {at}: area {}", u.area());
        }
    }
}

/// A slot a few hundred tolerances wide through a long bar: its corners
/// stay where they are (a vertex that the other operand's diagonal makes
/// within the tolerance of a corner goes, not the corner), so the slot
/// has its volume to rounding.
#[test]
fn thin_slot_keeps_its_corners() {
    let a = cuboid([0.0, 0.0, 0.0], [500.0, 40.0, 20.0], 1);
    for w in [1e-4, 1e-5, 0.05] {
        let (y0, y1) = (20.0 - w / 2.0, 20.0 - w / 2.0 + w);
        let b = cuboid([-1.0, y0, 10.0], [501.0, y1, 21.0], 2);
        let i = boolean(&a, &b, Op::Intersection).unwrap();
        let d = boolean(&a, &b, Op::Difference).unwrap();
        let slot = 500.0 * (y1 - y0) * 10.0;
        assert!((i.volume() - slot).abs() <= 1e-9 * slot, "slot {w}: {} for {slot}", i.volume());
        assert!((d.volume() - (400_000.0 - slot)).abs() <= 1e-12 * 400_000.0, "bar less slot {w}: {}", d.volume());
        assert_eq!(i.tris.len(), 12);
    }
}
