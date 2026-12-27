//! Speed measurements of the flow step: processor threads, and the GPU path.
use reopenscad_airflow::{Builder, Flow, Model, Par};
use std::time::Instant;

fn field(n: [usize; 3], walls: bool) -> Flow<f32> {
    let mut b = Builder::new(n, if walls { [true, false, false] } else { [true; 3] });
    if walls {
        // A ball in the duct, so that there are cut cells too.
        let r = n[1] as f64 * 0.2;
        let c = [n[0] as f64 * 0.3, n[1] as f64 * 0.5, n[2] as f64 * 0.5];
        b.solid_fn(2, move |p| ((p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2) + (p[2] - c[2]).powi(2)).sqrt() - r);
    }
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.52, 0.16);
    f.lat.store_u();
    f.lat.gforce = [1e-6, 0.0, 0.0];
    f.lat.init(|p| (0.0, [0.03 * (p[1] as f64 * 0.3).sin(), 0.02 * (p[2] as f64 * 0.2).sin(), 0.0]));
    f
}

fn dims(a: &str) -> [usize; 3] {
    let v: Vec<usize> = a.split('x').map(|x| x.parse().unwrap()).collect();
    if v.len() == 1 { [v[0]; 3] } else { [v[0], v[1], v[2]] }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let get = |k: usize, d: &str| a.get(k).cloned().unwrap_or(d.to_string());
    match get(1, "cpu").as_str() {
        "cpu" => {
            let n = dims(&get(2, "78"));
            let threads: Vec<usize> = get(3, "1,2,4,6,8").split(',').map(|x| x.parse().unwrap()).collect();
            let secs: f64 = get(4, "3").parse().unwrap();
            let walls = get(5, "open") == "walls";
            let mut f = field(n, walls);
            let cells = (n[0] * n[1] * n[2]) as f64;
            for t in threads {
                let par = Par::new(t);
                f.run(2, &par);
                let (t0, mut steps) = (Instant::now(), 0usize);
                let c0 = cpu_seconds();
                while steps < 2 || t0.elapsed().as_secs_f64() < secs {
                    f.step(&par);
                    steps += 1;
                }
                let dt = t0.elapsed().as_secs_f64();
                println!("cpu {}x{}x{} {} threads {t}: {:.1} million cells/s, {steps} steps, processor time / wall {:.2}", n[0], n[1], n[2], if walls { "walls" } else { "open" }, cells * steps as f64 / dt / 1e6, (cpu_seconds() - c0) / dt);
            }
        }
        // gb hash <cells> <steps> <threads>: the field's fingerprint after some steps on the processor.
        "hash" => {
            let n = dims(&get(2, "40"));
            let mut f = field(n, true);
            f.lat.enable_force();
            for c in 0..f.lat.cells() {
                f.lat.force[c] = [1e-6 * (c % 7) as f32, -2e-6 * (c % 5) as f32, 1e-6 * (c % 3) as f32];
            }
            f.run(get(3, "100").parse().unwrap(), &Par::new(get(4, "3").parse().unwrap()));
            println!("hash {}", f.lat.hash());
        }
        // gb gpu <cells> <seconds> <open|walls> <compare steps> <threads>
        "gpu" => {
            let n = dims(&get(2, "78"));
            let secs: f64 = get(3, "3").parse().unwrap();
            let walls = get(4, "open") == "walls";
            let check: usize = get(5, "50").parse().unwrap();
            let threads: usize = get(6, "8").parse().unwrap();
            let par = Par::new(threads);
            let cells = (n[0] * n[1] * n[2]) as f64;
            let mut g = field(n, walls);
            let t = Instant::now();
            let ok = g.use_gpu(None);
            let first = t.elapsed().as_secs_f64();
            let t = Instant::now();
            let _ = field([8, 8, 8], true).use_gpu(None);
            println!("device, kernel and start check: {:.3} s the first time in this process, {:.3} s after", first, t.elapsed().as_secs_f64());
            if !ok {
                println!("no GPU path: {}", g.fell_back.clone().unwrap_or_default());
                return;
            }
            println!("grid {}x{}x{} {}: {:.2} million cells, {} boundary cells, fields {} MB", n[0], n[1], n[2], if walls { "walls" } else { "open" }, cells / 1e6, g.lat.bcells.len(), g.lat.bytes_per_cell() as usize * g.lat.cells() >> 20);
            if check > 0 {
                let mut c = field(n, walls);
                c.run(check, &par);
                g.run(check, &par);
                let (a, b) = (c.lat.populations(), g.lat.populations());
                let (mut worst, mut same, mut top, mut count) = (0.0f64, 0usize, 0.0f64, 0usize);
                for k in 0..c.lat.cells() {
                    if !c.lat.is_fluid(k) {
                        continue;
                    }
                    for i in 0..19 {
                        let (x, y) = (a[k * 19 + i], b[k * 19 + i]);
                        worst = worst.max((x - y).abs() as f64);
                        top = top.max(x.abs() as f64);
                        same += (x.to_bits() == y.to_bits()) as usize;
                        count += 1;
                    }
                }
                let mut du = 0.0f64;
                let mut umax = 0.0f64;
                for k in 0..c.lat.cells() {
                    if c.lat.is_fluid(k) {
                        for a in 0..3 {
                            du = du.max((c.lat.u[k][a] - g.lat.u[k][a]).abs() as f64);
                            umax = umax.max(c.lat.u[k][a].abs() as f64);
                        }
                    }
                }
                println!("after {check} steps, GPU against processor: largest difference of a population {worst:.3e} (largest population {top:.3e}), same bits in {:.4} % of them; largest velocity difference {du:.3e} of {umax:.3e}; field hash {} / {}", 100.0 * same as f64 / count as f64, c.lat.hash(), g.lat.hash());
                if secs > 0.0 {
                    let (t0, mut steps) = (Instant::now(), 0usize);
                    let c0 = cpu_seconds();
                    while steps < 2 || t0.elapsed().as_secs_f64() < secs {
                        c.step(&par);
                        steps += 1;
                    }
                    let dt = t0.elapsed().as_secs_f64();
                    println!("processor, {threads} threads: {:.1} million cells/s ({steps} steps, processor time / wall {:.2})", cells * steps as f64 / dt / 1e6, (cpu_seconds() - c0) / dt);
                }
            }
            g.run(2, &par);
            let (t0, mut steps) = (Instant::now(), 0usize);
            let c0 = cpu_seconds();
            while steps < 2 || t0.elapsed().as_secs_f64() < secs {
                g.step(&par);
                steps += 1;
            }
            let dt = t0.elapsed().as_secs_f64();
            println!("GPU + {threads} threads for the boundary cells: {:.1} million cells/s ({steps} steps, processor time / wall {:.2}){}", cells * steps as f64 / dt / 1e6, (cpu_seconds() - c0) / dt, g.fell_back.clone().map_or(String::new(), |e| format!("; {e}")));
        }
        other => panic!("unknown mode {other}"),
    }
}

/// Processor time of this process so far, user + system.
fn cpu_seconds() -> f64 {
    #[repr(C)]
    struct Tv {
        s: i64,
        us: i32,
    }
    #[repr(C)]
    struct Ru {
        u: Tv,
        s: Tv,
        rest: [i64; 14],
    }
    extern "C" {
        fn getrusage(who: i32, r: *mut Ru) -> i32;
    }
    let mut r = Ru { u: Tv { s: 0, us: 0 }, s: Tv { s: 0, us: 0 }, rest: [0; 14] };
    // SAFETY: `r` has the layout of the system's `rusage` and lives through the call.
    unsafe { getrusage(0, &mut r) };
    r.u.s as f64 + r.u.us as f64 * 1e-6 + r.s.s as f64 + r.s.us as f64 * 1e-6
}
