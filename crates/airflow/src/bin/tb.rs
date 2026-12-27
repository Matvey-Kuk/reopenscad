//! Prints the measurement tables of the airflow spike.
//! `cargo run --release -p reopenscad-airflow --bin tb -- <section>...`
use reopenscad_airflow::cases::*;
use reopenscad_airflow::*;

const MODELS: [Model; 6] = [Model::Bgk, Model::Trt, Model::Rlb, Model::Rr3, Model::Rlbb, Model::Rr3b];

fn duct(par: &Par) {
    println!("## Square duct, body force: flow rate against the series solution\n");
    println!("| Model | Type | Side, cells | Turned | Walls | tau | Error % | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for model in MODELS {
        for a in [4.0, 8.0, 16.0, 32.0] {
            let m = square_duct::<f64>(a, 0.0, model, 0.8, true, par);
            println!("| {} | f64 | {} | 0 | half-way | 0.8 | {:+.2} | {} | {:.1} |", model.name(), a, m.err_pct(), m.steps, m.secs);
        }
    }
    for model in [Model::Trt, Model::Rr3b] {
        for a in [8.0, 16.0] {
            for tau in [0.55, 0.51] {
                let m = square_duct::<f64>(a, 0.0, model, tau, true, par);
                let m32 = square_duct::<f32>(a, 0.0, model, tau, true, par);
                println!("| {} | f64 | {} | 0 | half-way | {} | {:+.2} | {} | {:.1} |", model.name(), a, tau, m.err_pct(), m.steps, m.secs);
                println!("| {} | f32 | {} | 0 | half-way | {} | {:+.2} | {} | {:.1} |", model.name(), a, tau, m32.err_pct(), m32.steps, m32.secs);
            }
        }
    }
    for a in [4.0, 6.0, 8.0, 12.0, 16.0, 24.0] {
        for (name, bz) in [("interpolated", true), ("stair", false)] {
            for roll in [30.0, 45.0, 11.0] {
                let m = square_duct::<f32>(a, roll, Model::Rr3b, 0.8, bz, par);
                println!("| RR3B | f32 | {} | {} | {} | 0.8 | {:+.2} | {} | {:.1} |", a, roll, name, m.err_pct(), m.steps, m.secs);
            }
        }
    }
    for a in [8.0, 16.0] {
        for model in [Model::Trt, Model::Rlbb, Model::Rr3b] {
            let m = square_duct::<f32>(a, 30.0, model, 0.55, true, par);
            println!("| {} | f32 | {} | 30 | interpolated | 0.55 | {:+.2} | {} | {:.1} |", model.name(), a, m.err_pct(), m.steps, m.secs);
        }
    }
}

fn couette_t(par: &Par) {
    println!("\n## Couette flow\n");
    println!("| Model | Gap, cells | tau | Profile error / U | Wall shear / exact |");
    println!("|---|---|---|---|---|");
    for model in MODELS {
        for h in [4, 16] {
            for tau in [0.6, 1.0] {
                let (e, s) = couette::<f64>(h, model, tau, par);
                println!("| {} | {} | {} | {:.1e} | {:.5} |", model.name(), h, tau, e, s);
            }
        }
    }
}

