//! Fast tests that pin the conclusions of the airflow spike.
use reopenscad_airflow::cases::*;
use reopenscad_airflow::*;

fn par() -> Par {
    Par::new(4)
}

#[test]
fn square_duct_flow_rate_is_within_one_percent_at_16_cells() {
    for model in [Model::Bgk, Model::Trt, Model::Rlb, Model::Rr3, Model::Rlbb, Model::Rr3b] {
        let m = square_duct::<f64>(16.0, 0.0, model, 0.8, true, &par());
        assert!(m.err_pct().abs() < 1.0, "{} {}", model.name(), m.err_pct());
    }
    // f32 gives the same answer as f64 to four digits.
    let a = square_duct::<f32>(16.0, 0.0, Model::Rr3b, 0.8, true, &par());
    let b = square_duct::<f64>(16.0, 0.0, Model::Rr3b, 0.8, true, &par());
    assert!((a.value / b.value - 1.0).abs() < 2e-4, "{} {}", a.value, b.value);
}

#[test]
fn turned_duct_needs_interpolated_walls() {
    let smooth = square_duct::<f32>(8.0, 30.0, Model::Rr3b, 0.8, true, &par());
    let stair = square_duct::<f32>(8.0, 30.0, Model::Rr3b, 0.8, false, &par());
    assert!(smooth.err_pct().abs() < 2.0, "{}", smooth.err_pct());
    assert!(stair.err_pct().abs() > smooth.err_pct().abs());
    let stair45 = square_duct::<f32>(16.0, 45.0, Model::Rr3b, 0.8, false, &par());
    let smooth45 = square_duct::<f32>(16.0, 45.0, Model::Rr3b, 0.8, true, &par());
    assert!(stair45.err_pct().abs() > 4.0 && smooth45.err_pct().abs() < 1.5, "{} {}", stair45.err_pct(), smooth45.err_pct());
}

#[test]
fn couette_is_exact() {
    for model in [Model::Trt, Model::Rr3b] {
        let (err, shear) = couette::<f64>(8, model, 0.7, &par());
        assert!(err < 1e-10 && (shear - 1.0).abs() < 1e-6, "{} {err} {shear}", model.name());
    }
}

#[test]
fn cavity_matches_ghia_at_re_100() {
    let c = cavity::<f32>(32, 0, Model::Rr3b, 0.06, &par());
    assert!(!c.blown && c.rms_u < 0.012, "{c:?}");
    assert!((c.u_min / c.u_min_ref - 1.0).abs() < 0.06, "{c:?}");
}

#[test]
fn bulk_relaxed_model_survives_where_the_others_do_not() {
    // Cavity at Re 1000 on 32 cells, no eddy model: cell Reynolds 31.
    let good = cavity::<f32>(32, 2, Model::Rr3b, 0.06, &par());
    assert!(!good.blown && (good.u_min / good.u_min_ref - 1.0).abs() < 0.15, "{good:?}");
    assert!(cavity::<f32>(32, 2, Model::Rr3, 0.06, &par()).blown);
    assert!(cavity::<f32>(32, 2, Model::Trt, 0.06, &par()).blown);
}

#[test]
fn same_bits_for_any_thread_count() {
    assert!(deterministic(Model::Rr3b));
    assert!(deterministic(Model::Trt));
}

#[test]
fn a_plate_thinner_than_a_cell_does_not_leak() {
    for angle in [0.0, 30.0] {
        let (kept, thin, odd) = leak(16, 0.3, angle, 3000, &par());
        assert!(kept > 0.999 && kept < 1.001, "{angle} {kept}");
        assert!(thin > 100 && odd == 0, "{thin} {odd}");
    }
}

#[test]
fn eddy_model_keeps_the_flow_stable_at_zero_viscosity() {
    let (ok, e) = taylor_green::<f32>(16, Model::Rr3b, 0.5, 0.16, 0.08, 8.0, &par());
    assert!(ok && e < 1.0, "{e}");
    let (ok, _) = taylor_green::<f32>(32, Model::Bgk, 0.5001, 0.0, 0.08, 20.0, &par());
    assert!(!ok, "plain BGK should not survive this");
}

#[test]
fn fan_finds_its_working_point() {
    let (m, dp) = fan_loop(8, 24, 1, &par());
    assert!(m.err_pct().abs() < 1.5 && (dp - 1.0).abs() < 0.01, "{} {dp}", m.err_pct());
}

#[test]
fn conduction_through_two_materials_is_exact() {
    let (err, _) = two_material_wall(3, 5, 0.2, 167.0);
    assert!(err < 1e-9, "{err}");
}

#[test]
fn nusselt_numbers_of_developed_flow() {
    let plates = nusselt(8, false, 100.0, &par());
    assert!(plates.err_pct().abs() < 2.0, "{}", plates.err_pct());
    let pipe = nusselt(8, true, 50.0, &par());
    assert!(pipe.err_pct().abs() < 4.0, "{}", pipe.err_pct());
}

#[test]
fn natural_convection_at_ra_1e4() {
    let r = natural_cavity(24, 1e4, &par());
    assert!(!r.blown && (r.nu / DE_VAHL_DAVIS[0][0] - 1.0).abs() < 0.05, "{r:?}");
}

#[test]
fn cylinder_drag_at_re_20() {
    let r = cylinder(8, 20.0, 12, Model::Rr3b, true, 40.0, &par());
    // 12 diameters wide: blockage raises the drag a few percent over 2.05.
    assert!(!r.blown && r.cd > 1.9 && r.cd < 2.5, "{r:?}");
}
