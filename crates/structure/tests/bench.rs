//! Time and memory. Not part of the fast suite:
//! cargo test --release -p reopenscad-structure --test bench -- --ignored --nocapture --test-threads=1
use reopenscad_geom::testkit::{cuboid, sphere};
use reopenscad_structure::testparts;
use reopenscad_structure::*;

fn face(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}

fn head() {
    println!("| case | grid mm | solid cells | matrices | levels | rounds | iterations | cells s | set-up s | solve s | results s | total s | bytes / cell | threads |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
}

fn row(name: &str, p: &Problem, h: f64) -> Option<Solved> {
    let t0 = std::time::Instant::now();
    match solve_on(p, h) {
        Ok(s) => {
            let st = s.stats;
            println!(
                "| {name} | {h} | {} | {} | {} | {} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {} | {} |",
                s.solid_cells,
                st.matrices,
                st.levels,
                st.rounds,
                st.iterations,
                st.voxel_s,
                st.setup_s,
                st.solve_s,
                st.post_s,
                t0.elapsed().as_secs_f64(),
                st.bytes / s.solid_cells,
                if p.threads == 0 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { p.threads }
            );
            Some(s)
        }
        Err(e) => {
            println!("| {name} | {h} | {e} ({:.1} s) |", t0.elapsed().as_secs_f64());
            None
        }
    }
}

fn block(n: f64) -> reopenscad_geom::Mesh {
    cuboid([0.0; 3], [2.0 * n, n, n], 0)
}

fn block_problem(m: &reopenscad_geom::Mesh, n: f64) -> Problem<'_> {
    Problem::new(m, Material::builtin("AL6061-T6").unwrap()).fix("wall", face([0.0; 3], [0.0, n, n])).force("tip", face([2.0 * n, 0.0, 0.0], [2.0 * n, n, n]), [0.0, 0.0, -1000.0])
}

fn bracket_problem(m: &reopenscad_geom::Mesh) -> Problem<'_> {
    let mut p = Problem::new(m, Material::builtin("PETG").unwrap()).force("shelf", face([56.0, -8.0, 10.0], [66.0, 8.0, 10.0]), [0.0, 0.0, -19.6]);
    p.build_z = [0.0, 1.0, 0.0];
    p.print = Some(Print::new(3, 40.0));
    p.duration = Duration::Sustained;
    let seats = vec![Seat { at: [6.0, 0.0, 22.0], out: [1.0, 0.0, 0.0] }, Seat { at: [6.0, 0.0, -22.0], out: [1.0, 0.0, 0.0] }];
    p.screw("screws", seats, 8.0, 4.5, Some(testparts::wall()))
}

fn plate_problem(m: &reopenscad_geom::Mesh, a: f64, t: f64) -> Problem<'_> {
    Problem::new(m, Material::builtin("AL6061-T6").unwrap()).fix("edge", face([0.0; 3], [0.0, a, t])).force("tip", face([a, 0.0, 0.0], [a, a, t]), [0.0, 0.0, -1.0])
}

#[test]
#[ignore]
fn block_250k() {
    head();
    let m = block(50.0);
    row("block", &block_problem(&m, 50.0), 1.0);
}

#[test]
#[ignore]
fn block_2m() {
    head();
    let m = block(100.0);
    row("block", &block_problem(&m, 100.0), 1.0);
}

#[test]
#[ignore]
fn bracket_200k() {
    head();
    let m = testparts::bracket(4.0);
    row("bracket, screws + rest, shell + infill", &bracket_problem(&m), 0.5);
}

#[test]
#[ignore]
fn bracket_1_6m() {
    head();
    let m = testparts::bracket(4.0);
    row("bracket, screws + rest, shell + infill", &bracket_problem(&m), 0.25);
}

#[test]
#[ignore]
fn thin_plates() {
    head();
    for (a, name) in [(100.0, "plate, 3 cells thick"), (290.0, "plate, 3 cells thick"), (816.0, "plate, 3 cells thick")] {
        let m = cuboid([0.0; 3], [a, a, 3.0], 0);
        row(name, &plate_problem(&m, a, 3.0), 1.0);
    }
    for a in [204.0, 578.0] {
        let m = cuboid([0.0; 3], [a, a, 6.0], 0);
        row("plate, 6 cells thick", &plate_problem(&m, a, 6.0), 1.0);
    }
}

#[test]
#[ignore]
fn curved_bodies() {
    head();
    // A ball: every surface cell is cut its own way.
    let m = sphere(20.0, 96, 48, 0);
    let p = Problem::new(&m, Material::builtin("AL6061-T6").unwrap()).fix("floor", face([-20.0, -20.0, -20.0], [20.0, 20.0, -18.0])).force("top", face([-20.0, -20.0, 18.0], [20.0, 20.0, 20.0]), [0.0, 0.0, -100.0]);
    row("ball, r 20", &p, 0.5);
    // A thin tube: 3 cells through the wall, the box mostly empty.
    let m = testparts::tube(58.5, 60.0, 44.0, 180);
    let p = Problem::new(&m, Material::builtin("AL6061-T6").unwrap()).fix("floor", face([-60.0, -60.0, 0.0], [60.0, 60.0, 0.0])).force("top", face([-60.0, -60.0, 44.0], [60.0, 60.0, 44.0]), [100.0, 0.0, 0.0]);
    row("tube, wall 3 cells", &p, 0.5);
}

#[test]
#[ignore]
fn threads() {
    head();
    let m = block(50.0);
    let mut prints = Vec::new();
    for t in [1, 2, 4, 8] {
        let mut p = block_problem(&m, 50.0);
        p.threads = t;
        prints.push(row("block", &p, 1.0).unwrap().fingerprint());
    }
    println!("\nfingerprints: {prints:x?}");
    assert!(prints.iter().all(|x| *x == prints[0]));
}
