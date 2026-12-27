//! The boundary to the airflow engine: what the tool asks of it, what it gets back, and how
//! far each number can be trusted.
//!
//! `Airflow` is the real engine (crates/airflow). It answers `value ± band` with an accuracy
//! class that rests on the openings alone. What it does not look at (a throat inside a duct, a
//! rounded body, a part cut by the box, still warm air, ...) is judged here, and every such
//! judgement only widens a band or turns an answer into "unknown". Tests bring their own
//! engine: [`replace_engine`].

use crate::structure_host::{Unsolved, V3};
use crate::surface::{distance, length, unit};
use reopenscad_airflow::api as af;
pub use af::{gpu_available, Gpu, GpuFail, RanOn};
pub use reopenscad_airflow::viz::{self, Field, Polyline, Quantity, Slice};
use reopenscad_geom::Mesh;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// How far a number can be trusted, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Class {
    Smooth,
    Turbulent,
    Rough,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Class::Smooth => "smooth flow",
            Class::Turbulent => "turbulent",
            Class::Rough => "rough estimate",
        }
    }
}

/// A time mean as the engine gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Val {
    pub value: f64,
    /// Half the engine's band.
    pub band: f64,
    /// Error of the time mean alone.
    pub sem: f64,
    /// How much it swings.
    pub swing: f64,
    pub class: Class,
}

/// A number, or why there is none.
pub type Got = Result<Val, String>;
pub type Got3 = Result<[Val; 3], String>;

#[derive(Clone, Debug, PartialEq)]
pub struct OpeningResult {
    pub name: String,
    /// m3/h along the opening's axis.
    pub rate: Got,
    /// Pa against outside.
    pub pressure: Got,
    /// Pa a fan gives.
    pub rise: Option<Got>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProbeResult {
    pub name: String,
    pub velocity: Got3,
    pub speed: Got,
    pub temperature: Option<Got>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartResult {
    pub name: String,
    /// N.
    pub force: Got3,
    /// Hottest place, C.
    pub temperature: Option<Got>,
}

/// One solved flow setup.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    pub grid: f64,
    pub cells: usize,
    pub air_cells: usize,
    pub steps: usize,
    /// Everything the run watches had stopped drifting; if not, it ended at its cap and each
    /// number says for itself whether it had settled.
    pub settled: bool,
    pub turbulent: bool,
    pub reynolds: f64,
    /// Fewest cells across a named opening; infinite without one.
    pub across: f64,
    /// Fewest cells between walls where the air is fast; infinite in the open.
    pub passage: f64,
    /// Fastest air, m/s.
    pub peak: f64,
    /// Largest change of density, as a share.
    pub squeeze: f64,
    pub openings: Vec<OpeningResult>,
    pub probes: Vec<ProbeResult>,
    pub parts: Vec<PartResult>,
    pub field: Field,
    /// Smoke lines for pictures.
    pub lines: Vec<Polyline>,
    /// Where it was solved, for the person to know: the numbers are the same. `None`: stored
    /// before this was kept.
    pub ran_on: Option<RanOn>,
    /// Why not, or not all of it, on the graphics processor: a plain phrase.
    pub fell_back: Option<String>,
}

/// What the front end knows of a part that the engine does not look at.
#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    pub lo: V3,
    pub hi: V3,
    /// Share of the surface that is curved.
    pub round: f64,
    /// Another part nearer than two cells, if any.
    pub beside: Option<String>,
}

/// One setup, ready to solve.
pub struct Job {
    pub setup: af::Setup,
    pub bodies: Vec<Body>,
    /// Air moves only because it is warm, at least in part.
    pub natural: bool,
    /// Parts that take no heat because their material does not say how.
    pub sealed: bool,
    /// Two parts that conduct touch: they are taken as one piece there.
    pub joined: bool,
    /// The box that smoke lines are drawn in around, in a wind.
    pub target: Option<(V3, V3)>,
}

/// How far a run is.
#[derive(Clone, Debug, Default)]
pub struct Step {
    /// The quick run on a coarse grid that gives the starting flow.
    pub rough: bool,
    pub grid: f64,
    pub cells: usize,
    pub step: usize,
    pub min_steps: usize,
    pub max_steps: usize,
    /// How much what is watched still drifts, as a share; it ends below `TARGET`.
    pub drift: f64,
    /// Seconds in this stage.
    pub seconds: f64,
    pub cells_per_second: f64,
    /// Name, mean and error of what is watched, and whether it has settled.
    pub measures: Vec<(String, f64, f64, bool)>,
    /// Slice and lines of this moment, in the byte forms of `reopenscad_airflow::viz`.
    pub preview: Option<Arc<(Vec<u8>, Vec<u8>)>>,
    pub ran_on: Option<RanOn>,
    pub fell_back: Option<String>,
}

/// Drift at which a run ends, as a share of the value.
pub const TARGET: f64 = 0.02;

pub trait Engine: Send + Sync {
    /// Name and version: part of the key of every stored result.
    fn id(&self) -> String;
    /// Where this job will run, as far as can be told before.
    fn expected(&self, _job: &Job) -> RanOn {
        RanOn::Processor
    }
    /// The name of the graphics processor.
    fn device(&self) -> Option<String> {
        None
    }
    /// `step` returns false to stop; the answer is then `Unsolved` of kind `cancelled`.
    fn solve(&self, job: &Job, step: &mut dyn FnMut(Step) -> bool) -> Result<Solution, Unsolved>;
}

static OTHER: OnceLock<fn() -> Box<dyn Engine>> = OnceLock::new();

/// For tests that link this crate: every later flow asks this engine. No command, option or
/// environment variable of the program leads here, and it says so on stderr.
pub fn replace_engine(make: fn() -> Box<dyn Engine>) {
    let _ = OTHER.set(make);
    eprintln!("WARNING  TEST ENGINE: the airflow solver is replaced by canned answers. No number below is real.");
}

pub fn engine() -> Box<dyn Engine> {
    OTHER.get().map_or_else(|| Box::new(Airflow) as Box<dyn Engine>, |make| make())
}

