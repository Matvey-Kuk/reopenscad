//! The boundary to the structural engine: what the tool asks of it, and what it gets back.
//!
//! Everything the rest of the tool knows about solving is in the plain types of this file.
//! `Structure` is the real engine (crates/structure). Swapping it means changing `Structure`
//! and nothing else. Tests bring their own engine: [`replace_engine`].

use reopenscad_geom::Mesh;
use reopenscad_lang::{Lasting, Material};
use reopenscad_structure as st;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

pub type V3 = [f64; 3];

/// A piece of the loaded part's surface, in assembly coordinates.
#[derive(Clone)]
pub enum Place {
    Box { lo: V3, hi: V3 },
    /// Touching this solid (within 0.05 mm).
    On(Arc<Mesh>),
    /// Within `r` mm of any of the points.
    Near { points: Vec<V3>, r: f64 },
}

#[derive(Clone)]
pub enum Hold {
    Fix(Place),
    /// Can push, cannot pull.
    Rest(Place),
    /// The ring between `d` and `head` round `at` is held; `out` points out of the part.
    Seat { at: V3, out: V3, head: f64, d: f64 },
}

#[derive(Clone)]
pub enum Push {
    /// N in total.
    Force(Place, V3),
    /// MPa, square to the surface.
    Pressure(Place, f64),
    /// N mm, no net force.
    Torque(Place, V3),
    /// The part's own weight, -Z.
    Gravity,
}

/// One setup, ready to solve.
pub struct Job {
    pub part: String,
    /// The loaded part where the setup's state puts it.
    pub mesh: Arc<Mesh>,
    /// The direction layers stack in, in the same coordinates.
    pub build_z: V3,
    pub material: Material,
    /// The supports, each with the name errors and reactions use.
    pub holds: Vec<(String, Hold)>,
    pub loads: Vec<(String, Push)>,
    pub lasting: Lasting,
    /// Cell edge in mm; `None` lets the engine choose.
    pub grid: Option<f64>,
    /// Surface points whose movement and stress are wanted.
    pub points: Vec<V3>,
    /// The shape came out of `lighten()`: slits narrower than a cell are joined, not refused.
    pub lightened: bool,
}

/// How a solve is run. None of this changes the answer.
pub struct Control<'a> {
    pub threads: usize,
    /// Most solid cells a grid may have.
    pub budget: usize,
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(&Step) + Sync),
}

#[derive(Clone, Debug)]
pub struct Step {
    pub grid: f64,
    pub cells: usize,
    pub round: usize,
    pub iteration: usize,
    pub residual: f64,
}

/// A value and the range the truth is expected in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Banded {
    pub value: f64,
    pub low: f64,
    pub high: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub name: String,
    /// Force of the support on the part, N, on the finer and on the coarser grid.
    pub force: V3,
    pub coarse: V3,
    /// Where it acts.
    pub at: V3,
}

/// One setup solved on a pair of grids.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    pub grid: f64,
    pub coarse_grid: f64,
    pub cells: usize,
    pub iterations: usize,
    pub rounds: usize,
    /// Bytes at the peak.
    pub memory: usize,
    /// Strength for the load's duration / stress, at the worst judged place.
    pub safety: Banded,
    /// `between layers`, `along layers`, `yield`, `screw seat`, ...
    pub mode: String,
    pub safety_at: V3,
    /// That place is at an inner corner without a radius: its stress has no limit, it grows
    /// with every finer grid.
    pub sharp: bool,
    /// Largest movement, mm.
    pub deflection: Banded,
    pub deflection_at: V3,
    pub reactions: Vec<Reaction>,
    /// Movement of `Job::points` on both grids, same order; NaN where the grid has no answer.
    pub moves: Vec<[f32; 3]>,
    pub coarse_moves: Vec<[f32; 3]>,
    /// Von Mises stress at `Job::points` on both grids, MPa, as solid plastic would carry it;
    /// NaN where it is not judged (next to a support or a load patch).
    pub stress: Vec<f32>,
    pub coarse_stress: Vec<f32>,
    /// Stress / strength for the load's duration at `Job::points` on the finer grid.
    pub usage: Vec<f32>,
    /// The stress at `safety_at`, which may lie between the points or under the surface, and
    /// the same for the coarser grid with its own place.
    pub peak: f64,
    pub coarse_peak: f64,
    pub coarse_safety_at: V3,
    /// Things to know, such as stress next to a mount that is not judged.
    pub notes: Vec<String>,
    /// Things to act on, such as strain near the limit of the model.
    pub warnings: Vec<String>,
}

