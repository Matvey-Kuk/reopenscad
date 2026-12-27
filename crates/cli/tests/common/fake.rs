#![allow(dead_code)]
//! The whole program with a canned solver, for tests of everything round the solver. The
//! shipped binary has no such thing: a test starts its own test program again, which installs
//! the engine below and then runs the command line it was given (`enter`).

use crate::common::Out;
use reopenscad::airflow_host as air;
use reopenscad::structure_host::*;
use std::io::Write;
use std::process::Command;
use std::sync::atomic::Ordering;

const SPEC: &str = "SOLVE_TEST_SPEC";
const ARGS: &str = "SOLVE_TEST_ARGS";
const START: &str = "\u{1}program output\n";

/// Runs `reopenscad args` with the canned answers of `spec`. The calling test file needs a
/// test `canned_engine` that calls [`enter`].
pub fn fake(args: &[&str], spec: &str) -> Out {
    let o = command(args, spec).output().expect("cannot run the test program again");
    let stdout = String::from_utf8_lossy(&o.stdout).to_string();
    let (_, stdout) = stdout.split_once(START).unwrap_or_else(|| panic!("the canned program did not start: {stdout}"));
    let stderr = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(stderr.contains("WARNING  TEST ENGINE"), "canned answers must say so: {stderr}");
    Out { code: o.status.code().unwrap_or(-1), stdout: stdout.to_string(), stderr }
}

/// The command [`fake`] runs, for a test that watches it or ends it.
pub fn command(args: &[&str], spec: &str) -> Command {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "canned_engine", "--nocapture", "--test-threads=1"])
        .env(SPEC, spec)
        .env(ARGS, args.join("\u{1f}"))
        .env("RUST_MIN_STACK", "16777216")
        .env("XDG_CACHE_HOME", crate::common::no_viewer())
        .env_remove("REOPENSCAD_NO_CACHE");
    c
}

/// In the program started by [`fake`]: runs the command line and exits with its code.
pub fn enter() {
    let Ok(args) = std::env::var(ARGS) else { return };
    let args: Vec<String> = args.split('\u{1f}').map(str::to_string).collect();
    print!("{START}");
    std::io::stdout().flush().unwrap();
    replace_engine(|| Box::new(Fake { spec: std::env::var(SPEC).unwrap_or_default() }));
    air::replace_engine(|| Box::new(FakeAir(Fake { spec: std::env::var(SPEC).unwrap_or_default() })));
    let code = reopenscad::run_command_line(&args);
    std::io::stdout().flush().unwrap();
    std::process::exit(code as i32);
}

/// Answers from a text such as `safety=2.1:0.3 fine=0.05 deflection=1.6:0.1 sleep=1`, for tests:
/// `safety` and `deflection` are value:band, `fine` is the band after a refinement,
/// `unknown=TEXT` (underscores for spaces) refuses, `sleep` takes that many seconds.
/// The part moves like a hinged bar: down, in proportion to X. `stress=20` is the stress at
/// its low X end, falling to 0 at the other. `pull=100,0.1` is what each support holds up, N.
struct Fake {
    spec: String,
}