/// Air at `t` degrees C: density kg/m3 and kinematic viscosity m2/s.
pub fn air(t: f64) -> (f64, f64) {
    let a = reopenscad_airflow::units::Air::at(t);
    (a.rho, a.nu)
}

// ---------- the real engine ----------

pub struct Airflow;

/// Below this the steps are so short that a run takes over five times as long.
const SLOWEST_STEP: f64 = 0.015;

fn class(c: af::Class) -> Class {
    match c {
        af::Class::Smooth => Class::Smooth,
        af::Class::Turbulent => Class::Turbulent,
        af::Class::Rough => Class::Rough,
    }
}

fn got(v: af::Outcome) -> Got {
    v.map(|v| Val { value: v.value, band: v.band, sem: v.sem, swing: v.swing, class: class(v.class) }).map_err(|u| explain(&u).reason)
}

fn got3(v: Result<[af::Value; 3], af::Unknown>) -> Got3 {
    let one = |v: af::Value| Val { value: v.value, band: v.band, sem: v.sem, swing: v.swing, class: class(v.class) };
    v.map(|v| v.map(one)).map_err(|u| explain(&u).reason)
}

fn mm(x: f64) -> String {
    let digits = (2 - x.abs().max(1e-9).log10().floor() as i32).clamp(0, 6) as usize;
    let t = format!("{x:.digits$}");
    if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t }
}

/// The engine's reasons in the words of this language: what is wrong and what to change.
fn explain(u: &af::Unknown) -> Unsolved {
    use af::Unknown::*;
    let at = |p: &V3| crate::report::point(*p);
    match u {
        TooCoarse { what, cells, need, grid, try_grid } => Unsolved::new("too coarse", format!("grid {} mm is too coarse: {what} is {cells:.1} cells wide and needs {}; use grid={} or smaller", mm(*grid), mm(*need), mm(*try_grid))),
        ThinWall { part, thickness, at: p, grid, try_grid } => Unsolved::new("thin wall", format!("the wall of \"{part}\" at {} is {} mm, too thin for grid {} mm; use grid={} or a thicker wall", at(p), mm(*thickness), mm(*grid), mm(*try_grid))),
        // two causes, told apart: a mesh that is not closed (no grid mends it), and a closed
        // one the grid could not sort into inside and outside
        OpenMesh { part, edges: e } => {
            use crate::report::plural;
            let mut what = Vec::new();
            if e.open > 0 {
                what.push(format!("{} of its surface {} to one triangle only (a hole or a tear)", plural(e.open, "edge"), if e.open == 1 { "belongs" } else { "belong" }));
            }
            if e.shared > 0 {
                what.push(format!("{} {} shared by three or more triangles (walls that meet in a line, or bodies that touch along an edge)", plural(e.shared, "edge"), if e.shared == 1 { "is" } else { "are" }));
            }
            let place = if e.open + e.shared == 1 { format!("at {}", at(&e.at)) } else { format!("one at {}, all between {} and {}", at(&e.at), at(&e.lo), at(&e.hi)) };
            Unsolved::new("not closed", format!("\"{part}\" is not a closed solid: {}, {place}. Air would pass through it, and another grid= does not help. Close the surface there: repair an imported mesh or a polyhedron(); let pieces overlap by a little instead of only touching along an edge; or leave the part out of the air with ignore(\"{part}\")", what.join(" and ")))
        }
        OpenSurface { part, links, at: p } => Unsolved::new("not solid", format!("the solver could not tell inside from outside of \"{part}\" near {} at this grid ({}), although its mesh is closed: the grid falls badly on its surface there, the part is not at fault; use a slightly different grid= (5 % smaller)", at(p), if *links == 1 { "1 link between cells".to_string() } else { format!("{links} links between cells") })),
        Blocked { opening } => Unsolved::new("blocked", format!("\"{opening}\" has no air in front of it: it lies in a wall or outside the box of the flow()")),
        NotSettled { what, drift, steps } => Unsolved::new("not settled", format!("not settled: {} still drifts by {:.1} % after {steps} steps. The air keeps swinging or needs longer; a tighter in=, or a larger grid=, gets further in the same time", if what.contains(' ') { what.clone() } else { format!("\"{what}\"") }, 100.0 * drift)),
        Unstable { at: p, .. } => Unsolved::new("unstable", format!("the solver lost its footing{}: use a smaller grid=, or move the sides of the box away from fast air", if p[0].is_finite() { format!(" near {}", at(p)) } else { String::new() })),
        TooFast { speed, expected, at: p } => Unsolved::new("too fast", format!("the air reached {} m/s near {}, far more than the {} m/s the openings lead one to expect: something narrow in the way is not named; put a gate() there", mm(*speed), at(p), mm(*expected))),
        TooLarge { cells, try_grid, .. } => Unsolved::new("too large", format!("{} million cells are too many; use grid={} or a tighter in=", cells / 1_000_000, mm(*try_grid))),
        Cancelled { .. } => Unsolved::new("cancelled", "cancelled"),
        InsideWall { name } => Unsolved::new("inside a wall", format!("probe \"{name}\" lies inside a wall or outside the box of the flow(); move it into the air, a cell or more from any wall")),
        NoSuch { name } => Unsolved::new("no such", format!("the flow() has nothing named \"{name}\"")),
        StillAir { name, .. } => Unsolved::new("still air", format!("the air is still at \"{name}\": it has no direction")),
        NoThermal { name } => Unsolved::new("no conductivity", format!("\"{name}\" takes no heat in this flow(): its material does not say how it conducts (k=, W/(m K))")),
        BadSetup { why } => Unsolved::new("bad setup", why.clone()),
        NoHeatPath { part } => Unsolved::new("no way out for the heat", format!("the heat of \"{part}\" has nowhere to go: it must touch air that leaves the box, or a part whose material has k=")),
        HeatUnsolved { .. } => Unsolved::new("heat not solved", "the temperatures inside the parts were not solved: use another grid="),
        Compressed { swing, .. } => Unsolved::new("squeezed", format!("the solver squeezed the air by {:.0} %, which real air at this speed does not do: a passage is too narrow for this grid; use a smaller grid=", 100.0 * swing)),
        Unvalidated { what, why } => Unsolved::new("not validated", format!("no trusted number for {what}: {why}")),
        OffCurve { fan, flow, lo, hi } => Unsolved::new("off the curve", format!("fan \"{fan}\" would run at {} m3/h, outside its curve ({} to {} m3/h): another fan or the wind drives it", mm(*flow), mm(*lo), mm(*hi))),
        #[allow(unreachable_patterns)]
        other => Unsolved::new("no answer", other.to_string()),
    }
}

