//! Lightening a part: remove the material its loads do not need, inside an
//! envelope, and return a smooth closed shape.
pub mod field;
mod mma;
pub mod shape;

use field::{backward, by_layer, forward, smooth, Chain, Grid, Kind, NONE};
use reopenscad_geom::{boolean, Mesh, Op};
use reopenscad_solve::par::Par;
use reopenscad_structure::engine::{solve_design_with, DesignAnswer, DesignStep};
use reopenscad_structure::voxel::{depths, dominant_axes, frame_for, local_thickness, voxelise, Frame, DEPTH_CAP};
use reopenscad_structure::{analyse, Duration, GridSize, Load, Material, Print, Problem, Report, Support, Unknown};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Instant;

pub use shape::Cleaned;

type V3 = [f64; 3];

/// One set of supports and loads the lightened part must carry.
#[derive(Clone, Debug)]
pub struct Setup {
    pub name: String,
    pub supports: Vec<Support>,
    pub loads: Vec<Load>,
    pub duration: Duration,
    /// Weight of this setup's flexibility in the sum (`Combine::Weighted`).
    pub weight: f64,
}

/// How several setups count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Combine {
    /// Smallest weighted sum of the setups' flexibility (work of the loads).
    Weighted,
    /// Smallest flexibility of the worst setup (a smooth maximum, power 8).
    Worst,
}

/// How much to keep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// This share of the envelope's volume, 0 to 1.
    Fraction(f64),
    /// At most this mass in grams. Counted as solid material: the printed
    /// part, with infill, comes out lighter; its real mass is in the report.
    Mass(f64),
}

/// A mirror plane, in assembly coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SymPlane {
    pub point: V3,
    pub normal: V3,
}

/// What a running job reports.
#[derive(Clone, Copy, Debug)]
pub struct LightenProgress {
    /// "envelope", "optimise", "shape", "verify".
    pub stage: &'static str,
    pub iteration: usize,
    pub of: usize,
    /// Share of the envelope kept by the current field.
    pub kept: f64,
    /// The objective now, and its relative change since the last iteration.
    pub compliance: f64,
    pub compliance_change: f64,
    /// Largest change of a design variable in the last update.
    pub change: f64,
}

/// Everything about one lightening job.
pub struct LightenProblem<'a> {
    /// The part as written: nothing is kept outside it.
    pub envelope: &'a Mesh,
    pub material: Material,
    /// Needed for printed materials.
    pub print: Option<Print>,
    /// The direction layers stack in, assembly coordinates.
    pub build_z: V3,
    pub setups: Vec<Setup>,
    pub combine: Combine,
    /// Shapes that stay solid.
    pub keep: Vec<Mesh>,
    /// Shapes that stay empty.
    pub clear: Vec<Mesh>,
    pub target: Target,
    /// Thinnest member, mm. None: two wall stacks (2 x walls x line width)
    /// for prints, four cells for metals.
    pub min_member: Option<f64>,
    /// Thickest member, mm: round struts up to this size, and no plates or
    /// walls at all, so that the material goes into many struts instead of
    /// a few shells. At least twice `min_member`. It works as a limit on how
    /// full any neighbourhood may be (0.15 of it at twice `min_member`, less
    /// for a larger size), so the share of the blank that is kept must be
    /// under that. None: no limit.
    pub max_member: Option<f64>,
    /// The search holds down the highest stress over strength as well as
    /// the flexibility, with the strength of a printed plastic as the
    /// strength check judges it: lower across the layers and in shear
    /// between them than along them. Members then line up with the layers
    /// where the loads allow, and what must cross them comes out thicker.
    /// Costs one more solve per setup and round. No effect on a material
    /// without layers. Default false: on the cases measured (a lamp arm in
    /// three print poses at three mass targets, a crank arm) the finished
    /// part's safety came out the same within the scatter between runs, at
    /// twice the time.
    pub layers: bool,
    /// Steepest allowed overhang, degrees from the horizontal, for a shape
    /// that prints without supports. None: no rule.
    pub overhang: Option<f64>,
    pub symmetry: Vec<SymPlane>,
    /// Keep every supported and loaded surface solid, `min_member` deep (default true).
    pub keep_mounts: bool,
    pub grid: GridSize,
    /// Most cells of the envelope.
    pub cell_budget: usize,
    /// 0 = all hardware threads. The result does not depend on it.
    pub threads: usize,
    /// Design iterations after which the shape so far is also extracted
    /// (into `LightenResult::snapshots`), to show the form growing.
    pub snapshots: Vec<usize>,
    /// Solve every setup again on the finished part (default true). With
    /// false `LightenResult::verified` is empty: for callers that analyse the part themselves.
    pub verify: bool,
    /// Most design iterations.
    pub max_iterations: usize,
    /// Most triangles of the extracted surface.
    pub triangle_budget: usize,
    /// Only the density field: no shape, no verification.
    pub suggest: bool,
    /// Required safety in the verification of the finished shape.
    pub safety_factor: f64,
    pub progress: Option<&'a (dyn Fn(LightenProgress) + Sync)>,
    /// Set to true from any thread to stop: the result is `Cancelled`.
    pub cancel: Option<&'a AtomicBool>,
    /// Set to true from any thread to stop designing after the round that
    /// is running and make the part from the design so far (unlike `cancel`,
    /// which gives no result). The result carries a warning naming the round.
    pub finish: Option<&'a AtomicBool>,
    /// A file to save the state in every few iterations and when cancelled.
    /// If it holds the state of this same job, the run continues from it.
    pub checkpoint: Option<PathBuf>,
}

impl<'a> LightenProblem<'a> {
    pub fn new(envelope: &'a Mesh, material: Material, target: Target) -> LightenProblem<'a> {
        LightenProblem {
            envelope,
            material,
            print: None,
            build_z: [0.0, 0.0, 1.0],
            setups: Vec::new(),
            combine: Combine::Weighted,
            keep: Vec::new(),
            clear: Vec::new(),
            target,
            min_member: None,
            max_member: None,
            layers: false,
            overhang: None,
            symmetry: Vec::new(),
            keep_mounts: true,
            grid: GridSize::Auto,
            cell_budget: 2_000_000,
            threads: 0,
            snapshots: Vec::new(),
            verify: true,
            max_iterations: 100,
            triangle_budget: 1_000_000,
            suggest: false,
            safety_factor: 2.0,
            progress: None,
            cancel: None,
            finish: None,
            checkpoint: None,
        }
    }

    /// Adds a setup taken from a structural problem's supports and loads.
    pub fn setup(mut self, name: &str, supports: Vec<Support>, loads: Vec<Load>) -> Self {
        self.setups.push(Setup { name: name.into(), supports, loads, duration: Duration::Short, weight: 1.0 });
        self
    }
}

/// Why there is no result.
#[derive(Clone, Debug, PartialEq)]
pub enum LightenUnknown {
    BadInput(String),
    /// A structural solve failed; `reason` says what to change.
    Solve { setup: String, reason: Unknown },
    /// The target is below what must be kept anyway.
    TargetUnreachable { target: f64, least: f64 },
    /// The thinnest member is under three cells at this grid.
    TooCoarse { min_member: f64, grid: f64, try_grid: f64 },
    /// More cells than the budget.
    TooLarge { cells: usize, budget: usize, grid: f64 },
    /// At the target, supports and loads are no longer joined by material.
    LoadPathBroken { pieces: usize, kept: f64 },
    /// The surface or the kernel's booleans did not give a valid solid.
    Shape(String),
    Cancelled,
}

impl std::fmt::Display for LightenUnknown {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            LightenUnknown::BadInput(s) => write!(f, "{s}"),
            LightenUnknown::Solve { setup, reason } => write!(f, "setup \"{setup}\": {reason}"),
            LightenUnknown::TargetUnreachable { target, least } => write!(
                f,
                "target unreachable: {:.1} % of the envelope asked, but supports, loads and keep shapes alone are {:.1} %; raise the target or shrink the keep shapes",
                100.0 * target,
                100.0 * least
            ),
            LightenUnknown::TooCoarse { min_member, grid, try_grid } => {
                write!(f, "too coarse: the thinnest member of {min_member} mm is under 3 cells at grid {grid} mm (try grid {try_grid}, or a larger member)")
            }
            LightenUnknown::TooLarge { cells, budget, grid } => write!(f, "too large: about {cells} cells at grid {grid} mm, the budget is {budget}; use a larger grid or a thicker thinnest member"),
            LightenUnknown::LoadPathBroken { pieces, kept } => write!(
                f,
                "load path broken: keeping {:.1} % leaves supports and loads in {pieces} separate pieces; raise the target, or check that every load can reach a support through the envelope",
                100.0 * kept
            ),
            LightenUnknown::Shape(s) => write!(f, "no valid shape: {s}"),
            LightenUnknown::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for LightenUnknown {}

/// One design iteration.
#[derive(Clone, Debug, PartialEq)]
pub struct Iteration {
    pub iteration: usize,
    /// Sharpness of the threshold.
    pub beta: f64,
    /// Share of the envelope kept by the printed-density field.
    pub kept: f64,
    /// Work of the loads per setup, N mm.
    pub compliance: Vec<f64>,
    /// The objective (weighted sum or smooth maximum).
    pub objective: f64,
    /// Largest change of a design variable in the update that followed.
    pub change: f64,
    /// Solver iterations of this iteration, all setups.
    pub solver_iterations: usize,
    /// Share of the free cells between 0.1 and 0.9.
    pub grey: f64,
}

/// The density field on the grid.
pub struct DensityField {
    grid: Grid,
    rho: Vec<f32>,
}

impl DensityField {
    pub fn frame(&self) -> &Frame {
        &self.grid.frame
    }
    /// Grid position and density (0 to 1) of every envelope cell.
    pub fn cells(&self) -> impl Iterator<Item = ([u32; 3], f32)> + '_ {
        self.grid.ijk.iter().copied().zip(self.rho.iter().copied())
    }
    /// Centre of cell number `c` in assembly coordinates.
    pub fn centre(&self, c: usize) -> V3 {
        self.grid.centre(c)
    }
    /// Density at a point; None outside the envelope's cells.
    pub fn sample(&self, p: V3) -> Option<f32> {
        self.grid.cell_of(p).map(|c| self.rho[c])
    }
    /// Share of the envelope kept among the cells whose centres lie in the
    /// box; None if no cell does.
    pub fn kept_in(&self, lo: V3, hi: V3) -> Option<f64> {
        let (mut kept, mut all) = (0.0, 0.0);
        for c in 0..self.rho.len() {
            let p = self.grid.centre(c);
            if (0..3).all(|a| p[a] >= lo[a] && p[a] <= hi[a]) {
                kept += self.grid.fill[c] as f64 * self.rho[c] as f64;
                all += self.grid.fill[c] as f64;
            }
        }
        (all > 0.0).then(|| kept / all)
    }
    /// Share of the whole envelope kept.
    pub fn kept(&self) -> f64 {
        let all: f64 = self.grid.fill.iter().map(|x| *x as f64).sum();
        (0..self.rho.len()).map(|c| self.grid.fill[c] as f64 * self.rho[c] as f64).sum::<f64>() / all
    }
    /// Bits of the field, for comparing runs.
    pub fn fingerprint(&self) -> u64 {
        fnv(self.rho.iter().map(|x| x.to_bits() as u64))
    }
}

/// The verification of the finished shape under one setup.
pub struct Verified {
    pub setup: String,
    /// The structural analysis of the finished shape, with the real print
    /// settings; or why it gave no answer.
    pub report: Result<Report, Unknown>,
}

/// Seconds spent.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times {
    pub optimise_s: f64,
    pub shape_s: f64,
    pub verify_s: f64,
}

