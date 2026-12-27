//! T0 spike: the measured facts the design now rests on, as fast tests.
//! The full tables come from `cargo run --release -p reopenscad-solve --bin t0`.
use reopenscad_solve::cases::*;
use reopenscad_solve::element::FORMS;
use reopenscad_solve::par::hash_bits;
use reopenscad_solve::*;

const IM: Formulation = Formulation::IncompatibleModes;

fn mg(cycle: Cycle, coarsening: Coarsening) -> SolveOpts {
    let coarsest = if coarsening == Coarsening::Galerkin { 600 } else { 3000 };
    SolveOpts { precond: Precond::Mg(MgOpts { cycle, coarsening, coarsest, ..MgOpts::default() }), ..SolveOpts::default() }
}

/// The plain cube locks in bending; incompatible modes do not, down to one cell.
#[test]
fn cantilever_element_choice() {
    let o = accurate();
    for n in [1, 2, 4] {
        let r = cantilever(n, IM, &o);
        assert!(r.sol.converged);
        // -1 % of this is the reference: beam theory ignores the clamp's grip on the section.
        assert!(percent(r.defl, r.exact).abs() < 2.5, "n {n}: {}", percent(r.defl, r.exact));
        assert!(percent(r.sig_node, r.sig_exact).abs() < 0.5);
        // A cell-centre stress sits half a cell below the surface: low by 1 / n.
        assert!((percent(r.sig_cell, r.sig_exact) + 100.0 / n as f64).abs() < 0.5);
    }
    let one = cantilever(1, Formulation::Plain, &o);
    assert!(percent(one.defl, one.exact) < -30.0);
    assert!(percent(cantilever(2, Formulation::Plain, &o).defl, cantilever(2, IM, &o).defl) < -10.0);
    assert!(percent(cantilever(4, Formulation::Plain, &o).defl, cantilever(4, IM, &o).defl) < -3.0);
}

/// Shear strains taken at the element mean leave zero-energy modes.
#[test]
fn assumed_shear_is_singular() {
    assert!(cantilever(1, Formulation::AssumedShear, &accurate()).sol.singular);
    assert!(!cantilever(1, IM, &accurate()).sol.singular);
}

/// A wall 2.5 cells thick, faces cut by the grid: scaling the cell by its
/// filled share is 20 to 30 % too stiff (the review's finding 11); integrating
/// over the filled sub-cells is not.
#[test]
fn cut_wall() {
    let o = accurate();
    let one = percent_of(cut_cantilever(2.5, 0.0, Boundary::Fill, IM, &o));
    let both = percent_of(cut_cantilever(2.5, 0.75, Boundary::Fill, IM, &o));
    assert!(one < -15.0 && both < -25.0, "{one} {both}");
    for z0 in [0.0, 0.75, 0.6] {
        let e = percent_of(cut_cantilever(2.5, z0, Boundary::Sub, IM, &o));
        assert!(e.abs() < 5.0, "z0 {z0}: {e}");
    }
    let stairs = percent_of(cut_cantilever(2.5, 0.0, Boundary::Staircase, IM, &o));
    assert!(stairs > 50.0);
}

fn percent_of(r: BeamOut) -> f64 {
    assert!(r.sol.converged && !r.sol.singular);
    percent(r.defl, r.exact)
}

/// A beam turned 30 degrees to the grid and moved off it.
#[test]
fn turned_beam() {
    let o = accurate();
    let shift = [0.37, 0.21, 0.63];
    let sub4 = percent_of(bend3(4.0, 30.0, shift, Boundary::Sub, IM, 0.0, &o));
    let sub8 = percent_of(bend3(8.0, 30.0, shift, Boundary::Sub, IM, 0.0, &o));
    let stairs8 = percent_of(bend3(8.0, 30.0, shift, Boundary::Staircase, IM, 0.0, &o));
    assert!(sub4.abs() < 5.0, "{sub4}");
    assert!(sub8.abs() < 1.5, "{sub8}");
    assert!(stairs8 > 8.0, "{stairs8}");
    // The aligned beam, for scale.
    let aligned = percent_of(bend3(4.0, 0.0, aligned_shift(4.0), Boundary::Staircase, IM, 0.0, &o));
    assert!(aligned.abs() < 0.5, "{aligned}");
}

/// Transversely isotropic bar, axis along, across and oblique to the load: exact.
#[test]
fn anisotropic_bar() {
    for angle in [0.0, 90.0, 45.0, 30.0] {
        for form in FORMS {
            let (v, e, sol) = bar(angle, form, &accurate());
            assert!(sol.converged);
            assert!(percent(v, e).abs() < 1e-5, "{angle} {form:?}: {}", percent(v, e));
        }
    }
}