impl Engine for Airflow {
    fn id(&self) -> String {
        format!("airflow {}", env!("REOPENSCAD_FLOW_HASH"))
    }

    fn expected(&self, job: &Job) -> RanOn {
        af::expected_path(&job.setup)
    }

    fn device(&self) -> Option<String> {
        gpu_available().ok()
    }

    fn solve(&self, job: &Job, step: &mut dyn FnMut(Step) -> bool) -> Result<Solution, Unsolved> {
        let s = &job.setup;
        let mut tell = |p: &af::Progress| {
            let rough = p.stage == af::Stage::CoarseStart;
            step(Step {
                rough,
                grid: if rough { 2.0 * s.grid } else { s.grid },
                cells: p.cells,
                step: p.step,
                min_steps: p.min_steps,
                max_steps: p.max_steps,
                drift: p.drift,
                seconds: p.seconds,
                cells_per_second: p.cells_per_second,
                measures: p.measures.iter().filter(|m| !m.name.contains(crate::flowing::PLUG)).map(|m| (m.name.clone(), m.mean, m.sem, m.settled)).collect(),
                preview: p.preview.as_ref().map(|v| Arc::new((viz::slice_to_bytes(&v.slice), viz::streamlines_to_bytes(&v.lines)))),
                ran_on: Some(p.ran_on),
                fell_back: p.fell_back.clone(),
            })
        };
        let r = match af::run(s, &mut tell) {
            // shorter time steps squeeze the air less: the engine says how short, tried once
            Err(af::Unknown::Compressed { try_lattice_speed, .. }) if try_lattice_speed >= SLOWEST_STEP => {
                let mut slower = s.clone();
                slower.options.lattice_speed = try_lattice_speed;
                af::run(&slower, &mut tell)
            }
            r => r,
        }
        .map_err(|u| explain(&u))?;
        let hot = !job.setup.parts.iter().all(|p| p.thermal.is_none());
        let lines = smoke(job, &r);
        Ok(Solution {
            grid: s.grid,
            cells: r.info.cells,
            air_cells: r.info.air_cells,
            steps: r.info.steps,
            settled: r.info.settled,
            turbulent: r.info.turbulent,
            reynolds: r.info.reynolds,
            across: r.info.cells_across,
            passage: narrowest(&r.field).min(r.info.passage_cells),
            peak: r.info.peak_speed,
            squeeze: squeeze(&r.field, r.units.pressure()),
            openings: s
                .openings
                .iter()
                .map(|o| OpeningResult { name: o.name.clone(), rate: got(r.flow_rate(&o.name)), pressure: got(r.pressure(&o.name)), rise: matches!(o.kind, af::OpeningKind::Fan(_)).then(|| got(r.fan_pressure(&o.name))) })
                .collect(),
            probes: s.probes.iter().map(|p| ProbeResult { name: p.name.clone(), velocity: got3(r.velocity(&p.name)), speed: got(r.speed(&p.name)), temperature: hot.then(|| got(r.temperature_at(&p.name))) }).collect(),
            parts: s.parts.iter().filter(|p| job.bodies.iter().any(|b| b.name == p.name)).map(|p| PartResult { name: p.name.clone(), force: got3(r.force(&p.name)), temperature: p.thermal.is_some().then(|| got(r.temperature_of(&p.name))) }).collect(),
            field: r.field,
            lines,
            ran_on: Some(r.info.ran_on),
            fell_back: r.info.fell_back,
        })
    }
}

/// The lines a picture shows by default: a wind-tunnel rake in a wind, else lines through the
/// openings and past warm parts.
fn smoke(job: &Job, r: &af::Solution) -> Vec<Polyline> {
    let s = &job.setup;
    let size = (0..3).map(|k| s.hi[k] - s.lo[k]).fold(0.0, f64::max);
    let o = viz::StreamOptions { step_cells: 0.75, max_length: 5.0 * size, max_points: 1500, min_speed: 0.01 * r.info.peak_speed.max(1e-3), both_ways: false };
    let both = viz::StreamOptions { both_ways: true, ..o };
    let mut lines = r.wind_tunnel_lines([13, 9], job.target, 24, &o).unwrap_or_default();
    let mut seeds: Vec<V3> = s.openings.iter().flat_map(|o| across(o, 28)).collect();
    if job.natural {
        for p in s.parts.iter().filter(|p| p.watts > 0.0) {
            let Some((lo, hi)) = p.mesh.bounds() else { continue };
            for k in 0..24 {
                let a = std::f64::consts::TAU * k as f64 / 24.0;
                let reach = |i: usize| 0.5 * (hi[i] - lo[i]) + 2.0 * s.grid;
                seeds.push([0.5 * (lo[0] + hi[0]) + reach(0) * a.cos(), 0.5 * (lo[1] + hi[1]) + reach(1) * a.sin(), 0.5 * (lo[2] + hi[2])]);
            }
        }
    }
    lines.extend(r.field.streamlines(&seeds, &both));
    viz::compact(&lines, 0.1 * s.grid, 120_000)
}