impl Fake {
    fn get(&self, key: &str) -> Option<&str> {
        self.spec.split_whitespace().find_map(|w| w.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
    }
    fn banded(&self, key: &str, default: (f64, f64), refined: bool) -> Banded {
        let (mut v, mut b) = default;
        if let Some(t) = self.get(key) {
            let (x, y) = t.split_once(':').unwrap_or((t, "0"));
            v = x.parse().unwrap_or(v);
            b = y.parse().unwrap_or(b);
        }
        if refined {
            b = self.get("fine").and_then(|x| x.parse().ok()).unwrap_or(b);
        }
        Banded { value: v, low: v - b, high: v + b }
    }
}

impl Engine for Fake {
    fn id(&self) -> String {
        format!("fake-{}", self.spec)
    }
    fn estimate(&self, job: &Job) -> Estimate {
        let grid = job.grid.unwrap_or(0.5);
        let cells = job.mesh.volume() / grid.powi(3);
        Estimate { grid, cells, seconds: 1.0, bytes: cells * BYTES_PER_CELL, push_only: false }
    }
    fn solve(&self, job: &Job, control: &Control) -> Result<Solution, Unsolved> {
        let until = std::time::Instant::now() + std::time::Duration::from_secs_f64(self.get("sleep").and_then(|s| s.parse().ok()).unwrap_or(0.0));
        while std::time::Instant::now() < until {
            if control.cancel.load(Ordering::Relaxed) {
                return Err(Unsolved::new("cancelled", "cancelled"));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if let Some(why) = self.get("unknown") {
            return Err(Unsolved::new("engine", why.replace('_', " ")));
        }
        let grid = job.grid.unwrap_or(0.5);
        let refined = grid < 0.45;
        let deflection = self.banded("deflection", (1.6, 0.1), refined);
        let (lo, hi) = job.mesh.bounds().unwrap_or(([0.0; 3], [1.0; 3]));
        let mut total = [0.0; 3];
        for (_, l) in &job.loads {
            if let Push::Force(_, f) = l {
                for k in 0..3 {
                    total[k] += f[k];
                }
            }
        }
        let n = job.holds.len().max(1) as f64;
        let share = total.map(|x| -x / n);
        let sag = |scale: f64| -> Vec<[f32; 3]> { job.points.iter().map(|p| [0.0, 0.0, (-(p[0] - lo[0]) / (hi[0] - lo[0]).max(1e-9) * scale) as f32]).collect() };
        let safety = self.banded("safety", (3.0, 0.3), refined);
        // largest at the low X end, nothing at the other; the first 2 % count as the mount
        let stress_0: f64 = self.get("stress").and_then(|s| s.parse().ok()).unwrap_or(10.0);
        let stress: Vec<f32> = job
            .points
            .iter()
            .map(|p| {
                let t = (p[0] - lo[0]) / (hi[0] - lo[0]).max(1e-9);
                if t < 0.02 { f32::NAN } else { (stress_0 * (1.0 - t)) as f32 }
            })
            .collect();
        (control.progress)(&Step { grid, cells: 1000, round: 0, iteration: 1, residual: 1e-8 });
        Ok(Solution {
            grid,
            coarse_grid: grid * 1.6,
            cells: (job.mesh.volume() / grid.powi(3)) as usize,
            iterations: 10,
            rounds: 1,
            memory: 1 << 20,
            safety,
            mode: self.get("mode").unwrap_or("along_layers").replace('_', " "),
            safety_at: lo,
            sharp: false,
            deflection,
            deflection_at: hi,
            reactions: job
                .holds
                .iter()
                .enumerate()
                .map(|(i, (name, _))| {
                    let force = self.get("pull").and_then(|p| p.split(',').nth(i)?.parse().ok()).map_or(share, |z| [0.0, 0.0, z]);
                    Reaction { name: name.clone(), force, coarse: force, at: lo }
                })
                .collect(),
            moves: sag(deflection.value),
            coarse_moves: sag(deflection.high),
            stress: stress.clone(),
            usage: stress.iter().map(|s| (*s as f64 / (stress_0 * safety.value)) as f32).collect(),
            coarse_stress: stress,
            peak: f64::NAN,
            coarse_peak: f64::NAN,
            coarse_safety_at: lo,
            notes: Vec::new(),
            warnings: Vec::new(),
        })
    }
}

/// Air for `flow()`: the same everywhere. `rate=10`, `rise=12` (a fan's pressure), `p.NAME=5`
/// (pressure at an opening), `wind=1,0,-2` (velocity everywhere), `t.NAME=60` (a part or a probe,
/// C), `force=0.1,0,0`, `air=smooth|turbulent`, `across=12`, `squeeze=0.05`, `unsettled=NAME`
/// (that number has no answer), `air_unknown=TEXT`.
struct FakeAir(Fake);

impl FakeAir {
    fn num(&self, key: &str, default: f64) -> f64 {
        self.0.get(key).and_then(|x| x.parse().ok()).unwrap_or(default)
    }
    fn vec(&self, key: &str, default: V3) -> V3 {
        self.0.get(key).map_or(default, |t| {
            let v: Vec<f64> = t.split(',').map(|x| x.parse().unwrap()).collect();
            [v[0], v[1], v[2]]
        })
    }
}

impl air::Engine for FakeAir {
    fn id(&self) -> String {
        format!("fake-air-{}", self.0.spec)
    }
    fn expected(&self, job: &air::Job) -> air::RanOn {
        match self.0.get("real") {
            Some(_) => air::Airflow.expected(job),
            None if self.0.get("gpu").is_some() && job.setup.options.gpu == air::Gpu::Auto => air::RanOn::Gpu,
            None => air::RanOn::Processor,
        }
    }
    fn device(&self) -> Option<String> {
        self.0.get("gpu").map(|n| n.replace('_', " "))
    }
    fn solve(&self, job: &air::Job, step: &mut dyn FnMut(air::Step) -> bool) -> Result<air::Solution, Unsolved> {
        let s = &job.setup;
        // the engine itself, made to fail on the graphics processor: `real=NoDevice`, `real=MidRun:20`
        if let Some(how) = self.0.get("real") {
            let mut setup = s.clone();
            setup.options.gpu_fail = Some(match how.split_once(':').map_or((how, "0"), |x| x) {
                ("NoDevice", _) => air::GpuFail::NoDevice,
                ("Kernel", _) => air::GpuFail::Kernel,
                ("Memory", _) => air::GpuFail::Memory,
                ("MidRun", n) => air::GpuFail::MidRun(n.parse().unwrap()),
                ("SelfCheck", _) => air::GpuFail::SelfCheck,
                (other, _) => panic!("no such failure: {other}"),
            });
            return air::Airflow.solve(&air::Job { setup, bodies: job.bodies.clone(), natural: job.natural, sealed: job.sealed, joined: job.joined, target: job.target }, step);
        }
        // `gpu=Apple_M2` has one, `falls=3` leaves it at that step (0: before the first)
        let falls: Option<usize> = self.0.get("falls").and_then(|x| x.parse().ok());
        let path = |k: usize| match (self.expected(job), falls) {
            (air::RanOn::Gpu, Some(at)) if k >= at => (Some(air::RanOn::Processor), Some(if at == 0 { "not enough memory for this grid".to_string() } else { format!("the graphics processor stopped at step {at}; the processor went on from there") })),
            (on, _) => (Some(on), (on == air::RanOn::Processor && s.options.gpu == air::Gpu::Auto).then(|| "no graphics processor on this computer".to_string())),
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs_f64(self.num("sleep", 0.0));
        let mut k = 0;
        loop {
            k += 1;
            if !step(air::Step { rough: k == 1, grid: s.grid, cells: 1000, step: k, min_steps: 100, max_steps: 1000, drift: 0.5 / k as f64, seconds: 0.1, cells_per_second: 1e6, measures: vec![("rate".into(), 1.0, 0.1, false)], preview: None, ran_on: path(k).0, fell_back: path(k).1 }) {
                return Err(Unsolved::new("cancelled", "cancelled"));
            }
            if std::time::Instant::now() >= until {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if let Some(why) = self.0.get("air_unknown") {
            return Err(Unsolved::new("engine", why.replace('_', " ")));
        }
        let turbulent = self.0.get("air") == Some("turbulent");
        let class = if turbulent { air::Class::Turbulent } else { air::Class::Smooth };
        let v = |x: f64| air::Val { value: x, band: 0.0, sem: 0.0, swing: 0.0, class };
        let got = |name: &str, x: f64| if self.0.get("unsettled") == Some(name) { Err(format!("not settled: \"{name}\" still drifts")) } else { Ok(v(x)) };
        let wind = self.vec("wind", [0.0, 0.0, 2.0]);
        let size = wind.iter().map(|x| x * x).sum::<f64>().sqrt();
        let n = [0, 1, 2].map(|k| ((s.hi[k] - s.lo[k]) / s.grid).round() as usize);
        let count = n[0] * n[1] * n[2];
        let mut field = air::Field { n, origin: s.lo, dx: s.grid, mean_samples: 1, ..Default::default() };
        field.velocity = vec![wind.map(|x| x as f32); count];
        field.speed = vec![size as f32; count];
        field.pressure = vec![1.5; count];
        if s.parts.iter().any(|p| p.watts > 0.0) {
            field.temperature = vec![30.0; count];
        }
        let force = self.vec("force", [0.1, 0.0, 0.0]);
        Ok(air::Solution {
            grid: s.grid,
            cells: count,
            air_cells: count,
            steps: k,
            settled: self.0.get("unsettled").is_none(),
            turbulent,
            reynolds: 100.0,
            across: self.num("across", 12.0),
            passage: self.num("passage", f64::INFINITY),
            peak: size,
            squeeze: self.num("squeeze", 0.0),
            openings: s
                .openings
                .iter()
                .map(|o| air::OpeningResult {
                    name: o.name.clone(),
                    rate: got(&o.name, self.num("rate", 10.0)),
                    pressure: got(&o.name, self.num(&format!("p.{}", o.name), 1.0)),
                    rise: matches!(o.kind, reopenscad_airflow::api::OpeningKind::Fan(_)).then(|| got(&o.name, self.num("rise", 12.0))),
                })
                .collect(),
            probes: s
                .probes
                .iter()
                .map(|p| air::ProbeResult { name: p.name.clone(), velocity: Ok(wind.map(v)), speed: got(&p.name, size), temperature: Some(got(&p.name, self.num(&format!("t.{}", p.name), 30.0))) })
                .collect(),
            parts: s
                .parts
                .iter()
                .map(|p| air::PartResult { name: p.name.clone(), force: Ok(force.map(v)), temperature: p.thermal.is_some().then(|| got(&p.name, self.num(&format!("t.{}", p.name), 40.0))) })
                .collect(),
            field,
            lines: vec![air::Polyline { points: vec![[0.0; 3], [1.0, 2.0, 3.0]], speed: vec![1.0, 2.0], time: vec![0.0, 0.1] }],
            ran_on: path(k).0,
            fell_back: path(k).1,
        })
    }
}