/// Stress at a hole: cell centres read low, nodes are close but noisy.
#[test]
fn hole_stress() {
    let r = hole(8, Boundary::Sub, IM, &accurate());
    assert!(r.sol.converged);
    let (cell, node) = (percent(r.kt_cell, r.exact), percent(r.kt_node, r.exact));
    assert!(cell < -5.0 && cell > -20.0, "{cell}");
    assert!(node.abs() < 10.0, "{node}");
}

/// Clamped plate three cells thick.
#[test]
fn thin_plate() {
    let o = accurate();
    let (w, thin, sol) = plate(3, 20, IM, &o);
    assert!(sol.converged);
    // Thin-plate theory leaves out shear: about +5 % at side / thickness = 20.
    assert!(percent(w, thin) > 1.0 && percent(w, thin) < 6.0, "{}", percent(w, thin));
    let (wp, _, _) = plate(3, 20, Formulation::Plain, &o);
    assert!(percent(wp, w) < -5.0);
}

/// Iteration counts of the multigrid variants (tolerance 1e-6).
#[test]
fn multigrid_iterations() {
    let k = mg(Cycle::K, Coarsening::Galerkin);
    let v = mg(Cycle::V, Coarsening::Galerkin);
    let it = |body, o: &SolveOpts| {
        let s = scaling_model(body, IM).solve(o);
        assert!(s.converged && !s.breakdown, "{body:?}");
        s.iters
    };
    assert!(it(Body::Block(32), &k) <= 10);
    // Thin wall: the V-cycle degrades, the K-cycle holds.
    let (pk, pv) = (it(Body::Plate(104), &k), it(Body::Plate(104), &v));
    assert!(pk <= 15 && pv >= 2 * pk, "{pk} {pv}");
    assert!(it(Body::Shell(48), &k) <= 15);
    // Stiffness contrast does not matter; 1e-3 and 1e-6 cost the same.
    let (a, b) = (it(Body::Lattice(32, 1e-3), &k), it(Body::Lattice(32, 1e-6), &k));
    assert!(a <= 25 && b <= 25, "{a} {b}");
    // The first design's averaged coarse cells, on the thin plate: far worse.
    let red = it(Body::Plate(104), &mg(Cycle::V, Coarsening::Rediscretised));
    assert!(red >= 2 * pv, "{red} {pv}");
    // Jacobi alone needs hundreds to thousands.
    let j = SolveOpts { precond: Precond::Jacobi, max_iter: 20000, ..SolveOpts::default() };
    assert!(it(Body::Block(32), &j) > 200);
}

/// Same bits for 1, 2 and 8 threads.
#[test]
fn deterministic_across_threads() {
    let lattice = scaling_model(Body::Lattice(32, 1e-3), IM);
    let plate = scaling_model(Body::Plate(104), IM);
    for (name, m) in [("lattice", &lattice), ("plate", &plate)] {
        for pre in [Precond::Mg(MgOpts::default()), Precond::Jacobi] {
            let run = |threads| {
                let s = m.solve(&SolveOpts { precond: pre, threads, max_iter: 300, ..SolveOpts::default() });
                (hash_bits(&s.u), s.iters)
            };
            let one = run(1);
            assert_eq!(one, run(2), "{name} {pre:?}");
            assert_eq!(one, run(8), "{name} {pre:?}");
        }
    }
}

/// Gravity: a cantilever under its own weight against q L^4 / (8 E I) plus shear.
#[test]
fn self_weight() {
    let n = 4;
    let grid = Grid::new([10 * n, n, n], 1.0 / n as f64, [0.0; 3]);
    let mut m = Model::new(grid, IM);
    let mat = m.material(material::isotropic(E, NU));
    for c in 0..grid.cells() {
        m.solid(c, mat, 1.0);
    }
    m.fix_where(|_, q| if q[0] == 0 { 7 } else { 0 });
    m.gravity([0.0, 0.0, -1.0]);
    let sol = m.solve(&accurate());
    let mut tip = 0.0;
    for j in 0..=n {
        tip -= sol.u[3 * grid.node(10 * n, j, n / 2) + 2] / (n + 1) as f64;
    }
    let (l, i, a, g) = (10.0f64, 1.0 / 12.0, 1.0, E / (2.0 * (1.0 + NU)));
    let exact = l.powi(4) / (8.0 * E * i) + l * l / (2.0 * kappa(NU) * g * a);
    assert!(percent(tip, exact).abs() < 2.5, "{}", percent(tip, exact));
    assert!((m.max_displacement(&sol.u) / tip - 1.0).abs() < 0.02);
}