/// Points spread evenly over an opening.
fn across(o: &af::Opening, count: usize) -> Vec<V3> {
    let n = unit(o.axis);
    match &o.region {
        af::Region::Disc { centre, d, hub, .. } => {
            let (a, b) = beside(n);
            // a sunflower: even over the ring
            (0..count)
                .map(|k| {
                    let share = (k as f64 + 0.5) / count as f64;
                    let r = 0.5 * (hub * hub + share * (0.92 * d * 0.92 * d - hub * hub).max(0.0)).sqrt();
                    let t = k as f64 * 2.399_963;
                    [0, 1, 2].map(|i| centre[i] + r * (t.cos() * a[i] + t.sin() * b[i]))
                })
                .collect()
        }
        af::Region::Rect { centre, across, size, .. } => {
            let a = unit(*across);
            let b = [n[1] * a[2] - n[2] * a[1], n[2] * a[0] - n[0] * a[2], n[0] * a[1] - n[1] * a[0]];
            let nx = ((count as f64 * size[0] / size[1]).sqrt().round() as usize).clamp(2, count / 2);
            let ny = (count / nx).max(2);
            (0..nx * ny)
                .map(|k| {
                    let (u, v) = (((k % nx) as f64 + 0.5) / nx as f64 - 0.5, ((k / nx) as f64 + 0.5) / ny as f64 - 0.5);
                    [0, 1, 2].map(|i| centre[i] + u * size[0] * a[i] + v * size[1] * b[i])
                })
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The largest change of density in the finished field, as a share, but for the odd thousandth
/// of the cells. The engine's own number includes the start of the run, which rings.
fn squeeze(f: &Field, unit: f64) -> f64 {
    let mut all: Vec<f32> = f.pressure.iter().filter(|p| p.is_finite()).map(|p| p.abs()).collect();
    all.sort_unstable_by(f32::total_cmp);
    all.get(all.len().saturating_sub(1 + all.len() / 1000)).map_or(0.0, |p| *p as f64 / unit.max(1e-300))
}

/// Two unit vectors square to `n` and to each other.
pub fn beside(n: V3) -> (V3, V3) {
    let least = (0..3).min_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs())).unwrap_or(0);
    let mut e = [0.0; 3];
    e[least] = 1.0;
    let c = |a: V3, b: V3| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let a = unit(c(n, e));
    (a, c(n, a))
}

/// Fewest cells from wall to wall where the air is fast (at least half the fastest mean
/// speed), leaving out the twentieth of those cells that sit in corners. Infinite when fast air
/// is not between walls.
pub fn narrowest(f: &Field) -> f64 {
    let size = |c: usize| {
        let v = f.velocity[c];
        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
    };
    let top = (0..f.velocity.len()).map(size).fold(0.0f32, f32::max);
    if top <= 0.0 {
        return f64::INFINITY;
    }
    let mut widths: Vec<usize> = Vec::new();
    for k in 0..f.n[2] {
        for j in 0..f.n[1] {
            for i in 0..f.n[0] {
                let c = f.at(i, j, k);
                if f.is_solid(c) || size(c) < 0.5 * top {
                    continue;
                }
                let at = [i, j, k];
                let mut least = usize::MAX;
                for a in 0..3 {
                    let mut run = 1;
                    let mut walls = 0;
                    for up in [false, true] {
                        let mut p = at;
                        loop {
                            if if up { p[a] + 1 >= f.n[a] } else { p[a] == 0 } {
                                break;
                            }
                            if up { p[a] += 1 } else { p[a] -= 1 }
                            if f.is_solid(f.at(p[0], p[1], p[2])) {
                                walls += 1;
                                break;
                            }
                            run += 1;
                        }
                    }
                    if walls == 2 {
                        least = least.min(run);
                    }
                }
                widths.push(least);
            }
        }
    }
    if widths.is_empty() {
        return f64::INFINITY;
    }
    widths.sort_unstable();
    match widths[widths.len() / 20] {
        usize::MAX => f64::INFINITY,
        n => n as f64,
    }
}

/// Share of a surface that is curved: made of small flat facets that meet their neighbours at
/// a small angle. A box with rounded edges is mostly flat; a ball is all curved.
pub fn roundness(m: &Mesh) -> f64 {
    let n = m.tris.len();
    let area2 = |i: usize| {
        let [a, b, c] = m.tri(i);
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    };
    let normals: Vec<V3> = (0..n).map(area2).collect();
    let areas: Vec<f64> = normals.iter().map(|x| 0.5 * length(*x)).collect();
    let total: f64 = areas.iter().sum();
    if total <= 0.0 {
        return 0.0;
    }
    let mut edges: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    for (i, t) in m.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i as u32);
        }
    }
    // flat faces: triangles joined across edges without a bend
    let mut root: Vec<u32> = (0..n as u32).collect();
    fn find(root: &mut [u32], mut i: u32) -> u32 {
        while root[i as usize] != i {
            root[i as usize] = root[root[i as usize] as usize];
            i = root[i as usize];
        }
        i
    }
    let mut bends: Vec<(u32, u32)> = Vec::new();
    for pair in edges.values().filter(|p| p.len() == 2) {
        let (a, b) = (pair[0], pair[1]);
        let (na, nb) = (unit(normals[a as usize]), unit(normals[b as usize]));
        let cos = na[0] * nb[0] + na[1] * nb[1] + na[2] * nb[2];
        if cos > 0.999_99 {
            let (x, y) = (find(&mut root, a), find(&mut root, b));
            root[x as usize] = y;
        } else if cos > 0.866 {
            bends.push((a, b));
        }
    }
    let mut face = vec![0.0; n];
    let owner: Vec<u32> = (0..n as u32).map(|i| find(&mut root, i)).collect();
    for i in 0..n {
        face[owner[i] as usize] += areas[i];
    }
    let mut curved = vec![false; n];
    for (a, b) in bends {
        for i in [a, b] {
            let o = owner[i as usize] as usize;
            curved[o] |= face[o] < 0.04 * total;
        }
    }
    (0..n).filter(|i| curved[owner[*i] as usize]).map(|i| areas[i]).sum::<f64>() / total
}

// ---------- how far the numbers can be trusted ----------

/// A number with its whole band.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    pub value: f64,
    pub low: f64,
    pub high: f64,
    pub class: Class,
}

fn round(value: f64, band: f64, class: Class) -> Judged {
    Judged { value, low: value - band, high: value + band, class }
}

/// Below this many cells across, a passage has no answer; below the second only a rough one.
const NO_PASSAGE: f64 = 4.0;
const FULL_PASSAGE: f64 = 8.0;