/// Why there is no solution. `kind` is a stable word for scripts.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsolved {
    pub kind: String,
    pub reason: String,
}

impl Unsolved {
    pub fn new(kind: &str, reason: impl Into<String>) -> Unsolved {
        Unsolved { kind: kind.into(), reason: reason.into() }
    }
}

pub struct Estimate {
    pub grid: f64,
    pub cells: f64,
    pub seconds: f64,
    pub bytes: f64,
    /// A support that can only push: solved many times over.
    pub push_only: bool,
}

pub trait Engine: Sync + Send {
    /// Changes whenever the same job could get another answer. Part of the cache key.
    fn id(&self) -> String;
    /// What a job will cost, before it runs.
    fn estimate(&self, job: &Job) -> Estimate;
    fn solve(&self, job: &Job, control: &Control) -> Result<Solution, Unsolved>;
    /// The grid that settles a close call.
    fn finer(&self, grid: f64) -> f64 {
        st::grid_series(grid, -2)
    }
}

/// Bytes a solve needs per solid cell (measured: 600 to 1010).
pub const BYTES_PER_CELL: f64 = 1000.0;

static OTHER: OnceLock<fn() -> Box<dyn Engine>> = OnceLock::new();

/// For tests that link this crate: every later solve asks this engine. No command, option or
/// environment variable of the program leads here, and it says so on stderr.
pub fn replace_engine(make: fn() -> Box<dyn Engine>) {
    let _ = OTHER.set(make);
    eprintln!("WARNING  TEST ENGINE: the solver is replaced by canned answers. No strength or movement below is real.");
}

/// The engine a command uses.
pub fn engine() -> Box<dyn Engine> {
    OTHER.get().map_or_else(|| Box::new(Structure) as Box<dyn Engine>, |make| make())
}

// ---------- the real engine ----------

pub struct Structure;

fn region(p: &Place) -> st::Region {
    match p {
        Place::Box { lo, hi } => st::Region::Box { lo: *lo, hi: *hi },
        Place::On(m) => st::Region::On { mesh: (**m).clone(), d: 0.05 },
        Place::Near { points, r } => st::Region::Near { points: points.clone(), d: *r },
    }
}

/// The material's numbers in the engine's terms.
fn material(m: &Material) -> (st::Material, Option<st::Print>) {
    let numbers = st::Material {
        name: m.name.clone(),
        // a plastic without layers is still a plastic: it creeps
        printed: !m.metal,
        e_xy: m.e,
        e_z: m.e_z,
        nu: m.nu,
        g_z: m.g_z,
        s_xy: m.s,
        s_z: m.s_z,
        s_sz: m.s_sz,
        density: m.density,
        fatigue: m.fatigue.map(|f| f * m.s),
        flexible: m.flexible,
        max_temp_c: m.max_temp.unwrap_or(f64::INFINITY),
    };
    let print = match &m.print {
        _ if m.metal || numbers.is_resin() => None,
        None => Some(st::Print::new(1, 100.0)),
        Some(p) => {
            let mut q = st::Print::new(p.walls, p.infill);
            q.line_width = p.line;
            q.layer_height = p.layer;
            q.top_layers = p.top;
            q.bottom_layers = p.bottom;
            q.pattern = match p.pattern.as_str() {
                "gyroid" => st::Pattern::Gyroid,
                "cubic" => st::Pattern::Cubic,
                _ => st::Pattern::Other,
            };
            Some(q)
        }
    };
    (numbers, print)
}

