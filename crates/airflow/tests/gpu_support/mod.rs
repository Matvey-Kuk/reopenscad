//! Shared by the graphics-processor test files: setups, a full comparison
//! of two solutions bit for bit, and a lock so that tests which read the
//! touch counter or load the machine run one at a time.
#![allow(dead_code)]
use reopenscad_airflow::api::*;
use reopenscad_airflow::cases::{rect_tube, scene_fan_duct};
use reopenscad_geom::testkit;
use std::sync::{Mutex, MutexGuard};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

pub fn alone() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether this machine has a graphics processor the solver can use.
/// Asked once: every question moves the touch counter.
pub fn here() -> bool {
    static HERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *HERE.get_or_init(|| gpu_available().is_ok())
}

/// How many stages a run of this setup has (a coarse start comes first on large grids).
pub fn stage_count(s: &Setup, sol: &Solution) -> u64 {
    if s.options.coarse_start && sol.info.cells >= 40_000 { 2 } else { 1 }
}

/// One progress report without the wall-clock parts.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub stage: Stage,
    pub step: usize,
    pub min_steps: usize,
    pub max_steps: usize,
    pub drift: u64,
    pub sim_time: u64,
    pub cells: usize,
    pub measures: String,
    pub ran_on: RanOn,
    pub fell_back: Option<String>,
}

impl Seen {
    /// The same report with the path taken left out.
    pub fn numbers(&self) -> Seen {
        Seen { ran_on: RanOn::Processor, fell_back: None, ..self.clone() }
    }
}

pub fn see(p: &Progress) -> Seen {
    Seen { stage: p.stage, step: p.step, min_steps: p.min_steps, max_steps: p.max_steps, drift: p.drift.to_bits(), sim_time: p.sim_time.to_bits(), cells: p.cells, measures: format!("{:?}", p.measures), ran_on: p.ran_on, fell_back: p.fell_back.clone() }
}

pub fn solve(s: &Setup, gpu: Gpu, fail: Option<GpuFail>) -> (Solution, Vec<Seen>) {
    let mut s = s.clone();
    s.options.gpu = gpu;
    s.options.gpu_fail = fail;
    let mut seen = Vec::new();
    let sol = run(&s, &mut |p: &Progress| {
        seen.push(see(p));
        true
    })
    .unwrap_or_else(|e| panic!("{gpu:?} {fail:?}: the solve gave no result: {e}"));
    (sol, seen)
}

/// Everything a solution stores and every reading it gives, as text lines
/// `name: bits`, so two solutions can be compared and the first difference named.
pub fn everything(s: &Setup, sol: &Solution) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let hash32 = |v: &mut dyn Iterator<Item = u32>| {
        let (mut h, mut n) = (0xcbf29ce484222325u64, 0usize);
        for x in v {
            for b in x.to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            n += 1;
        }
        format!("{n} numbers, hash {h:016x}")
    };
    let f = &sol.field;
    out.push(("field.n".into(), format!("{:?} origin {:?} dx {:?} mean_samples {}", f.n, f.origin.map(f64::to_bits), f.dx.to_bits(), f.mean_samples)));
    out.push(("field.velocity".into(), hash32(&mut f.velocity.iter().flat_map(|v| v.iter().map(|x| x.to_bits())))));
    out.push(("field.speed".into(), hash32(&mut f.speed.iter().map(|x| x.to_bits()))));
    out.push(("field.pressure".into(), hash32(&mut f.pressure.iter().map(|x| x.to_bits()))));
    out.push(("field.temperature".into(), hash32(&mut f.temperature.iter().map(|x| x.to_bits()))));
    out.push(("field.blocked".into(), hash32(&mut f.blocked.iter().map(|x| *x as u32))));
    out.push(("seeds".into(), format!("{:?}", sol.seeds.iter().map(|p| p.map(f64::to_bits)).collect::<Vec<_>>())));
    let mut info = sol.info.clone();
    info.seconds = 0.0;
    info.ran_on = RanOn::Processor;
    info.fell_back = None;
    out.push(("info".into(), format!("{info:?}")));
    out.push(("units".into(), format!("{:?}", sol.units)));
    let val = |r: Outcome| match r {
        Ok(v) => format!("value {:016x} band {:016x} sem {:016x} swing {:016x} {:?}", v.value.to_bits(), v.band.to_bits(), v.sem.to_bits(), v.swing.to_bits(), v.class),
        Err(e) => format!("unknown {e:?}"),
    };
    let val3 = |r: Result<[Value; 3], Unknown>| match r {
        Ok(v) => v.iter().map(|v| val(Ok(*v))).collect::<Vec<_>>().join(" | "),
        Err(e) => format!("unknown {e:?}"),
    };
    for o in &s.openings {
        out.push((format!("flow_rate {}", o.name), val(sol.flow_rate(&o.name))));
        out.push((format!("pressure {}", o.name), val(sol.pressure(&o.name))));
        out.push((format!("fan_pressure {}", o.name), val(sol.fan_pressure(&o.name))));
        for p in &s.openings {
            out.push((format!("pressure_drop {} {}", o.name, p.name), val(sol.pressure_drop(&o.name, &p.name))));
        }
    }
    for p in &s.probes {
        out.push((format!("velocity {}", p.name), val3(sol.velocity(&p.name))));
        out.push((format!("speed {}", p.name), val(sol.speed(&p.name))));
        out.push((format!("direction {}", p.name), format!("{:?}", sol.direction(&p.name).map(|d| d.map(f64::to_bits)))));
        out.push((format!("temperature_at {}", p.name), val(sol.temperature_at(&p.name))));
    }
    for p in &s.parts {
        out.push((format!("temperature_of {}", p.name), val(sol.temperature_of(&p.name))));
        out.push((format!("force {}", p.name), val3(sol.force(&p.name))));
        out.push((format!("drag {}", p.name), val(sol.drag(&p.name))));
        out.push((format!("lift {}", p.name), val(sol.lift(&p.name, [0.0, 1.0, 0.0]))));
    }
    out
}