fn cavity_t(par: &Par, big: bool) {
    println!("\n## Lid-driven cavity against Ghia, Ghia and Shin (1982)\n");
    println!("| Re | Cells | Model | Type | RMS of u on the centreline / U | u min (Ghia) | v max (Ghia) | v min (Ghia) | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    let sizes: &[usize] = if big { &[32, 64, 128] } else { &[32, 64] };
    for re in 0..3 {
        for n in sizes {
            for model in [Model::Trt, Model::Rr3, Model::Rlbb, Model::Rr3b] {
                let c = cavity::<f32>(*n, re, model, 0.06, par);
                row_cavity(re, *n, model, "f32", &c);
            }
        }
    }
    for re in [0, 2] {
        let c = cavity::<f64>(64, re, Model::Rr3b, 0.06, par);
        row_cavity(re, 64, Model::Rr3b, "f64", &c);
    }
}

fn row_cavity(re: usize, n: usize, model: Model, ty: &str, c: &Cavity) {
    if c.blown {
        println!("| {} | {} | {} | {} | blew up | | | | {} | {:.0} |", [100, 400, 1000][re], n, model.name(), ty, c.steps, c.secs);
        return;
    }
    println!(
        "| {} | {} | {} | {} | {:.4} | {:.4} ({:.4}) | {:.4} ({:.4}) | {:.4} ({:.4}) | {} | {:.0} |",
        [100, 400, 1000][re],
        n,
        model.name(),
        ty,
        c.rms_u,
        c.u_min,
        c.u_min_ref,
        c.v_max,
        c.v_ref[0],
        c.v_min,
        c.v_ref[1],
        c.steps,
        c.secs
    );
}

fn pipe(par: &Par) {
    println!("\n## Laminar pipe entrance length (99 % of the final centreline speed)\n");
    println!("| D, cells | Re | Inlet speed, lattice | L/D measured | Durst et al. 2005 | Error % | Centre / mean speed (2) | Mass flow out / in | Density in / out | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for (d, re, len, u0) in [(12, 40.0, 8, 0.04), (12, 40.0, 8, 0.01), (20, 40.0, 8, 0.01), (12, 100.0, 14, 0.04), (12, 100.0, 14, 0.015), (20, 100.0, 14, 0.015)] {
        let (le, ref_, ratio, mass, dens, steps, secs) = pipe_entrance(d, re, len, u0, par);
        println!("| {} | {} | {} | {:.2} | {:.2} | {:+.1} | {:.3} | {:.5} | {:.4} | {} | {:.0} |", d, re, u0, le, ref_, 100.0 * (le / ref_ - 1.0), ratio, mass, dens, steps, secs);
    }
}

fn step_t(par: &Par) {
    println!("\n## Backward-facing step, expansion 2, 2-D: reattachment length / step height\n");
    println!("| Step, cells | Re | Measured | Erturk 2008 | Error % | Steps | s |");
    println!("|---|---|---|---|---|---|---|");
    for (h, re, len, ref_) in [(10, 100.0, 16, 2.922), (20, 100.0, 16, 2.922), (10, 200.0, 20, 4.982), (20, 200.0, 20, 4.982), (20, 400.0, 30, 8.237)] {
        let (x, steps, secs) = backward_step(h, re, len, par);
        println!("| {} | {} | {:.3} | {} | {:+.1} | {} | {:.0} |", h, re, x, ref_, 100.0 * (x / ref_ - 1.0), steps, secs);
    }
}

fn expansion(par: &Par) {
    println!("\n## Sudden expansion of a square duct, area x 4, plug inflow: pressure recovery\n");
    println!("| Small side, cells | Re | Model | Cs | Recovery / dynamic pressure | Borda-Carnot | Error % | Loss coefficient K (0.5625) | Flow out / in | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for (a, re, model, cs) in [(8, 4000.0, Model::Rr3b, 0.16), (8, 4000.0, Model::Trt, 0.16), (8, 4000.0, Model::Rr3, 0.16), (8, 200.0, Model::Rr3b, 0.0), (12, 4000.0, Model::Rr3b, 0.16), (16, 4000.0, Model::Rr3b, 0.16)] {
        let (cp, ref_, mass, steps, secs, blown) = sudden_expansion(a, re, model, cs, par);
        if blown {
            println!("| {} | {} | {} | {} | blew up | | | | | {} | {:.0} |", a, re, model.name(), cs, steps, secs);
        } else {
            println!("| {} | {} | {} | {} | {:.3} | {:.3} | {:+.1} | {:.3} | {:.4} | {} | {:.0} |", a, re, model.name(), cs, cp, ref_, 100.0 * (cp / ref_ - 1.0), 1.0 - 0.0625 - cp, mass, steps, secs);
        }
    }
}

fn cyl(par: &Par, big: bool) {
    println!("\n## Cylinder in a stream, 2-D\n");
    println!("| Re | D, cells | Box width / D | Walls | Model | Cd | ± | Strouhal | Lift swing | Cells | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut rows: Vec<(f64, usize, usize, bool, Model, f64)> = vec![
        (20.0, 8, 20, true, Model::Rr3b, 60.0),
        (20.0, 16, 20, true, Model::Rr3b, 60.0),
        (20.0, 16, 20, false, Model::Rr3b, 60.0),
        (20.0, 16, 20, true, Model::Trt, 60.0),
        (100.0, 8, 20, true, Model::Rr3b, 220.0),
        (100.0, 16, 20, true, Model::Rr3b, 220.0),
        (100.0, 16, 20, false, Model::Rr3b, 220.0),
        (100.0, 16, 20, true, Model::Trt, 220.0),
    ];
    if big {
        rows.push((20.0, 24, 20, true, Model::Rr3b, 60.0));
        rows.push((100.0, 24, 20, true, Model::Rr3b, 220.0));
        rows.push((100.0, 16, 40, true, Model::Rr3b, 220.0));
    }
    for (re, d, w, bz, model, times) in rows {
        let r = cylinder(d, re, w, model, bz, times, par);
        println!(
            "| {} | {} | {} | {} | {} | {:.3} | {:.3} | {} | {:.3} | {} | {} | {:.0} |{}",
            re,
            d,
            w,
            if bz { "interpolated" } else { "stair" },
            model.name(),
            r.cd,
            r.cd_sem,
            if r.cl_swing > 0.01 { format!("{:.3}", r.strouhal) } else { "steady".to_string() },
            r.cl_swing,
            r.cells,
            r.steps,
            r.secs,
            if r.blown { " blew up" } else { "" }
        );
    }
}

fn bluff(par: &Par, big: bool) {
    println!("\n## Sphere and cube in a stream, 3-D\n");
    println!("| Body | Re | Size, cells | Box width / size | Model | Cs | Walls | Cd | ± | Cell Re | tau - 0.5 | Cells | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut rows: Vec<(bool, f64, usize, usize, Model, f64, bool, f64)> = vec![
        (false, 100.0, 8, 6, Model::Rr3b, 0.0, true, 40.0),
        (false, 100.0, 12, 6, Model::Rr3b, 0.0, true, 40.0),
        (false, 100.0, 12, 6, Model::Rr3b, 0.0, false, 40.0),
        (true, 10000.0, 8, 6, Model::Rr3b, 0.16, true, 60.0),
        (true, 10000.0, 12, 6, Model::Rr3b, 0.16, true, 60.0),
        (true, 10000.0, 12, 6, Model::Rlbb, 0.16, true, 60.0),
        (true, 10000.0, 12, 6, Model::Rr3, 0.16, true, 60.0),
        (true, 10000.0, 12, 6, Model::Trt, 0.16, true, 60.0),
        (false, 10000.0, 12, 6, Model::Rr3b, 0.16, true, 60.0),
    ];
    if big {
        rows.push((true, 10000.0, 16, 6, Model::Rr3b, 0.16, true, 60.0));
        rows.push((false, 100.0, 16, 6, Model::Rr3b, 0.0, true, 40.0));
    }
    for (cube, re, l, w, model, cs, bz, times) in rows {
        let r = bluff3d(l, cube, re, w, model, cs, bz, times, par);
        let nu = 0.06 * l as f64 / re;
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {:.3} | {:.3} | {:.0} | {:.1e} | {} | {} | {:.0} |{}",
            if cube { "cube" } else { "sphere" },
            re,
            l,
            w,
            model.name(),
            cs,
            if bz { "interpolated" } else { "stair" },
            r.cd,
            r.cd_sem,
            0.06 / nu,
            3.0 * nu,
            r.cells,
            r.steps,
            r.secs,
            if r.blown { " blew up" } else { "" }
        );
    }
}