pub struct LightenResult {
    /// The finished part: (surface inside the envelope) with the keep shapes
    /// added and the clear shapes removed. None in suggest mode.
    pub mesh: Option<Mesh>,
    /// The raw closed surface of the field, reaching up to two cells out of
    /// the envelope. None in suggest mode.
    pub surface: Option<Mesh>,
    pub field: DensityField,
    pub history: Vec<Iteration>,
    /// Stopped because the design settled (true) or at the iteration limit.
    pub converged: bool,
    /// Grid used, mm, and its cells.
    pub grid: f64,
    pub cells: usize,
    /// Thinnest member asked for, mm.
    pub min_member: f64,
    /// Work of the loads on the solid envelope and on the final field, per setup, N mm.
    pub envelope_compliance: Vec<f64>,
    pub compliance: Vec<f64>,
    /// The same for the thinned copy of the shape that the design loop loads (the history's numbers).
    pub thinned_compliance: Vec<f64>,
    /// Volume of the envelope and of the finished part, mm3 (0 in suggest mode).
    pub envelope_volume: f64,
    pub volume: f64,
    /// What the clean-up on the grid did.
    pub cleaned: Cleaned,
    /// Closed pieces of the finished part (1 is right).
    pub bodies: usize,
    /// Thinnest place of the finished part by the local-thickness field, mm
    /// (plus or minus one cell), and the value 5 % of the cells are under.
    pub thinnest: f64,
    pub thin_5pct: f64,
    /// The thickest generated member, mm: the diameter of the largest ball that fits into the part outside the drawn keep shapes, to one cell.
    pub thickest: f64,
    /// Thinnest place outside the kept regions, mm (plus or minus one cell):
    /// kept regions are the caller's own geometry.
    pub thinnest_generated: f64,
    /// Where the thinnest wall is, on the part's surface (assembly coordinates).
    pub thinnest_at: V3,
    /// Area hanging flatter than the overhang angle (45 if none was given), and the whole area, mm2.
    pub overhang_area: (f64, f64),
    pub verified: Vec<Verified>,
    /// The shapes at the iterations asked for in `LightenProblem::snapshots`:
    /// the field's surface cut to the envelope, without clean-up of thin members.
    pub snapshots: Vec<(usize, Mesh)>,
    pub warnings: Vec<String>,
    /// Memory held while optimising, bytes: the solvers' own count plus this crate's arrays.
    pub bytes: usize,
    pub times: Times,
}

/// Stiffness of an empty cell against a solid one.
pub const EMPTY: f64 = 1e-6;
/// Stiffness of a cell is its density to this power; the power starts at 1 and
/// reaches this value at design iteration `PENALTY_RAMP`.
const PENALTY: f64 = 3.0;
const PENALTY_RAMP: usize = 12;
/// The threshold is made sharper only when no solve of the last round took
/// more than this many iterations, or the solves have stopped getting
/// easier, or after `PATIENCE` more rounds.
const CALM_SOLVE: usize = 40;
const PATIENCE: usize = 30;
/// Stiffness of an empty cell at the start of the design loop.
const EMPTY_START: f64 = 1e-3;
/// Thickest member: the most of the neighbourhood of a cell that may be
/// solid when no thickest member is asked (the rule is then off; see where
/// the neighbourhood and the share are worked out from the two sizes).
const MAX_FULL: f64 = 0.5;
/// The power of the mean that stands for the fullest neighbourhood.
const MAX_POWER: f64 = 12.0;
/// Strength in the search (`LightenProblem::layers`): the power of the mean
/// that stands for the highest stress over strength, the power of the
/// density that solid stress is multiplied by, and what the strength term
/// weighs against flexibility (each scaled to its largest slope). (A weight
/// that rose until the design grid showed the safety asked for wrecked the
/// design: that grid reads half the safety the finished part is judged to have.)
const STRESS_POWER: f64 = 8.0;
const STRESS_GREY: f64 = 0.5;
const STRESS_WEIGHT: f64 = 1.0;
/// Empty cells are left out of the solves once empty space is this soft or softer.
const LEAVE_OUT_UNDER: f64 = 1.5e-5;
/// Solver iterations one solve of the design loop may take; one that runs out is used as it is.
const LOOP_CAP: usize = 150;
const BETA_MAX: f64 = 16.0;
/// Solver tolerance while the threshold is still being sharpened.
const LOOSE: f64 = 1e-3;
/// Threshold of the thinned copy that carries the loads in the design loop.
const THIN: f64 = 0.75;
const MOVE: f64 = 0.2;

