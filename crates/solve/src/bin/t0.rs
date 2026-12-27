//! T0 spike bench: prints the measurement tables as Markdown.
//! `cargo run --release -p reopenscad-solve --bin t0 -- <section>...`
//! Sections: beam cut rot bar hole plate mg small mid big twogrid threads.
use std::time::Instant;

use reopenscad_solve::cases::*;
use reopenscad_solve::element::FORMS;
use reopenscad_solve::model::BOUNDARIES;
use reopenscad_solve::par::hash_bits;
use reopenscad_solve::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let want = |s: &str| args.is_empty() || args.iter().any(|a| a == s);
    let threads = Par::all().threads;
    println!("threads: {threads}");
    if want("beam") {
        beam();
    }
    if want("cut") {
        cut();
    }
    if want("rot") {
        rot();
    }
    if want("ghost") {
        ghosts();
    }
    if want("bar") {
        bars();
    }
    if want("hole") {
        holes();
    }
    if want("plate") {
        plates();
    }
    if want("mg") {
        mg_options();
    }
    if want("small") {
        scaling(0);
    }
    if want("mid") {
        scaling(1);
    }
    if want("big") {
        scaling(2);
    }
    if want("aniso") {
        aniso();
    }
    if want("twogrid") {
        twogrid();
    }
    if want("threads") {
        thread_scaling();
    }
}

fn beam() {
    println!("\n### Cantilever, grid-aligned, L = 10 t, square section\n");
    println!("| cells through | element | cells | deflection | Timoshenko | error % | stress node err % | stress top-cell err % | iters | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for n in [1, 2, 3, 4, 6, 8, 12] {
        for form in FORMS {
            let r = cantilever(n, form, &accurate());
            println!(
                "| {n} | {} | {} | {:.5} | {:.5} | {:+.2} | {:+.2} | {:+.2} | {}{} | {:.2} |",
                form.name(),
                r.sol.solid_cells,
                r.defl,
                r.exact,
                percent(r.defl, r.exact),
                percent(r.sig_node, r.sig_exact),
                percent(r.sig_cell, r.sig_exact),
                r.sol.iters,
                flag(&r.sol),
                r.sol.setup_s + r.sol.solve_s
            );
        }
    }
}

fn flag(s: &Solution) -> &'static str {
    if s.singular {
        " (singular)"
    } else if s.breakdown {
        " (breakdown)"
    } else if s.converged {
        ""
    } else {
        " (not converged)"
    }
}

fn cut() {
    println!("\n### Cantilever, grid-aligned, thickness not a whole number of cells (4 wide, L = 10 t)\n");
    println!("| thickness (cells) | faces cut | boundary | element | deflection | Timoshenko | error % | iters |");
    println!("|---|---|---|---|---|---|---|---|");
    for t in [2.5, 4.5, 8.5] {
        for (z0, label) in [(0.0, "one (0.5)"), (0.75, "both (0.25 + 0.25)"), (0.6, "both (0.4 + 0.1)")] {
            for bnd in BOUNDARIES {
                for form in [Formulation::Plain, Formulation::IncompatibleModes] {
                    let r = cut_cantilever(t, z0, bnd, form, &accurate());
                    println!(
                        "| {t} | {label} | {} | {} | {:.5} | {:.5} | {:+.2} | {}{} |",
                        bnd.name(),
                        form.name(),
                        r.defl,
                        r.exact,
                        percent(r.defl, r.exact),
                        r.sol.iters,
                        flag(&r.sol)
                    );
                }
            }
        }
    }
}