fn stability(par: &Par) {
    println!("\n## Stability: Taylor-Green vortex, 32 cells, peak speed 0.08, 20 turnover times\n");
    println!("Entries: kinetic energy left at the end / start, or `blew up`.\n");
    println!("| Model | Type | Cs | tau-0.5 = 1e-2 | 1e-3 | 1e-4 | 1e-5 | 0 |");
    println!("|---|---|---|---|---|---|---|---|");
    for model in MODELS {
        for cs in [0.0, 0.16] {
            let mut line = format!("| {} | f32 | {} |", model.name(), cs);
            for dt in [1e-2, 1e-3, 1e-4, 1e-5, 0.0] {
                let (ok, e) = taylor_green::<f32>(32, model, 0.5 + dt, cs, 0.08, 20.0, par);
                line += &if ok { format!(" {:.3} |", e) } else { " blew up |".to_string() };
            }
            println!("{line}");
        }
    }
    for model in [Model::Trt, Model::Rr3b] {
        let mut line = format!("| {} | f64 | 0.16 |", model.name());
        for dt in [1e-2, 1e-3, 1e-4, 1e-5, 0.0] {
            let (ok, e) = taylor_green::<f64>(32, model, 0.5 + dt, 0.16, 0.08, 20.0, par);
            line += &if ok { format!(" {:.3} |", e) } else { " blew up |".to_string() };
        }
        println!("{line}");
    }
    println!("\nPeak speed 0.15 (Mach 0.26), Cs 0.16:\n");
    println!("| Model | tau-0.5 = 1e-3 | 1e-4 | 0 |");
    println!("|---|---|---|---|");
    for model in MODELS {
        let mut line = format!("| {} |", model.name());
        for dt in [1e-3, 1e-4, 0.0] {
            let (ok, e) = taylor_green::<f32>(32, model, 0.5 + dt, 0.16, 0.15, 20.0, par);
            line += &if ok { format!(" {:.3} |", e) } else { " blew up |".to_string() };
        }
        println!("{line}");
    }
}