/// What holds a whole run back, whatever is asked of it.
pub fn whole_run(job: &Job, s: &Solution) -> Option<String> {
    if s.squeeze > 0.1 {
        return Some(format!("the solver squeezed the air by {:.0} %, which real air at this speed does not do: a passage is much narrower than the openings named; put a gate() in it, or use a smaller grid=", 100.0 * s.squeeze));
    }
    if s.passage < NO_PASSAGE {
        return Some(format!("the air passes a gap only {} cells wide; it needs {}: use grid={} or smaller", s.passage, FULL_PASSAGE, mm(s.grid * s.passage / FULL_PASSAGE)));
    }
    for o in &job.setup.openings {
        let r = s.openings.iter().find(|x| x.name == o.name);
        let Some(q) = r.and_then(|r| r.rate.as_ref().ok()) else { continue };
        match &o.kind {
            af::OpeningKind::Fan(points) => {
                let free = points.last().map_or(0.0, |p| p[0]);
                if q.value < -0.02 * free {
                    return Some(format!("the air goes backwards through fan \"{}\" ({:.2} m3/h): its curve says nothing about that", o.name, q.value));
                }
                if q.value > 1.1 * free {
                    return Some(format!("the air goes through fan \"{}\" faster than it can blow freely ({:.1} m3/h against {:.1}): its curve says nothing about that", o.name, q.value, free));
                }
            }
            af::OpeningKind::InletRate(want) if (q.value - want).abs() > 0.1 * want => {
                return Some(format!("\"{}\" should feed {:.2} m3/h, but {:.2} came through: part of it is covered by a wall, or the grid is too coarse for it", o.name, want, q.value));
            }
            _ => {}
        }
    }
    None
}

/// The share of the value that a flow number may be off by, and its class.
fn share(job: &Job, s: &Solution) -> (f64, Class) {
    let across = s.across.min(s.passage);
    let (mut f, mut c) = if s.turbulent || fast(job, s) {
        (0.3, Class::Turbulent)
    } else if across >= 12.0 {
        (0.05, Class::Smooth)
    } else if across >= FULL_PASSAGE {
        (0.1, Class::Smooth)
    } else {
        (0.3, Class::Rough)
    };
    if across < FULL_PASSAGE || walled(job, s).is_some() {
        (f, c) = (f64::max(f, 0.4), Class::Rough);
    }
    if s.squeeze > 0.03 {
        // air that is squeezed by a share is that share off, and its pressure twice
        f += 2.0 * s.squeeze;
    }
    if !across.is_finite() && c == Class::Smooth {
        // in the open there is no width to judge the grid by
        (f, c) = (0.3, Class::Rough);
    }
    if job.natural {
        (f, c) = (f64::max(f, 0.4), Class::Rough);
    }
    (f, c)
}

/// Is the flow fast enough to be turbulent anywhere it matters? The engine asks the widest
/// speed it was told to expect; this asks the speed that came out.
fn fast(job: &Job, s: &Solution) -> bool {
    let nu = air(job.setup.ambient).1;
    let mut width = if s.passage.is_finite() { s.passage * s.grid } else { 0.0 };
    for o in &job.setup.openings {
        width = f64::max(width, match &o.region {
            af::Region::Disc { d, .. } => *d,
            af::Region::Rect { size, .. } => 2.0 * size[0] * size[1] / (size[0] + size[1]),
            _ => 0.0,
        });
        let q = s.openings.iter().find(|x| x.name == o.name).and_then(|x| x.rate.as_ref().ok()).map_or(0.0, |v| v.value.abs()) / 3600.0;
        let (area, wide) = match &o.region {
            af::Region::Disc { d, hub, .. } => (0.785 * (d * d - hub * hub), d - hub),
            af::Region::Rect { size, .. } => (size[0] * size[1], 2.0 * size[0] * size[1] / (size[0] + size[1])),
            _ => continue,
        };
        if q / (area * 1e-6) * wide * 1e-3 / nu > 2000.0 {
            return true;
        }
    }
    if let af::Faces::Wind(w) = job.setup.faces {
        let largest = job.bodies.iter().map(|b| (0..3).map(|k| b.hi[k] - b.lo[k]).fold(0.0, f64::max)).fold(0.0, f64::max);
        return length(w) * largest * 1e-3 / nu > 300.0;
    }
    s.passage.is_finite() && s.peak * s.passage * s.grid * 1e-3 / nu > 2000.0
}

/// Turbulent air between walls. The engine has no model of the thin layer at a wall: it slows
/// about two cells of air there, so the friction reads high and the core runs too fast. In a
/// straight duct 12 cells wide (Re 7400) the pressure drop came out ten times too high and the
/// core 1.9 times too fast. The answer is the share of the core speed that may be missing.
fn walled(job: &Job, s: &Solution) -> Option<f64> {
    if !s.passage.is_finite() || !(s.turbulent || fast(job, s)) {
        return None;
    }
    let core = (1.0 - 4.0 / s.passage.max(4.0)).powi(2);
    Some((1.0 - core).clamp(0.4, 0.8))
}

/// The share of a pressure loss that is left when all of its friction is wrong.
const FRICTION: f64 = 0.1;

/// Towards zero, a loss may be as small as `FRICTION` of what was computed.
fn less_friction(job: &Job, s: &Solution, j: Judged) -> Judged {
    if walled(job, s).is_none() {
        return j;
    }
    let near = FRICTION * j.value;
    Judged { low: j.low.min(near), high: j.high.max(near), ..j }
}

/// Less friction lets a fan blow more, at most as much as it can blow freely.
fn more_flow(job: &Job, s: &Solution) -> f64 {
    if walled(job, s).is_none() {
        return 1.0;
    }
    job.setup
        .openings
        .iter()
        .filter_map(|o| {
            let af::OpeningKind::Fan(points) = &o.kind else { return None };
            let q = s.openings.iter().find(|x| x.name == o.name)?.rate.as_ref().ok()?.value.abs();
            Some((points.last()?[0] / q.max(1e-9)).max(1.0))
        })
        .fold(1.0, f64::max)
}