fn unsolved(e: st::Unknown, part: &str, volume: f64, budget: usize) -> Unsolved {
    use st::Unknown as U;
    let grid = |g: f64| reopenscad_lang::fmt_num(g);
    let text = e.to_string();
    match e {
        U::Cancelled => Unsolved::new("cancelled", text),
        U::NotHeld { reason } => Unsolved::new("not held", format!("\"{part}\" is not held: {reason}")),
        U::EmptyRegion { name } => Unsolved::new("no surface", format!("{name} selects no surface of \"{part}\" that the solver can hold or push")),
        U::RegionLostAtGrid { name, grid: g } => Unsolved::new("too coarse", format!("too coarse: {name} is smaller than grid {} mm can see (try a smaller $grid, or a larger surface)", grid(g))),
        U::TooCoarse { at, wall, cells, grid: g, try_grid } => {
            let hint = match try_grid {
                Some(t) if volume / t.powi(3) <= budget as f64 => format!(" (try $grid={})", grid(t)),
                Some(t) => format!(" (it needs a grid of {} mm, which is over the cell limit: make the wall thicker)", grid(t)),
                None => " (a grid fine enough is over the cell limit: solve a smaller part, or simplify it)".to_string(),
            };
            Unsolved::new("too coarse", format!("too coarse: the wall at {} is {} mm, {cells:.1} cells at grid {} mm{hint}", crate::report::point(at), crate::report::mm(wall), grid(g)))
        }
        U::TooLarge { cells, budget, grid: g } => Unsolved::new("too large", format!("grid {} mm needs about {cells} cells, over the limit of {budget} (use a larger $grid)", grid(g))),
        U::NotConverged { .. } => Unsolved::new("not converged", text),
        U::RestNotSettled { .. } => Unsolved::new("not settled", text),
        U::OutsideValidRange { .. } => Unsolved::new("outside valid range", format!("{text} in \"{part}\"")),
        U::NoFatigueNumber { material } => Unsolved::new("no fatigue number", format!("no fatigue strength is known for \"{material}\" under a cyclic load: give material(..., fatigue=)")),
        U::NotJudged { .. } => Unsolved::new("not judged", text),
        U::GapNotResolved { .. } => Unsolved::new("too coarse", text),
        U::Disconnected { .. } => Unsolved::new("too coarse", text.replace("try a smaller grid", "try a smaller $grid")),
        _ => Unsolved::new("engine", text.replace("try grid ", "try $grid=")),
    }
}

/// Movements: the band is the difference between the two grids, at least 7 % of the value.
pub fn movement_band(fine: f64, coarse: f64) -> f64 {
    (st::report::DEFLECTION_K * (fine - coarse).abs()).max(st::report::DEFLECTION_FLOOR * fine.abs())
}

/// Peak stress: the engine's rule for safety, put on the stress itself. `ratio` is between
/// the two cell sizes; `moved` when the worst place is not the same on both grids.
pub fn stress_band(fine: f64, coarse: f64, ratio: f64, moved: bool) -> f64 {
    let floor = if moved { st::report::STRESS_MOVED } else { st::report::STRESS_FLOOR };
    ((fine - coarse).abs() / (ratio - 1.0).clamp(0.05, 1.0)).max(floor * fine.abs())
}

/// An inner corner without a radius (faces that meet at more than 30 degrees) within `r`.
pub fn sharp_corner(mesh: &Mesh, at: V3, r: f64) -> bool {
    st::sharp_inner_corner(mesh, at, r)
}

pub(crate) fn problem<'a>(job: &'a Job, threads: usize) -> st::Problem<'a> {
    let (material, print) = material(&job.material);
    let mut p = st::Problem::new(&job.mesh, material);
    p.print = print;
    p.build_z = job.build_z;
    p.narrow_gaps_ok = job.lightened;
    p.duration = match job.lasting {
        Lasting::Short => st::Duration::Short,
        Lasting::Sustained => st::Duration::Sustained,
        Lasting::Cyclic => st::Duration::Cyclic,
    };
    p.threads = threads;
    for (name, h) in &job.holds {
        p = match h {
            Hold::Fix(w) => p.fix(name, region(w)),
            Hold::Rest(w) => p.rest(name, region(w)),
            Hold::Seat { at, out, head, d } => p.screw(name, vec![st::Seat { at: *at, out: *out }], *head, *d, None),
        };
    }
    for (name, l) in &job.loads {
        p = match l {
            Push::Force(w, f) => p.force(name, region(w), *f),
            Push::Pressure(w, mpa) => p.pressure(name, region(w), *mpa),
            Push::Torque(w, m) => p.torque(name, region(w), *m),
            Push::Gravity => p.gravity([0.0, 0.0, -reopenscad_lang::GRAVITY]),
        };
    }
    p
}

impl Engine for Structure {
    fn id(&self) -> String {
        format!("structure-{}", env!("REOPENSCAD_SOLVER_HASH"))
    }

    fn estimate(&self, job: &Job) -> Estimate {
        let volume = job.mesh.volume().abs().max(1e-9);
        let grid = job.grid.unwrap_or_else(|| st::grid_series((volume / st::report::AUTO_CELLS).cbrt(), 0));
        let e = st::estimate(&problem(job, 0), grid);
        // the engine counts one solve on an idle machine. With the second grid, the surface
        // and other work on the machine, five designs took 4 to 8 times as long
        Estimate { grid, cells: e.cells as f64, seconds: 5.0 * e.seconds, bytes: e.bytes as f64, push_only: e.push_only }
    }