fn leak_t(par: &Par) {
    println!("\n## Leak: two chambers, a plate between them, 1 % more pressure on one side, 20 000 steps\n");
    println!("| Plate thickness, cells | Turned | Pressure difference kept | Thin links found | Odd links |");
    println!("|---|---|---|---|---|");
    for thick in [1.5, 0.7, 0.3, 0.05] {
        for angle in [0.0, 30.0, 45.0] {
            let (kept, thin, odd) = leak(24, thick, angle, 20000, par);
            println!("| {} | {} | {:.5} | {} | {} |", thick, angle, kept, thin, odd);
        }
    }
}

fn perf() {
    println!("\n## Speed: 128^3 box with walls, million cell updates per second\n");
    println!("| Model | Type | 1 thread | 2 | 4 | 8 | Bytes per cell |");
    println!("|---|---|---|---|---|---|---|");
    for model in [Model::Trt, Model::Rlb, Model::Rr3, Model::Rlbb, Model::Rr3b] {
        let mut l32 = format!("| {} | f32 |", model.name());
        let mut l64 = format!("| {} | f64 |", model.name());
        let (mut b32, mut b64) = (0.0, 0.0);
        for t in [1, 2, 4, 8] {
            let (s, b) = speed::<f32>(128, model, t, 30);
            l32 += &format!(" {:.1} |", s);
            b32 = b;
            let (s, b) = speed::<f64>(128, model, t, 30);
            l64 += &format!(" {:.1} |", s);
            b64 = b;
        }
        println!("{l32} {:.0} |", b32);
        println!("{l64} {:.0} |", b64);
    }
    println!("\nSame bits for 1, 2, 3 and 8 threads: TRT {}, RLBB {}, RR3B {}", deterministic(Model::Trt), deterministic(Model::Rlbb), deterministic(Model::Rr3b));
}