fn fnv(it: impl Iterator<Item = u64>) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for v in it {
        for b in v.to_le_bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// The largest size of the series 1, 1.25, 1.6, 2, 2.5, 3.2, 4, 5, 6.3, 8 (x 10^k) not above `x`.
fn series_at_most(x: f64) -> f64 {
    const S: [f64; 10] = [1.0, 1.25, 1.6, 2.0, 2.5, 3.2, 4.0, 5.0, 6.3, 8.0];
    let k = x.log10().floor();
    let base = 10f64.powf(k);
    let mut best = base;
    for s in S {
        if s * base <= x * (1.0 + 1e-12) {
            best = s * base;
        }
    }
    best
}

/// Grid axes with the layers along one of them.
fn axes_for(m: &Mesh, build_z: V3) -> [[f64; 3]; 3] {
    let d = dominant_axes(m);
    let l = (build_z[0] * build_z[0] + build_z[1] * build_z[1] + build_z[2] * build_z[2]).sqrt();
    let z = [build_z[0] / l, build_z[1] / l, build_z[2] / l];
    let col = |a: usize| [d[0][a], d[1][a], d[2][a]];
    let dot = |p: V3, q: V3| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
    if (0..3).any(|a| dot(col(a), z).abs() > 1.0 - 1e-9) {
        return d;
    }
    // The dominant direction least along the layers' normal, made square to it.
    let mut a = 0;
    for k in 1..3 {
        if dot(col(k), z).abs() < dot(col(a), z).abs() {
            a = k;
        }
    }
    let c = col(a);
    let t = dot(c, z);
    let mut x = [c[0] - t * z[0], c[1] - t * z[1], c[2] - t * z[2]];
    let xl = dot(x, x).sqrt();
    x = [x[0] / xl, x[1] / xl, x[2] / xl];
    let y = [z[1] * x[2] - z[2] * x[1], z[2] * x[0] - z[0] * x[2], z[0] * x[1] - z[1] * x[0]];
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
}

/// Empty cells out of the solve. Once the stiffness of empty space is down
/// to `LEAVE_OUT_UNDER` of solid, cells no stiffer than twice that get the
/// multiplier 0, except those next to stiffer ones (a skin that
/// keeps members that touch by an edge from hinging). What then hangs on no
/// support of some setup goes too; but if a supported or loaded cell would
/// hang loose, nothing is left out this time. Returns how many cells went.
/// (Empty space at a millionth of solid next to full members is what the
/// solver crawls on; and a cell that is out costs nothing.)
fn leave_out(g: &Grid, mult: &mut [f32], void: f64, held: &[Vec<bool>], pinned: &[bool]) -> usize {
    if void > LEAVE_OUT_UNDER {
        return 0;
    }
    let n = mult.len();
    let cut = (2.0 * void) as f32;
    let mut stays: Vec<bool> = (0..n).map(|c| mult[c] > cut || pinned[c]).collect();
    {
        let before = stays.clone();
        for c in 0..n {
            if !before[c] && g.nb[c].iter().any(|m| *m != NONE && before[*m as usize]) {
                stays[c] = true;
            }
        }
    }
    for hd in held {
        let mut reached = vec![false; n];
        let mut front: Vec<usize> = (0..n).filter(|c| hd[*c] && stays[*c]).collect();
        for c in &front {
            reached[*c] = true;
        }
        while let Some(c) = front.pop() {
            for m in g.nb[c] {
                if m != NONE && stays[m as usize] && !reached[m as usize] {
                    reached[m as usize] = true;
                    front.push(m as usize);
                }
            }
        }
        for c in 0..n {
            if stays[c] && !reached[c] {
                if pinned[c] {
                    return 0;
                }
                stays[c] = false;
            }
        }
    }
    let mut gone = 0;
    for c in 0..n {
        if !stays[c] {
            mult[c] = 0.0;
            gone += 1;
        }
    }
    gone
}

/// The highest density level at which every supported or loaded cell is
/// still joined, through cells at or over that level, to a support of every
/// setup: how firmly the design hangs together. Found by halving, to 1/256.
fn joined_level(g: &Grid, rho: &[f32], held: &[Vec<bool>], pinned: &[bool]) -> f32 {
    let n = rho.len();
    let joined = |t: f32| -> bool {
        for hd in held {
            let mut reached = vec![false; n];
            let mut front: Vec<usize> = (0..n).filter(|c| hd[*c]).collect();
            for c in &front {
                reached[*c] = true;
            }
            while let Some(c) = front.pop() {
                for m in g.nb[c] {
                    let m = m as usize;
                    if m as u32 != NONE && !reached[m] && (rho[m] >= t || pinned[m]) {
                        reached[m] = true;
                        front.push(m);
                    }
                }
            }
            if (0..n).any(|c| pinned[c] && !reached[c]) {
                return false;
            }
        }
        true
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..8 {
        let mid = 0.5 * (lo + hi);
        if joined(mid) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

enum Msg {
    Step(Box<StepData>),
    Mutual(Vec<f64>),
    Done(Result<usize, Unknown>),
}

struct StepData {
    info: Option<(Frame, Vec<[u32; 3]>, Vec<f32>, Vec<bool>, Vec<bool>)>,
    energy: Vec<f64>,
    use2: Vec<f64>,
    compliance: f64,
    iterations: usize,
}

/// Thinnest place of a finished part by the local-thickness field, the value
/// 5 % of its cells are under, and the thinnest place outside the kept
/// regions (those are the caller's own geometry: threads, pocket walls). mm.
fn measure_members(part: &Mesh, g: &Grid, kind: &[Kind], axes: [[f64; 3]; 3], h: f64, build_z: V3, par: &Par) -> (f64, f64, f64) {
    let vox = voxelise(part, frame_for(part, axes, h));
    let depth = depths(part, &vox, build_z, DEPTH_CAP, par);
    let thick = local_thickness(&vox, &depth);
    let pg = Grid::new(vox.frame.clone(), vox.cells.clone(), vox.mask.iter().map(|m| m.count_ones() as f32 / 64.0).collect(), build_z);
    let sized = shape::member_sizes(&pg, &thick);
    let mut th: Vec<f32> = sized.iter().map(|s| s.1).collect();
    th.sort_by(|a, b| a.total_cmp(b));
    if th.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let own = sized.iter().filter(|s| g.cell_of(pg.centre(s.0)).map_or(true, |c| kind[c] != Kind::Keep)).map(|s| s.1).fold(f32::INFINITY, f32::min);
    let thinnest = th[0] as f64 * h;
    (thinnest, th[th.len() / 20] as f64 * h, if own.is_finite() { own as f64 * h } else { thinnest })
}

/// The grid size and the thinnest member a run would use.
fn grid_for(p: &LightenProblem, volume: f64) -> Result<(f64, f64), LightenUnknown> {
    let member_default = p.print.map(|pr| 2.0 * pr.wall());
    Ok(match p.grid {
        GridSize::Size(h) => {
            if !(h > 0.0) {
                return Err(LightenUnknown::BadInput(format!("grid size must be positive, got {h}")));
            }
            let m = p.min_member.or(member_default).unwrap_or(4.0 * h);
            if m / h < 3.0 - 1e-9 {
                return Err(LightenUnknown::TooCoarse { min_member: m, grid: h, try_grid: series_at_most(m / 4.0) });
            }
            (h, m)
        }
        GridSize::Auto => {
            let h0 = series_at_most((volume / 100_000.0).cbrt());
            match p.min_member.or(member_default) {
                Some(m) => (h0.min(series_at_most(m / 4.0)), m),
                None => (h0, 4.0 * h0),
            }
        }
    })
}

/// What a run would cost, without running it.
#[derive(Clone, Copy, Debug)]
pub struct LightenEstimate {
    /// Grid size the run would use, mm.
    pub grid: f64,
    /// Thinnest member it would aim for, mm.
    pub min_member: f64,
    /// Cells of the envelope at that grid.
    pub cells: usize,
    /// A rough time on an idle 8-thread machine, seconds, re-analysis
    /// included when `verify` is on. Fitted to one part (see the engine
    /// document); expect a factor of 3 either way, and several times more
    /// on a busy machine.
    pub seconds: f64,
}

/// Cells and a rough time for a problem, from the envelope's volume only.
pub fn estimate(p: &LightenProblem) -> Result<LightenEstimate, LightenUnknown> {
    let volume = p.envelope.volume();
    if !(volume > 0.0) {
        return Err(LightenUnknown::BadInput("the envelope is empty or not a closed solid with outward faces".into()));
    }
    let (grid, min_member) = grid_for(p, volume)?;
    let cells = (volume / grid.powi(3)) as usize;
    let design = cells as f64 * p.setups.len().max(1) as f64 * EST_ITERATIONS.min(p.max_iterations as f64) * EST_PER_CELL;
    let fine = reopenscad_structure::grid_series(grid, -2);
    let verify = if p.verify { p.setups.len() as f64 * (volume / fine.powi(3)) * EST_VERIFY_PER_CELL } else { 0.0 };
    Ok(LightenEstimate { grid, min_member, cells, seconds: design + verify })
}

/// Design iterations a run typically takes, and measured seconds per cell,
/// setup and design iteration, and per cell and setup of the re-analysis.
const EST_ITERATIONS: f64 = 60.0;
const EST_PER_CELL: f64 = 1.0e-5;
const EST_VERIFY_PER_CELL: f64 = 8.0e-5;

/// The thinnest wall of a finished part, measured on its surface: from every
/// triangle a line goes into the material along the inward normal, and the
/// wall is the distance to where it comes out again. Sampled at an eighth of
/// the grid size. Triangles in `skip` regions (kept shapes: the caller's own
/// geometry) are left out, and so is the thinnest 1 mm2 of surface (slivers
/// of the triangulation). Returns the wall in mm (capped at twice
/// `min_member`) and a point on it.
pub fn thinnest_wall(part: &Mesh, axes: [[f64; 3]; 3], h: f64, min_member: f64, skip: &dyn Fn(V3) -> bool) -> (f64, V3) {
    let vox = voxelise(part, frame_for(part, axes, 0.5 * h));
    let mut index = std::collections::HashMap::with_capacity(vox.cells.len());
    for (k, c) in vox.cells.iter().enumerate() {
        index.insert(*c, k);
    }
    let inside = |p: V3| -> bool {
        let c = vox.frame.to_cells(p);
        if c.iter().any(|x| *x < 0.0) {
            return false;
        }
        let q = [c[0].floor(), c[1].floor(), c[2].floor()];
        let Some(k) = index.get(&[q[0] as u32, q[1] as u32, q[2] as u32]) else { return false };
        let b = [0, 1, 2].map(|a| (((c[a] - q[a]) * 4.0) as u64).min(3));
        vox.mask[*k] >> (b[0] + 4 * (b[1] + 4 * b[2])) & 1 == 1
    };
    let sub = 0.125 * h;
    let cap = 2.0 * min_member;
    // Sharp edges (the material's angle under 90 degrees): the wedge behind
    // one tapers to nothing by its nature and is not a wall.
    let normal = |t: &[u32; 3]| -> Option<V3> {
        let [a, b, c] = t.map(|i| part.verts[i as usize]);
        let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (len > 1e-9).then(|| [n[0] / len, n[1] / len, n[2] / len])
    };
    let mut edge_of: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
    let mut sharp: Vec<(V3, V3)> = Vec::new();
    for (k, t) in part.tris.iter().enumerate() {
        for e in 0..3 {
            let (i, j) = (t[e], t[(e + 1) % 3]);
            if let Some(&other) = edge_of.get(&(j, i)) {
                let (Some(n1), Some(n2)) = (normal(t), normal(&part.tris[other])) else { continue };
                let dot = n1[0] * n2[0] + n1[1] * n2[1] + n1[2] * n2[2];
                // Convex: the other triangle's far corner lies behind this one's plane.
                let far = part.tris[other].iter().copied().find(|v| *v != i && *v != j).unwrap_or(i);
                let (pa, pf) = (part.verts[i as usize], part.verts[far as usize]);
                let side = (pf[0] - pa[0]) * n1[0] + (pf[1] - pa[1]) * n1[1] + (pf[2] - pa[2]) * n1[2];
                if dot < -0.05 && side < 0.0 {
                    sharp.push((pa, part.verts[j as usize]));
                }
            } else {
                edge_of.insert((i, j), k);
            }
        }
    }
    let to_sharp = |p: V3| -> f64 {
        let mut best = f64::INFINITY;
        for (a, b) in &sharp {
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ap = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
            let l2 = ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2];
            let u = if l2 > 0.0 { ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / l2).clamp(0.0, 1.0) } else { 0.0 };
            let d = [ap[0] - u * ab[0], ap[1] - u * ab[1], ap[2] - u * ab[2]];
            best = best.min(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
        }
        best.sqrt()
    };
    let tri_grid = reopenscad_structure::voxel::TriGrid::new(part.tris.iter().map(|t| t.map(|i| part.verts[i as usize])).collect(), vec![0; part.tris.len()], h.max(0.5));
    let mut walls: Vec<(f64, f64, V3)> = Vec::new();
    for t in &part.tris {
        let [a, b, c] = t.map(|i| part.verts[i as usize]);
        let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len < 1e-9 {
            continue;
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        let mid = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
        let at = |d: f64| [0, 1, 2].map(|k| mid[k] - d * n[k]);
        if skip(at(0.25 * h)) {
            continue;
        }
        // Into the material (the sampling may put the surface a step off), then out again.
        let mut d = 0.5 * sub;
        let mut entered = false;
        let mut wall = cap;
        while d < cap {
            let now = inside(at(d));
            if now {
                entered = true;
            } else if entered || d > 2.0 * sub {
                wall = if entered { d - 0.25 * sub } else { sub };
                break;
            }
            d += 0.5 * sub;
        }
        // Within twice its own thickness of a sharp edge it is that edge's wedge.
        if wall < min_member && to_sharp(mid) <= 2.0 * wall + sub {
            continue;
        }
        // A wall has two faces that run nearly parallel: the middle of the
        // line is then half the wall from the nearest surface. Where it is
        // clearly nearer (faces more than about 30 degrees apart), the line
        // crosses a blunt edge, a chamfer or a rounded nose, not a wall.
        if wall < min_member {
            let near = tri_grid.nearest(at(0.5 * wall), cap)[0];
            if near < 0.85 * 0.5 * wall - sub {
                continue;
            }
        }
        walls.push((wall, 0.5 * len, mid));
    }
    walls.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut area = 0.0;
    for w in &walls {
        area += w.1;
        if area >= 1.0 {
            return (w.0, w.2);
        }
    }
    (cap, [0.0; 3])
}

/// Rounds of smoothing of the extracted surface (`shape::taubin`).
const SMOOTH_ROUNDS: usize = 8;

/// One half of a closed surface joined to its mirror image in the plane:
/// the result is symmetric to the last bit. None if the pieces do not close.
fn mirror_half(surface: &Mesh, plane: &SymPlane) -> Option<Mesh> {
    let len = (plane.normal[0] * plane.normal[0] + plane.normal[1] * plane.normal[1] + plane.normal[2] * plane.normal[2]).sqrt();
    let n = [plane.normal[0] / len, plane.normal[1] / len, plane.normal[2] / len];
    // A box over the positive side.
    let seed = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let cross = |a: V3, b: V3| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let w = cross(seed, n);
    let wl = (w[0] * w[0] + w[1] * w[1] + w[2] * w[2]).sqrt();
    let w = [w[0] / wl, w[1] / wl, w[2] / wl];
    let u = cross(n, w);
    let mut reach = 1.0f64;
    for v in &surface.verts {
        reach = reach.max((0..3).map(|a| (v[a] - plane.point[a]).abs()).sum::<f64>());
    }
    let big = 2.0 * reach + 10.0;
    let mut half_space = reopenscad_geom::testkit::cuboid([-big, 0.0, -big], [big, big, big], 0);
    for v in half_space.verts.iter_mut() {
        let q = *v;
        *v = [0, 1, 2].map(|a| plane.point[a] + q[0] * u[a] + q[1] * n[a] + q[2] * w[a]);
    }
    let half = boolean(surface, &half_space, Op::Intersection).ok()?;
    let dist = |v: &V3| (0..3).map(|a| (v[a] - plane.point[a]) * n[a]).sum::<f64>();
    let tol = 1e-7 * big;
    let on: Vec<bool> = half.verts.iter().map(|v| dist(v).abs() <= tol).collect();
    let mut verts: Vec<V3> = half.verts.iter().zip(&on).map(|(v, o)| if *o { let d = dist(v); [0, 1, 2].map(|a| v[a] - d * n[a]) } else { *v }).collect();
    let count = verts.len();
    // The reflection of a point off the plane is a new vertex; a point on it is shared.
    let mut twin: Vec<u32> = (0..count as u32).collect();
    for i in 0..count {
        if !on[i] {
            let d = dist(&verts[i]);
            let v = verts[i];
            twin[i] = verts.len() as u32;
            verts.push([0, 1, 2].map(|a| v[a] - 2.0 * d * n[a]));
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::new();
    for t in &half.tris {
        // The cut face itself is inside the result: left out.
        if t.iter().all(|i| on[*i as usize]) {
            continue;
        }
        tris.push(*t);
        tris.push([twin[t[0] as usize], twin[t[2] as usize], twin[t[1] as usize]]);
    }
    let m = Mesh { src: vec![0; tris.len()], verts, tris };
    m.validate().ok()?;
    Some(m)
}

/// The error function, to 1.5e-7 (Abramowitz and Stegun 7.1.26).
fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    y.copysign(x)
}

/// What the design loop asks of a setup's solver.
enum Cmd {
    Solve(Vec<f32>),
    Adjoint(Vec<f64>),
    End,
}

struct Link {
    name: String,
    to: Sender<Cmd>,
    from: Receiver<Msg>,
}

impl Link {
    fn step(&self) -> Result<StepData, LightenUnknown> {
        match self.from.recv() {
            Ok(Msg::Step(s)) => Ok(*s),
            Ok(Msg::Done(Err(Unknown::Cancelled))) => Err(LightenUnknown::Cancelled),
            Ok(Msg::Done(Err(e))) => Err(LightenUnknown::Solve { setup: self.name.clone(), reason: e }),
            _ => Err(LightenUnknown::Shape(format!("the solver of setup \"{}\" stopped", self.name))),
        }
    }
    fn mutual(&self) -> Result<Vec<f64>, LightenUnknown> {
        match self.from.recv() {
            Ok(Msg::Mutual(m)) => Ok(m),
            Ok(Msg::Done(Err(Unknown::Cancelled))) => Err(LightenUnknown::Cancelled),
            Ok(Msg::Done(Err(e))) => Err(LightenUnknown::Solve { setup: self.name.clone(), reason: e }),
            _ => Err(LightenUnknown::Shape(format!("the solver of setup \"{}\" stopped", self.name))),
        }
    }
}

/// Lightens the envelope. See `LightenProblem` and `LightenResult`.
///
/// The same problem gives the same result bits for any thread count. A run
/// continued from a checkpoint repeats the uninterrupted run only to the
/// solver's tolerance (its first solve starts cold).
pub fn lighten(p: &LightenProblem) -> Result<LightenResult, LightenUnknown> {
    let bad = |s: String| Err(LightenUnknown::BadInput(s));
    if p.setups.is_empty() {
        return bad("lighten needs at least one setup of supports and loads".into());
    }
    if let Some(e) = p.material.problem() {
        return bad(e);
    }
    if p.material.printed && !p.material.is_resin() && p.print.is_none() {
        return bad(format!("no print settings: \"{}\" is printed, give walls and infill", p.material.name));
    }
    let volume = p.envelope.volume();
    if !(volume > 0.0) {
        return bad("the envelope is not a solid with volume".into());
    }
    let want = match p.target {
        Target::Fraction(f) => f,
        Target::Mass(g) => g / (p.material.density * 1e-3 * volume),
    };
    if !(want > 0.0) || !want.is_finite() {
        return bad("the target must be positive".into());
    }
    if want >= 1.0 {
        return bad(match p.target {
            Target::Fraction(_) => "the target must be under 1: nothing would be removed".to_string(),
            Target::Mass(g) => format!("the envelope already weighs less than {g} g solid ({:.1} g): nothing to remove", p.material.density * 1e-3 * volume),
        });
    }
    if let Some(a) = p.overhang {
        if !(a > 0.0 && a < 90.0) {
            return bad(format!("the overhang angle must be between 0 and 90 degrees, got {a}"));
        }
    }
    // Grid.
    let (h, min_member) = grid_for(p, volume)?;
    if !(min_member > 0.0) {
        return bad("the thinnest member must be positive".into());
    }
    if let Some(m) = p.max_member {
        if !(m >= 2.0 * min_member) {
            return bad(format!("the thickest member ({m} mm) must be at least twice the thinnest ({min_member} mm)"));
        }
    }
    let cells_est = (volume / (h * h * h)) as usize;
    if cells_est > p.cell_budget {
        return Err(LightenUnknown::TooLarge { cells: cells_est, budget: p.cell_budget, grid: h });
    }
    let axes = axes_for(p.envelope, p.build_z);
    let cancelled = || p.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let say = |stage: &'static str, iteration: usize, kept: f64, compliance: f64, compliance_change: f64, change: f64| {
        if let Some(f) = p.progress {
            f(LightenProgress { stage, iteration, of: p.max_iterations, kept, compliance, compliance_change, change });
        }
    };
    // In the design loop every cell is solid material or nothing: thin
    // members print as walls throughout.
    let solid_print = p.print.map(|pr| Print { infill: 100.0, ..pr });
    let t0 = Instant::now();
    say("envelope", 0, 1.0, 0.0, 0.0, 0.0);

    // The solvers' tolerance: loose while the design still moves, tight at the end.
    let solver_tol = AtomicU64::new(1e-6f64.to_bits());
    let solver_tol = &solver_tol;
    std::thread::scope(|scope| -> Result<LightenResult, LightenUnknown> {
        let all_threads = if p.threads == 0 { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { p.threads };
        let side_by_side = p.setups.len().min(all_threads).max(1);
        let inner_threads = (all_threads / side_by_side).max(1);
        let mut links: Vec<Link> = Vec::new();
        for s in &p.setups {
            let (to, rx) = channel::<Cmd>();
            let (tx, from) = channel::<Msg>();
            links.push(Link { name: s.name.clone(), to, from });
            let material = p.material.clone();
            scope.spawn(move || {
                let mut prob = Problem::new(p.envelope, material);
                prob.build_z = p.build_z;
                prob.print = solid_print;
                prob.supports = s.supports.clone();
                prob.loads = s.loads.clone();
                prob.duration = s.duration;
                prob.threads = inner_threads;
                prob.cell_budget = usize::MAX;
                prob.tolerance = 1e-6;
                prob.max_iterations = LOOP_CAP;
                prob.cancel = p.cancel;
                prob.design_tolerance = Some(solver_tol);
                prob.mirror_planes = p.symmetry.iter().map(|s| (s.point, s.normal)).collect();
                let mut first = true;
                let r = solve_design_with(&prob, Some(axes), h, &mut |st: &DesignStep| {
                    let sent = if let Some(mu) = st.mutual {
                        tx.send(Msg::Mutual(mu.to_vec()))
                    } else {
                        let info = first.then(|| (st.frame.clone(), st.cell_ijk.to_vec(), st.fill.to_vec(), st.pinned.to_vec(), st.held.to_vec()));
                        first = false;
                        let data = StepData { info, energy: st.energy.to_vec(), use2: st.use2.to_vec(), compliance: st.compliance, iterations: st.iterations };
                        tx.send(Msg::Step(Box::new(data)))
                    };
                    if sent.is_err() {
                        return DesignAnswer::End;
                    }
                    match rx.recv() {
                        Ok(Cmd::Solve(m)) => DesignAnswer::Solve(m),
                        Ok(Cmd::Adjoint(w)) => DesignAnswer::Adjoint(w),
                        _ => DesignAnswer::End,
                    }
                });
                let _ = tx.send(Msg::Done(r.map(|s| s.stats.bytes)));
            });
        }
        // The solid envelope first: it gives the grid and the reference.
        let mut first: Vec<StepData> = Vec::new();
        for l in &links {
            first.push(l.step()?);
        }
        let (frame, ijk, fill, mut pinned, held0) = first[0].info.take().unwrap();
        // Per setup: the cells at its supports.
        let mut held: Vec<Vec<bool>> = vec![held0];
        for s in first.iter_mut().skip(1) {
            let (_, other, _, pin, hd) = s.info.take().unwrap();
            held.push(hd);
            if other.len() != ijk.len() {
                return Err(LightenUnknown::Shape("the setups do not share one grid".into()));
            }
            for c in 0..pin.len() {
                pinned[c] |= pin[c];
            }
        }
        let envelope_compliance: Vec<f64> = first.iter().map(|s| s.compliance).collect();
        let grid = Grid::new(frame, ijk, fill, p.build_z);
        let n = grid.len();
        let total: f64 = grid.fill.iter().map(|x| *x as f64).sum();

        // Fixed cells: supports and loads up to `min_member` deep, keep and clear shapes.
        let mut kind = vec![Kind::Free; n];
        // Where the caller drew a keep shape over a support or a load, that shape
        // is what stays there: no more is kept round it. (Nineteen small load
        // pads each kept three cells deep were more than a tenth of a part.)
        let mut in_keep = vec![false; n];
        for m in &p.keep {
            for (c, inside) in grid.inside(m).into_iter().enumerate() {
                in_keep[c] |= inside;
            }
        }
        let mut front: Vec<usize> = (0..n).filter(|c| pinned[*c] && !in_keep[*c]).collect();
        let mut auto_keep = pinned.clone();
        // A member deep, so that a member can start there. Where that alone
        // would be more than three quarters of what may stay (many small load patches),
        // it is kept less deep, a layer of cells at a time.
        let mut layer_of = vec![u32::MAX; n];
        for c in 0..n {
            if auto_keep[c] {
                layer_of[c] = 0;
            }
        }
        let deepest = (min_member / h).ceil() as u32;
        for layer in 1..deepest {
            let mut next = Vec::new();
            for c in front {
                for m in grid.nb[c] {
                    if m != NONE && layer_of[m as usize] == u32::MAX {
                        layer_of[m as usize] = layer;
                        next.push(m as usize);
                    }
                }
            }
            front = next;
        }
        let mut depth = deepest;
        while depth > 1 && (0..n).filter(|c| layer_of[*c] < depth).map(|c| grid.fill[c] as f64).sum::<f64>() > 0.75 * want * total {
            depth -= 1;
        }
        for c in 0..n {
            auto_keep[c] = layer_of[c] < depth;
        }
        for c in 0..n {
            if auto_keep[c] && p.keep_mounts {
                kind[c] = Kind::Keep;
            }
        }
        for c in 0..n {
            if in_keep[c] {
                kind[c] = Kind::Keep;
            }
        }
        // The share of each cell that drawn keep shapes cover: their exact
        // faces are joined to the part at the end, so the surface need not
        // trace them cell by cell.
        let mut drawn = vec![0.0f32; n];
        for m in &p.keep {
            for (c, share) in grid.share(m).into_iter().enumerate() {
                drawn[c] = drawn[c].max(share);
            }
        }
        for m in &p.clear {
            for (c, inside) in grid.inside(m).into_iter().enumerate() {
                if inside {
                    kind[c] = Kind::Clear;
                }
            }
        }
        // Mirror partners.
        let mut mirrors: Vec<Vec<u32>> = Vec::new();
        for s in &p.symmetry {
            let l = (s.normal[0] * s.normal[0] + s.normal[1] * s.normal[1] + s.normal[2] * s.normal[2]).sqrt();
            if !(l > 0.0) {
                return Err(LightenUnknown::BadInput("a symmetry plane needs a normal".into()));
            }
            let nrm = [s.normal[0] / l, s.normal[1] / l, s.normal[2] / l];
            mirrors.push(
                (0..n)
                    .map(|c| {
                        let x = grid.centre(c);
                        let d = (0..3).map(|a| (x[a] - s.point[a]) * nrm[a]).sum::<f64>();
                        grid.cell_of([0, 1, 2].map(|a| x[a] - 2.0 * d * nrm[a])).map_or(NONE, |m| m as u32)
                    })
                    .collect(),
            );
        }
        // Fixed cells follow the mirror planes too.
        for m in &mirrors {
            let old = kind.clone();
            for c in 0..n {
                if m[c] != NONE && old[c] == Kind::Free {
                    kind[c] = old[m[c] as usize];
                }
            }
            for c in 0..n {
                if m[c] != NONE && old[m[c] as usize] == Kind::Clear {
                    kind[c] = Kind::Clear;
                }
            }
        }
        let least = (0..n).filter(|c| kind[*c] == Kind::Keep).map(|c| grid.fill[c] as f64).sum::<f64>() / total;
        if least >= want {
            return Err(LightenUnknown::TargetUnreachable { target: want, least });
        }
        if !kind.iter().any(|k| *k == Kind::Free) {
            return Err(LightenUnknown::TargetUnreachable { target: want, least });
        }
        let mirror = |v: &mut [f32]| {
            for m in &mirrors {
                let old = v.to_vec();
                for c in 0..old.len() {
                    if m[c] != NONE {
                        v[c] = 0.5 * (old[c] + old[m[c] as usize]);
                    }
                }
            }
        };

        // The chain. The loads are carried by a thinned copy of the shape
        // (threshold 0.75 instead of 0.5 on the same filtered field). A
        // member that exists in the thinned copy at all is at least 2.24
        // standard deviations of the filter wide in the shape itself: the
        // filter is a Gaussian of min / 2.24 (a pass adds 1/2 cell^2 of variance).
        let sd = min_member / h / 2.24;
        let passes = ((2.0 * sd * sd).round() as usize).max(1);
        let run = p.overhang.map(|a| (a.to_radians().tan() - 1e-9).ceil().clamp(1.0, 3.0) as usize);
        // Measured: taking the outside as empty parts the thinned copy from loads that sit on a face
        // (MBB beam: compliance 5e5 against 189), so the envelope's faces mirror the field.
        let empty = [false; 3];
        // No cells are tied yet (`field::wall_links`): tried on walls against the outside, it broke the load path of a thin plate.
        let link: Vec<u32> = Vec::new();
        let mut chain = Chain { passes, empty, beta: 1.0, eta: THIN, overhang: run, link: link.clone() };
        let order = by_layer(&grid);
        // The volume a design variable stands for: its own cell and the cells tied to it.
        let mut stands_for = grid.fill.clone();
        if !link.is_empty() {
            for c in 0..n {
                if link[c] as usize != c {
                    stands_for[link[c] as usize] += grid.fill[c];
                    stands_for[c] = 0.0;
                }
            }
        }
        let dv = smooth(&grid, &stands_for, passes, true, empty);

        let mut x: Vec<f32> = kind
            .iter()
            .map(|k| match k {
                Kind::Free => want as f32,
                Kind::Keep => 1.0,
                Kind::Clear => 0.0,
            })
            .collect();
        let mut mma = mma::Mma::new();
        let mut step_c = vec![MOVE as f32; n];
        let mut last_d = vec![0.0f32; n];
        let mut start = 1;
        let mut beta_since = 0;
        let job = fnv([n as u64, h.to_bits(), want.to_bits(), min_member.to_bits(), passes as u64, run.unwrap_or(0) as u64, p.setups.len() as u64, mirrors.len() as u64]
            .into_iter()
            .chain(kind.iter().map(|k| *k as u64)));
        if let Some(path) = &p.checkpoint {
            if let Some((it, beta, since, xs, sc, ld)) = load_checkpoint(path, job, n) {
                (start, chain.beta, beta_since, x, step_c, last_d) = (it + 1, beta, since, xs, sc, ld);
            }
        }
        let save = |it: usize, beta: f64, since: usize, x: &[f32], step_c: &[f32], last_d: &[f32]| {
            if let Some(path) = &p.checkpoint {
                let mut b: Vec<u8> = Vec::with_capacity(40 + 12 * x.len());
                for v in [CHECKPOINT_MAGIC, job, it as u64, beta.to_bits(), since as u64] {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                for v in x.iter().chain(step_c).chain(last_d) {
                    b.extend_from_slice(&v.to_le_bytes());
                }
                let tmp = path.with_extension("tmp");
                if std::fs::write(&tmp, &b).is_ok() {
                    let _ = std::fs::rename(&tmp, path);
                }
            }
        };

        // Thickest member: passes of the smoothing that make a bell curve a third of it wide.
        // Thickest member. The neighbourhood is wide enough, and the share of
        // it that may be solid low enough, that a round strut of the thickest
        // size passes and a plate of the thinnest size does not: a plate fills
        // a wide neighbourhood in proportion to its thickness over the width,
        // a strut to the square of that. (A ball as wide as the member, half
        // full at most, lets any plate under two thirds of the size through:
        // the result was a shell with holes.)
        let max_rule = p.max_member.map(|m| {
            let wide = m * m / (2.0 * min_member);
            let plate = erf(min_member / (8f64.sqrt() * wide));
            let strut = 1.0 - (-m * m / (8.0 * wide * wide)).exp();
            (((2.0 * (wide / h).powi(2)).round() as usize).max(2), (plate * strut).sqrt())
        });
        let max_passes = max_rule.map(|r| r.0);
        let max_full = max_rule.map_or(MAX_FULL, |r| r.1);
        let stress_on = p.layers && p.material.printed && !p.material.is_resin();
        let mut history: Vec<Iteration> = Vec::new();
        let mut rough_solves = 0usize;
        let mut stopped_early: Option<usize> = None;
        let mut snapshots: Vec<(usize, Mesh)> = Vec::new();
        let mut converged = false;
        let mut calm = 0;
        let mut last_objective = f64::NAN;
        let mut rho;
        let mut compliance;
        let mut it = start;
        loop {
            // Loose all the way: the designs of the tests came out the same with it, and a
            // tighter solve once the design is sharp cost the most where solves are slowest.
            solver_tol.store(LOOSE.to_bits(), Ordering::Relaxed);
            rho = forward(&grid, &chain, &kind, &order, &x);
            let shape_chain = Chain { eta: 0.5, ..chain.clone() };
            let kept = {
                let r = forward(&grid, &shape_chain, &kind, &order, &x);
                let kept = (0..n).map(|c| grid.fill[c] as f64 * r[c] as f64).sum::<f64>() / total;
                if p.snapshots.contains(&it) && !p.suggest {
                    let (f, cleaned) = shape::clean(&grid, &kind, &pinned, &vec![0.0; n], &r, kept, 1, 0.0, 0.0, false);
                    let surface = shape::surface(&grid, &shape::Samples::new(&grid, &f), cleaned.level);
                    if let Ok(m) = boolean(&surface, p.envelope, Op::Intersection) {
                        snapshots.push((it, m));
                    }
                }
                kept
            };
            // The first field is grey all over, with solid kept shapes in it and
            // empty cleared cells beside them: at the full penalty and the final
            // void stiffness the solver crawled there (residual 0.03 after 200
            // iterations, where the solid blank took 10). So the penalty rises
            // from 1 to 3 over the first iterations, and empty cells start a
            // thousand times stiffer than they end and soften over the same
            // iterations. (Held at a thousandth to the end, the empty space
            // carried load and the design came out in two pieces.)
            let pen = if it < PENALTY_RAMP { 1.0 + (PENALTY - 1.0) * (it as f64 - 1.0) / (PENALTY_RAMP as f64 - 1.0) } else { PENALTY };
            // (Tied to the sharpness instead, empty space stayed stiff enough for
            // twenty-odd rounds to carry lightly loaded pads by itself: the
            // design let go of them and never took them back.)
            let void = (EMPTY_START * (EMPTY / EMPTY_START).powf((it as f64 - 1.0) / (PENALTY_RAMP as f64 - 1.0))).max(EMPTY);
            // Stiffness of a cell from its density, and the slope of that.
            let stiff = |r: f64| r.powf(pen);
            let slope = |r: f64| pen * r.powf(pen - 1.0);
            let mut mult: Vec<f32> = rho.iter().map(|r| (void + (1.0 - void) * stiff(*r as f64)) as f32).collect();
            let out_now = leave_out(&grid, &mut mult, void, &held, &pinned);
            if std::env::var_os("L1_TRACE").is_some() {
                eprintln!("  joined at level {:.3}", joined_level(&grid, &rho, &held, &pinned));
            }
            if std::env::var_os("L1_TRACE").is_some() && out_now > 0 {
                eprintln!("  {:.1} % of the cells left out of the solves", 100.0 * out_now as f64 / n as f64);
            }
            let ta = Instant::now();
            let mut steps = Vec::new();
            // The setups side by side, each on its own solver thread, as many at
            // a time as there are threads. (One after the other, four setups took
            // four times as long a round.)
            for batch in links.chunks(side_by_side) {
                for l in batch {
                    let _ = l.to.send(Cmd::Solve(mult.clone()));
                }
                for l in batch {
                    match l.step() {
                        Ok(st) => steps.push(st),
                        Err(e) => {
                            // What was reached so far is kept: the next run goes on from here.
                            if it > start {
                                save(it - 1, chain.beta, beta_since, &x, &step_c, &last_d);
                            }
                            return Err(e);
                        }
                    }
                }
            }
            if std::env::var_os("L1_TRACE").is_some() {
                eprintln!("iteration {it}: solves {:.3} s, solver iterations {:?}, beta {}", ta.elapsed().as_secs_f64(), steps.iter().map(|s| s.iterations).collect::<Vec<_>>(), chain.beta);
            }
            rough_solves += steps.iter().filter(|s| s.iterations >= LOOP_CAP).count();
            compliance = steps.iter().map(|s| s.compliance).collect::<Vec<f64>>();
            // Objective and the weight of each setup's sensitivity.
            let (objective, w): (f64, Vec<f64>) = match p.combine {
                Combine::Weighted => (compliance.iter().zip(&p.setups).map(|(c, s)| c * s.weight).sum(), p.setups.iter().map(|s| s.weight).collect()),
                Combine::Worst => {
                    let top = compliance.iter().copied().fold(0.0f64, f64::max);
                    let j = top * compliance.iter().map(|c| (c / top).powi(8)).sum::<f64>().powf(1.0 / 8.0);
                    (j, compliance.iter().map(|c| (c / j).powi(7)).collect())
                }
            };
            let mut d_rho = vec![0.0f64; n];
            for (k, s) in steps.iter().enumerate() {
                for c in 0..n {
                    let r = rho[c] as f64;
                    if mult[c] > 0.0 {
                        d_rho[c] -= w[k] * (1.0 - void) * slope(r) * s.energy[c] / mult[c] as f64;
                    }
                }
            }
            // Scaled so that single precision holds it.
            let top = d_rho.iter().fold(0.0f64, |m, v| m.max(v.abs())).max(1e-300);
            for v in d_rho.iter_mut() {
                *v /= top;
            }
            // Thickest member: the solid share of the neighbourhood of every free
            // cell (kept cells count as empty, a face of the envelope as a mirror)
            // may not pass `max_full`: a second requirement next to the mass, held
            // by the update below. (As a slope added to the flexibility's it
            // failed twice: measured on the thinned copy it did not see walls of
            // the least thickness, and measured on the shape it told the update to
            // empty every lightly loaded cell, which cut the bosses of the coral
            // loose in the first round. Scaling over-full neighbourhoods down
            // inside the update thinned their members until they came apart.)
            // Strength, layers and all: the highest stress over strength of the
            // design (a power mean over the free cells, of solid stress times
            // the root of the density, so that thin grey does not count as
            // overloaded) is held down next to the flexibility. Its slope takes
            // one more solve per setup: how each cell's stiffness changes the
            // stress everywhere. (The other part of the slope, by the cell's own
            // density, says that less material is less stress: with it the
            // update thinned walls under the least thickness, and it is left out.)
            if stress_on {
                // Counted: the cells the search may change. (Counting kept shapes away from the mounts as well gave no gain on the lamp arm.)
                let free = |c: usize| kind[c] == Kind::Free && rho[c] > 1e-3 && mult[c] > 0.0;
                let mut d_s = vec![0.0f64; n];
                let mut worst_use = 0.0f64;
                let mut asked: Vec<(f64, Vec<f64>)> = Vec::new();
                for st in &steps {
                    let s_of = |c: usize| if free(c) { (rho[c] as f64).powf(STRESS_GREY) * st.use2[c].sqrt() } else { 0.0 };
                    let top = (0..n).map(s_of).fold(0.0f64, f64::max);
                    worst_use = worst_use.max(top);
                    // Power mean of s / top: its slope by s of a cell is (s / top) ^ (P - 1) / sum ^ (1 - 1 / P) / top.
                    let sum: f64 = (0..n).map(|c| (s_of(c) / top.max(1e-300)).powf(STRESS_POWER)).sum();
                    let lead = if top > 0.0 && sum > 0.0 { sum.powf(1.0 / STRESS_POWER - 1.0) / top } else { 0.0 };
                    // By the stress measure squared of the cell (what the solver differentiates).
                    let w: Vec<f64> = (0..n)
                        .map(|c| {
                            let s = s_of(c);
                            if s > 0.0 { lead * (s / top).powf(STRESS_POWER - 1.0) * (rho[c] as f64).powf(STRESS_GREY) / (2.0 * st.use2[c].sqrt()) } else { 0.0 }
                        })
                        .collect();
                    asked.push((top, w));
                }
                for batch in (0..links.len()).collect::<Vec<_>>().chunks(side_by_side) {
                    for &k in batch {
                        let _ = links[k].to.send(Cmd::Adjoint(asked[k].1.clone()));
                    }
                    for &k in batch {
                        let mu = links[k].mutual()?;
                        // Setups in proportion to how near each is to breaking.
                        let top = asked[k].0;
                        for c in 0..n {
                            d_s[c] += top * (1.0 - void) * slope(rho[c] as f64) * mu[c];
                        }
                    }
                }
                let big = d_s.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                // In full where the design grid shows less than the safety asked
                // for; fading with the square of the margin where it shows more
                // (a part far from breaking is shaped by stiffness alone).
                let weight = STRESS_WEIGHT * (worst_use * p.safety_factor).powi(2).min(1.0);
                if std::env::var_os("L1_TRACE").is_some() {
                    eprintln!("  strength: worst stress over strength {worst_use:.3} (safety {:.2}) on the design grid, weight {weight:.2}", 1.0 / worst_use.max(1e-300));
                }
                if big > 0.0 {
                    for c in 0..n {
                        d_rho[c] += weight * d_s[c] / big;
                    }
                }
            }
            let mut sens = backward(&grid, &chain, &kind, &order, &x, &rho, &d_rho);
            mirror(&mut sens);
            let grey = (0..n).filter(|c| kind[*c] == Kind::Free && rho[*c] > 0.1 && rho[*c] < 0.9).count() as f64 / kind.iter().filter(|k| **k == Kind::Free).count() as f64;
            let solver_iterations = steps.iter().map(|s| s.iterations).sum();
            let compliance_change = (objective - last_objective) / objective;
            last_objective = objective;
            let last_change = history.last().map_or(1.0, |h: &Iteration| h.change);
            history.push(Iteration { iteration: it, beta: chain.beta, kept, compliance: compliance.clone(), objective, change: 0.0, solver_iterations, grey });
            say("optimise", it, kept, objective, compliance_change, last_change);
            if cancelled() {
                save(it - 1, chain.beta, beta_since, &x, &step_c, &last_d);
                return Err(LightenUnknown::Cancelled);
            }
            // Settled: sharp, and the last update moved nothing much.
            calm = if compliance_change.abs() < 1e-3 { calm + 1 } else { 0 };
            if chain.beta >= BETA_MAX && (calm >= 3 || last_change < 0.01) && (kept / want - 1.0).abs() < 0.02 {
                converged = true;
                break;
            }
            // Or it has stopped getting better: sharp for eight rounds, and
            // the objective within 1 % of what it was five rounds ago. (Cells
            // on the surface can go on flipping for a long time at no gain.)
            if chain.beta >= BETA_MAX && beta_since >= 8 && history.len() > 5 && (kept / want - 1.0).abs() < 0.02 {
                let then = history[history.len() - 6].objective;
                if ((objective - then) / objective).abs() < 0.01 {
                    converged = true;
                    break;
                }
            }
            if p.finish.is_some_and(|f| f.load(Ordering::Relaxed)) {
                stopped_early = Some(it);
                break;
            }
            if it >= p.max_iterations {
                break;
            }
            // Update by the optimality criterion. The multiplier is found by
            // bisection on the volume of the printed density itself.
            let goal = want * total;
            // Smaller steps once the threshold is sharp: single cells flip otherwise.
            let mv = MOVE * (2.0 / chain.beta).clamp(0.25, 1.0);
            let xn = if let Some(local) = max_passes {
                // Two requirements (the mass, and how full a neighbourhood may
                // be): the method of moving asymptotes, from the slopes of both.
                let nominal = forward(&grid, &shape_chain, &kind, &order, &x);
                let free: Vec<usize> = (0..n).filter(|c| kind[*c] == Kind::Free).collect();
                let pick = |v: &[f32]| -> Vec<f64> { free.iter().map(|c| v[*c] as f64).collect() };
                let vol = (0..n).map(|c| grid.fill[c] as f64 * nominal[c] as f64).sum::<f64>();
                let fill: Vec<f64> = grid.fill.iter().map(|f| *f as f64 / goal).collect();
                let d_vol = pick(&backward(&grid, &shape_chain, &kind, &order, &x, &nominal, &fill));
                let own: Vec<f32> = (0..n).map(|c| if kind[c] == Kind::Free { nominal[c] } else { 0.0 }).collect();
                let mean = smooth(&grid, &own, local, false, [false; 3]);
                let worst = free.iter().map(|c| mean[*c] as f64 / max_full).fold(1e-9f64, f64::max);
                // The fullest neighbourhood, as a power mean over all of them so that it has a slope everywhere near the top.
                let sum = free.iter().map(|c| (mean[*c] as f64 / max_full / worst).powf(MAX_POWER)).sum::<f64>() / free.len() as f64;
                let lead = sum.powf(1.0 / MAX_POWER - 1.0) / (max_full * free.len() as f64) / sum.powf(1.0 / MAX_POWER);
                let over: Vec<f32> = (0..n).map(|c| if kind[c] == Kind::Free { (lead * (mean[c] as f64 / max_full / worst).powf(MAX_POWER - 1.0)) as f32 } else { 0.0 }).collect();
                let back = smooth(&grid, &over, local, true, [false; 3]);
                let d_own: Vec<f64> = (0..n).map(|c| if kind[c] == Kind::Free { back[c] as f64 } else { 0.0 }).collect();
                let d_full = pick(&backward(&grid, &shape_chain, &kind, &order, &x, &nominal, &d_own));
                let xf = pick(&x);
                let lo: Vec<f64> = free.iter().map(|c| (x[*c] as f64 - (step_c[*c] as f64).min(mv)).max(0.0)).collect();
                let hi: Vec<f64> = free.iter().map(|c| (x[*c] as f64 + (step_c[*c] as f64).min(mv)).min(1.0)).collect();
                let (xs, lam) = mma.step(&xf, &lo, &hi, &pick(&sens), &[vol / goal - 1.0, worst - 1.0], &[d_vol, d_full]);
                if std::env::var_os("L1_TRACE").is_some() {
                    eprintln!("  update: mass {:+.4} of the target, fullest neighbourhood {:.3} of the limit, multipliers {:.3e} {:.3e}", vol / goal - 1.0, worst, lam[0], lam[1]);
                }
                let mut xn = x.clone();
                for (k, c) in free.iter().enumerate() {
                    xn[*c] = xs[k] as f32;
                }
                mirror(&mut xn);
                xn
            } else {
                let step = |lambda: f64| -> (Vec<f32>, f64) {
                    let mut xn = vec![0.0f32; n];
                    for c in 0..n {
                        let mut v = x[c] as f64;
                        if kind[c] == Kind::Free {
                            let b = ((-sens[c] as f64).max(0.0) / (lambda * dv[c] as f64)).sqrt();
                            let m = (step_c[c] as f64).min(mv);
                            v = (v * b).clamp((v - m).max(0.0), (v + m).min(1.0));
                        }
                        xn[c] = v as f32;
                    }
                    mirror(&mut xn);
                    for c in 0..n {
                        match kind[c] {
                            Kind::Keep => xn[c] = 1.0,
                            Kind::Clear => xn[c] = 0.0,
                            Kind::Free => {}
                        }
                    }
                    let r = forward(&grid, &shape_chain, &kind, &order, &xn);
                    let vol = (0..n).map(|c| grid.fill[c] as f64 * r[c] as f64).sum::<f64>();
                    (xn, vol)
                };
                let (mut lo, mut hi) = (1e-12f64, 1e12f64);
                while hi / lo > 1.0 + 1e-5 {
                    let mid = (lo * hi).sqrt();
                    if step(mid).1 > goal {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                step((lo * hi).sqrt()).0
            };
            // A cell that turns round takes half the step next time; one that keeps going, a little more.
            for c in 0..n {
                let d = xn[c] - x[c];
                step_c[c] = if d * last_d[c] < 0.0 { (step_c[c] * 0.5).max(1e-3) } else { (step_c[c] * 1.2).min(MOVE as f32) };
                last_d[c] = d;
            }
            let change = (0..n).map(|c| (xn[c] - x[c]).abs()).fold(0.0f32, f32::max) as f64;
            history.last_mut().unwrap().change = change;
            x = xn;
            beta_since += 1;
            if chain.beta < BETA_MAX && it >= 15 && (beta_since >= 10 || change < 0.02) {
                // Sharper only once the solver has an easy time again: a sharper
                // threshold wipes out what is not a member yet, loads then hang
                // on next to nothing (which is what the solver crawls on), and
                // the next rounds grow the members back. A second step on top of
                // an unhealed first cuts loads off for good; waiting is cheap.
                let hardest = steps.iter().map(|s| s.iterations).max().unwrap_or(0);
                // ... or it is no longer getting easier: under a tenth less work than five rounds ago.
                let work = |h: &Iteration| h.solver_iterations as f64;
                let level_off = beta_since >= 10 && history.len() > 5 && work(&history[history.len() - 1]) > 0.9 * work(&history[history.len() - 6]);
                if std::env::var_os("L1_TRACE").is_some() && hardest > CALM_SOLVE && !level_off {
                    eprintln!("  not sharper yet: a solve took {hardest} iterations (calm is {CALM_SOLVE}), waited {}", beta_since.saturating_sub(10));
                }
                if hardest <= CALM_SOLVE || level_off || beta_since >= 10 + PATIENCE {
                    chain.beta *= 2.0;
                    mma.restart();
                    beta_since = 0;
                }
            }
            if it % 5 == 0 {
                save(it, chain.beta, beta_since, &x, &step_c, &last_d);
            }
            it += 1;
        }
        // Let the solvers go.
        // The shape itself (threshold 0.5), and what the loads do to it.
        rho = forward(&grid, &Chain { eta: 0.5, ..chain.clone() }, &kind, &order, &x);
        let thinned_compliance = compliance.clone();
        solver_tol.store(1e-6f64.to_bits(), Ordering::Relaxed);
        // Not after an early stop: these are the slowest solves of all, and
        // the point of stopping is to see the shape now. The numbers of the
        // field are then those of the last round (rough).
        if stopped_early.is_none() {
            let mut mult: Vec<f32> = rho.iter().map(|r| (EMPTY + (1.0 - EMPTY) * (*r as f64).powi(3)) as f32).collect();
            leave_out(&grid, &mut mult, EMPTY, &held, &pinned);
            for (b, batch) in links.chunks(side_by_side).enumerate() {
                for l in batch {
                    let _ = l.to.send(Cmd::Solve(mult.clone()));
                }
                for (k, l) in batch.iter().enumerate() {
                    compliance[b * side_by_side + k] = l.step()?.compliance;
                }
            }
        }
        let mut bytes = n * (24 + 12 + 4 + 7 * 4 + 1 + 4) + p.setups.len() * n * 8;
        for l in &links {
            let _ = l.to.send(Cmd::End);
        }
        for l in &links {
            if let Ok(Msg::Done(Ok(b))) = l.from.recv() {
                bytes += b;
            }
        }
        let mut times = Times { optimise_s: t0.elapsed().as_secs_f64(), ..Times::default() };
        let cells = n;
        let mut out = LightenResult {
            mesh: None,
            surface: None,
            field: DensityField { grid, rho },
            history,
            converged,
            grid: h,
            cells,
            min_member,
            envelope_compliance,
            compliance,
            thinned_compliance,
            envelope_volume: volume,
            volume: 0.0,
            cleaned: Cleaned::default(),
            bodies: 0,
            thinnest: 0.0,
            thin_5pct: 0.0,
            thickest: 0.0,
            thinnest_generated: 0.0,
            thinnest_at: [0.0; 3],
            overhang_area: (0.0, 0.0),
            verified: Vec::new(),
            snapshots,
            warnings: Vec::new(),
            bytes,
            times,
        };
        match stopped_early {
            Some(round) => out.warnings.push(format!("stopped early at round {round} of at most {}: the design had not settled, and the field's numbers are rough (not solved again)", p.max_iterations)),
            None if !converged => out.warnings.push(format!("the design had not settled after {} iterations", p.max_iterations)),
            None => {}
        }
        if rough_solves > 0 {
            out.warnings.push(format!("{rough_solves} solves of the design loop ran out of iterations and were used as they were"));
        }
        if p.suggest {
            return Ok(out);
        }

        // Shape.
        let t1 = Instant::now();
        say("shape", it, out.field.kept(), last_objective, 0.0, 0.0);
        let g = &out.field.grid;
        let kernel = |a: &Mesh, b: &Mesh, op: Op, what: &str| boolean(a, b, op).map_err(|e| LightenUnknown::Shape(format!("{what}: {e:?}")));
        let mut keeps: Vec<Mesh> = Vec::new();
        for m in &p.keep {
            keeps.push(kernel(m, p.envelope, Op::Intersection, "cutting a keep shape to the envelope")?);
        }
        // The level is chosen on the grid; the finished part's volume is
        // measured and the grid's target corrected until it is within 0.5 %.
        // Thin members are removed on the grid; if the finished part still
        // measures thinner than asked (less one cell), they are removed harder.
        let par = if p.threads == 0 { Par::all() } else { Par::new(p.threads) };
        // The shape is taken from a field that is the same on both sides of every mirror plane.
        let mut shape_rho = out.field.rho.clone();
        for m in &mirrors {
            let old = shape_rho.clone();
            for c in 0..old.len() {
                if m[c] != NONE {
                    shape_rho[c] = 0.5 * (old[c] + old[m[c] as usize]);
                }
            }
        }
        let mut harder = 0.0;
        let mut in_pieces = false;
        let (surface, part, cleaned) = loop {
        let mut aim = want;
        let mut round = 0;
        let mut last: Option<(Mesh, Mesh, Cleaned)> = None;
        let (surface, part, cleaned) = loop {
            // Members more than two cells under the asked size go, unless
            // that would cut the path of the loads: then they stay and the
            // measured thinnest member tells.
            let mut open_r = 0.5 * min_member / h - 0.5 + 1e-9 + harder;
            let (f, cleaned) = loop {
                // The volume comes first: thin members are given up before more is kept.
                // Walls against the outside: half a cell over the minimum, for the rounding.
                let wall = min_member / h + 0.5;
                let got = shape::clean(g, &kind, &pinned, &drawn, &shape_rho, aim, 1, open_r, wall, open_r < 1.0);
                if got.1.held_pieces <= 1 || open_r < 1.0 {
                    break got;
                }
                open_r -= 0.5;
                if round == 0 && open_r < 1.0 {
                    out.warnings.push("members thinner than asked were kept: removing them would cut the path of the loads".into());
                }
            };
            if cleaned.held_pieces > 1 {
                // A correction of the volume must not cost a member: keep the last good shape.
                match last.take() {
                    Some(good) => {
                        out.warnings.push(format!("the volume is {:.1} % off the target: a closer level would cut a member", 100.0 * (good.1.volume() / volume / want - 1.0)));
                        break good;
                    }
                    // Stopped early, the design may not have formed its members yet:
                    // the shape is given all the same, to be looked at, with the pieces counted.
                    None if stopped_early.is_some() => {
                        if !in_pieces {
                            in_pieces = true;
                            out.warnings.push(format!(
                                "supports and loads are in {} separate pieces at {:.1} % kept: the design had not formed its members yet",
                                cleaned.held_pieces,
                                100.0 * cleaned.kept
                            ));
                        }
                    }
                    None => return Err(LightenUnknown::LoadPathBroken { pieces: cleaned.held_pieces, kept: cleaned.kept }),
                }
            }
            let mut samples = shape::Samples::new(g, &f);
            let mut surface = shape::surface(g, &samples, cleaned.level);
            while surface.tris.len() > p.triangle_budget {
                samples = samples.halved();
                surface = shape::surface(g, &samples, cleaned.level);
                if round == 0 {
                    out.warnings.push(format!("the surface was extracted at {} mm spacing to stay under {} triangles", samples.step * h, p.triangle_budget));
                }
            }
            if surface.tris.is_empty() {
                return Err(LightenUnknown::Shape("the field has no surface at the target".into()));
            }
            surface.validate().map_err(|e| LightenUnknown::Shape(format!("the extracted surface is not a closed solid: {e:?}")))?;
            // The cells' ripples are smoothed out of the surface, and with mirror
            // planes the part is made of one half and its exact mirror image. What
            // the part shares with the envelope and with the kept shapes is cut and
            // joined afterwards: those faces stay exactly as they were drawn.
            // Smoothing can fold a very thin neck of the surface through itself;
            // the cuts then fail, and less smoothing is tried.
            let raw = surface;
            let smoothing = SMOOTH_ROUNDS;
            let mut tries = vec![smoothing, smoothing / 3, 0];
            tries.dedup();
            let mut part = None;
            for (k, rounds) in tries.iter().enumerate() {
                let last = k + 1 == tries.len();
                let mut surface = raw.clone();
                shape::taubin(&mut surface, *rounds);
                let mut mirrored = true;
                for sp in &p.symmetry {
                    match mirror_half(&surface, sp) {
                        Some(m) => surface = m,
                        None => mirrored = false,
                    }
                }
                if !mirrored && !last {
                    continue;
                }
                match boolean(&surface, p.envelope, Op::Intersection) {
                    Ok(m) => {
                        if !mirrored && round == 0 {
                            out.warnings.push("the surface could not be mirrored exactly: it is symmetric only to the grid".into());
                        }
                        part = Some((m, surface));
                        break;
                    }
                    Err(e) if last => return Err(LightenUnknown::Shape(format!("cutting the surface to the envelope: {e:?}"))),
                    Err(_) => {}
                }
            }
            let (mut part, surface) = part.expect("the last try returns or fails");
            for m in &keeps {
                part = kernel(&part, m, Op::Union, "adding a keep shape")?;
            }
            for m in &p.clear {
                part = kernel(&part, m, Op::Difference, "removing a clear shape")?;
            }
            part.validate().map_err(|e| LightenUnknown::Shape(format!("the finished part is not a closed solid: {e:?}")))?;
            let got = part.volume() / volume;
            // What walls and narrow holes needed comes on top of the target.
            let want = want + cleaned.added.max(0.0);
            round += 1;
            if cleaned.lowered {
                out.warnings.push(format!("{:.1} % of the envelope is kept instead of {:.1} %: less would part the loads from the supports", 100.0 * got, 100.0 * want));
                break (surface, part, cleaned);
            }
            if (got / want - 1.0).abs() < 0.005 || round == 4 || cancelled() {
                break (surface, part, cleaned);
            }
            aim = (aim * want / got).clamp(0.5 * aim, 1.5 * aim);
            last = Some((surface, part, cleaned));
        };
        if cancelled() {
            return Err(LightenUnknown::Cancelled);
        }
        let (thinnest, thin_5pct, generated) = measure_members(&part, g, &kind, axes, h, p.build_z, &par);
        (out.thinnest, out.thin_5pct, out.thinnest_generated) = (thinnest, thin_5pct, generated);
        // Removing harder was tried and is off: it took load-carrying members with it
        // (cantilever test: safety 3.8 fell to 0.4) without raising the measured minimum.
        const HARDER_MAX: f64 = 0.0;
        // Walls are measured on the finished surface itself.
        let (wall, wall_at) = thinnest_wall(&part, axes, h, min_member, &|q| g.cell_of(q).map_or(false, |c| kind[c] == Kind::Keep));
        let generated = generated.min(wall);
        (out.thinnest_generated, out.thinnest_at) = (generated, wall_at);
        if generated >= min_member - h || harder >= HARDER_MAX || cleaned.lowered {
            if generated < min_member - h {
                out.warnings.push(format!("the thinnest generated member measures {generated:.2} mm, {min_member:.2} mm was asked"));
            }
            out.thickest = cleaned.thickest * h;
            if let Some(m) = p.max_member {
                if out.thickest > 1.5 * m {
                    out.warnings.push(format!("the thickest generated member measures {:.1} mm, at most {m:.1} mm was asked", out.thickest));
                }
            }
            break (surface, part, cleaned);
        }
        harder += 0.5;
        };
        if cleaned.added > 0.005 {
            out.warnings.push(format!(
                "{:.1} % of the volume was added to the target: walls against the outside and narrow holes were brought to the least member size",
                100.0 * cleaned.added
            ));
        }
        if cleaned.wall < min_member / h + 0.5 - 1e-6 && min_member / h >= 2.0 {
            out.warnings.push(format!(
                "walls against the outside are held to {:.2} mm, not {min_member:.2}: the full rule would add over 5 % of the volume",
                (cleaned.wall.ceil() - if cleaned.wall > 0.0 { 0.5 } else { 0.0 }).max(0.0) * h
            ));
        }
        out.volume = part.volume();
        out.bodies = shape::bodies(&part);
        if out.bodies != 1 {
            out.warnings.push(format!("the finished part is {} separate pieces", out.bodies));
        }
        out.overhang_area = shape::overhang_area(&part, p.build_z, p.overhang.unwrap_or(45.0));
        out.cleaned = cleaned;
        times.shape_s = t1.elapsed().as_secs_f64();

        // The finished shape, with the real print settings, under every setup.
        let t2 = Instant::now();
        say("verify", it, out.volume / volume, last_objective, 0.0, 0.0);
        for s in p.setups.iter().filter(|_| p.verify) {
            let mut prob = Problem::new(&part, p.material.clone());
            prob.build_z = p.build_z;
            prob.print = p.print;
            prob.supports = s.supports.clone();
            prob.loads = s.loads.clone();
            prob.duration = s.duration;
            prob.threads = p.threads;
            prob.safety_factor = p.safety_factor;
            prob.threads = p.threads;
            // One series step pair finer than the design grid, if the budget allows:
            // members of four design cells are then six cells across.
            let fine = reopenscad_structure::grid_series(h, -2);
            prob.grid = GridSize::Size(if out.volume / fine.powi(3) <= p.cell_budget as f64 { fine } else { h });
            prob.cancel = p.cancel;
            // Where two members meet, the notch between them tapers to nothing: no grid resolves its end.
            // Wider slits were closed on the design grid (gaps of one or two cells are filled).
            prob.narrow_gaps_ok = true;
            let mut at = if out.volume / fine.powi(3) <= p.cell_budget as f64 { fine } else { h };
            let mut report = analyse(&prob, &[]);
            // A thin place or a narrow gap the analysis cannot resolve: twice more on finer grids, within the budget.
            for _ in 0..2 {
                let finer = reopenscad_structure::grid_series(at, -2);
                if !matches!(report, Err(Unknown::TooCoarse { .. } | Unknown::GapNotResolved { .. } | Unknown::Disconnected { .. } | Unknown::RegionLostAtGrid { .. })) || out.volume / finer.powi(3) > p.cell_budget as f64 {
                    break;
                }
                at = finer;
                prob.grid = GridSize::Size(at);
                report = analyse(&prob, &[]);
            }
            if matches!(report, Err(Unknown::Cancelled)) {
                return Err(LightenUnknown::Cancelled);
            }
            out.verified.push(Verified { setup: s.name.clone(), report });
        }
        times.verify_s = t2.elapsed().as_secs_f64();
        out.times = times;
        out.surface = Some(surface);
        out.mesh = Some(part);
        Ok(out)
    })
}

const CHECKPOINT_MAGIC: u64 = 0x4c49_4748_5445_4e32;

/// Iteration, sharpness, iterations since it changed, design variables, step sizes, last changes.
#[allow(clippy::type_complexity)]
fn load_checkpoint(path: &std::path::Path, job: u64, n: usize) -> Option<(usize, f64, usize, Vec<f32>, Vec<f32>, Vec<f32>)> {
    let b = std::fs::read(path).ok()?;
    if b.len() != 40 + 12 * n {
        return None;
    }
    let word = |k: usize| u64::from_le_bytes(b[8 * k..8 * k + 8].try_into().unwrap());
    if word(0) != CHECKPOINT_MAGIC || word(1) != job {
        return None;
    }
    let part = |k: usize| -> Vec<f32> { b[40 + 4 * n * k..40 + 4 * n * (k + 1)].chunks(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect() };
    Some((word(2) as usize, f64::from_bits(word(3)), word(4) as usize, part(0), part(1), part(2)))
}