/// The high end (away from zero) of a rate or a speed, `more` times larger.
fn stretched(j: Judged, more: f64) -> Judged {
    if j.value >= 0.0 { Judged { high: j.high.max(j.value * more), ..j } } else { Judged { low: j.low.min(j.value * more), ..j } }
}

fn widen(job: &Job, s: &Solution, v: &Val, floor: f64) -> Judged {
    let (f, c) = share(job, s);
    round(v.value, v.band.max(f * v.value.abs()).max(3.0 * v.sem).max(floor), c.max(v.class))
}

pub fn rate(job: &Job, s: &Solution, v: &Val) -> Judged {
    stretched(widen(job, s, v, 0.0), more_flow(job, s))
}

pub fn pressure(job: &Job, s: &Solution, v: &Val) -> Judged {
    less_friction(job, s, widen(job, s, v, 0.0))
}

/// Pressure at `a` minus that at `b`: as uncertain as the larger of the two, however close.
pub fn drop_between(job: &Job, s: &Solution, a: &Val, b: &Val) -> Judged {
    let (f, c) = share(job, s);
    let sem = 3.0 * (a.sem + b.sem);
    let v = a.value - b.value;
    less_friction(job, s, round(v, (f * a.value.abs().max(b.value.abs())).max(sem).max(f * v.abs()), c.max(a.class).max(b.class)))
}

pub fn speed(job: &Job, s: &Solution, v: &Val) -> Judged {
    let j = stretched(widen(job, s, v, 0.01 * s.peak), more_flow(job, s));
    let low = j.low.min((1.0 - walled(job, s).unwrap_or(0.0)) * v.value);
    Judged { low: low.max(0.0), ..j }
}

/// Each component as uncertain as the whole speed is.
pub fn velocity(job: &Job, s: &Solution, v: &[Val; 3]) -> [Judged; 3] {
    let (f, c) = share(job, s);
    let f = f.max(walled(job, s).unwrap_or(0.0)).max(more_flow(job, s) - 1.0);
    let size = length(v.map(|x| x.value));
    v.map(|x| round(x.value, (f * size).max(x.band).max(3.0 * x.sem).max(0.01 * s.peak), c.max(x.class)))
}

/// A unit vector and the range of each component within the cone the truth may lie in.
pub fn direction(job: &Job, s: &Solution, v: &[Val; 3]) -> Result<[Judged; 3], String> {
    let mean = v.map(|x| x.value);
    let size = length(mean);
    if size < (0.02 * s.peak).max(1e-3) {
        return Err("the air is still there: it has no direction".into());
    }
    let (_, c) = share(job, s);
    let c = v.iter().fold(c, |c, x| c.max(x.class));
    // est.: how far a mean flow is turned by what this solver leaves out
    let base = match c {
        Class::Smooth => 5.0f64,
        Class::Turbulent => 10.0,
        Class::Rough => 15.0,
    };
    let wander = length(v.map(|x| x.sem)) * 3.0 / size;
    if wander > 0.5 {
        return Err("the air keeps turning there: it has no steady direction".into());
    }
    let cone = base.to_radians() + wander.asin();
    let d = mean.map(|x| x / size);
    Ok(d.map(|x| {
        let t = x.clamp(-1.0, 1.0).acos();
        Judged { value: x, low: (t + cone).min(std::f64::consts::PI).cos(), high: (t - cone).max(0.0).cos(), class: c }
    }))
}

/// The hottest place of a part, or the air at a probe (`part` is `None`), C.
pub fn temperature(job: &Job, s: &Solution, v: &Val, part: Option<&str>) -> Result<Judged, String> {
    let ambient = job.setup.ambient;
    let rise = v.value - ambient;
    let (flow, mut c) = share(job, s);
    let mut high = if s.turbulent || flow >= 0.3 { 0.4 } else if s.across.min(s.passage) >= 16.0 { 0.15 } else { 0.3 };
    if let Some(name) = part {
        let source = job.setup.parts.iter().find(|p| p.name == name).is_some_and(|p| p.watts > 0.0);
        if source && rise < 0.05 {
            return Err(format!("\"{name}\" is heated but stays at the temperature of the air, so its heat has nowhere to go in this calculation: it must touch air, or a part whose material has k="));
        }
        if let Some(b) = job.bodies.iter().find(|b| b.name == name) {
            let least = (0..3).map(|k| b.hi[k] - b.lo[k]).fold(f64::MAX, f64::min) / s.grid;
            // a plate may be thin; what gives off heat needs a surface the grid can see
            let wide = middle((0..3).map(|k| b.hi[k] - b.lo[k]).collect()) / s.grid;
            if source && (wide < 3.0 || least < 1.0) {
                return Err(format!("grid {} mm is too coarse for \"{name}\", which is heated and {} cells across; use grid={} or smaller", mm(s.grid), mm(wide.min(least)), mm(s.grid * (wide / 6.0).min(least / 2.0))));
            }
            if wide < 6.0 || least < 3.0 {
                high = f64::max(high, 0.4);
                c = Class::Rough;
            }
        }
    }
    // what is not counted here all makes the real part cooler: radiation, and walls taken as
    // tight to heat
    let low = if job.natural || job.sealed || walled(job, s).is_some() { f64::max(high, 0.5) } else { high };
    let noise = v.sem * 3.0;
    let size = rise.abs();
    Ok(Judged { value: v.value, low: v.value - (low * size).max(noise).max(0.2), high: v.value + (high * size).max(noise).max(0.2), class: c.max(v.class) })
}