    fn solve(&self, job: &Job, control: &Control) -> Result<Solution, Unsolved> {
        let mut p = problem(job, control.threads);
        // decisions are made by the checks, so the engine must not refine on its own
        p.safety_factor = 1e-12;
        p.grid = job.grid.map_or(st::GridSize::Auto, st::GridSize::Size);
        p.cell_budget = control.budget;
        let step = |s: st::Progress| (control.progress)(&Step { grid: s.grid, cells: s.solid_cells, round: s.round, iteration: s.iteration, residual: s.residual });
        p.progress = Some(&step);
        p.cancel = Some(control.cancel);
        let r = st::analyse(&p, &[]).map_err(|e| unsolved(e, &job.part, job.mesh.volume(), control.budget))?;
        let (fine, coarse) = (&r.solved, &r.coarse);
        // both solves have the same supports; a force without its pair would have no band
        let reactions = fine
            .reactions
            .iter()
            .map(|x| {
                let y = coarse.reactions.iter().find(|y| y.name == x.name).ok_or_else(|| Unsolved::new("engine", format!("{} has a force on one of the two grids only", x.name)))?;
                Ok(Reaction { name: x.name.clone(), force: x.force, coarse: y.force, at: x.at })
            })
            .collect::<Result<Vec<_>, Unsolved>>()?;
        let moved = |s: &st::Solved| -> Vec<[f32; 3]> { job.points.iter().map(|q| s.displacement_at(*q).map_or([f32::NAN; 3], |u| u.map(|x| x as f32))).collect() };
        let judged = |s: &st::Solved, q: V3| s.stress_at(q).filter(|x| !x.in_mount_zone);
        let stress = |s: &st::Solved| -> Vec<f32> { job.points.iter().map(|q| judged(s, *q).map_or(f32::NAN, |x| x.von_mises as f32)).collect() };
        let peak = |s: &st::Solved| judged(s, s.safety_at).map_or(f64::NAN, |x| x.von_mises);
        let band = |b: &st::Banded| Banded { value: b.value, low: b.lo, high: b.hi };
        Ok(Solution {
            grid: r.grid,
            coarse_grid: r.coarse_grid,
            cells: fine.solid_cells,
            iterations: fine.stats.iterations,
            rounds: fine.stats.rounds,
            memory: fine.stats.bytes,
            safety: band(&r.safety),
            // without layers there is nothing to be along
            mode: if job.material.print.is_none() && r.mode == st::Mode::AlongLayers { "yield".to_string() } else { r.mode.name().to_string() },
            safety_at: r.safety_at,
            sharp: fine.safety_at_sharp_corner && r.mode != st::Mode::ScrewSeat,
            deflection: band(&r.deflection),
            deflection_at: fine.max_deflection_at,
            reactions,
            moves: moved(fine),
            coarse_moves: moved(coarse),
            stress: stress(fine),
            coarse_stress: stress(coarse),
            usage: job.points.iter().map(|q| judged(fine, *q).map_or(f32::NAN, |x| (1.0 / x.safety) as f32)).collect(),
            peak: peak(fine),
            coarse_peak: peak(coarse),
            coarse_safety_at: coarse.safety_at,
            notes: r.notes.iter().filter(|n| !fine.warnings.contains(n)).cloned().collect(),
            warnings: fine.warnings.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    /// The language prints the table and the engine carries its own copy: they must agree.
    #[test]
    fn the_language_and_the_engine_hold_the_same_materials() {
        let mut seen = 0;
        for r in reopenscad_lang::materials::TABLE {
            let name = if r.dry { format!("{}-DRY", r.name) } else { r.name.to_string() };
            let e = reopenscad_structure::Material::builtin(&name).unwrap_or_else(|| panic!("the engine has no {name}"));
            assert_eq!((e.printed, e.flexible, e.e_xy, e.e_z, e.nu, e.s_xy, e.s_z, e.density), (!r.metal, r.flexible, r.e, r.e_z, r.nu, r.s, r.s_z, r.density), "{name}");
            assert_eq!(e.fatigue, r.fatigue, "{name}");
            assert_eq!(e.is_resin(), r.resin, "{name}");
            assert_eq!(r.resin.then_some(e.max_temp_c), if r.resin { r.max_temp } else { None }, "{name}");
            if let Some(g) = r.g_z {
                assert_eq!(e.g_z, g, "{name}");
            }
            seen += 1;
        }
        assert_eq!(seen, reopenscad_structure::Material::names().len() + reopenscad_structure::Material::resin_names().len());
    }
}
