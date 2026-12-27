//! The lightening engine (`crates/lighten`) in the terms of the command line. Everything in
//! this file can change a result, so its text is part of the key of stored ones.
//~ (A line marked like this one is left out of it: it changes nothing for a stored result, or
//~ only what `max=` asks for, which is in the key by itself.)

use crate::structure_host::{problem, Job, Unsolved, V3};
use reopenscad_geom::Mesh;
use reopenscad_lighten as li;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Rounds after which the shape so far is kept, to show it growing.
const SNAPSHOTS: [usize; 5] = [5, 10, 20, 35, 60];

/// One `lighten()`, ready to run. Everything is where the state of the setups puts the part.
pub struct LightenJob {
    /// The part as written, with the supports and loads of each setup.
    pub setups: Vec<(String, Job)>,
    pub to: f64,
    pub min: Option<f64>,
    pub max: Option<f64>, //~
    /// Point and normal of each mirror plane.
    pub symmetry: Vec<(V3, V3)>,
    pub overhang: Option<f64>,
    pub grid: Option<f64>,
    pub worst: bool,
    pub keep: Vec<Arc<Mesh>>,
    pub clear: Vec<Arc<Mesh>>,
}

/// The lighter shape and what was measured on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Lightened {
    /// In the coordinates of the part.
    pub mesh: Arc<Mesh>,
    pub grid: f64,
    pub cells: usize,
    pub iterations: usize,
    /// It ended because the shape stopped changing, not at the limit of rounds.
    pub settled: bool,
    /// Share of the volume that is left.
    pub kept: f64,
    /// Thinnest member outside the kept regions, mm, to one grid cell; and what was asked.
    pub thinnest: f64,
    /// Where that is, in the coordinates of the part.
    pub thinnest_at: V3,
    pub asked_min: f64,
    pub thickest: Option<f64>, //~ largest member outside keep(), mm; not in results of before
    pub bodies: usize,
    pub warnings: Vec<String>,
    /// The shape after so many rounds, in the coordinates of the part.
    pub snapshots: Vec<(usize, Arc<Mesh>)>,
    /// Centre of every cell of the original part and how much of it is left, 0 to 255; in the
    /// coordinates of the part.
    pub field: Vec<([f32; 3], u8)>,
}

pub fn id() -> String {
    format!("lighten-{}", env!("REOPENSCAD_LIGHTEN_HASH"))
}

fn engine_problem<'a>(job: &'a LightenJob) -> li::LightenProblem<'a> {
    let first = &job.setups[0].1;
    let base = problem(first, 0);
    let mut p = li::LightenProblem::new(&first.mesh, base.material.clone(), li::Target::Fraction(job.to));
    p.print = base.print.clone();
    p.build_z = first.build_z;
    for (name, j) in &job.setups {
        let s = problem(j, 0);
        p.setups.push(li::Setup { name: name.clone(), supports: s.supports, loads: s.loads, duration: s.duration, weight: 1.0 });
    }
    p.combine = if job.worst { li::Combine::Worst } else { li::Combine::Weighted };
    p.keep = job.keep.iter().map(|m| (**m).clone()).collect();
    p.clear = job.clear.iter().map(|m| (**m).clone()).collect();
    p.min_member = job.min;
    p.max_member = job.max; //~
    p.overhang = job.overhang;
    p.symmetry = job.symmetry.iter().map(|(point, normal)| li::SymPlane { point: *point, normal: *normal }).collect();
    p.grid = job.grid.map_or(reopenscad_structure::GridSize::Auto, reopenscad_structure::GridSize::Size);
    p.snapshots = SNAPSHOTS.to_vec();
    // the finished shape is judged by the checks, under every loads() of the design
    p.verify = false;
    p
}

fn unsolved(e: li::LightenUnknown) -> Unsolved {
    use li::LightenUnknown as U;
    let kind = match &e {
        U::Cancelled => "cancelled",
        U::BadInput(_) => "input",
        U::Solve { .. } => "setup",
        U::TargetUnreachable { .. } => "target",
        U::TooCoarse { .. } => "too coarse",
        U::TooLarge { .. } => "too large",
        U::LoadPathBroken { .. } => "load path",
        U::Shape(_) => "shape",
    };
    Unsolved::new(kind, e.to_string())
}

/// Grid, cells and rough seconds on an idle machine.
pub fn estimate(job: &LightenJob) -> Result<(f64, usize, f64), Unsolved> {
    li::estimate(&engine_problem(job)).map(|e| (e.grid, e.cells, e.seconds)).map_err(unsolved)
}

pub struct LightenControl<'a> {
    pub threads: usize,
    pub budget: usize,
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(li::LightenProgress) + Sync),
    /// Where a run that is stopped leaves off, for the next one to go on from.
    pub checkpoint: Option<PathBuf>,
    pub finish: &'a AtomicBool, //~ makes the shape from the design so far
}

/// The shape where the setups put the part; the caller moves it back.
pub fn run(job: &LightenJob, control: &LightenControl) -> Result<Lightened, Unsolved> {
    let mut p = engine_problem(job);
    p.threads = control.threads;
    p.cell_budget = control.budget;
    p.cancel = Some(control.cancel);
    p.progress = Some(control.progress);
    p.checkpoint = control.checkpoint.clone();
    p.finish = Some(control.finish); //~
    let r = li::lighten(&p).map_err(unsolved)?;
    let mesh = r.mesh.ok_or_else(|| Unsolved::new("shape", "the engine returned no shape"))?;
    let field = r.field.cells().enumerate().map(|(c, (_, d))| (r.field.centre(c).map(|x| x as f32), (d.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
    Ok(Lightened {
        kept: mesh.volume() / job.setups[0].1.mesh.volume(),
        mesh: Arc::new(mesh),
        grid: r.grid,
        cells: r.cells,
        iterations: r.history.len(),
        settled: r.converged,
        thinnest: r.thinnest_generated,
        thinnest_at: r.thinnest_at,
        asked_min: r.min_member,
        thickest: Some(r.thickest).filter(|t| *t > 0.0), //~
        bodies: r.bodies,
        warnings: r.warnings,
        snapshots: r.snapshots.into_iter().map(|(k, m)| (k, Arc::new(m))).collect(),
        field,
    })
}