fn heat(par: &Par, big: bool) {
    println!("\n## Conduction through a wall of two materials (exact)\n");
    println!("| Cells | k1 / k2 | Largest error / temperature difference | CG iterations |");
    println!("|---|---|---|---|");
    for (n1, n2, k1, k2) in [(3, 5, 0.2, 167.0), (8, 8, 1.0, 1.0), (4, 12, 167.0, 0.2), (1, 1, 0.2, 5.0)] {
        let (e, it) = two_material_wall(n1, n2, k1, k2);
        println!("| {} + {} | {} / {} | {:.1e} | {} |", n1, n2, k1, k2, e, it);
    }
    println!("\n## Nusselt number of developed laminar flow, walls at one temperature\n");
    println!("| Passage | Cells across | Peclet | Nu | Exact | Error % | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|");
    for (size, pipe, pe) in [(4, false, 100.0), (8, false, 100.0), (16, false, 100.0), (32, false, 100.0), (16, false, 400.0), (8, true, 50.0), (12, true, 50.0), (16, true, 50.0), (24, true, 50.0), (16, true, 20.0)] {
        let m = nusselt(size, pipe, pe, par);
        println!("| {} | {} | {} | {:.3} | {} | {:+.1} | {} | {:.0} |", if pipe { "pipe" } else { "plates" }, size, pe, m.value, m.exact, m.err_pct(), m.steps, m.secs);
    }
    println!("\n## Hot plate along a laminar stream, 2-D: mean Nusselt number\n");
    println!("| Plate, cells | Re | Nu | 0.664 Re^0.5 Pr^(1/3) | Error % | Steps | s |");
    println!("|---|---|---|---|---|---|---|");
    for (l, re) in [(32, 500.0), (64, 500.0), (64, 2000.0), (128, 2000.0)] {
        if l == 128 && !big {
            continue;
        }
        let m = hot_plate(l, re, par);
        println!("| {} | {} | {:.2} | {:.2} | {:+.1} | {} | {:.0} |", l, re, m.value, m.exact, m.err_pct(), m.steps, m.secs);
    }
    println!("\n## Heated block (0.2 W, k = 5) in a 20 mm duct, air in at 1 m/s: heat balance\n");
    println!("| Cell, mm | Heat carried out / released | Heat through the surface / released | Hottest rise, K | Steps | s |");
    println!("|---|---|---|---|---|---|");
    for scale in [1, 2] {
        let (out, rise, surf, steps, secs) = heated_block(scale, par);
        println!("| {} | {:.4} | {:.4} | {:.2} | {} | {:.0} |", 2.0 / scale as f64, out, surf, rise, steps, secs);
    }
}

fn natural(par: &Par, big: bool) {
    println!("\n## Natural convection in a square cavity against de Vahl Davis (1983)\n");
    println!("| Ra | Cells | Nu (ref) | Error % | u max (ref) | v max (ref) | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|");
    for (k, ra) in [1e4, 1e5, 1e6].iter().enumerate() {
        let sizes: &[usize] = if big { &[32, 64, 128] } else { &[32, 64] };
        for n in sizes {
            let r = natural_cavity(*n, *ra, par);
            let d = DE_VAHL_DAVIS[k];
            if r.blown {
                println!("| {:e} | {} | blew up | | | | {} | {:.0} |", ra, n, r.steps, r.secs);
            } else {
                println!("| {:e} | {} | {:.3} ({}) | {:+.1} | {:.2} ({}) | {:.2} ({}) | {} | {:.0} |", ra, n, r.nu, d[0], 100.0 * (r.nu / d[0] - 1.0), r.u_max, d[1], r.v_max, d[2], r.steps, r.secs);
            }
        }
    }
}

fn fan_t(par: &Par) {
    println!("\n## Fan in a loop of square duct: working point against the hand solution\n");
    println!("| Duct side, cells | Length | Fan curve | Flow, cells^3/step | Hand solution | Error % | Pressure rise / hand | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for (a, len, kind) in [(8, 32, 0), (16, 32, 0), (16, 64, 1), (24, 48, 1)] {
        let (m, dp) = fan_loop(a, len, kind, par);
        println!("| {} | {} | {} | {:.4} | {:.4} | {:+.2} | {:.4} | {} | {:.0} |", a, len, if kind == 0 { "straight line" } else { "4 points" }, m.value, m.exact, m.err_pct(), dp, m.steps, m.secs);
    }
}