/// Panics, naming every stored field or reading that differs.
pub fn same(what: &str, s: &Setup, a: &Solution, b: &Solution) {
    let (ea, eb) = (everything(s, a), everything(s, b));
    assert_eq!(ea.len(), eb.len());
    let bad: Vec<String> = ea.iter().zip(&eb).filter(|(x, y)| x != y).map(|(x, y)| format!("  {}:\n    first  {}\n    second {}", x.0, x.1, y.1)).collect();
    assert!(bad.is_empty(), "{what}: the two results differ in\n{}", bad.join("\n"));
}

/// The reports of two runs carry the same numbers at the same steps.
pub fn same_reports(what: &str, a: &[Seen], b: &[Seen]) {
    assert_eq!(a.len(), b.len(), "{what}: {} reports against {}", a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert_eq!(x.numbers(), y.numbers(), "{what}: a progress report differs");
    }
}

fn small(mut s: Setup) -> Setup {
    s.options.threads = 2;
    s
}

/// An empty open box in a 3 m/s wind: no walls at all.
pub fn empty_wind(grid: f64) -> Setup {
    let mut s = Setup::new([-16.0, -16.0, -20.0], [16.0, 16.0, 28.0], grid);
    s.faces = Faces::Wind([0.0, 0.0, 3.0]);
    s.probes.push(Probe { name: "mid".into(), at: [0.5, 0.5, 0.5] });
    small(s)
}

/// A cube in a wind (walls of a body, forces on it).
pub fn cube_wind(grid: f64) -> Setup {
    let mut s = Setup::new([-30.0, -30.0, -36.0], [30.0, 30.0, 60.0], grid);
    s.faces = Faces::Wind([0.0, 0.0, 5.0]);
    s.parts.push(Part { name: "Cube".into(), mesh: testkit::cuboid([-6.0, -6.0, -6.0], [6.0, 6.0, 6.0], 0), thermal: None, watts: 0.0 });
    s.probes.push(Probe { name: "wake".into(), at: [0.5, 0.5, 20.5] });
    small(s)
}

/// A square tube fed at a fixed rate, with gates and an outlet.
pub fn tube(grid: f64) -> Setup {
    let mut s = Setup::new([-7.0, -7.0, 0.0], [7.0, 7.0, 60.0], grid);
    s.faces = Faces::Closed;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(10.0, 10.0, 1.5, -5.0, 65.0), thermal: None, watts: 0.0 });
    let z = [0.0, 0.0, 1.0];
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [10.0, 10.0], layers: 1.0 };
    let rate = 0.05 * 100e-6 * 3600.0;
    s.openings.push(Opening { name: "in".into(), region: rect(0.0), axis: z, kind: OpeningKind::InletRate(rate) });
    s.openings.push(Opening { name: "a".into(), region: rect(40.5), axis: z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "b".into(), region: rect(55.5), axis: z, kind: OpeningKind::Gate });
    s.openings.push(Opening { name: "out".into(), region: rect(60.0), axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "mid".into(), at: [0.5, 0.5, 50.5] });
    small(s)
}

/// A fan that follows its curve, in a duct with a nozzle.
pub fn fan(grid: f64) -> Setup {
    let mut s = scene_fan_duct(grid);
    s.options.min_cells_across = 4.0;
    small(s)
}

/// A chip that releases heat on the floor of a channel; with `gravity` the
/// warm air also rises (a force on every cell).
pub fn heat(grid: f64, gravity: bool) -> Setup {
    let z = [0.0, 0.0, 1.0];
    let mut s = Setup::new([-12.0, -7.0, 0.0], [12.0, 7.0, 40.0], grid);
    s.faces = Faces::Closed;
    s.ambient = 25.0;
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(20.0, 10.0, 1.5, -5.0, 45.0), thermal: None, watts: 0.0 });
    s.parts.push(Part { name: "Chip".into(), mesh: testkit::cuboid([-3.0, -5.5, 12.0], [3.0, -1.0, 18.0], 0), thermal: Some(Solid { k: 5.0, emissivity: 0.3 }), watts: 0.2 });
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [20.0, 10.0], layers: 1.0 };
    s.openings.push(Opening { name: "in".into(), region: rect(0.0), axis: z, kind: OpeningKind::InletSpeed(0.15) });
    s.openings.push(Opening { name: "out".into(), region: rect(40.0), axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "wake".into(), at: [0.5, -3.5, 24.5] });
    if gravity {
        s.gravity = Some([0.0, 9.81, 0.0]);
    }
    small(s)
}

/// The same setup stopped after `steps` steps (in each stage).
pub fn capped(mut s: Setup, steps: usize) -> Setup {
    s.options.max_steps = steps;
    s
}

/// Resident memory of this process, megabytes (asks `ps`).
pub fn resident_mb() -> f64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().expect("ps");
    String::from_utf8_lossy(&out.stdout).trim().parse::<f64>().expect("rss") / 1024.0
}