fn middle(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// How uncertain the force of a wind on a part is: a share of the whole force, or why there is
/// no number. `size` is the raw force, N.
pub fn force_share(job: &Job, s: &Solution, part: &str, size: f64) -> Result<(f64, Class), String> {
    let af::Faces::Wind(w) = job.setup.faces else { return Err("forces of the air need wind() in the flow()".into()) };
    let b = job.bodies.iter().find(|b| b.name == part).ok_or_else(|| format!("\"{part}\" is not in the air of this flow()"))?;
    let set = &job.setup;
    if let Some(other) = &b.beside {
        return Err(format!("\"{part}\" touches or nearly touches \"{other}\", and the force on the two cannot be told apart; make them one part for this flow(), or ignore() one of them"));
    }
    let d = unit(w);
    let main = (0..3).max_by(|x, y| d[*x].abs().total_cmp(&d[*y].abs())).unwrap_or(0);
    let across: Vec<usize> = (0..3).filter(|k| *k != main).collect();
    let wide = |k: usize| b.hi[k] - b.lo[k];
    let least = wide(across[0]).min(wide(across[1]));
    let cells = least / s.grid;
    if cells < FULL_PASSAGE - 1e-6 {
        return Err(format!("\"{part}\" is only {} cells across the wind and needs {FULL_PASSAGE}; use grid={} or smaller", mm(cells), mm(least / FULL_PASSAGE)));
    }
    let (front, back) = if d[main] > 0.0 { (b.lo[main] - set.lo[main], set.hi[main] - b.hi[main]) } else { (set.hi[main] - b.hi[main], b.lo[main] - set.lo[main]) };
    let sides = across.iter().map(|k| (b.lo[*k] - set.lo[*k]).min(set.hi[*k] - b.hi[*k])).fold(f64::MAX, f64::min);
    if sides < 2.0 * s.grid || front < 0.75 * least || back < 1.5 * least {
        return Err(format!("the box leaves too little air round \"{part}\" for a force: {} mm in front, {} behind, {} at the sides; leave out in= to have it chosen", mm(front.max(0.0)), mm(back.max(0.0)), mm(sides.max(0.0))));
    }
    let blocked = wide(across[0]) * wide(across[1]) / ((set.hi[across[0]] - set.lo[across[0]]) * (set.hi[across[1]] - set.lo[across[1]]));
    if blocked > 0.12 {
        return Err(format!("\"{part}\" fills {:.0} % of the box across the wind, which makes the force read high; leave out in= or make the box wider (5 % or less)", 100.0 * blocked));
    }
    let re = length(w) * least * 1e-3 / air(set.ambient).1;
    if b.round > 0.25 && re > 300.0 {
        return Err(format!("the force on a rounded shape rests on a layer of air far thinner than a cell, which this solver does not see. The raw number was {} N, and it can be wrong by a factor of two or more", mm(size)));
    }
    let base = if re > 300.0 { 0.3 } else if cells >= 16.0 { 0.15 } else { 0.25 };
    Ok((base + if blocked > 0.05 { 0.1 } else { 0.0 }, Class::Rough))
}

/// The force on a part along a unit vector, or its components: `along` empty asks for the vector.
pub fn force(job: &Job, s: &Solution, part: &str, f: &[Val; 3]) -> Result<[Judged; 3], String> {
    let size = length(f.map(|x| x.value));
    let (share, c) = force_share(job, s, part, size)?;
    Ok(f.map(|x| round(x.value, (share * size).max(x.band).max(3.0 * x.sem), c.max(x.class))))
}

/// The same along one direction.
pub fn force_along(job: &Job, s: &Solution, part: &str, f: &[Val; 3], d: V3) -> Result<Judged, String> {
    let all = force(job, s, part, f)?;
    let v: f64 = (0..3).map(|k| f[k].value * d[k]).sum();
    let band = all.iter().map(|x| 0.5 * (x.high - x.low)).fold(0.0, f64::max);
    Ok(round(v, band, all[0].class))
}

/// The air at a free point, from the stored mean field: mean velocity, and how far the last
/// instant was from it.
pub fn at_point(s: &Solution, p: V3) -> Result<(V3, f64), String> {
    let f = &s.field;
    let Some(c) = f.cell_of(p) else { return Err(format!("{} is outside the box of the flow()", crate::report::point(p))) };
    if !s.settled {
        return Err("the run as a whole did not settle, so the air at a point cannot be told from one moment; put a probe() there, which is followed for itself".into());
    }
    for a in 0..3 {
        for up in [false, true] {
            let mut q = c;
            if if up { q[a] + 1 >= f.n[a] } else { q[a] == 0 } {
                continue;
            }
            if up { q[a] += 1 } else { q[a] -= 1 }
            if f.is_solid(f.at(q[0], q[1], q[2])) || f.is_solid(f.at(c[0], c[1], c[2])) {
                return Err(format!("{} is in a wall or within a cell of one ({} mm), where the speed is not resolved", crate::report::point(p), mm(s.grid)));
            }
        }
    }
    let v = f.velocity_at(p).ok_or_else(|| format!("{} is in a wall", crate::report::point(p)))?;
    let now = f.speed[f.at(c[0], c[1], c[2])] as f64;
    let mean = f.velocity[f.at(c[0], c[1], c[2])].map(|x| x as f64);
    Ok((v, (now - length(mean)).abs()))
}

/// The fastest or slowest mean speed in a box, where it is, and how far that cell's last
/// instant was from it. Cells that touch a wall are left out for the slowest.
pub fn extreme(s: &Solution, within: Option<(V3, V3)>, slowest: bool) -> Result<(f64, V3, f64), String> {
    if !s.settled {
        return Err("the run as a whole did not settle, so its fastest and slowest places are those of one moment; put a probe() where it matters, which is followed for itself".into());
    }
    let f = &s.field;
    let mut best: Option<(f64, V3, f64)> = None;
    for k in 0..f.n[2] {
        for j in 0..f.n[1] {
            for i in 0..f.n[0] {
                let c = f.at(i, j, k);
                if f.is_solid(c) {
                    continue;
                }
                let p = [i, j, k].map(|x| x as f64 + 0.5);
                let p = [0, 1, 2].map(|a| f.origin[a] + p[a] * f.dx);
                if within.is_some_and(|(lo, hi)| (0..3).any(|a| p[a] < lo[a] || p[a] > hi[a])) {
                    continue;
                }
                let v = length(f.velocity[c].map(|x| x as f64));
                if best.is_some_and(|b| if slowest { v >= b.0 } else { v <= b.0 }) {
                    continue;
                }
                if slowest {
                    let at = [i, j, k];
                    let wall = (0..3).any(|a| {
                        [false, true].iter().any(|up| {
                            let mut q = at;
                            if if *up { q[a] + 1 >= f.n[a] } else { q[a] == 0 } {
                                return false;
                            }
                            if *up { q[a] += 1 } else { q[a] -= 1 }
                            f.is_solid(f.at(q[0], q[1], q[2]))
                        })
                    });
                    if wall {
                        continue;
                    }
                }
                best = Some((v, p, (f.speed[c] as f64 - v).abs()));
            }
        }
    }
    best.ok_or_else(|| "there is no air in that box, or only cells that touch a wall".into())
}

/// The band of a speed read from the field.
pub fn field_speed(job: &Job, s: &Solution, v: f64, jitter: f64) -> Judged {
    let c = share(job, s).1;
    speed(job, s, &Val { value: v, band: jitter, sem: 0.0, swing: jitter, class: c })
}

/// `velocity` for a point of the field.
pub fn as_values(v: V3, jitter: f64) -> [Val; 3] {
    v.map(|x| Val { value: x, band: 0.0, sem: jitter / 3.0, swing: jitter, class: Class::Smooth })
}

/// True when two boxes are nearer than `d`.
pub fn near_boxes(a: (V3, V3), b: (V3, V3), d: f64) -> bool {
    let gap = [0, 1, 2].map(|k| (a.0[k] - b.1[k]).max(b.0[k] - a.1[k]).max(0.0));
    distance(gap, [0.0; 3]) < d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(n: [usize; 3], solid: impl Fn([usize; 3]) -> bool, v: [f32; 3]) -> Field {
        let mut f = Field { n, origin: [0.0; 3], dx: 1.0, mean_samples: 1, ..Field::default() };
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    let s = solid([i, j, k]);
                    f.velocity.push(if s { [0.0; 3] } else { v });
                    f.speed.push(if s { f32::NAN } else { length(v.map(|x| x as f64)) as f32 });
                    f.pressure.push(if s { f32::NAN } else { 0.0 });
                }
            }
        }
        f
    }

    #[test]
    fn the_narrowest_passage_is_found_between_walls_only() {
        // a channel 6 cells high, open to the sides
        let f = field([20, 20, 10], |p| p[2] < 2 || p[2] >= 8, [1.0, 0.0, 0.0]);
        assert_eq!(narrowest(&f), 6.0);
        assert_eq!(narrowest(&field([10, 10, 10], |_| false, [1.0, 0.0, 0.0])), f64::INFINITY);
        assert_eq!(narrowest(&field([10, 10, 10], |_| false, [0.0; 3])), f64::INFINITY);
    }

    /// A mesh that is not closed and a grid that could not sort a closed one are two causes:
    /// each is told as what it is, with the place and what to do.
    #[test]
    fn an_open_mesh_and_a_bad_grid_are_told_apart() {
        let open = explain(&af::Unknown::OpenMesh { part: "Duct".into(), edges: af::LooseEdges { open: 12, shared: 0, at: [10.0, 0.0, 5.0], lo: [10.0, -4.0, 1.0], hi: [10.0, 4.0, 9.0] } });
        assert_eq!(open.kind, "not closed");
        assert_eq!(
            open.reason,
            "\"Duct\" is not a closed solid: 12 edges of its surface belong to one triangle only (a hole or a tear), one at [10.0, 0.0, 5.0], all between [10.0, -4.0, 1.0] and [10.0, 4.0, 9.0]. Air would pass through it, and another grid= does not help. Close the surface there: repair an imported mesh or a polyhedron(); let pieces overlap by a little instead of only touching along an edge; or leave the part out of the air with ignore(\"Duct\")"
        );
        let pinched = explain(&af::Unknown::OpenMesh { part: "Duct".into(), edges: af::LooseEdges { open: 0, shared: 1, at: [0.0, 0.0, 11.0], lo: [0.0, 0.0, 8.0], hi: [0.0, 0.0, 14.0] } });
        assert!(pinched.reason.starts_with("\"Duct\" is not a closed solid: 1 edge is shared by three or more triangles (walls that meet in a line, or bodies that touch along an edge), at [0.0, 0.0, 11.0]. "), "{}", pinched.reason);
        let grid = explain(&af::Unknown::OpenSurface { part: "Duct".into(), links: 3, at: [1.0, 2.0, 3.0] });
        assert_eq!(grid.kind, "not solid");
        assert_eq!(grid.reason, "the solver could not tell inside from outside of \"Duct\" near [1.0, 2.0, 3.0] at this grid (3 links between cells), although its mesh is closed: the grid falls badly on its surface there, the part is not at fault; use a slightly different grid= (5 % smaller)");
        assert!(!open.reason.contains("at this grid") && !grid.reason.contains("not a closed solid"));
    }

    #[test]
    fn a_box_is_not_round_and_a_ball_is() {
        let tri = |v: Vec<V3>, t: Vec<[u32; 3]>| Mesh { src: vec![0; t.len()], verts: v, tris: t };
        let cube = tri(
            (0..8).map(|i| [(i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2 & 1) as f64]).collect(),
            vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]],
        );
        assert_eq!(roundness(&cube), 0.0);
        // a ball of 24 by 12 patches
        let (nu, nv) = (24u32, 12u32);
        let mut v = vec![[0.0, 0.0, -1.0], [0.0, 0.0, 1.0]];
        for j in 1..nv {
            for i in 0..nu {
                let (a, b) = (std::f64::consts::TAU * i as f64 / nu as f64, std::f64::consts::PI * j as f64 / nv as f64);
                v.push([b.sin() * a.cos(), b.sin() * a.sin(), -b.cos()]);
            }
        }
        let at = |j: u32, i: u32| 2 + (j - 1) * nu + i % nu;
        let mut t = Vec::new();
        for i in 0..nu {
            t.push([0, at(1, i + 1), at(1, i)]);
            t.push([1, at(nv - 1, i), at(nv - 1, i + 1)]);
            for j in 1..nv - 1 {
                t.push([at(j, i), at(j, i + 1), at(j + 1, i)]);
                t.push([at(j, i + 1), at(j + 1, i + 1), at(j + 1, i)]);
            }
        }
        assert!(roundness(&tri(v, t)) > 0.95);
    }
}