fn duct44_t(threads: usize, big: bool) {
    use reopenscad_airflow::api::*;
    println!("\n## The fan duct through the API (hand estimate: 4.3 m3/h, 26 Pa, 6 m/s)\n");
    println!("| Grid, mm | Model | Walls | Cells | Slot, cells | Flow at the slot, m3/h | Flow at the intake | Slot / intake | Fan pressure, Pa | Jet speed 10 mm out, m/s | Jet direction z | Peak speed | Density swing | Thin links | Re | tau - 0.5 | y+ | Settled | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut rows: Vec<(f64, Model, bool)> = vec![(1.6, Model::Rr3b, true), (1.6, Model::Rr3b, false), (1.25, Model::Rr3b, true), (1.0, Model::Rr3b, true)];
    if big {
        rows.push((0.8, Model::Rr3b, true));
    }
    for (g, model, interp) in rows {
        let mut s = duct44_setup(g);
        s.options.threads = threads;
        s.options.model = model;
        s.options.interpolated_walls = interp;
        s.options.max_steps = 100_000;
        let show = |r: Outcome| match r {
            Ok(v) => format!("{:.2} (sem {:.3}, swing {:.2})", v.value, v.sem, v.swing),
            Err(e) => format!("unknown: {e}"),
        };
        match run(&s, &mut |_| true) {
            Err(e) => println!("| {} | {} | {} | unknown: {} |", g, model.name(), if interp { "interpolated" } else { "stair" }, e),
            Ok(sol) => {
                let dir = sol.direction("jet").map(|d| format!("{:.3}", d[2])).unwrap_or_else(|e| e.to_string());
                let thin: usize = sol.info.voxel.iter().map(|v| v.thin_links).sum();
                let ratio = match (sol.flow_rate("slot"), sol.flow_rate("intake")) {
                    (Ok(a), Ok(b)) => format!("{:.4}", a.value / b.value),
                    _ => "-".to_string(),
                };
                println!(
                    "| {} | {} | {} | {} | {:.1} | {} | {} | {} | {} | {} | {} | {:.1} | {:.4} | {} | {:.0} | {:.1e} | {:.0} | {} | {} | {:.0} |",
                    g,
                    model.name(),
                    if interp { "interpolated" } else { "stair" },
                    sol.info.cells,
                    sol.info.cells_across,
                    show(sol.flow_rate("slot")),
                    show(sol.flow_rate("intake")),
                    ratio,
                    show(sol.fan_pressure("fan")),
                    show(sol.speed("jet")),
                    dir,
                    sol.info.peak_speed,
                    sol.info.density_swing,
                    thin,
                    sol.info.reynolds,
                    sol.info.tau - 0.5,
                    sol.info.y_plus,
                    sol.info.settled,
                    sol.info.steps,
                    sol.info.seconds
                );
            }
        }
    }
}

fn cavstab(par: &Par) {
    println!("\n## Stability in the lid-driven cavity, 32 cells, lid speed 0.06, up to 120 lid passes\n");
    println!("Entries: lowest u on the centreline / U (Ghia: -0.327 at Re 400, -0.383 at 1 000, -0.419 at 3 200), or `blew up`.\n");
    println!("| Cs | Re | Cell Re | tau - 0.5 | BGK | TRT | RLB | RR3 | RLBB | RR3B |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for cs in [0.0, 0.1, 0.16] {
        for re in [1, 2, 3, 4, 5] {
            let r = [100.0, 400.0, 1000.0, 3200.0, 10000.0, 100000.0][re];
            let mut line = format!("| {} | {} | {:.0} | {:.1e} |", cs, r, r / 32.0, 3.0 * 0.06 * 32.0 / r);
            for model in [Model::Bgk, Model::Trt, Model::Rlb, Model::Rr3, Model::Rlbb, Model::Rr3b] {
                let c = cavity_cs::<f32>(32, re, model, 0.06, cs, par);
                line += &if c.blown { " blew up |".to_string() } else { format!(" {:.3} |", c.u_min) };
            }
            println!("{line}");
        }
    }
}

fn scenes(threads: usize, big: bool) {
    use reopenscad_airflow::api::*;
    println!("\n## Three whole jobs through the API, {threads} threads\n");
    println!("| Job | Grid, mm | Cells | Steps | Settled | s | Million cells / s | Estimate before the run, s | MB | Re | y+ | Readings |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let show = |r: Outcome| match r {
        Ok(v) => format!("{v}"),
        Err(e) => format!("unknown: {e}"),
    };
    let mut jobs: Vec<(&str, f64)> = vec![("fan duct", 2.0), ("box", 3.0), ("wind", 8.0), ("box", 2.0), ("wind", 5.0), ("fan duct", 1.0)];
    if big {
        jobs.push(("wind", 4.0));
    }
    let only_box = std::env::args().any(|a| a == "box");
    if only_box {
        jobs = vec![("box", 2.5)];
    }
    for (job, g) in jobs {
        let mut s = match job {
            "fan duct" => scene_fan_duct(g),
            "box" => scene_box(g),
            _ => scene_wind(g),
        };
        s.options.threads = threads;
        s.options.max_steps = 150_000;
        if only_box {
            // Coarser than the default allows, and a short cap, to get an
            // answer on a busy machine.
            s.options.min_cells_across = 4.0;
            s.options.max_steps = 20_000;
        }
        let est = estimate(&s, 20e6);
        let mut last = 0;
        match run(&s, &mut |p: &Progress| {
            if p.step >= last + 5000 {
                last = p.step;
                eprintln!("{job} {g}: step {} drift {:.4} {:.0}s", p.step, p.drift, p.seconds);
            }
            true
        }) {
            Err(e) => println!("| {job} | {g} | {} | unknown: {e} |", est.cells),
            Ok(sol) => {
                let i = &sol.info;
                let read = match job {
                    "fan duct" => format!("flow {} m3/h; fan {} Pa; jet {} m/s", show(sol.flow_rate("exit")), show(sol.fan_pressure("fan")), show(sol.speed("jet"))),
                    "box" => format!("flow {} m3/h; vent {} m3/h; source {} C; air above {} C", show(sol.flow_rate("fan")), show(sol.flow_rate("vent")), show(sol.temperature_of("Source")), show(sol.temperature_at("above"))),
                    _ => {
                        let d = sol.drag("Body");
                        let cd = d.as_ref().map(|d| d.value / (0.5 * sol.units.rho * 25.0 * 0.01)).unwrap_or(f64::NAN);
                        format!("drag {} N (Cd {:.2}; a cube face-on is about 1.05 from memory)", show(d), cd)
                    }
                };
                println!(
                    "| {job} | {g} | {} | {} | {} | {:.0} | {:.1} | {:.0} | {:.0} | {:.0} | {:.0} | {} |",
                    i.cells,
                    i.steps,
                    i.settled,
                    i.seconds,
                    i.cells as f64 * i.steps as f64 / i.seconds / 1e6,
                    est.seconds,
                    i.bytes as f64 / 1e6,
                    i.reynolds,
                    i.y_plus,
                    read
                );
            }
        }
    }
}

/// Friction of a turbulent square duct against Blasius, with and without
/// the wall law, and the front end's straight duct through the interface.
fn turb(par: &Par, threads: usize) {
    println!("\n## Turbulent square duct (periodic): friction factor / Blasius 0.316 Re^-1/4\n");
    println!("| Cells across | Re | y+ of the first cell | No eddy viscosity | Smagorinsky 0.16 alone | With the wall law | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|");
    for (n, re) in [(8usize, 5000.0), (12, 5000.0), (12, 7400.0), (16, 7400.0), (24, 7400.0), (12, 20000.0), (16, 20000.0), (24, 20000.0), (16, 50000.0)] {
        let t = std::time::Instant::now();
        let none = cases::turbulent_duct(n, re, 0.0, false, par);
        let smag = cases::turbulent_duct(n, re, 0.16, false, par);
        let wall = cases::turbulent_duct(n, re, 0.16, true, par);
        let f: f64 = 0.316 / re.powf(0.25);
        let yplus = 0.5 * re * (f / 8.0).sqrt() / n as f64;
        println!("| {n} | {re:.0} | {yplus:.0} | {:.2} | {:.2} | {:.2} | {} | {:.0} |", none.0, smag.0, wall.0, wall.2, t.elapsed().as_secs_f64());
    }
    println!("\n## Straight 30 x 30 mm duct through the interface, fixed-rate fan, pressure fall from 25 mm to 195 mm after the fan\n");
    println!("| m3/h | Re | Cell, mm | Wall law | Fall, Pa | Blasius developed, Pa | Flow at the last gate / fan | Density swing | Steps | s |");
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for (rate, grid, law) in [(12.0, 2.5, false), (12.0, 2.5, true), (12.0, 1.5, true), (1.0, 2.5, true), (30.0, 2.5, true)] {
        use reopenscad_airflow::api::*;
        let mut s = cases::straight_duct(rate, grid);
        s.options.threads = threads;
        s.options.wall_law = law;
        let t = std::time::Instant::now();
        let u = rate / 3600.0 / 900e-6;
        let re = u * 0.03 / 1.516e-5;
        let blasius = 0.316 / re.powf(0.25) * 0.17 / 0.03 * 0.5 * 1.204 * u * u;
        let laminar = 56.9 / re * 0.17 / 0.03 * 0.5 * 1.204 * u * u;
        match run(&s, &mut |_| true) {
            Err(e) => println!("| {rate} | {re:.0} | {grid} | {law} | {e} | | | | | {:.0} |", t.elapsed().as_secs_f64()),
            Ok(sol) => {
                let drop = sol.pressure_drop("a", "c");
                let q = sol.flow_rate("c").map(|v| v.value / rate);
                println!("| {rate} | {re:.0} | {grid} | {law} | {} | {:.2} | {} | {:.4} | {} | {:.0} |", drop.map_or_else(|e| e.to_string(), |v| v.to_string()), if re > 2300.0 { blasius } else { laminar }, q.map_or_else(|e| e.to_string(), |v| format!("{v:.4}")), sol.info.density_swing, sol.info.steps, t.elapsed().as_secs_f64());
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |s: &str| args.iter().any(|a| a == s || a == "all");
    let big = args.iter().any(|a| a == "big");
    let threads = args.iter().find_map(|a| a.strip_prefix("threads=").and_then(|v| v.parse().ok())).unwrap_or(Par::hardware());
    let par = Par::new(threads);
    if has("duct") {
        duct(&par);
    }
    if has("couette") {
        couette_t(&par);
    }
    if has("cavity") {
        cavity_t(&par, big);
    }
    if has("pipe") {
        pipe(&par);
    }
    if has("step") {
        step_t(&par);
    }
    if has("expansion") {
        expansion(&par);
    }
    if has("cylinder") {
        cyl(&par, big);
    }
    if has("bluff") {
        bluff(&par, big);
    }
    if has("stability") {
        stability(&par);
    }
    if has("leak") {
        leak_t(&par);
    }
    if has("turb") {
        turb(&par, threads);
    }
    if has("heat") {
        heat(&par, big);
    }
    if has("natural") {
        natural(&par, big);
    }
    if has("fan") {
        fan_t(&par);
    }
    if has("cavstab") {
        cavstab(&par);
    }
    if has("duct44") {
        duct44_t(threads, big);
    }
    if has("scenes") {
        scenes(threads, big);
    }
    if has("perf") {
        perf();
    }
}