fn rot() {
    println!("\n### Free beam in three-point bending, L = 12 t, square section\n");
    println!("| cells through | pose | boundary | element | solid cells | deflection | Timoshenko | error % | iters | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let shift = [0.37, 0.21, 0.63];
    for n in [2.0, 3.0, 4.0, 6.0, 8.0] {
        for form in [Formulation::Plain, Formulation::IncompatibleModes] {
            let r = bend3(n, 0.0, aligned_shift(n), Boundary::Staircase, form, 0.0, &accurate());
            row_rot(n, "aligned", "exact", form, &r);
        }
    }
    for n in [2.0, 2.5, 3.0, 4.0, 6.0, 8.0] {
        for bnd in BOUNDARIES {
            for form in [Formulation::Plain, Formulation::IncompatibleModes] {
                let r = bend3(n, 30.0, shift, bnd, form, 0.0, &accurate());
                row_rot(n, "30 deg + shift", bnd.name(), form, &r);
            }
        }
    }
    println!("\nSpread over grid position (30 deg, incompatible modes), error % at shifts 0, (0.25,0.1,0.4), (0.5,0.3,0.8), (0.37,0.21,0.63):\n");
    println!("| cells through | boundary | errors % |");
    println!("|---|---|---|");
    for n in [2.5, 4.0, 8.0] {
        for bnd in BOUNDARIES {
            let mut s = String::new();
            for sh in [[0.0; 3], [0.25, 0.1, 0.4], [0.5, 0.3, 0.8], shift] {
                let r = bend3(n, 30.0, sh, bnd, Formulation::IncompatibleModes, 0.0, &accurate());
                s += &format!("{:+.1} ", percent(r.defl, r.exact));
            }
            println!("| {n} | {} | {s}|", bnd.name());
        }
    }
}

fn ghosts() {
    println!("\n### Cells that hang on by an edge: 30 deg beam with and without a film of stiffness around the body (incompatible modes)\n");
    println!("| cells through | boundary | film | cells | distinct matrices | error % | iters | flag |");
    println!("|---|---|---|---|---|---|---|---|");
    let shift = [0.37, 0.21, 0.63];
    for n in [2.0, 2.5, 4.0, 8.0, 16.0] {
        for bnd in [Boundary::Staircase, Boundary::Fill, Boundary::Sub] {
            for ghost in [0.0, 1e-6, 1e-3] {
                let r = bend3(n, 30.0, shift, bnd, Formulation::IncompatibleModes, ghost, &accurate());
                println!("| {n} | {} | {ghost:e} | {} | {} | {:+.2} | {} | {} |", bnd.name(), r.sol.solid_cells, r.sol.matrices, percent(r.defl, r.exact), r.sol.iters, flag(&r.sol));
            }
        }
    }
    println!("\nOther poses (8 cells through, incompatible modes), error %:\n");
    println!("| pose | staircase | fill share | sub-cells | sub-cells x share |");
    println!("|---|---|---|---|---|");
    for (angle, sh, label) in [(0.0, shift, "0 deg + shift"), (10.0, shift, "10 deg + shift"), (30.0, shift, "30 deg + shift"), (45.0, shift, "45 deg + shift")] {
        let mut row = format!("| {label} |");
        for bnd in [Boundary::Staircase, Boundary::Fill, Boundary::Sub, Boundary::SubFill] {
            let r = bend3(8.0, angle, sh, bnd, Formulation::IncompatibleModes, 0.0, &accurate());
            row += &format!(" {:+.2} |", percent(r.defl, r.exact));
        }
        println!("{row}");
    }
    println!("\nFiner (30 deg + shift, incompatible modes), error %:\n");
    println!("| cells through | staircase | fill share | sub-cells | sub-cells x share |");
    println!("|---|---|---|---|---|");
    for n in [12.0, 16.0] {
        let mut row = format!("| {n} |");
        for bnd in [Boundary::Staircase, Boundary::Fill, Boundary::Sub, Boundary::SubFill] {
            let r = bend3(n, 30.0, shift, bnd, Formulation::IncompatibleModes, 0.0, &accurate());
            row += &format!(" {:+.2} |", percent(r.defl, r.exact));
        }
        println!("{row}");
    }
}

fn row_rot(n: f64, pose: &str, bnd: &str, form: Formulation, r: &BeamOut) {
    println!(
        "| {n} | {pose} | {bnd} | {} | {} | {:.6} | {:.6} | {:+.2} | {}{} | {:.2} |",
        form.name(),
        r.sol.solid_cells,
        r.defl,
        r.exact,
        percent(r.defl, r.exact),
        r.sol.iters,
        flag(&r.sol),
        r.sol.setup_s + r.sol.solve_s
    );
}

fn bars() {
    println!("\n### Bar pulled along x, transversely isotropic (E_p 2000, E_z 1200, nu 0.35 / 0.30, G_z 630)\n");
    println!("| material axis to load | element | stretch | exact | error % | iters |");
    println!("|---|---|---|---|---|---|");
    for angle in [0.0, 90.0, 45.0, 30.0] {
        for form in FORMS {
            let (v, e, sol) = bar(angle, form, &accurate());
            println!("| {angle} deg | {} | {:.9} | {:.9} | {:+.1e} | {}{} |", form.name(), v, e, percent(v, e), sol.iters, flag(&sol));
        }
    }
}

fn holes() {
    println!("\n### Strip with a hole (d / w = 0.2), peak stress / applied\n");
    println!("| cells across radius | boundary | element | cells | peak, cell centres | error % | peak, nodes (cells at least half filled) | error % | peak, nodes (all cells) | error % | reference | iters |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for nr in [2, 3, 4, 6, 8, 12, 16] {
        for bnd in BOUNDARIES {
            for form in [Formulation::Plain, Formulation::IncompatibleModes] {
                if form == Formulation::Plain && bnd != Boundary::Staircase && bnd != Boundary::Sub {
                    continue;
                }
                let r = hole(nr, bnd, form, &accurate());
                println!(
                    "| {nr} | {} | {} | {} | {:.3} | {:+.1} | {:.3} | {:+.1} | {:.3} | {:+.1} | {:.3} | {}{} |",
                    bnd.name(),
                    form.name(),
                    r.sol.solid_cells,
                    r.kt_cell,
                    percent(r.kt_cell, r.exact),
                    r.kt_node,
                    percent(r.kt_node, r.exact),
                    r.kt_node_all,
                    percent(r.kt_node_all, r.exact),
                    r.exact,
                    r.sol.iters,
                    flag(&r.sol)
                );
            }
        }
    }
}

fn plates() {
    println!("\n### Clamped square plate under pressure, centre deflection\n");
    println!("| cells thick | side / thickness | element | cells | deflection | thin plate | error % | iters | s |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for (nt, ratio) in [(1, 40), (2, 40), (3, 40), (4, 40), (6, 40), (3, 20), (3, 80)] {
        for form in FORMS {
            let (w, e, sol) = plate(nt, ratio, form, &accurate());
            println!(
                "| {nt} | {ratio} | {} | {} | {:.3} | {:.3} | {:+.2} | {}{} | {:.2} |",
                form.name(),
                sol.solid_cells,
                w,
                e,
                percent(w, e),
                sol.iters,
                flag(&sol),
                sol.setup_s + sol.solve_s
            );
        }
    }
}

fn run_line(name: &str, m: &Model, label: &str, o: &SolveOpts) -> Solution {
    let sol = m.solve(o);
    println!(
        "| {name} | {} | {} | {label} | {} | {}{} | {:.1e} | {:.2} | {:.2} | {:.0} | {} |",
        m.grid.cells(),
        sol.solid_cells,
        sol.levels,
        sol.iters,
        flag(&sol),
        sol.rel_res,
        sol.setup_s,
        sol.solve_s,
        sol.bytes as f64 / sol.solid_cells as f64,
        o.threads
    );
    sol
}

fn header() {
    println!("| body | grid cells | solid cells | preconditioner | levels | iterations | residual | set-up s | solve s | bytes / solid cell | threads |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
}

fn mg_options() {
    println!("\n### Multigrid options (tolerance 1e-6, incompatible modes)\n");
    header();
    let bodies = [
        ("block 32", Body::Block(32)),
        ("plate 104 x 104 x 3", Body::Plate(104)),
        ("plate 290 x 290 x 3", Body::Plate(290)),
        ("shell 48, wall 3", Body::Shell(48)),
        ("lattice 32, 1e-3", Body::Lattice(32, 1e-3)),
        ("lattice 32, 1e-6", Body::Lattice(32, 1e-6)),
        ("noise 32, 1e-3", Body::Noise(32, 1e-3)),
    ];
    for (name, body) in bodies {
        let m = scaling_model(body, Formulation::IncompatibleModes);
        let g = Coarsening::Galerkin;
        let r = Coarsening::Rediscretised;
        let variants = [
            (g, 1, 4.0, Cycle::V),
            (g, 2, 4.0, Cycle::V),
            (g, 2, 10.0, Cycle::V),
            (g, 3, 10.0, Cycle::V),
            (g, 4, 30.0, Cycle::V),
            (g, 2, 10.0, Cycle::W),
            (g, 1, 4.0, Cycle::K),
            (g, 2, 10.0, Cycle::K),
            (g, 3, 10.0, Cycle::K),
            (r, 2, 10.0, Cycle::V),
            (r, 2, 10.0, Cycle::K),
        ];
        for (coarsening, degree, ratio, cycle) in variants {
            if coarsening == r && name.starts_with("plate 290") {
                // Averaged coarse cells cannot halve a 3-cell wall twice: the
                // coarsest level stays too large for the dense solve.
                continue;
            }
            let o = SolveOpts {
                precond: Precond::Mg(MgOpts { coarsening, degree, ratio, coarsest: if coarsening == g { 600 } else { 3000 }, cycle }),
                max_iter: 500,
                ..SolveOpts::default()
            };
            run_line(name, &m, &format!("{coarsening:?}, {cycle:?}-cycle, degree {degree}, ratio {ratio}"), &o);
        }
    }
}

fn scaling(size: usize) {
    println!("\n### Solver scaling, size class {size} (tolerance 1e-6, incompatible modes)\n");
    header();
    let b = [32, 64, 128][size];
    let p = [100, 290, 816][size];
    let s = [48, 128, 160][size];
    let bodies = [
        (format!("block {b}^3"), Body::Block(b)),
        (format!("plate {p} x {p} x 3"), Body::Plate(p)),
        (format!("shell {s}^3, wall 3"), Body::Shell(s)),
        (format!("lattice {b}^3, 1e-3"), Body::Lattice(b, 1e-3)),
        (format!("lattice {b}^3, 1e-6"), Body::Lattice(b, 1e-6)),
        (format!("lattice {b}^3, 1e-9"), Body::Lattice(b, 1e-9)),
        (format!("noise {b}^3, 1e-3"), Body::Noise(b, 1e-3)),
    ];
    for (name, body) in bodies {
        if size == 2 && matches!(body, Body::Noise(..)) {
            println!("| {name} | | | not run: coarse matrices would need about 1.4 GB | | | | | | | |");
            continue;
        }
        let t = Instant::now();
        let m = scaling_model(body, Formulation::IncompatibleModes);
        eprintln!("{name}: model built in {:.1} s", t.elapsed().as_secs_f64());
        run_line(&name, &m, "multigrid, K-cycle (default)", &SolveOpts::default());
        let v = MgOpts { cycle: Cycle::V, ..MgOpts::default() };
        run_line(&name, &m, "multigrid, V-cycle", &SolveOpts { precond: Precond::Mg(v), max_iter: [500, 500, 300][size], ..SolveOpts::default() });
        let cap = [20000, 5000, 1000][size];
        if size == 2 && !matches!(body, Body::Block(_) | Body::Plate(_) | Body::Lattice(_, 1e-3)) {
            continue;
        }
        run_line(&name, &m, "Jacobi", &SolveOpts { precond: Precond::Jacobi, max_iter: cap, ..SolveOpts::default() });
    }
}

/// Multigrid on a printed-like material: stiff in the layer, soft across, axis turned.
fn aniso() {
    use reopenscad_solve::material::{rot_y, rotate, transverse};
    println!("\n### Anisotropic material and the solver (tolerance 1e-6, incompatible modes, K-cycle)\n");
    header();
    for (label, ez) in [("E_z / E_p = 0.6", 0.6), ("E_z / E_p = 0.4", 0.4), ("E_z / E_p = 0.1", 0.1)] {
        for (name, dims) in [("block 32^3", [32, 32, 32]), ("plate 104 x 104 x 3", [104, 104, 3])] {
            let grid = Grid::new(dims, 1.0, [0.0; 3]);
            let mut m = Model::new(grid, Formulation::IncompatibleModes);
            let g = 2000.0 / 2.7;
            let mat = m.material(rotate(&transverse(2000.0, 2000.0 * ez, 0.35, 0.3, ez * g), &rot_y(30.0)));
            for c in 0..grid.cells() {
                m.solid(c, mat, 1.0);
            }
            if dims[2] == 3 {
                let n = dims[0];
                m.fix_where(|_, q| if q[0] == 0 || q[0] == n || q[1] == 0 || q[1] == n { 7 } else { 0 });
                m.traction(2, true, [0.0, 0.0, -1.0]);
            } else {
                m.fix_where(|_, q| if q[0] == 0 { 7 } else { 0 });
                m.traction(0, true, [0.0, 0.0, -1.0]);
            }
            run_line(&format!("{name}, {label}, axis 30 deg"), &m, "multigrid, K-cycle", &SolveOpts::default());
        }
    }
}

fn thread_scaling() {
    println!("\n### Threads (block 64^3, multigrid)\n");
    header();
    let m = scaling_model(Body::Block(64), Formulation::IncompatibleModes);
    let mut hashes = Vec::new();
    for threads in [1, 2, 4, 8] {
        let sol = run_line("block 64^3", &m, "multigrid, K-cycle", &SolveOpts { threads, ..SolveOpts::default() });
        hashes.push(hash_bits(&sol.u));
    }
    println!("\nresult hashes: {hashes:x?}");
}

fn twogrid() {
    println!("\n### Two-grid band: |fine - coarse| against the true error of the fine result\n");
    println!("| case | coarse | fine | coarse value | fine value | reference | band % | true error % | band / error |");
    println!("|---|---|---|---|---|---|---|---|---|");
    let o = accurate();
    let im = Formulation::IncompatibleModes;
    let line = |case: &str, nc: String, nf: String, c: f64, f: f64, exact: f64| {
        let (band, err) = (100.0 * (f - c).abs() / f.abs(), percent(f, exact));
        println!("| {case} | {nc} | {nf} | {c:.5} | {f:.5} | {exact:.5} | {band:.2} | {err:+.2} | {:.2} |", band / err.abs());
    };
    for form in [Formulation::Plain, im] {
        for (a, b) in [(1, 2), (2, 4), (3, 6), (4, 8)] {
            let (c, f) = (cantilever(a, form, &o), cantilever(b, form, &o));
            line(&format!("cantilever deflection, {}", form.name()), a.to_string(), b.to_string(), c.defl, f.defl, f.exact);
        }
    }
    for (a, b) in [(2, 4), (4, 8)] {
        let (c, f) = (cantilever(a, im, &o), cantilever(b, im, &o));
        line("cantilever stress (top cell centre)", a.to_string(), b.to_string(), c.sig_cell, f.sig_cell, f.sig_exact);
    }
    let shift = [0.37, 0.21, 0.63];
    for bnd in BOUNDARIES {
        for (a, b) in [(2.0, 4.0), (2.5, 5.0), (3.0, 6.0), (4.0, 8.0)] {
            // The coarse grid is the same body on cells twice the size: half the cells through, half the shift.
            let half = shift.map(|s| 0.5 * s);
            let (c, f) = (bend3(a, 30.0, half, bnd, im, 0.0, &o), bend3(b, 30.0, shift, bnd, im, 0.0, &o));
            // Deflection scales as 1 / n for a fixed load: bring both to the fine scale.
            line(&format!("30 deg beam deflection, {}", bnd.name()), a.to_string(), b.to_string(), c.defl * a / b, f.defl, f.exact);
        }
    }
    for bnd in BOUNDARIES {
        for (a, b) in [(2, 4), (4, 8), (8, 16)] {
            let (c, f) = (hole(a, bnd, im, &o), hole(b, bnd, im, &o));
            line(&format!("hole peak (cell centres), {}", bnd.name()), a.to_string(), b.to_string(), c.kt_cell, f.kt_cell, f.exact);
            line(&format!("hole peak (nodes), {}", bnd.name()), a.to_string(), b.to_string(), c.kt_node, f.kt_node, f.exact);
        }
    }
    for (a, b) in [(1, 2), (2, 4), (3, 6)] {
        let ((c, _, _), (f, e, _)) = (plate(a, 40, im, &o), plate(b, 40, im, &o));
        // Deflection scales as side^4 / t^3 = n at fixed side / thickness.
        line("plate deflection (side / t = 40)", a.to_string(), b.to_string(), c * b as f64 / a as f64, f, e);
    }
}
