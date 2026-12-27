//! One part, one grid: build the stiffness, apply supports and loads, solve,
//! and read the answer.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use reopenscad_geom::Mesh;
use reopenscad_solve::element::{b_at, g_at, sign, strain_with, Element, Formulation, Kit, NSUB};
use reopenscad_solve::material::{isotropic, rotate, stress as c_times, transverse, von_mises, C6};
use reopenscad_solve::multigrid::{Mg, MgOpts};
use reopenscad_solve::operator::{Index, Level, Topo, NONE};
use reopenscad_solve::par::Par;
use reopenscad_solve::pcg::pcg_from;

use crate::material::{Duration, Material, Pattern, Print, STRAIN_LIMIT, STRAIN_WARN};
use crate::voxel::*;

/// A part of the surface, chosen by where it is (assembly coordinates, mm).
#[derive(Clone, Debug)]
pub enum Region {
    /// The whole surface.
    All,
    /// The surface inside this box (faces included).
    Box { lo: V3, hi: V3 },
    /// The surface within `d` of another solid ("where it touches").
    On { mesh: Mesh, d: f64 },
    /// The surface within `d` of any of these points.
    Near { points: Vec<V3>, d: f64 },
}

/// Where a screw head sits: a point on the seat and the direction out of the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seat {
    pub at: V3,
    pub out: V3,
}

#[derive(Clone, Debug)]
pub enum SupportKind {
    /// Held: no movement along the chosen assembly axes.
    Fix { region: Region, axes: [bool; 3] },
    /// Lies against something rigid: can push on it, cannot pull.
    Rest { region: Region },
    /// Screws: the ring under each head (between hole `d` and `head`
    /// diameter) is held. `into`: the part also rests on that solid.
    Screw { seats: Vec<Seat>, head: f64, d: f64, into: Option<Mesh> },
}

#[derive(Clone, Debug)]
pub struct Support {
    pub name: String,
    pub kind: SupportKind,
}

#[derive(Clone, Debug)]
pub enum LoadKind {
    /// Total force (N) spread evenly over the region.
    Force { region: Region, force: V3 },
    /// Pressure (MPa) pushing on the region's surface.
    Pressure { region: Region, pressure: f64 },
    /// A pure turning moment (N mm, vector along the turning axis) on the region.
    Torque { region: Region, moment: V3 },
    /// The part's own weight; `g` in m/s2, for example [0, 0, -9.80665].
    Gravity { g: V3 },
}

#[derive(Clone, Debug)]
pub struct Load {
    pub name: String,
    pub kind: LoadKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GridSize {
    /// Chosen by the engine (see `analyse`).
    Auto,
    /// Cell edge, mm.
    Size(f64),
}

/// What the solver is doing, for a progress display.
#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub stage: &'static str,
    /// Cell edge of the solve in hand, mm.
    pub grid: f64,
    pub solid_cells: usize,
    /// Push-only round (0 first).
    pub round: usize,
    pub iteration: usize,
    pub residual: f64,
}

/// Everything about one part under one set of loads.
#[derive(Clone)]
pub struct Problem<'a> {
    /// A closed solid in assembly coordinates, mm.
    pub mesh: &'a Mesh,
    /// The direction layers stack in, in assembly coordinates. Ignored for metals.
    pub build_z: V3,
    pub material: Material,
    /// Needed for printed materials.
    pub print: Option<Print>,
    pub supports: Vec<Support>,
    pub loads: Vec<Load>,
    pub duration: Duration,
    /// Required ratio of strength to stress (default 2).
    pub safety_factor: f64,
    pub grid: GridSize,
    /// 0 = all hardware threads. The result does not depend on it.
    pub threads: usize,
    /// Most solid cells a solve may use (default 2 000 000).
    pub cell_budget: usize,
    /// Relative residual the solver stops at (default 1e-7).
    pub tolerance: f64,
    /// Iteration limit per solve (default 400).
    pub max_iterations: usize,
    pub progress: Option<&'a (dyn Fn(Progress) + Sync)>,
    /// Set to true from any thread to stop: the result is `Unknown::Cancelled`.
    pub cancel: Option<&'a AtomicBool>,
    /// For design loops: when set, each solve reads its tolerance from here
    /// (the bits of an f64) instead of `tolerance`, so the caller can solve
    /// loosely while the design still moves. Default None.
    pub design_tolerance: Option<&'a AtomicU64>,
    /// Mirror planes (a point and a normal, assembly coordinates) the grid
    /// should respect: where a plane is square to a grid axis the grid is
    /// shifted so that the plane lies on a cell boundary, and each cell then
    /// has an exact mirror image. Default empty.
    pub mirror_planes: Vec<([f64; 3], [f64; 3])>,
    /// Gaps narrower than a cell are joined with a warning instead of
    /// `GapNotResolved`, however many cell faces they cover (default
    /// false). For shapes whose only such gaps are the tapering ends of
    /// notches where two members meet: a generated organic part.
    pub narrow_gaps_ok: bool,
}

impl<'a> Problem<'a> {
    pub fn new(mesh: &'a Mesh, material: Material) -> Problem<'a> {
        Problem {
            mesh,
            build_z: [0.0, 0.0, 1.0],
            material,
            print: None,
            supports: Vec::new(),
            loads: Vec::new(),
            duration: Duration::Short,
            safety_factor: 2.0,
            grid: GridSize::Auto,
            threads: 0,
            cell_budget: 2_000_000,
            tolerance: 1e-7,
            max_iterations: 400,
            progress: None,
            cancel: None,
            design_tolerance: None,
            mirror_planes: Vec::new(),
            narrow_gaps_ok: false,
        }
    }
    pub fn fix(mut self, name: &str, region: Region) -> Self {
        self.supports.push(Support { name: name.into(), kind: SupportKind::Fix { region, axes: [true; 3] } });
        self
    }
    pub fn rest(mut self, name: &str, region: Region) -> Self {
        self.supports.push(Support { name: name.into(), kind: SupportKind::Rest { region } });
        self
    }
    pub fn screw(mut self, name: &str, seats: Vec<Seat>, head: f64, d: f64, into: Option<Mesh>) -> Self {
        self.supports.push(Support { name: name.into(), kind: SupportKind::Screw { seats, head, d, into } });
        self
    }
    pub fn force(mut self, name: &str, region: Region, force: V3) -> Self {
        self.loads.push(Load { name: name.into(), kind: LoadKind::Force { region, force } });
        self
    }
    pub fn pressure(mut self, name: &str, region: Region, pressure: f64) -> Self {
        self.loads.push(Load { name: name.into(), kind: LoadKind::Pressure { region, pressure } });
        self
    }
    pub fn torque(mut self, name: &str, region: Region, moment: V3) -> Self {
        self.loads.push(Load { name: name.into(), kind: LoadKind::Torque { region, moment } });
        self
    }
    pub fn gravity(mut self, g: V3) -> Self {
        self.loads.push(Load { name: "gravity".into(), kind: LoadKind::Gravity { g } });
        self
    }
}

/// Why there is no answer. The text says what to change.
#[derive(Clone, Debug, PartialEq)]
pub enum Unknown {
    /// The input cannot be used as it is.
    BadInput(String),
    /// A printed material without walls and infill.
    NoPrintSettings { material: String },
    /// A cyclic load on a material with no fatigue number.
    NoFatigueNumber { material: String },
    /// A support or load selects no surface.
    EmptyRegion { name: String },
    /// The mesh has surface there, but too little for this grid to pick up.
    RegionLostAtGrid { name: String, grid: f64 },
    /// The part, or a piece of it, can still move as a whole.
    NotHeld { reason: String },
    /// At this grid the part falls into pieces that are not all held.
    Disconnected { pieces: usize, loose_at: V3, loose_cells: usize, grid: f64 },
    /// A push-only support kept switching between pushing and lifting.
    RestNotSettled { rounds: usize },
    NotConverged { residual: f64, iterations: usize },
    /// Supports do not carry what the loads apply.
    Unbalanced { relative: f64 },
    /// Fewer than 3 cells through a loaded wall.
    TooCoarse { at: V3, wall: f64, cells: f64, grid: f64, try_grid: Option<f64> },
    /// The grid needed is over the cell budget.
    TooLarge { cells: usize, budget: usize, grid: f64 },
    /// The limit lies inside the error band, also after refining once.
    TooClose { what: String, value: f64, band: f64, limit: f64 },
    /// Two faces of the part closer together than one cell: the grid would join them.
    GapNotResolved { at: V3, faces: usize, grid: f64 },
    /// Supports and load patches cover the part: no place is left where the stress can be judged.
    NotJudged { reason: String },
    /// Movement or strain beyond what a linear solve can describe.
    OutsideValidRange { reason: String },
    Cancelled,
}

fn p3(v: V3) -> String {
    format!("[{:.1}, {:.1}, {:.1}]", v[0], v[1], v[2])
}

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unknown::BadInput(s) => write!(f, "{s}"),
            Unknown::NoPrintSettings { material } => write!(f, "no print settings: \"{material}\" is printed, give walls and infill"),
            Unknown::NoFatigueNumber { material } => write!(f, "no fatigue strength is known for \"{material}\": give one, or do not use a cyclic load"),
            Unknown::EmptyRegion { name } => write!(f, "\"{name}\" selects no surface of the part"),
            Unknown::RegionLostAtGrid { name, grid } => write!(f, "\"{name}\" selects a surface too small for grid {grid} mm; use a smaller grid or a larger region"),
            Unknown::NotHeld { reason } => write!(f, "not held: {reason}"),
            Unknown::Disconnected { pieces, loose_at, loose_cells, grid } => write!(
                f,
                "at grid {grid} mm the part is {pieces} separate pieces and the one at {} ({loose_cells} cells) is not held: a thin feature is lost at this grid (try a smaller grid) or the part is not one solid",
                p3(*loose_at)
            ),
            Unknown::RestNotSettled { rounds } => write!(f, "support pulls and does not settle after {rounds} rounds"),
            Unknown::NotConverged { residual, iterations } => write!(f, "not converged: residual {residual:.0e} after {iterations} iterations"),
            Unknown::Unbalanced { relative } => write!(f, "supports and loads do not balance (off by {relative:.1e} of the load)"),
            Unknown::TooCoarse { at, wall, cells, grid, try_grid } => {
                write!(f, "too coarse: the wall at {} is {wall:.1} mm, {cells:.1} cells at grid {grid} mm", p3(*at))?;
                match try_grid {
                    Some(g) => write!(f, " (try grid {g})"),
                    None => write!(f, " (a grid fine enough is over the cell budget)"),
                }
            }
            Unknown::TooLarge { cells, budget, grid } => write!(f, "grid {grid} mm needs about {cells} cells, over the budget of {budget}"),
            Unknown::TooClose { what, value, band, limit } => write!(f, "too close to call: {what} {value:.3} +- {band:.3} against {limit}"),
            Unknown::GapNotResolved { at, faces, grid } => write!(f, "too coarse: a gap narrower than one cell at {} would be closed at grid {grid} mm ({faces} cell faces); use a smaller grid", p3(*at)),
            Unknown::NotJudged { reason } => write!(f, "strength not judged: {reason}"),
            Unknown::OutsideValidRange { reason } => write!(f, "outside the valid range of the linear solver: {reason}"),
            Unknown::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl std::error::Error for Unknown {}

/// What limits the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    BetweenLayers,
    AlongLayers,
    Yield,
    ScrewSeat,
    /// Printed part pressed across its layers.
    Crushing,
}

impl Mode {
    /// A stable number for byte forms: 1 between layers, 2 along layers, 3 yield, 4 screw seat, 5 crushing.
    pub fn code(&self) -> u8 {
        match self {
            Mode::BetweenLayers => 1,
            Mode::AlongLayers => 2,
            Mode::Yield => 3,
            Mode::ScrewSeat => 4,
            Mode::Crushing => 5,
        }
    }
    /// The mode of a code; None for 0 (nothing known) and unknown codes.
    pub fn from_code(c: u8) -> Option<Mode> {
        [Mode::BetweenLayers, Mode::AlongLayers, Mode::Yield, Mode::ScrewSeat, Mode::Crushing].into_iter().find(|m| m.code() == c)
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::BetweenLayers => "between layers",
            Mode::AlongLayers => "along layers",
            Mode::Yield => "yield",
            Mode::ScrewSeat => "screw seat",
            Mode::Crushing => "crushing",
        }
    }
}

/// What one support carries.
#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub name: String,
    /// Force of the support on the part, N, assembly axes.
    pub force: V3,
    /// Held surface, mm2.
    pub area: f64,
    /// Nodes holding at the end / nodes the support selected (they differ for push-only supports).
    pub holding: usize,
    pub nodes: usize,
    /// Where the force acts: the centre of the reacting grid nodes, weighted
    /// by the size of each node's force (all selected nodes when nothing reacts).
    pub at: V3,
    /// Screws: the pull each seat's screw carries, N (0 when pushed).
    pub screw_pull: Vec<f64>,
    /// Screws: pull over ring area, MPa.
    pub seat_pressure: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub iterations: usize,
    pub residual: f64,
    /// |f - K u| / |f| on the free dofs, computed afresh at the end.
    pub true_residual: f64,
    /// Moment of that residual over (summed load sizes x longest side).
    pub moment_imbalance: f64,
    /// Push-only rounds solved.
    pub rounds: usize,
    pub levels: usize,
    /// Distinct cut-cell matrices.
    pub matrices: usize,
    pub free_dofs: usize,
    /// Solver memory at its peak, bytes (levels, work vectors, fields kept).
    pub bytes: usize,
    pub voxel_s: f64,
    pub setup_s: f64,
    pub solve_s: f64,
    pub post_s: f64,
}

/// Results at one mesh vertex, for colour maps and drawn deformation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexResult {
    /// Movement, mm, assembly axes. NaN where the solution has no cell
    /// within two cells of the vertex.
    pub u: [f32; 3],
    /// Stress over strength for the load duration (1 / safety at this place). NaN where nothing is known.
    pub stress_use: f32,
    /// Equivalent (von Mises) stress, MPa: the stress solid material carries
    /// at the local strain, as in `StressAt`. NaN where nothing is known.
    pub stress: f32,
    /// Its parts in the print's axes, MPa, as in `StressAt`: the larger
    /// principal stress within the layers (signed), the pull across the
    /// layers (0 under compression), the shear between layers. For a
    /// material that is not printed the axes are the part's build axes.
    pub along_layers: f32,
    pub across_layers: f32,
    pub layer_shear: f32,
    /// The mode that governs here: `Mode::code()` (0 where nothing is known).
    pub mode: u8,
    /// False next to supports and load patches, where the stress is not
    /// judged, and where nothing is known.
    pub judged: bool,
}

impl VertexResult {
    /// True when both the movement and the stress are known here.
    pub fn known(&self) -> bool {
        !self.u[0].is_nan() && !self.stress.is_nan()
    }
}

/// Version of the byte layout of `surface_to_bytes`.
pub const SURFACE_BYTES_VERSION: u32 = 3;

/// A compact byte form of per-vertex results: "RSVF", version, count (all
/// little-endian u32), then 34 bytes per vertex: u (3 x f32), stress_use,
/// stress, along_layers, across_layers, layer_shear (f32 each), mode (u8),
/// judged (u8). An unknown value is the one NaN 0x7fc00000. The same input
/// gives the same bytes.
pub fn surface_to_bytes(v: &[VertexResult]) -> Vec<u8> {
    let mut b = Vec::with_capacity(12 + 34 * v.len());
    b.extend_from_slice(b"RSVF");
    b.extend_from_slice(&SURFACE_BYTES_VERSION.to_le_bytes());
    b.extend_from_slice(&(v.len() as u32).to_le_bytes());
    for x in v {
        for f in [x.u[0], x.u[1], x.u[2], x.stress_use, x.stress, x.along_layers, x.across_layers, x.layer_shear] {
            b.extend_from_slice(&if f.is_nan() { f32::NAN } else { f }.to_le_bytes());
        }
        b.push(x.mode);
        b.push(x.judged as u8);
    }
    b
}

/// Reads what `surface_to_bytes` wrote; None for another version or a damaged block.
pub fn surface_from_bytes(b: &[u8]) -> Option<Vec<VertexResult>> {
    if b.len() < 12 || &b[0..4] != b"RSVF" || u32::from_le_bytes(b[4..8].try_into().ok()?) != SURFACE_BYTES_VERSION {
        return None;
    }
    let n = u32::from_le_bytes(b[8..12].try_into().ok()?) as usize;
    if b.len() != 12 + 34 * n {
        return None;
    }
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    Some((0..n).map(|i| 12 + 34 * i).map(|o| VertexResult { u: [f(o), f(o + 4), f(o + 8)], stress_use: f(o + 12), stress: f(o + 16), along_layers: f(o + 20), across_layers: f(o + 24), layer_shear: f(o + 28), mode: b[o + 32], judged: b[o + 33] != 0 }).collect())
}

/// Stress at a point, in the print's axes (z across the layers), MPa.
/// The stress is the one solid material would carry at the local strain
/// (solid-equivalent). In the infill the averaged stress is lower by the
/// infill share squared; `safety` already uses the infill's own strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StressAt {
    /// xx yy zz yz xz xy
    pub tensor: [f64; 6],
    /// Largest principal stress within the layer, by size (sign kept).
    pub along_layers: f64,
    /// Pull across the layers (0 when pushed together).
    pub across_layers: f64,
    /// Shear between layers.
    pub layer_shear: f64,
    pub von_mises: f64,
    /// Strength / stress for the problem's duration at this point.
    pub safety: f64,
    pub in_mount_zone: bool,
}

/// The answer on one grid.
pub struct Solved {
    pub frame: Frame,
    pub solid_cells: usize,
    /// Volume of the cells, mm3 (the mesh volume up to the sub-cell size).
    pub volume: f64,
    /// Mass with shell and infill, g.
    pub mass: f64,
    /// Largest movement, mm, and where.
    pub max_deflection: f64,
    pub max_deflection_at: V3,
    /// Strength for this load duration / stress at the worst judged place
    /// (the required safety factor is not in it).
    pub safety: f64,
    pub mode: Mode,
    pub safety_at: V3,
    /// True when `safety_at` lies within three cells of a sharp inner corner of
    /// the mesh (faces meeting at more than 30 degrees, hollow side out): the
    /// stress there has no finite peak and the safety moves with the grid.
    pub safety_at_sharp_corner: bool,
    /// The same ratio inside mount and load zones, where the stress is an
    /// artefact of how supports are modelled. Not judged; reported as a note.
    pub mount_zone_safety: f64,
    /// Factor on strength, factor on stiffness that the duration applied.
    pub duration_factors: (f64, f64),
    pub reactions: Vec<Reaction>,
    /// Sum of all applied loads, N.
    pub applied: V3,
    /// |reactions + applied| over the sum of the sizes of all nodal loads.
    pub imbalance: f64,
    /// Share of the material's grid nodes where strength was judged (the rest lies in mount and load zones).
    pub judged_share: f64,
    /// Largest strain at a judged place.
    pub max_strain: f64,
    /// Thinnest wall among the places stressed over a quarter of the peak, mm, and where.
    pub thinnest_loaded_wall: f64,
    pub thinnest_loaded_wall_at: V3,
    pub warnings: Vec<String>,
    pub stats: Stats,
    pub(crate) level: Level,
    pub(crate) u: Vec<f64>,
    pub(crate) strain: Vec<[f64; 6]>,
    /// Per node: 0 no material, else factor on stress for judging (1 shell, sqrt(share) infill).
    pub(crate) judge: Vec<f32>,
    pub(crate) zone: Vec<bool>,
    pub(crate) cindex: Index,
    pub(crate) surf: Surface,
    pub(crate) c: C6,
    pub(crate) q: [[f64; 3]; 3],
    pub(crate) strength: [f64; 3],
    pub(crate) printed: bool,
    pub(crate) thick: Vec<f32>,
    pub(crate) fill: Vec<f32>,
}

/// Sample points of the part's surface.
pub(crate) struct Surface {
    /// Assembly coordinates.
    pos: Vec<V3>,
    tri: Vec<u32>,
    area: Vec<f32>,
    /// Outward unit normal per triangle, assembly axes.
    normal: Vec<V3>,
}

impl Surface {
    fn new(m: &Mesh, h: f64) -> Surface {
        let total = m.area();
        let pitch = (0.5 * h).max((total / 4.0e6).sqrt());
        let mut s = Surface { pos: Vec::new(), tri: Vec::new(), area: Vec::new(), normal: Vec::new() };
        for t in 0..m.tris.len() {
            let [a, b, c] = m.tri(t);
            let n = cross(sub(b, a), sub(c, a));
            let ar = 0.5 * norm(n);
            s.normal.push(unit(n));
            if ar == 0.0 {
                continue;
            }
            let edge = norm(sub(b, a)).max(norm(sub(c, a))).max(norm(sub(c, b)));
            let k = ((edge / pitch).ceil() as usize).clamp(1, 4096);
            // Three points per small triangle: exact for the products of
            // linear shape functions a flat face brings.
            let da = (ar / (3 * k * k) as f64) as f32;
            let kf = k as f64;
            let mut put = |u: f64, v: f64| {
                s.pos.push(add(a, add(mul(sub(b, a), u / kf), mul(sub(c, a), v / kf))));
                s.tri.push(t as u32);
                s.area.push(da);
            };
            let (p, q) = (1.0 / 6.0, 2.0 / 3.0);
            for i in 0..k {
                for j in 0..k - i {
                    let (u, v) = (i as f64, j as f64);
                    put(u + p, v + p);
                    put(u + q, v + p);
                    put(u + p, v + q);
                    if j + 1 < k - i {
                        put(u + 1.0 - p, v + 1.0 - p);
                        put(u + 1.0 - q, v + 1.0 - p);
                        put(u + 1.0 - p, v + 1.0 - q);
                    }
                }
            }
        }
        s
    }
}

enum Picker<'a> {
    All,
    Box(V3, V3),
    On(TriGrid, V3, V3, f64),
    Near(&'a [V3], f64),
}

impl<'a> Picker<'a> {
    fn new(r: &'a Region) -> Picker<'a> {
        match r {
            Region::All => Picker::All,
            Region::Box { lo, hi } => {
                let e = 1e-6;
                Picker::Box([0, 1, 2].map(|a| lo[a].min(hi[a]) - e), [0, 1, 2].map(|a| lo[a].max(hi[a]) + e))
            }
            Region::On { mesh, d } => {
                let tris: Vec<[V3; 3]> = (0..mesh.tris.len()).map(|t| mesh.tri(t)).collect();
                let (lo, hi) = mesh.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
                let ext = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
                let class = vec![0u8; tris.len()];
                Picker::On(TriGrid::new(tris, class, (ext / 48.0).max(*d).max(1e-9)), lo.map(|x| x - d), hi.map(|x| x + d), *d)
            }
            Region::Near { points, d } => Picker::Near(points, *d),
        }
    }
    fn has(&self, p: V3) -> bool {
        match self {
            Picker::All => true,
            Picker::Box(lo, hi) => (0..3).all(|a| p[a] >= lo[a] && p[a] <= hi[a]),
            Picker::On(g, lo, hi, d) => (0..3).all(|a| p[a] >= lo[a] && p[a] <= hi[a]) && g.within(p, *d),
            Picker::Near(pts, d) => pts.iter().any(|q| norm(sub(p, *q)) <= *d),
        }
    }
}

/// A surface sample tied to the grid.
#[derive(Clone, Copy)]
struct Patch {
    cell: u32,
    /// Position within the cell, 0 to 1 per axis (a little outside when the
    /// sample's own cell holds no material).
    t: [f32; 3],
    area: f32,
    tri: u32,
    /// Position in cells.
    pos: V3,
}

fn shape(t: [f32; 3]) -> [f64; 8] {
    let mut n = [1.0f64; 8];
    for (q, nq) in n.iter_mut().enumerate() {
        for a in 0..3 {
            *nq *= if q >> a & 1 == 1 { t[a] as f64 } else { 1.0 - t[a] as f64 };
        }
    }
    n
}

pub(crate) struct Setup {
    pub frame: Frame,
    pub cindex: Index,
    pub surf: Surface,
}

impl Setup {
    /// The samples a picker selects, each with the cell that carries it.
    fn patches(&self, topo: &Topo, pick: &dyn Fn(usize, V3) -> bool) -> Vec<Patch> {
        let n = self.frame.n;
        let mut out = Vec::new();
        for i in 0..self.surf.pos.len() {
            let p = self.surf.pos[i];
            if !pick(i, p) {
                continue;
            }
            let pc = self.frame.to_cells(p);
            let ng = self.frame.vec_to_grid(self.surf.normal[self.surf.tri[i] as usize]);
            for step in [0.02, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0] {
                let q = sub(pc, mul(ng, step));
                if (0..3).any(|a| q[a] < 0.0 || q[a] >= n[a] as f64) {
                    continue;
                }
                let ijk = q.map(|x| x.floor() as u32);
                let c = self.cindex.get(Topo::cell_key(&n, ijk));
                if c == NONE {
                    continue;
                }
                let t = [0, 1, 2].map(|a| ((pc[a] - ijk[a] as f64).clamp(-1.0, 2.0)) as f32);
                out.push(Patch { cell: c, t, area: self.surf.area[i], tri: self.surf.tri[i], pos: pc });
                break;
            }
        }
        let _ = topo;
        out
    }

    fn region(&self, topo: &Topo, r: &Region) -> Vec<Patch> {
        let pk = Picker::new(r);
        self.patches(topo, &|_, p| pk.has(p))
    }

    /// The node that holds a patch: the nearest one on the cell face that looks outward.
    fn face_node(&self, topo: &Topo, p: &Patch) -> u32 {
        let ng = self.frame.vec_to_grid(self.surf.normal[p.tri as usize]);
        let mut a = 0;
        for k in 1..3 {
            if ng[k].abs() > ng[a].abs() + 1e-9 {
                a = k;
            }
        }
        let mut q = 0;
        for k in 0..3 {
            let bit = if k == a { ng[a] > 0.0 } else { p.t[k] >= 0.5 };
            q |= (bit as usize) << k;
        }
        topo.cell_nodes[p.cell as usize][q]
    }
}

fn sym_eig3(s: &[f64; 6]) -> [f64; 3] {
    // Jacobi sweeps on [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]].
    let mut a = [[s[0], s[5], s[4]], [s[5], s[1], s[3]], [s[4], s[3], s[2]]];
    for _ in 0..12 {
        let off = a[0][1].abs() + a[0][2].abs() + a[1][2].abs();
        if off < 1e-14 * (a[0][0].abs() + a[1][1].abs() + a[2][2].abs()) + 1e-300 {
            break;
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q] == 0.0 {
                continue;
            }
            let th = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = th.signum() / (th.abs() + (th * th + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let sn = t * c;
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - sn * akq;
                a[k][q] = sn * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - sn * aqk;
                a[q][k] = sn * apk + c * aqk;
            }
        }
    }
    [a[0][0], a[1][1], a[2][2]]
}

/// Eigenvalues (ascending) and vectors of a symmetric 6 x 6 matrix.
fn sym_eig6(mut a: [[f64; 6]; 6]) -> ([f64; 6], [[f64; 6]; 6]) {
    let mut v = [[0.0; 6]; 6];
    for (i, r) in v.iter_mut().enumerate() {
        r[i] = 1.0;
    }
    for _ in 0..60 {
        let mut off = 0.0;
        for p in 0..6 {
            for q in p + 1..6 {
                off += a[p][q] * a[p][q];
            }
        }
        if off < 1e-30 {
            break;
        }
        for p in 0..6 {
            for q in p + 1..6 {
                if a[p][q].abs() < 1e-300 {
                    continue;
                }
                let th = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
                let t = if th >= 0.0 { 1.0 } else { -1.0 } / (th.abs() + (th * th + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..6 {
                    let (akp, akq) = (a[k][p], a[k][q]);
                    a[k][p] = c * akp - s * akq;
                    a[k][q] = s * akp + c * akq;
                }
                for k in 0..6 {
                    let (apk, aqk) = (a[p][k], a[q][k]);
                    a[p][k] = c * apk - s * aqk;
                    a[q][k] = s * apk + c * aqk;
                }
                for k in 0..6 {
                    let (vkp, vkq) = (v[k][p], v[k][q]);
                    v[k][p] = c * vkp - s * vkq;
                    v[k][q] = s * vkp + c * vkq;
                }
            }
        }
    }
    let mut order = [0, 1, 2, 3, 4, 5];
    order.sort_by(|i, j| a[*i][*i].partial_cmp(&a[*j][*j]).unwrap());
    let mut val = [0.0; 6];
    let mut vec = [[0.0; 6]; 6];
    for (k, o) in order.iter().enumerate() {
        val[k] = a[*o][*o];
        for r in 0..6 {
            vec[k][r] = v[r][*o];
        }
    }
    (val, vec)
}

/// Rows of the rigid motions at position x: movement = row . (shift, turn).
fn rigid_rows(x: V3) -> [[f64; 6]; 3] {
    [[1.0, 0.0, 0.0, 0.0, x[2], -x[1]], [0.0, 1.0, 0.0, -x[2], 0.0, x[0]], [0.0, 0.0, 1.0, x[1], -x[0], 0.0]]
}

/// Solves a 6 x 6 system by elimination with pivoting; `None` when singular.
fn solve6(mut m: [[f64; 7]; 6]) -> Option<[f64; 6]> {
    let top = m.iter().flat_map(|r| r[..6].iter()).fold(0.0f64, |a, b| a.max(b.abs()));
    for col in 0..6 {
        let mut p = col;
        for r in col + 1..6 {
            if m[r][col].abs() > m[p][col].abs() {
                p = r;
            }
        }
        if m[p][col].abs() <= 1e-10 * top {
            return None;
        }
        m.swap(col, p);
        let d = m[col][col];
        for x in m[col].iter_mut() {
            *x /= d;
        }
        for r in 0..6 {
            if r != col {
                let f = m[r][col];
                for x in 0..7 {
                    m[r][x] -= f * m[col][x];
                }
            }
        }
    }
    Some([m[0][6], m[1][6], m[2][6], m[3][6], m[4][6], m[5][6]])
}

/// Stress in the print's axes from stress in grid axes: Q^T s Q.
fn to_print_axes(s: &[f64; 6], q: &[[f64; 3]; 3]) -> [f64; 6] {
    let m = [[s[0], s[5], s[4]], [s[5], s[1], s[3]], [s[4], s[3], s[2]]];
    let mut t = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                t[i][j] += m[i][k] * q[k][j];
            }
        }
    }
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                r[i][j] += q[k][i] * t[k][j];
            }
        }
    }
    [r[0][0], r[1][1], r[2][2], r[1][2], r[0][2], r[0][1]]
}

/// (along layers, pull across, shear between) from stress in print axes.
fn layer_parts(s: &[f64; 6]) -> (f64, f64, f64) {
    let mean = 0.5 * (s[0] + s[1]);
    let rad = (0.25 * (s[0] - s[1]).powi(2) + s[5] * s[5]).sqrt();
    let along = if (mean + rad).abs() >= (mean - rad).abs() { mean + rad } else { mean - rad };
    (along, s[2].max(0.0), (s[3] * s[3] + s[4] * s[4]).sqrt())
}

impl Solved {
    /// Stress / strength (before the duration factor) and the governing mode.
    fn utilisation(&self, n: usize) -> (f64, Mode) {
        let s = c_times(&self.c, &self.strain[n]);
        let k = self.judge[n] as f64;
        if !self.printed {
            return (k * von_mises(&s) / self.strength[0], Mode::Yield);
        }
        let sp = to_print_axes(&s, &self.q);
        let (along, pull, shear) = layer_parts(&sp);
        let press = (-sp[2]).max(0.0);
        let a = along.abs() / self.strength[0];
        let b = ((pull / self.strength[1]).powi(2) + (shear / self.strength[2]).powi(2)).sqrt();
        // Pressed across the layers: no compression data, so the tensile
        // strength along the layers stands in (materials reference 5.7).
        let c = press / self.strength[0];
        if c > a && c > b {
            (k * c, Mode::Crushing)
        } else if b > a {
            (k * b, Mode::BetweenLayers)
        } else {
            (k * a, Mode::AlongLayers)
        }
    }

    fn node_pos(&self, n: usize) -> V3 {
        let q = self.level.topo.node_ijk[n];
        self.frame.to_asm([q[0] as f64, q[1] as f64, q[2] as f64])
    }

    /// The cell holding point `p` (assembly coordinates) or the nearest one
    /// within a cell and a half, and the position within it.
    fn locate(&self, p: V3) -> Option<(usize, [f32; 3])> {
        let pc = self.frame.to_cells(p);
        let n = self.frame.n;
        let mut best: Option<(f64, usize, [u32; 3])> = None;
        let base = pc.map(|x| x.floor() as i64);
        for dz in -2..=2i64 {
            for dy in -2..=2i64 {
                for dx in -2..=2i64 {
                    let q = [base[0] + dx, base[1] + dy, base[2] + dz];
                    if (0..3).any(|a| q[a] < 0 || q[a] >= n[a] as i64) {
                        continue;
                    }
                    let ijk = q.map(|x| x as u32);
                    let c = self.cindex.get(Topo::cell_key(&n, ijk));
                    if c == NONE {
                        continue;
                    }
                    // Distance from the point to the cell's box.
                    let d2: f64 = (0..3).map(|a| (q[a] as f64 - pc[a]).max(pc[a] - q[a] as f64 - 1.0).max(0.0).powi(2)).sum();
                    if best.map_or(true, |b| d2 < b.0) {
                        best = Some((d2, c as usize, ijk));
                    }
                }
            }
        }
        let (d2, c, ijk) = best?;
        if d2 > 2.25 {
            return None;
        }
        Some((c, [0, 1, 2].map(|a| (pc[a] - ijk[a] as f64).clamp(0.0, 1.0) as f32)))
    }

    /// Movement of the point `p` (assembly coordinates), mm. `None` when `p`
    /// is not in or next to the part.
    pub fn displacement_at(&self, p: V3) -> Option<V3> {
        let (c, t) = self.locate(p)?;
        let w = shape(t);
        let mut u = [0.0; 3];
        for (q, n) in self.level.topo.cell_nodes[c].iter().enumerate() {
            for a in 0..3 {
                u[a] += w[q] * self.u[3 * *n as usize + a];
            }
        }
        Some(self.frame.vec_to_asm(u))
    }

    /// Stress at the grid node nearest to `p`, averaged over the cells
    /// around it. `None` when `p` is not in or next to the part's material.
    pub fn stress_at(&self, p: V3) -> Option<StressAt> {
        let (c, t) = self.locate(p)?;
        let nodes = self.level.topo.cell_nodes[c];
        let mut best: Option<(f64, usize)> = None;
        for (q, n) in nodes.iter().enumerate() {
            if self.judge[*n as usize] == 0.0 {
                continue;
            }
            let d: f64 = (0..3).map(|a| ((q >> a & 1) as f64 - t[a] as f64).powi(2)).sum();
            if best.map_or(true, |b| d < b.0) {
                best = Some((d, *n as usize));
            }
        }
        let n = best?.1;
        let s = to_print_axes(&c_times(&self.c, &self.strain[n]), &self.q);
        let (along, pull, shear) = layer_parts(&s);
        let (ut, _) = self.utilisation(n);
        Some(StressAt {
            tensor: s,
            along_layers: along,
            across_layers: pull,
            layer_shear: shear,
            von_mises: von_mises(&s),
            safety: self.duration_factors.0 / ut,
            in_mount_zone: self.zone[n],
        })
    }

    /// Results at the vertices of a mesh (the part's own, or any mesh on
    /// it), in the mesh's vertex order, from this solution.
    pub fn surface(&self, m: &Mesh) -> Vec<VertexResult> {
        m.verts
            .iter()
            .map(|p| {
                let nan = f32::NAN;
                let mut v = VertexResult { u: [nan; 3], stress_use: nan, stress: nan, along_layers: nan, across_layers: nan, layer_shear: nan, mode: 0, judged: false };
                if let Some(u) = self.displacement_at(*p) {
                    v.u = [u[0] as f32, u[1] as f32, u[2] as f32];
                }
                // Stress: weighed between the cell's nodes that have material
                // (the weights of the others are shared out), so the picture
                // has no jumps inside a cell. No value is above the largest
                // node value. Mode and `judged` are the nearest node's.
                if let (Some((c, t)), Some(near)) = (self.locate(*p), self.judged_node(*p)) {
                    let w = shape(t);
                    let (mut sum, mut acc) = (0.0f64, [0.0f64; 5]);
                    for (q, n) in self.level.topo.cell_nodes[c].iter().enumerate() {
                        let n = *n as usize;
                        if self.judge[n] == 0.0 || w[q] <= 0.0 {
                            continue;
                        }
                        let sp = to_print_axes(&c_times(&self.c, &self.strain[n]), &self.q);
                        let (along, pull, shear) = layer_parts(&sp);
                        let vals = [self.utilisation(n).0 / self.duration_factors.0, von_mises(&sp), along, pull, shear];
                        for k in 0..5 {
                            acc[k] += w[q] as f64 * vals[k];
                        }
                        sum += w[q] as f64;
                    }
                    if sum > 1e-6 {
                        v.stress_use = (acc[0] / sum) as f32;
                        v.stress = (acc[1] / sum) as f32;
                        (v.along_layers, v.across_layers, v.layer_shear) = ((acc[2] / sum) as f32, (acc[3] / sum) as f32, (acc[4] / sum) as f32);
                    } else {
                        // All the weight lies on nodes without material: the nearest one with it.
                        let (ut, _) = self.utilisation(near);
                        v.stress_use = (ut / self.duration_factors.0) as f32;
                        let sp = to_print_axes(&c_times(&self.c, &self.strain[near]), &self.q);
                        let (along, pull, shear) = layer_parts(&sp);
                        v.stress = von_mises(&sp) as f32;
                        (v.along_layers, v.across_layers, v.layer_shear) = (along as f32, pull as f32, shear as f32);
                    }
                    v.mode = self.utilisation(near).1.code();
                    v.judged = !self.zone[near];
                }
                v
            })
            .collect()
    }

    /// The nearest node with material of the cell that holds `p`.
    fn judged_node(&self, p: V3) -> Option<usize> {
        let (c, t) = self.locate(p)?;
        let mut best: Option<(f64, usize)> = None;
        for (q, n) in self.level.topo.cell_nodes[c].iter().enumerate() {
            if self.judge[*n as usize] == 0.0 {
                continue;
            }
            let d: f64 = (0..3).map(|a| ((q >> a & 1) as f64 - t[a] as f64).powi(2)).sum();
            if best.map_or(true, |b| d < b.0) {
                best = Some((d, *n as usize));
            }
        }
        best.map(|b| b.1)
    }

    fn region_nodes(&self, r: &Region) -> Vec<u32> {
        let pk = Picker::new(r);
        let n = self.frame.n;
        let mut out = Vec::new();
        for i in 0..self.surf.pos.len() {
            let p = self.surf.pos[i];
            if !pk.has(p) {
                continue;
            }
            let pc = self.frame.to_cells(p);
            let ng = self.frame.vec_to_grid(self.surf.normal[self.surf.tri[i] as usize]);
            for step in [0.02, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0] {
                let q = sub(pc, mul(ng, step));
                if (0..3).any(|a| q[a] < 0.0 || q[a] >= n[a] as f64) {
                    continue;
                }
                let c = self.cindex.get(Topo::cell_key(&n, q.map(|x| x.floor() as u32)));
                if c != NONE {
                    out.extend_from_slice(&self.level.topo.cell_nodes[c as usize]);
                    break;
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Rigid motion (shift at the centroid, turn vector in radians) that best
    /// fits the movement of a region, in grid axes.
    fn fit_rigid(&self, nodes: &[u32]) -> Option<(V3, V3)> {
        if nodes.len() < 3 {
            return None;
        }
        let mut c = [0.0; 3];
        for n in nodes {
            let q = self.level.topo.node_ijk[*n as usize];
            for a in 0..3 {
                c[a] += q[a] as f64;
            }
        }
        let c = mul(c, 1.0 / nodes.len() as f64);
        let mut m = [[0.0f64; 7]; 6];
        for n in nodes {
            let q = self.level.topo.node_ijk[*n as usize];
            let x = [q[0] as f64 - c[0], q[1] as f64 - c[1], q[2] as f64 - c[2]];
            let rows = rigid_rows(x);
            for a in 0..3 {
                let ua = self.u[3 * *n as usize + a];
                for i in 0..6 {
                    m[i][6] += rows[a][i] * ua;
                    for j in 0..6 {
                        m[i][j] += rows[a][i] * rows[a][j];
                    }
                }
            }
        }
        let s = solve6(m)?;
        // Positions were in cells: turn = (mm per cell) / (mm per cell size).
        Some(([s[0], s[1], s[2]], mul([s[3], s[4], s[5]], 1.0 / self.frame.h)))
    }

    /// Mean movement of a surface region, mm, assembly axes.
    pub fn mean_displacement(&self, r: &Region) -> Option<V3> {
        let nodes = self.region_nodes(r);
        if nodes.is_empty() {
            return None;
        }
        let mut u = [0.0; 3];
        for n in &nodes {
            for a in 0..3 {
                u[a] += self.u[3 * *n as usize + a];
            }
        }
        Some(self.frame.vec_to_asm(mul(u, 1.0 / nodes.len() as f64)))
    }

    /// Angle in degrees by which region `a` turns against region `b`: each
    /// region's movement is fitted by a rigid motion and the two turns are
    /// compared. `None` when a region selects no surface or lies on one line.
    pub fn bend_angle(&self, a: &Region, b: &Region) -> Option<f64> {
        let (_, wa) = self.fit_rigid(&self.region_nodes(a))?;
        let (_, wb) = self.fit_rigid(&self.region_nodes(b))?;
        Some(norm(sub(wa, wb)).to_degrees())
    }

    /// A fingerprint of the displacement field's bits: equal for equal results.
    pub fn fingerprint(&self) -> u64 {
        reopenscad_solve::par::hash_bits(&self.u)
    }

    /// Local wall thickness at `p`, mm (at most 12 cells are told apart).
    pub fn thickness_at(&self, p: V3) -> Option<f64> {
        let (c, _) = self.locate(p)?;
        Some(self.thick[c] as f64 * self.frame.h)
    }
}

fn cancelled(p: &Problem) -> bool {
    p.cancel.map_or(false, |c| c.load(Ordering::Relaxed))
}

/// Solves the problem on a grid of cell size `h` (mm) along `axes`.
/// What a design loop outside this crate (lighten) sees after each solve.
pub struct DesignStep<'a> {
    /// The grid: axes, corner, cell size.
    pub frame: &'a Frame,
    /// Grid position of every stored cell, in grid order (x fastest... as stored).
    pub cell_ijk: &'a [[u32; 3]],
    /// Share of each cell inside the mesh, 0 to 1.
    pub fill: &'a [f32],
    /// Stiffness multiplier of each cell from the print model (1 = solid).
    pub base: &'a [f32],
    /// Cells that touch a supported or loaded grid node.
    pub pinned: &'a [bool],
    /// Cells that touch a supported grid node.
    pub held: &'a [bool],
    /// Twice the strain energy of each cell at its current stiffness, N mm.
    pub energy: &'a [f64],
    /// Work of the loads: sum of force x movement, N mm.
    pub compliance: f64,
    /// Largest movement of a grid node, mm.
    pub max_movement: f64,
    /// Solver iterations and push-only rounds of this solve.
    pub iterations: usize,
    pub rounds: usize,
    /// Per cell: (stress / strength for the duration) squared at the cell's
    /// centre, for solid material at the cell's strain. For a printed
    /// plastic with layers the measure is the smooth sum
    /// (stress within the layers, von Mises of its three parts / strength along) ^2
    /// + (pull across the layers / strength across) ^2
    /// + (pressure across / strength along) ^2
    /// + (shear between layers / shear strength between layers) ^2;
    /// for any other material (von Mises / strength) ^2.
    pub use2: &'a [f64],
    /// After `DesignAnswer::Adjoint(w)`: per cell, how the sum over cells of
    /// w x use2 changes when the cell's multiplier rises by one, through the
    /// movements alone (the adjoint sensitivity). `None` in the step after a solve.
    pub mutual: Option<&'a [f64]>,
}

/// The answer of a design loop to a step.
pub enum DesignAnswer {
    /// Solve again with the stiffness of cell c multiplied by this (0 leaves the cell out).
    Solve(Vec<f32>),
    /// One more solve with the same stiffness: the sensitivity of the sum
    /// over cells of weight x `use2` to every cell's multiplier. The hook is
    /// called again with `mutual` filled in.
    Adjoint(Vec<f64>),
    End,
}

/// As `DesignHook`, with the adjoint solve on offer.
pub type DesignHookWith<'h> = &'h mut dyn FnMut(&DesignStep) -> DesignAnswer;

/// (stress / strength) squared of `DesignStep::use2` from the stress in the
/// print's axes, and its slope by each stress part.
fn fail2(sp: &[f64; 6], st: &[f64; 3], layered: bool) -> (f64, [f64; 6]) {
    if !layered {
        let (a, b, c) = (sp[0], sp[1], sp[2]);
        let k = 1.0 / (st[0] * st[0]);
        let v = a * a + b * b + c * c - a * b - b * c - c * a + 3.0 * (sp[3] * sp[3] + sp[4] * sp[4] + sp[5] * sp[5]);
        return (k * v, [k * (2.0 * a - b - c), k * (2.0 * b - c - a), k * (2.0 * c - a - b), k * 6.0 * sp[3], k * 6.0 * sp[4], k * 6.0 * sp[5]]);
    }
    let (ka, kz, ks) = (1.0 / (st[0] * st[0]), 1.0 / (st[1] * st[1]), 1.0 / (st[2] * st[2]));
    let (a, b) = (sp[0], sp[1]);
    let kn = if sp[2] > 0.0 { kz } else { ka };
    let v = ka * (a * a - a * b + b * b + 3.0 * sp[5] * sp[5]) + kn * sp[2] * sp[2] + ks * (sp[3] * sp[3] + sp[4] * sp[4]);
    (v, [ka * (2.0 * a - b), ka * (2.0 * b - a), 2.0 * kn * sp[2], 2.0 * ks * sp[3], 2.0 * ks * sp[4], ka * 6.0 * sp[5]])
}


/// The answer of a design loop: `Some(m)` solves again with the stiffness of
/// cell c multiplied by `m[c]` (on top of `base`); `None` ends the loop.
/// A multiplier of 0 leaves the cell out of that solve: grid nodes with no
/// other cell do not move and cost nothing. What is left must still hang
/// together and be held, which is the caller's to see to.
pub type DesignHook<'h> = &'h mut dyn FnMut(&DesignStep) -> Option<Vec<f32>>;

/// `solve_on` with a design loop: after every solve `hook` may change the
/// cells' stiffness and ask for another solve, warm-started from the last
/// movement. `axes`: grid axes in assembly coordinates (columns), or None for
/// the part's dominant faces. The returned `Solved` belongs to the last
/// stiffness; its mass and volume are still the whole mesh's.
/// Gravity loads are those of the whole mesh throughout.
pub fn solve_design(p: &Problem, axes: Option<[[f64; 3]; 3]>, h: f64, hook: DesignHook) -> Result<Solved, Unknown> {
    solve_design_with(p, axes, h, &mut |s: &DesignStep| match hook(s) {
        Some(m) => DesignAnswer::Solve(m),
        None => DesignAnswer::End,
    })
}

/// `solve_design` with a hook that may also ask for adjoint sensitivities.
pub fn solve_design_with(p: &Problem, axes: Option<[[f64; 3]; 3]>, h: f64, hook: DesignHookWith) -> Result<Solved, Unknown> {
    let par = if p.threads == 0 { Par::all() } else { Par::new(p.threads) };
    solve_core(p, axes.unwrap_or_else(|| dominant_axes(p.mesh)), h, &par, Some(hook))
}

pub(crate) fn solve_at(p: &Problem, axes: [[f64; 3]; 3], h: f64, par: &Par) -> Result<Solved, Unknown> {
    solve_core(p, axes, h, par, None)
}

fn solve_core(p: &Problem, axes: [[f64; 3]; 3], h: f64, par: &Par, mut design: Option<DesignHookWith>) -> Result<Solved, Unknown> {
    let t0 = Instant::now();
    let mut warnings: Vec<String> = Vec::new();
    let mat = &p.material;
    if let Some(e) = mat.problem() {
        return Err(Unknown::BadInput(e));
    }
    if !(h > 0.0) || !h.is_finite() {
        return Err(Unknown::BadInput(format!("grid size must be positive, got {h}")));
    }
    if !(p.safety_factor > 0.0) {
        return Err(Unknown::BadInput(format!("safety factor must be positive, got {}", p.safety_factor)));
    }
    // A resin has no layers: from here on it is a solid judged by yield, like a metal.
    let layered = mat.printed && !mat.is_resin();
    if mat.is_resin() && p.print.is_some() {
        return Err(Unknown::BadInput(format!("\"{}\" is a resin: it is solid, walls and infill do not apply; leave the print settings out", mat.name)));
    }
    let print = match (layered, p.print) {
        (true, None) => return Err(Unknown::NoPrintSettings { material: mat.name.clone() }),
        (true, Some(pr)) => {
            if pr.walls == 0 && pr.infill <= 0.0 {
                return Err(Unknown::NoPrintSettings { material: mat.name.clone() });
            }
            if !(pr.line_width > 0.0 && pr.layer_height > 0.0) {
                return Err(Unknown::BadInput("line width and layer height must be positive".into()));
            }
            Some(pr)
        }
        (false, _) => None,
    };
    let (k_strength, k_stiff) = p.duration.factors(mat).ok_or(Unknown::NoFatigueNumber { material: mat.name.clone() })?;
    if p.supports.is_empty() {
        return Err(Unknown::NotHeld { reason: "the part has no support; add a fix, rest or screw".into() });
    }
    if norm(p.build_z) == 0.0 {
        return Err(Unknown::BadInput("the print direction is a zero vector".into()));
    }
    let mesh_volume = p.mesh.volume();
    if p.mesh.is_empty() || !(mesh_volume > 0.0) {
        return Err(Unknown::BadInput("the part is empty or not a closed solid with outward faces".into()));
    }
    let estimate = mesh_volume / h.powi(3);
    if estimate > 1.3 * p.cell_budget as f64 + 1000.0 {
        return Err(Unknown::TooLarge { cells: estimate as usize, budget: p.cell_budget, grid: h });
    }
    let report = |stage: &'static str, cells: usize, round: usize, it: usize, res: f64| {
        if let Some(f) = p.progress {
            f(Progress { stage, grid: h, solid_cells: cells, round, iteration: it, residual: res });
        }
    };
    report("cells", 0, 0, 0, 0.0);
    let mut frame = frame_for(p.mesh, axes, h);
    for (point, normal) in &p.mirror_planes {
        let ng = frame.vec_to_grid(*normal);
        let len = norm(ng);
        for a in 0..3 {
            if len > 0.0 && ng[a].abs() > 0.999 * len {
                // Cell coordinate of the plane along this axis: make it a whole number.
                let at = frame.to_cells(*point)[a];
                let off = at - at.floor();
                if off > 1e-9 && off < 1.0 - 1e-9 {
                    let shift = (1.0 - off) * h;
                    frame.origin[a] -= shift;
                    frame.n[a] += 1;
                }
            }
        }
    }
    let mut vox = voxelise(p.mesh, frame);
    let mut cells = vox.cells.len();
    if cells == 0 {
        return Err(Unknown::TooCoarse { at: [0.0; 3], wall: 0.0, cells: 0.0, grid: h, try_grid: None });
    }
    if cells > p.cell_budget.saturating_add(p.cell_budget / 2) {
        return Err(Unknown::TooLarge { cells, budget: p.cell_budget, grid: h });
    }
    if (vox.volume - mesh_volume).abs() > 0.02 * mesh_volume + p.mesh.area() * h / 4.0 {
        return Err(Unknown::BadInput(format!(
            "the part is not a closed solid: its faces enclose {mesh_volume:.1} mm3 but {:.1} mm3 is inside them",
            vox.volume
        )));
    }
    if cancelled(p) {
        return Err(Unknown::Cancelled);
    }
    // Shells may be thicker than the wall-thickness search goes: look as far as the thickest shell.
    let reach = print.map_or(0.0, |pr| pr.wall().max(pr.top()).max(pr.bottom()) / h + 1.5).max(DEPTH_CAP);
    let depth = depths(p.mesh, &vox, p.build_z, reach, par);
    #[allow(unused_mut)]
    let mut thick = local_thickness(&vox, &depth);
    let mut fill: Vec<f32> = vox.mask.iter().map(|m| m.count_ones() as f32 / 64.0).collect();
    // Shell and infill.
    let share = print.map_or(1.0, |pr| pr.share());
    let mut shell = vec![1.0f32; cells];
    if let Some(pr) = print {
        if pr.infill < 15.0 && pr.infill > 0.0 {
            warnings.push(format!("infill {} % is under 15 %: the infill law is not fitted that low", pr.infill));
        }
        if pr.pattern == Pattern::Other {
            warnings.push("the infill law is fitted to gyroid and cubic infill; other patterns differ".into());
        }
        if share < 1.0 {
            let t = [pr.wall() / h, pr.top() / h, pr.bottom() / h];
            for (c, s) in shell.iter_mut().enumerate() {
                let mut f = 0.0f64;
                for k in 0..3 {
                    f = f.max((t[k] - depth[c][k] as f64 + 0.5).clamp(0.0, 1.0));
                }
                // In eighths: keeps the number of distinct coarse matrices small.
                *s = ((f * 8.0).round() / 8.0) as f32;
            }
        }
    }
    let mut scale: Vec<f32> = shell.iter().map(|f| (*f as f64 + (1.0 - *f as f64) * share * share) as f32).collect();
    drop(depth);
    if scale.iter().any(|x| *x == 0.0) {
        // No infill: the inside is empty. Cells without stiffness are no part of the model.
        let keep: Vec<bool> = scale.iter().map(|x| *x > 0.0).collect();
        let mut k = keep.iter();
        vox.cells.retain(|_| *k.next().unwrap());
        for v in [&mut fill, &mut shell, &mut scale, &mut thick] {
            let mut k = keep.iter();
            v.retain(|_| *k.next().unwrap());
        }
        let mut k = keep.iter();
        vox.mask.retain(|_| *k.next().unwrap());
        cells = vox.cells.len();
    }
    let cells = cells;
    // Material in grid axes.
    let bz = unit(frame.vec_to_grid(p.build_z));
    let mut ax = [1.0, 0.0, 0.0];
    if bz[0].abs() > 0.9 {
        ax = [0.0, 1.0, 0.0];
    }
    let qx = unit(sub(ax, mul(bz, dot(ax, bz))));
    let qy = cross(bz, qx);
    let mut q = [[0.0; 3]; 3];
    for i in 0..3 {
        q[i] = [qx[i], qy[i], bz[i]];
    }
    let c: C6 = if layered {
        let cm = transverse(mat.e_xy * k_stiff, mat.e_z * k_stiff, mat.nu, mat.nu, mat.g_z * k_stiff);
        // Along a grid axis the turn is a relabelling: keep the zeros exact.
        rotate(&cm, &q)
    } else {
        isotropic(mat.e_xy * k_stiff, mat.nu)
    };
    let kit = Kit::new(&c, h, Formulation::IncompatibleModes);
    // One matrix per pattern of inside sub-cells.
    let mut ids: HashMap<u64, u32> = HashMap::new();
    let mut masks: Vec<u64> = Vec::new();
    let mut elem = Vec::with_capacity(cells);
    for m in &vox.mask {
        let next = masks.len() as u32;
        let id = *ids.entry(*m).or_insert(next);
        if id == next {
            masks.push(*m);
        }
        elem.push(id);
    }
    drop(ids);
    let level_elem = elem.clone();
    // `S1A_FILM` overrides the film for the sensitivity study only.
    let film = std::env::var("S1A_FILM").ok().and_then(|v| v.parse().ok()).unwrap_or(FILM);
    let mut els: Vec<Element> = masks.iter().map(|_| Element { gmean: Vec::new(), k: Vec::new(), recover: Vec::new() }).collect();
    par.chunks(&mut els, 1, |k, e| {
        let m = masks[k];
        let mut w = [1.0f64; NSUB];
        if m != u64::MAX {
            for (s, ws) in w.iter_mut().enumerate() {
                // A trace of stiffness in the empty part keeps cut cells well posed.
                *ws = if m >> s & 1 == 1 { 1.0 } else { film };
            }
        }
        e[0] = kit.build(&w);
    });
    let mut pool = Vec::with_capacity(576 * els.len());
    let mut recover = Vec::with_capacity(216 * els.len());
    let mut gmeans: Vec<f64> = Vec::with_capacity(54 * els.len());
    for e in &els {
        pool.extend_from_slice(&e.k);
        recover.extend_from_slice(&e.recover);
        gmeans.extend_from_slice(&e.gmean);
    }
    let matrices = els.len();
    drop(els);
    let topo = Topo::new(frame.n, vox.cells.clone());
    let nodes = topo.node_ijk.len();
    let setup = Setup { frame, cindex: topo.cell_index(), surf: Surface::new(p.mesh, h) };
    let voxel_s = t0.elapsed().as_secs_f64();
    let t1 = Instant::now();

    // An empty selection: is there no surface, or too little for this grid?
    let why_empty = |name: String, region: &Region| -> Unknown {
        let fine = Surface::new(p.mesh, h / 8.0);
        let pk = Picker::new(region);
        if fine.pos.iter().any(|x| pk.has(*x)) {
            Unknown::RegionLostAtGrid { name, grid: h }
        } else {
            Unknown::EmptyRegion { name }
        }
    };
    // Loads.
    let mut f = vec![0.0f64; 3 * nodes];
    let mut load_nodes: Vec<u32> = Vec::new();
    for l in &p.loads {
        let add_patch = |pt: &Patch, force: V3, f: &mut [f64], mark: &mut Vec<u32>| {
            let w = shape(pt.t);
            for (qn, n) in topo.cell_nodes[pt.cell as usize].iter().enumerate() {
                for a in 0..3 {
                    f[3 * *n as usize + a] += w[qn] * force[a];
                }
                mark.push(*n);
            }
        };
        match &l.kind {
            LoadKind::Force { region, force } => {
                let ps = setup.region(&topo, region);
                let area: f64 = ps.iter().map(|x| x.area as f64).sum();
                if !(area > 0.0) {
                    return Err(why_empty(l.name.clone(), region));
                }
                let fg = frame.vec_to_grid(*force);
                for pt in &ps {
                    add_patch(pt, mul(fg, pt.area as f64 / area), &mut f, &mut load_nodes);
                }
            }
            LoadKind::Pressure { region, pressure } => {
                let ps = setup.region(&topo, region);
                if ps.is_empty() {
                    return Err(why_empty(l.name.clone(), region));
                }
                let mut none = Vec::new();
                for pt in &ps {
                    let ng = frame.vec_to_grid(setup.surf.normal[pt.tri as usize]);
                    add_patch(pt, mul(ng, -pressure * pt.area as f64), &mut f, &mut none);
                }
            }
            LoadKind::Torque { region, moment } => {
                let ps = setup.region(&topo, region);
                let area: f64 = ps.iter().map(|x| x.area as f64).sum();
                if !(area > 0.0) {
                    return Err(why_empty(l.name.clone(), region));
                }
                // Tractions w x r about the centroid: no net force; J w = moment.
                let mut cen = [0.0; 3];
                for pt in &ps {
                    cen = add(cen, mul(pt.pos, pt.area as f64 / area));
                }
                let mut j = [[0.0f64; 3]; 3];
                for pt in &ps {
                    let r = mul(sub(pt.pos, cen), h);
                    let r2 = dot(r, r);
                    for a in 0..3 {
                        for b in 0..3 {
                            j[a][b] += pt.area as f64 * (if a == b { r2 } else { 0.0 } - r[a] * r[b]);
                        }
                    }
                }
                let mg = frame.vec_to_grid(*moment);
                let w = solve3(j, mg).ok_or(Unknown::BadInput(format!("torque \"{}\": the region lies on one line, it cannot take this moment", l.name)))?;
                for pt in &ps {
                    let r = mul(sub(pt.pos, cen), h);
                    add_patch(pt, mul(cross(w, r), pt.area as f64), &mut f, &mut load_nodes);
                }
            }
            LoadKind::Gravity { g } => {
                let gg = frame.vec_to_grid(*g);
                let table = sub_shapes();
                for c in 0..cells {
                    let dens = shell[c] as f64 + (1.0 - shell[c] as f64) * share;
                    // g/cm3 = 1e-6 kg/mm3; kg m/s2 = N.
                    let wsub = mat.density * 1e-6 * dens * (h / 4.0).powi(3);
                    let m = vox.mask[c];
                    let mut wn = [0.0f64; 8];
                    if m == u64::MAX {
                        wn = [8.0; 8];
                    } else {
                        for s in 0..64 {
                            if m >> s & 1 == 1 {
                                for qn in 0..8 {
                                    wn[qn] += table[s][qn];
                                }
                            }
                        }
                    }
                    for (qn, n) in topo.cell_nodes[c].iter().enumerate() {
                        for a in 0..3 {
                            f[3 * *n as usize + a] += wn[qn] * wsub * gg[a];
                        }
                    }
                }
            }
        }
    }
    load_nodes.sort_unstable();
    load_nodes.dedup();
    let mut applied = [0.0; 3];
    let mut l1 = 0.0;
    for n in 0..nodes {
        for a in 0..3 {
            applied[a] += f[3 * n + a];
            l1 += f[3 * n + a].abs();
        }
    }

    // Supports.
    struct Held {
        nodes: Vec<u32>,
        area: f64,
        /// Seats of a screw: node ranges into `nodes`, ring areas, axes (grid).
        seats: Vec<(usize, usize, f64, V3)>,
    }
    let mut held: Vec<Held> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut base = vec![0u8; nodes];
    let mut owner = vec![u32::MAX; 3 * nodes];
    // Push-only entries: (node, axis, outward sign, support).
    let mut rest: Vec<(u32, u8, f64, u32)> = Vec::new();
    let mut support_nodes: Vec<u32> = Vec::new();
    let add_rest = |ps: &[Patch], name: &str, held: &mut Vec<Held>, names: &mut Vec<String>, owner: &mut Vec<u32>, rest: &mut Vec<(u32, u8, f64, u32)>| -> Result<(), Unknown> {
        let id = held.len() as u32;
        // One direction for the whole support: its mean outward normal.
        let mut mean = [0.0; 3];
        for pt in ps {
            mean = add(mean, mul(frame.vec_to_grid(setup.surf.normal[pt.tri as usize]), pt.area as f64));
        }
        let mean = unit(mean);
        let mut a = 0;
        for k in 1..3 {
            if mean[k].abs() > mean[a].abs() {
                a = k;
            }
        }
        if mean[a].abs() < REST_FLAT {
            return Err(Unknown::BadInput(format!(
                "\"{name}\": the resting surface is tilted against the part's main faces (or curved); a push-only support needs a flat face along them. Hold it with a fix instead, or rest on another face"
            )));
        }
        let sgn = if mean[a] > 0.0 { 1.0 } else { -1.0 };
        let mut ns = Vec::new();
        for pt in ps {
            let ng = frame.vec_to_grid(setup.surf.normal[pt.tri as usize]);
            if ng[a] * sgn < 0.5 {
                continue;
            }
            let mut qn = 0;
            for k in 0..3 {
                let bit = if k == a { sgn > 0.0 } else { pt.t[k] >= 0.5 };
                qn |= (bit as usize) << k;
            }
            ns.push(topo.cell_nodes[pt.cell as usize][qn]);
        }
        ns.sort_unstable();
        ns.dedup();
        for n in &ns {
            let d = 3 * *n as usize + a;
            if owner[d] == u32::MAX {
                owner[d] = id;
                rest.push((*n, a as u8, sgn, id));
            }
        }
        let area = ps.iter().map(|x| x.area as f64).sum();
        held.push(Held { nodes: ns, area, seats: Vec::new() });
        names.push(name.to_string());
        Ok(())
    };
    // Supports that hold both ways first, then the push-only ones: a dof a
    // fix or a screw holds is never given to a rest, whatever the order they
    // were declared in. `place` remembers that order for the report.
    let mut place: Vec<(usize, u8)> = Vec::new();
    let mut later: Vec<(usize, u8, String, Vec<Patch>)> = Vec::new();
    for (si, s) in p.supports.iter().enumerate() {
        let id = held.len() as u32;
        match &s.kind {
            SupportKind::Fix { region, axes } => {
                let ps = setup.region(&topo, region);
                if ps.is_empty() {
                    return Err(why_empty(s.name.clone(), region));
                }
                // Assembly axes to grid axes.
                let mut bits = 0u8;
                for i in 0..3 {
                    if !axes[i] {
                        continue;
                    }
                    let mut e = [0.0; 3];
                    e[i] = 1.0;
                    let g = frame.vec_to_grid(e);
                    match (0..3).find(|a| g[*a].abs() > 1.0 - 1e-9) {
                        Some(a) => bits |= 1 << a,
                        None => {
                            if *axes != [true; 3] {
                                return Err(Unknown::BadInput(format!(
                                    "\"{}\": holding single axes needs them along the part's main faces; hold all three",
                                    s.name
                                )));
                            }
                            bits = 7;
                        }
                    }
                }
                if bits == 0 {
                    return Err(Unknown::BadInput(format!("\"{}\" holds no axis", s.name)));
                }
                let mut ns = Vec::new();
                for pt in &ps {
                    ns.push(setup.face_node(&topo, pt));
                }
                ns.sort_unstable();
                ns.dedup();
                for n in &ns {
                    for a in 0..3 {
                        if bits >> a & 1 == 1 && owner[3 * *n as usize + a] == u32::MAX {
                            owner[3 * *n as usize + a] = id;
                            base[*n as usize] |= 1 << a;
                        }
                    }
                }
                support_nodes.extend_from_slice(&ns);
                held.push(Held { nodes: ns, area: ps.iter().map(|x| x.area as f64).sum(), seats: Vec::new() });
                names.push(s.name.clone());
                place.push((si, 0));
            }
            SupportKind::Rest { region } => {
                let ps = setup.region(&topo, region);
                if ps.is_empty() {
                    return Err(why_empty(s.name.clone(), region));
                }
                later.push((si, 0, s.name.clone(), ps));
            }
            SupportKind::Screw { seats, head, d, into } => {
                if !(head > d && *d >= 0.0) {
                    return Err(Unknown::BadInput(format!("\"{}\": the head must be wider than the hole", s.name)));
                }
                let mut hd = Held { nodes: Vec::new(), area: 0.0, seats: Vec::new() };
                let mut taken: std::collections::HashSet<u32> = std::collections::HashSet::new();
                for (k, seat) in seats.iter().enumerate() {
                    let out = unit(seat.out);
                    let reach = (0.25 * head).max(1.5 * h);
                    let ps = setup.patches(&topo, &|i, x| {
                        let r = sub(x, seat.at);
                        let along = dot(r, out);
                        let radial = norm(sub(r, mul(out, along)));
                        along.abs() <= reach && radial <= 0.5 * head + 1e-9 && radial >= 0.5 * d - 1e-9 && dot(setup.surf.normal[setup.surf.tri[i] as usize], out) > 0.5
                    });
                    if ps.is_empty() {
                        // The ring under the head, sampled finely and without the test on the face's direction.
                        let fine = Surface::new(p.mesh, h / 8.0);
                        let ring = |x: V3| {
                            let r = sub(x, seat.at);
                            let along = dot(r, out);
                            let radial = norm(sub(r, mul(out, along)));
                            along.abs() <= reach && radial <= 0.5 * head + 1e-9 && radial >= 0.5 * d - 1e-9
                        };
                        let name = format!("{} (seat {})", s.name, k + 1);
                        return Err(if fine.pos.iter().any(|x| ring(*x)) { Unknown::RegionLostAtGrid { name, grid: h } } else { Unknown::EmptyRegion { name } });
                    }
                    let mut ns = Vec::new();
                    for pt in &ps {
                        ns.push(setup.face_node(&topo, pt));
                    }
                    ns.sort_unstable();
                    ns.dedup();
                    // Where two heads overlap, a node belongs to the seat nearer to it.
                    let nearest = |n: u32| -> usize {
                        let q = topo.node_ijk[n as usize];
                        let x = frame.to_asm([q[0] as f64, q[1] as f64, q[2] as f64]);
                        let mut best = (f64::INFINITY, 0);
                        for (j, st) in seats.iter().enumerate() {
                            let d = norm(sub(x, st.at));
                            // Equally near: the seat that comes first by position, not by listing.
                            let tie = (d - best.0).abs() <= 1e-9 && st.at < seats[best.1].at;
                            if d < best.0 - 1e-9 || tie {
                                best = (d, j);
                            }
                        }
                        best.1
                    };
                    ns.retain(|n| nearest(*n) == k && taken.insert(*n));
                    if ns.is_empty() {
                        // All its nodes belong to a nearer seat.
                        return Err(Unknown::RegionLostAtGrid { name: format!("{} (seat {})", s.name, k + 1), grid: h });
                    }
                    for n in &ns {
                        for a in 0..3 {
                            if owner[3 * *n as usize + a] == u32::MAX {
                                owner[3 * *n as usize + a] = id;
                                base[*n as usize] |= 1 << a;
                            }
                        }
                    }
                    let area: f64 = ps.iter().map(|x| x.area as f64).sum();
                    hd.seats.push((hd.nodes.len(), hd.nodes.len() + ns.len(), area, frame.vec_to_grid(out)));
                    hd.area += area;
                    hd.nodes.extend_from_slice(&ns);
                }
                support_nodes.extend_from_slice(&hd.nodes);
                held.push(hd);
                names.push(s.name.clone());
                place.push((si, 0));
                if let Some(m) = into {
                    let ps = setup.region(&topo, &Region::On { mesh: m.clone(), d: 0.05 });
                    if ps.is_empty() {
                        warnings.push(format!("\"{}\": the part does not touch the solid it is screwed into", s.name));
                    } else {
                        later.push((si, 1, format!("{} (rest)", s.name), ps));
                    }
                }
            }
        }
    }
    for (si, sub_place, name, ps) in &later {
        add_rest(ps, name, &mut held, &mut names, &mut owner, &mut rest)?;
        support_nodes.extend_from_slice(&held.last().unwrap().nodes);
        place.push((*si, *sub_place));
    }
    drop(later);
    support_nodes.sort_unstable();
    support_nodes.dedup();

    // Pieces: cells joined through faces.
    let (comp, mut bridged) = components(&topo, &setup.cindex, &vox.mask);
    // The same inside one cell: its material in two pieces that do not touch.
    let split: Vec<bool> = masks.iter().map(|m| sub_pieces(*m) > 1).collect();
    if split.iter().any(|x| *x) {
        for c in 0..cells {
            if split[level_elem[c] as usize] && !joined_nearby(&topo, &setup.cindex, &vox.mask, topo.cell_ijk[c], vox.mask[c], None) {
                bridged = Some((bridged.map_or(topo.cell_ijk[c], |b| b.0), bridged.map_or(0, |b| b.1) + 1));
            }
        }
    }
    if let Some((q, faces)) = bridged {
        let at = frame.to_asm([q[0] as f64 + 0.5, q[1] as f64 + 0.5, q[2] as f64 + 0.5]);
        // A slit that cuts a member crosses at least 3 x 3 cell faces. A few
        // faces are a feather edge where two surfaces meet at a flat angle.
        if faces > GAP_FACES && !p.narrow_gaps_ok {
            return Err(Unknown::GapNotResolved { at, faces, grid: h });
        }
        warnings.push(format!("a gap narrower than one cell at {} ({faces} cell faces) is treated as closed", p3(at)));
    }
    let pieces = comp.iter().copied().max().map_or(0, |m| m as usize + 1);
    let mut node_comp = vec![0u32; nodes];
    for (cidx, k) in comp.iter().enumerate() {
        for n in topo.cell_nodes[cidx] {
            node_comp[n as usize] = *k;
        }
    }
    if pieces > 1 {
        warnings.push(format!("at grid {h} mm the part is {pieces} separate pieces"));
    }
    // Specks that a feather edge leaves at this grid (each under a thousandth
    // of the cells): where the caller allows it, their own nodes are held
    // and they carry nothing. Nodes shared with a larger piece stay free.
    let mut speck = vec![false; pieces];
    if p.narrow_gaps_ok && pieces > 1 {
        let mut size = vec![0usize; pieces];
        for k in comp.iter() {
            size[*k as usize] += 1;
        }
        let limit = (comp.len() / 1000).max(8);
        let mut own = vec![true; nodes];
        for (cidx, k) in comp.iter().enumerate() {
            if size[*k as usize] > limit {
                for n in topo.cell_nodes[cidx] {
                    own[n as usize] = false;
                }
            }
        }
        let mut held = 0;
        for k in 0..pieces {
            speck[k] = size[k] <= limit;
            held += speck[k] as usize * size[k];
        }
        for (cidx, k) in comp.iter().enumerate() {
            if speck[*k as usize] {
                for n in topo.cell_nodes[cidx] {
                    if own[n as usize] {
                        base[n as usize] = 7;
                    }
                }
            }
        }
        if held > 0 {
            warnings.push(format!("{held} cells in specks cut off at grid {h} mm are held in place and carry nothing"));
        }
    }
    let speck = speck;
    let nijk: Vec<[u32; 3]> = topo.node_ijk.clone();
    let check_held = |fixed: &[u8]| -> Result<(), Unknown> {
        // Per piece: do the held dofs stop all six rigid motions?
        let mut cen = vec![[0.0f64; 4]; pieces];
        for n in 0..nodes {
            let q = nijk[n];
            let e = &mut cen[node_comp[n] as usize];
            for a in 0..3 {
                e[a] += q[a] as f64;
            }
            e[3] += 1.0;
        }
        let mut gram = vec![[[0.0f64; 6]; 6]; pieces];
        let mut count = vec![0usize; pieces];
        let ext = frame.n.iter().copied().max().unwrap() as f64;
        for n in 0..nodes {
            if fixed[n] == 0 {
                continue;
            }
            let k = node_comp[n] as usize;
            let q = nijk[n];
            let x = [0, 1, 2].map(|a| (q[a] as f64 - cen[k][a] / cen[k][3]) / ext);
            let rows = rigid_rows(x);
            for a in 0..3 {
                if fixed[n] >> a & 1 == 1 {
                    count[k] += 1;
                    for i in 0..6 {
                        for j in 0..6 {
                            gram[k][i][j] += rows[a][i] * rows[a][j];
                        }
                    }
                }
            }
        }
        for k in 0..pieces {
            if speck[k] {
                continue;
            }
            let (val, vec) = sym_eig6(gram[k]);
            if count[k] > 0 && val[0] > 1e-10 * count[k] as f64 {
                continue;
            }
            if pieces > 1 {
                let cells_k = comp.iter().filter(|x| **x as usize == k).count();
                let at = frame.to_asm([cen[k][0] / cen[k][3], cen[k][1] / cen[k][3], cen[k][2] / cen[k][3]]);
                return Err(Unknown::Disconnected { pieces, loose_at: at, loose_cells: cells_k, grid: h });
            }
            let v = vec[0];
            let t = frame.vec_to_asm([v[0], v[1], v[2]]);
            let w = frame.vec_to_asm([v[3], v[4], v[5]]);
            let dir = |d: V3| {
                let d = unit(d);
                format!("[{:.2}, {:.2}, {:.2}]", d[0], d[1], d[2])
            };
            let reason = if count[k] == 0 {
                "no support holds any of the part".to_string()
            } else if norm(w) > 0.3 * norm(t) {
                format!("the supports leave the part free to turn about an axis along {}; hold a second place or another axis", dir(w))
            } else {
                format!("the supports leave the part free to slide along {}; hold that direction somewhere", dir(t))
            };
            return Err(Unknown::NotHeld { reason });
        }
        Ok(())
    };

    let design_base: Vec<f32> = if design.is_some() { scale.clone() } else { Vec::new() };
    let mut pinned = vec![false; if design.is_some() { cells } else { 0 }];
    let mut held_cells = vec![false; if design.is_some() { cells } else { 0 }];
    if design.is_some() {
        for n in support_nodes.iter() {
            for c in topo.node_cells[*n as usize] {
                if c != NONE {
                    held_cells[c as usize] = true;
                }
            }
        }
        for n in support_nodes.iter().chain(load_nodes.iter()) {
            for c in topo.node_cells[*n as usize] {
                if c != NONE {
                    pinned[c as usize] = true;
                }
            }
        }
    }
    let mut level = Level::build(topo, elem, scale, pool, base.clone());
    level.rigid = true;
    let mut active = vec![true; rest.len()];
    let mut u = vec![0.0f64; 3 * nodes];
    let mut stats = Stats { matrices, voxel_s, ..Stats::default() };
    let mut setup_s = t1.elapsed().as_secs_f64();
    let mut solve_s = 0.0;
    let mut kf = vec![0.0f64; 3 * nodes];
    let mut design_s: Vec<[f64; 24]> = Vec::new();
    let mut adjoint: Vec<f64> = Vec::new();
    let rounds_max = REST_ROUNDS;
    let mut round;
    let mut rounds_done = 0;
    'design: loop {
    round = 0;
    let its_before = stats.iterations;
    loop {
        let ts = Instant::now();
        let mut fixed = base.clone();
        for (i, (n, a, _, _)) in rest.iter().enumerate() {
            if active[i] {
                fixed[*n as usize] |= 1 << a;
            }
        }
        if let Err(e) = check_held(&fixed) {
            return Err(match e {
                Unknown::NotHeld { reason } if round > 0 => Unknown::NotHeld { reason: format!("the loads lift the part off its rest: {reason}") },
                e => e,
            });
        }
        if round > 0 || !rest.is_empty() {
            level.set_fixed(fixed);
        }
        let mut b = f.clone();
        for (i, x) in b.iter_mut().enumerate() {
            if level.dinv[i] == 0.0 {
                *x = 0.0;
                u[i] = 0.0;
            }
        }
        if std::env::var_os("S1A_TRACE").is_some() {
            eprintln!("  held check and fixed: {:.3} s", ts.elapsed().as_secs_f64());
        }
        let mut mg = Mg::new(&level, mg_opts(), par);
        if std::env::var_os("S1A_TRACE").is_some() {
            eprintln!("  + multigrid: {:.3} s", ts.elapsed().as_secs_f64());
        }
        stats.levels = mg.levels();
        stats.bytes = stats.bytes.max(level.bytes() + mg.bytes() + 8 * 8 * b.len());
        setup_s += ts.elapsed().as_secs_f64();
        let ts = Instant::now();
        // The residual's sum is the force the supports fail to report. If it
        // is not small the solve goes on to a tighter tolerance.
        let tol0 = p.design_tolerance.map_or(p.tolerance, |t| f64::from_bits(t.load(Ordering::Relaxed)));
        let mut tol = tol0;
        // The final solves of a design loop (full tolerance) get five times the iterations, at least 2000: a part of thin members in empty space is slow.
        let mut left = if p.design_tolerance.is_some() && tol0 <= 2e-6 { (5 * p.max_iterations).max(2000) } else { p.max_iterations };
        let mut st;
        loop {
            let before = stats.iterations;
            st = pcg_from(&level, &b, &mut u, &mut mg, tol, left, par, &mut |it, res| {
                report("solve", cells, round, before + it, res);
                !cancelled(p)
            });
            stats.iterations += st.iters;
            left -= st.iters.min(left);
            stats.residual = st.rel_res;
            if st.cancelled || !st.converged {
                break;
            }
            level.apply_unmasked(&u, &mut kf, par);
            // The true residual on the free dofs: its size, its sum (a force
            // no support reports) and its moment about the middle of the grid.
            let mut sum = [0.0f64; 3];
            let mut mom = [0.0f64; 3];
            let mut r2 = 0.0;
            let mid = [0, 1, 2].map(|a| 0.5 * frame.n[a] as f64);
            for n in 0..nodes {
                let mut r = [0.0; 3];
                for a in 0..3 {
                    if level.dinv[3 * n + a] != 0.0 {
                        r[a] = kf[3 * n + a] - f[3 * n + a];
                    }
                }
                if r != [0.0; 3] {
                    let q = level.topo.node_ijk[n];
                    let x = [0, 1, 2].map(|a| q[a] as f64 - mid[a]);
                    sum = add(sum, r);
                    mom = add(mom, cross(x, r));
                    r2 += dot(r, r);
                }
            }
            let bn = b.iter().map(|x| x * x).sum::<f64>().sqrt();
            let arm = frame.n.iter().copied().max().unwrap() as f64;
            stats.true_residual = if bn > 0.0 { r2.sqrt() / bn } else { 0.0 };
            stats.moment_imbalance = if l1 > 0.0 { norm(mom) / (l1 * arm) } else { 0.0 };
            let fine = norm(sum) <= 0.3 * BALANCE * l1 && norm(mom) <= 0.3 * BALANCE * l1 * arm && stats.true_residual <= 10.0 * tol0;
            // A loose solve of a design loop is not held to the balance of forces:
            // the design moves on before that would matter.
            let loose = p.design_tolerance.is_some() && tol0 > 1e-4;
            if fine || loose || tol < 1e-13 || left == 0 {
                break;
            }
            tol *= 0.03;
        }
        drop(mg);
        if std::env::var_os("S1A_TRACE").is_some() {
            eprintln!("  solve: {:.3} s, {} iterations", ts.elapsed().as_secs_f64(), st.iters);
        }
        solve_s += ts.elapsed().as_secs_f64();
        rounds_done += 1;
        stats.rounds = rounds_done;
        if st.cancelled {
            return Err(Unknown::Cancelled);
        }
        // A solve inside a design loop that ran out of iterations is used as it
        // is, whatever its residual (which may rise for a while): conjugate
        // gradients never move away from the answer in the energy sense, the next
        // design step starts from it, and the finished part is analysed again
        // on its own. (Giving up here threw away half an hour of design steps.)
        let rough = p.design_tolerance.is_some() && !st.cancelled && !st.breakdown && st.rel_res.is_finite() && u.iter().all(|v| v.is_finite());
        if !st.converged && !rough {
            return Err(Unknown::NotConverged { residual: st.rel_res, iterations: stats.iterations });
        }
        if rest.is_empty() {
            break;
        }
        // Reaction of a support on the part = K u - f. A rest may only push.
        let umax = u.iter().fold(0.0f64, |m, x| m.max(x.abs()));
        let mut changes = 0;
        for (i, (n, a, sgn, _)) in rest.iter().enumerate() {
            let d = 3 * *n as usize + *a as usize;
            if active[i] {
                if (kf[d] - f[d]) * sgn > 1e-9 * l1 {
                    active[i] = false;
                    changes += 1;
                }
            } else if u[d] * sgn > 1e-9 * umax {
                active[i] = true;
                changes += 1;
            }
        }
        if std::env::var_os("S1A_TRACE").is_some() {
            eprintln!("round {round}: {changes} changes, {} holding, {} iterations", active.iter().filter(|x| **x).count(), st.iters);
        }
        if changes == 0 {
            break;
        }
        round += 1;
        if round > rounds_max {
            return Err(Unknown::RestNotSettled { rounds: rounds_max });
        }
    }
    let Some(hook) = design.as_mut() else { break 'design };
    let mut energy = vec![0.0f64; cells];
    {
        let (lv, uu) = (&level, &u);
        par.chunks(&mut energy, 2048, |ck, out| {
            for (k, o) in out.iter_mut().enumerate() {
                let c = ck * 2048 + k;
                let mut ue = [0.0f64; 24];
                for (q, n) in lv.topo.cell_nodes[c].into_iter().enumerate() {
                    for a in 0..3 {
                        ue[3 * q + a] = uu[3 * n as usize + a];
                    }
                }
                let ke = &lv.pool[lv.elem[c] as usize * 576..][..576];
                let mut e = 0.0;
                for i in 0..24 {
                    let mut r = 0.0;
                    for j in 0..24 {
                        r += ke[i * 24 + j] * ue[j];
                    }
                    e += ue[i] * r;
                }
                *o = lv.scale[c] as f64 * e;
            }
        });
    }
    let compliance: f64 = (0..3 * nodes).map(|d| f[d] * u[d]).sum();
    let max_movement = (0..nodes).map(|n| u[3 * n] * u[3 * n] + u[3 * n + 1] * u[3 * n + 1] + u[3 * n + 2] * u[3 * n + 2]).fold(0.0f64, f64::max).sqrt();
    // Stress in the print's axes at a cell's centre from the movements of its
    // eight nodes: one 6 x 24 matrix for every cell (solid material).
    if design_s.is_empty() {
        let b0 = b_at([0.0; 3], h);
        design_s = vec![[0.0f64; 24]; 6];
        for j in 0..24 {
            let e: [f64; 6] = std::array::from_fn(|r| b0[r][j]);
            let sp = to_print_axes(&c_times(&c, &e), &q);
            for r in 0..6 {
                design_s[r][j] = sp[r];
            }
        }
    }
    let design_strength = {
        let (sxy_k, sz_k) = print.map_or((1.0, 1.0), |pr| pr.layer_knockdown());
        [mat.s_xy * sxy_k * k_strength, mat.s_z * sz_k * k_strength, mat.s_sz * sz_k * k_strength]
    };
    let centre_stress = |cell: usize, uu: &[f64]| -> [f64; 6] {
        let mut sp = [0.0f64; 6];
        for (qn, n) in level.topo.cell_nodes[cell].into_iter().enumerate() {
            for a in 0..3 {
                let v = uu[3 * n as usize + a];
                for r in 0..6 {
                    sp[r] += design_s[r][3 * qn + a] * v;
                }
            }
        }
        sp
    };
    let use2: Vec<f64> = (0..cells).map(|cell| if level.scale[cell] > 0.0 { fail2(&centre_stress(cell, &u), &design_strength, layered).0 } else { 0.0 }).collect();
    let mut mutual: Option<Vec<f64>> = None;
    let answer = loop {
        let step = DesignStep {
            frame: &frame,
            cell_ijk: &level.topo.cell_ijk,
            fill: &fill,
            base: &design_base,
            pinned: &pinned,
            held: &held_cells,
            energy: &energy,
            compliance,
            max_movement,
            iterations: stats.iterations - its_before,
            rounds: round + 1,
            use2: &use2,
            mutual: mutual.as_deref(),
        };
        match hook(&step) {
            DesignAnswer::Adjoint(w) => {
                if w.len() != cells || w.iter().any(|x| !x.is_finite()) {
                    return Err(Unknown::BadInput("design loop: one weight per cell is needed for the adjoint solve".into()));
                }
                // The right-hand side: the slope of the weighed sum by every movement.
                let mut rhs = vec![0.0f64; 3 * nodes];
                for cell in 0..cells {
                    if w[cell] == 0.0 || level.scale[cell] <= 0.0 {
                        continue;
                    }
                    let g = fail2(&centre_stress(cell, &u), &design_strength, layered).1;
                    for (qn, n) in level.topo.cell_nodes[cell].into_iter().enumerate() {
                        for a in 0..3 {
                            let mut v = 0.0;
                            for r in 0..6 {
                                v += design_s[r][3 * qn + a] * g[r];
                            }
                            rhs[3 * n as usize + a] += w[cell] * v;
                        }
                    }
                }
                if adjoint.len() != 3 * nodes {
                    adjoint = vec![0.0f64; 3 * nodes];
                }
                for i in 0..3 * nodes {
                    if level.dinv[i] == 0.0 {
                        rhs[i] = 0.0;
                        adjoint[i] = 0.0;
                    }
                }
                let mut mu = vec![0.0f64; cells];
                if rhs.iter().any(|x| *x != 0.0) {
                    let ts = Instant::now();
                    let mut mg = Mg::new(&level, mg_opts(), par);
                    let tol = p.design_tolerance.map_or(p.tolerance, |t| f64::from_bits(t.load(Ordering::Relaxed)));
                    let before = stats.iterations;
                    let st = pcg_from(&level, &rhs, &mut adjoint, &mut mg, tol, p.max_iterations, par, &mut |it, res| {
                        report("solve", cells, round, before + it, res);
                        !cancelled(p)
                    });
                    drop(mg);
                    stats.iterations += st.iters;
                    solve_s += ts.elapsed().as_secs_f64();
                    if st.cancelled {
                        return Err(Unknown::Cancelled);
                    }
                    if st.breakdown || !adjoint.iter().all(|v| v.is_finite()) {
                        adjoint.fill(0.0);
                    }
                    let (lv, uu, la) = (&level, &u, &adjoint);
                    par.chunks(&mut mu, 2048, |ck, out| {
                        for (k, o) in out.iter_mut().enumerate() {
                            let cell = ck * 2048 + k;
                            let (mut ue, mut le) = ([0.0f64; 24], [0.0f64; 24]);
                            for (qn, n) in lv.topo.cell_nodes[cell].into_iter().enumerate() {
                                for a in 0..3 {
                                    ue[3 * qn + a] = uu[3 * n as usize + a];
                                    le[3 * qn + a] = la[3 * n as usize + a];
                                }
                            }
                            let ke = &lv.pool[lv.elem[cell] as usize * 576..][..576];
                            let mut e = 0.0;
                            for i in 0..24 {
                                let mut r = 0.0;
                                for j in 0..24 {
                                    r += ke[i * 24 + j] * ue[j];
                                }
                                e += le[i] * r;
                            }
                            // K u = f whatever the multipliers: the movements answer a stiffer cell with -K^-1 (dK) u.
                            *o = -(design_base[cell] as f64) * e;
                        }
                    });
                }
                mutual = Some(mu);
            }
            other => break other,
        }
    };
    match answer {
        DesignAnswer::End | DesignAnswer::Adjoint(_) => break 'design,
        DesignAnswer::Solve(m) => {
            if m.len() != cells || m.iter().any(|x| !(*x >= 0.0) || !x.is_finite()) {
                return Err(Unknown::BadInput("design loop: one multiplier per cell is needed, none under 0".into()));
            }
            let sc: Vec<f32> = m.iter().zip(&design_base).map(|(a, b)| a * b).collect();
            // Nodes that the last answer left without a cell are free again.
            level.fixed = base.clone();
            level.set_scale(sc);
        }
    }
    }
    let topo = &level.topo;
    stats.free_dofs = level.free_dofs();
    stats.setup_s = setup_s;
    stats.solve_s = solve_s;
    let t2 = Instant::now();
    report("results", cells, round, stats.iterations, stats.residual);

    // Reactions.
    let mut reactions: Vec<Reaction> = names
        .iter()
        .zip(&held)
        .map(|(n, hd)| Reaction { name: n.clone(), force: [0.0; 3], area: hd.area, holding: 0, nodes: hd.nodes.len(), at: [0.0; 3], screw_pull: Vec::new(), seat_pressure: Vec::new() })
        .collect();
    let mut total = applied;
    // Per support: sum of |force| x node position, and of |force|.
    let mut centre = vec![([0.0f64; 3], 0.0f64); held.len()];
    for d in 0..3 * nodes {
        if level.fixed[d / 3] >> (d % 3) & 1 == 1 && owner[d] != u32::MAX {
            let r = kf[d] - f[d];
            reactions[owner[d] as usize].force[d % 3] += r;
            total[d % 3] += r;
            let q = level.topo.node_ijk[d / 3];
            let c = &mut centre[owner[d] as usize];
            for a in 0..3 {
                c.0[a] += r.abs() * q[a] as f64;
            }
            c.1 += r.abs();
        }
    }
    for (k, hd) in held.iter().enumerate() {
        let c = centre[k];
        let g = if c.1 > 0.0 {
            [c.0[0] / c.1, c.0[1] / c.1, c.0[2] / c.1]
        } else {
            let mut m = [0.0; 3];
            for n in &hd.nodes {
                for a in 0..3 {
                    m[a] += level.topo.node_ijk[*n as usize][a] as f64 / hd.nodes.len().max(1) as f64;
                }
            }
            m
        };
        reactions[k].at = frame.to_asm(g);
    }
    let imbalance = if l1 > 0.0 { norm(total) / l1 } else { 0.0 };
    let (sxy_k, sz_k) = print.map_or((1.0, 1.0), |pr| pr.layer_knockdown());
    let strength = [mat.s_xy * sxy_k, mat.s_z * sz_k, mat.s_sz * sz_k];
    let mut seat_worst: Option<(f64, V3)> = None;
    for (k, hd) in held.iter().enumerate() {
        reactions[k].holding = hd.nodes.iter().filter(|n| (0..3).any(|a| level.fixed[**n as usize] >> a & 1 == 1 && owner[3 * **n as usize + a] == k as u32)).count();
        for (from, to, area, out) in &hd.seats {
            let mut r = [0.0; 3];
            let mut cen = [0.0; 3];
            for n in &hd.nodes[*from..*to] {
                for a in 0..3 {
                    let d = 3 * *n as usize + a;
                    if owner[d] == k as u32 {
                        r[a] += kf[d] - f[d];
                    }
                    cen[a] += topo.node_ijk[*n as usize][a] as f64 / (to - from) as f64;
                }
            }
            // The head pushes into the part: a pull on the screw.
            let pull = (-dot(r, *out)).max(0.0);
            let pressure = pull / area;
            reactions[k].screw_pull.push(pull);
            reactions[k].seat_pressure.push(pressure);
            let ut = pressure / strength[0];
            if seat_worst.map_or(true, |w| ut > w.0) {
                seat_worst = Some((ut, frame.to_asm(cen)));
            }
        }
        reactions[k].force = frame.vec_to_asm(reactions[k].force);
    }
    if imbalance > BALANCE {
        return Err(Unknown::Unbalanced { relative: imbalance });
    }
    // In the order the supports were declared.
    let mut order: Vec<usize> = (0..reactions.len()).collect();
    order.sort_by_key(|k| place[*k]);
    let reactions: Vec<Reaction> = order.iter().map(|k| reactions[*k].clone()).collect();

    // Strain at the nodes: each adjoining cell's strain at the node, weighted by its filled share.
    let bn: Vec<_> = (0..8).map(|qn| b_at(sign(qn), h)).collect();
    let gn: Vec<_> = (0..8).map(|qn| g_at(sign(qn), h)).collect();
    let mut strain = vec![[0.0f64; 6]; nodes];
    let (lv, uu, fl, rc) = (&level, &u, &fill, &recover);
    let masks_of = &vox.mask;
    let gmn = &gmeans;
    par.chunks(&mut strain, 1024, |k, chunk| {
        for (i, out) in chunk.iter_mut().enumerate() {
            let n = k * 1024 + i;
            let cs = &lv.topo.node_cells[n];
            // Cells mostly empty are left out unless there is nothing else.
            let floor = if cs.iter().any(|c| *c != NONE && fl[*c as usize] >= 0.5) { 0.5 } else { 0.0 };
            let mut wsum = 0.0;
            for (d, c) in cs.iter().enumerate() {
                if *c == NONE || fl[*c as usize] < floor {
                    continue;
                }
                let c = *c as usize;
                let qn = 7 - d;
                let mut ue = [0.0f64; 24];
                for (j, m) in lv.topo.cell_nodes[c].iter().enumerate() {
                    ue[3 * j..3 * j + 3].copy_from_slice(&uu[3 * *m as usize..3 * *m as usize + 3]);
                }
                let rec = &rc[lv.elem[c] as usize * 216..][..216];
                let gmean = &gmn[lv.elem[c] as usize * 54..][..54];
                let w = fl[c] as f64;
                // Read the strain at the node if the material reaches it,
                // else at the nearest point of the material: no reading
                // beyond the surface.
                let m = masks_of[c];
                let corner = [0, 1, 2].map(|a| 3 * (qn >> a & 1));
                let (bq, gq);
                let (bm, gm) = if m >> (corner[0] + 4 * (corner[1] + 4 * corner[2])) & 1 == 1 {
                    (&bn[qn], &gn[qn])
                } else {
                    let node = [0, 1, 2].map(|a| (qn >> a & 1) as f64);
                    let mut best = (f64::INFINITY, node);
                    for s in 0..64usize {
                        if m >> s & 1 == 0 {
                            continue;
                        }
                        let lo = [s % 4, (s / 4) % 4, s / 16].map(|x| x as f64 * 0.25);
                        let pt = [0, 1, 2].map(|a| node[a].clamp(lo[a], lo[a] + 0.25));
                        let d2: f64 = (0..3).map(|a| (pt[a] - node[a]).powi(2)).sum();
                        if d2 < best.0 {
                            best = (d2, pt);
                        }
                    }
                    let xi = best.1.map(|x| 2.0 * x - 1.0);
                    bq = b_at(xi, h);
                    gq = g_at(xi, h);
                    (&bq, &gq)
                };
                let e = strain_with(rec, gmean, bm, gm, &ue);
                for r in 0..6 {
                    out[r] += w * e[r];
                }
                wsum += w;
            }
            if wsum > 0.0 {
                for x in out.iter_mut() {
                    *x /= wsum;
                }
            }
        }
    });
    // Judging: which nodes carry material, with what factor, and which lie in mount zones.
    let critical = if layered { 2.0 * print.map_or(0.42, |pr| pr.line_width) } else { 0.5 };
    let passes = if critical > 2.0 * h { (((critical / h - 2.0) / 2.0).ceil() as usize).min(3) } else { 0 };
    for _ in 0..passes {
        let old = strain.clone();
        let old = &old;
        par.chunks(&mut strain, 1024, |k, chunk| {
            for (i, out) in chunk.iter_mut().enumerate() {
                let n = k * 1024 + i;
                let mut acc = [0.0f64; 6];
                let mut cnt = 0.0;
                for c in lv.topo.node_cells[n] {
                    if c == NONE || fl[c as usize] < 0.5 {
                        continue;
                    }
                    for m in lv.topo.cell_nodes[c as usize] {
                        for r in 0..6 {
                            acc[r] += old[m as usize][r];
                        }
                        cnt += 1.0;
                    }
                }
                if cnt > 0.0 {
                    *out = acc.map(|x| x / cnt);
                }
            }
        });
    }
    let core_factor = share.sqrt() as f32;
    let mut judge = vec![0f32; nodes];
    for n in 0..nodes {
        let mut any = false;
        let mut has_shell = false;
        for c in topo.node_cells[n] {
            if c != NONE && fill[c as usize] >= 0.5 {
                any = true;
                has_shell |= shell[c as usize] > 0.05;
            }
        }
        if any {
            judge[n] = if has_shell || share >= 1.0 { 1.0 } else { core_factor };
        }
    }
    let nindex = topo.node_index();
    let zr = (critical / h).max(2.0);
    let mut zone = vec![false; nodes];
    let ri = zr.ceil() as i64;
    let nn = frame.n;
    for seeds in [&support_nodes, &load_nodes] {
        for s in seeds.iter() {
            let q = topo.node_ijk[*s as usize];
            for dz in -ri..=ri {
                for dy in -ri..=ri {
                    for dx in -ri..=ri {
                        if ((dx * dx + dy * dy + dz * dz) as f64) > zr * zr + 1e-9 {
                            continue;
                        }
                        let t = [q[0] as i64 + dx, q[1] as i64 + dy, q[2] as i64 + dz];
                        if (0..3).any(|a| t[a] < 0 || t[a] > nn[a] as i64) {
                            continue;
                        }
                        let m = nindex.get(Topo::node_key(&nn, t.map(|x| x as u32)));
                        if m != NONE {
                            zone[m as usize] = true;
                        }
                    }
                }
            }
        }
    }
    drop(nindex);
    let mut out = Solved {
        frame,
        solid_cells: cells,
        volume: vox.volume,
        mass: 0.0,
        max_deflection: 0.0,
        max_deflection_at: [0.0; 3],
        safety: f64::INFINITY,
        mode: if layered { Mode::AlongLayers } else { Mode::Yield },
        safety_at_sharp_corner: false,
        safety_at: [0.0; 3],
        mount_zone_safety: f64::INFINITY,
        duration_factors: (k_strength, k_stiff),
        reactions,
        applied: frame.vec_to_asm(applied),
        imbalance,
        judged_share: 0.0,
        max_strain: 0.0,
        thinnest_loaded_wall: f64::INFINITY,
        thinnest_loaded_wall_at: [0.0; 3],
        warnings,
        stats,
        level,
        u,
        strain,
        judge,
        zone,
        cindex: setup.cindex,
        surf: setup.surf,
        c,
        q,
        strength,
        printed: layered,
        thick,
        fill,
    };
    let topo = &out.level.topo;
    for c in 0..cells {
        let dens = shell[c] as f64 + (1.0 - shell[c] as f64) * share;
        out.mass += out.fill[c] as f64 * dens * h.powi(3) * mat.density * 1e-3;
    }
    // Peaks.
    let mut ut = vec![0f32; nodes];
    let (mut peak, mut peak_n, mut peak_mode) = (0.0f64, usize::MAX, out.mode);
    let mut zone_peak = 0.0f64;
    let (mut dmax, mut dn) = (0.0f64, 0usize);
    let (mut n_material, mut n_judged) = (0usize, 0usize);
    for n in 0..nodes {
        if out.judge[n] == 0.0 {
            continue;
        }
        let d2 = out.u[3 * n].powi(2) + out.u[3 * n + 1].powi(2) + out.u[3 * n + 2].powi(2);
        if d2 > dmax {
            dmax = d2;
            dn = n;
        }
        let (v, mode) = out.utilisation(n);
        n_material += 1;
        if out.zone[n] {
            zone_peak = zone_peak.max(v);
            continue;
        }
        n_judged += 1;
        ut[n] = v as f32;
        if v > peak {
            peak = v;
            peak_n = n;
            peak_mode = mode;
        }
        let e = sym_eig3(&{
            let s = out.strain[n];
            // Engineering shear to tensor shear.
            [s[0], s[1], s[2], 0.5 * s[3], 0.5 * s[4], 0.5 * s[5]]
        });
        out.max_strain = out.max_strain.max(e.iter().fold(0.0f64, |m, x| m.max(x.abs())));
    }
    out.judged_share = n_judged as f64 / n_material.max(1) as f64;
    if out.judged_share < 0.5 {
        out.warnings.push(format!("strength is judged on only {:.0} % of the part: the rest is next to supports and load patches", 100.0 * out.judged_share));
    }
    out.max_deflection = dmax.sqrt();
    out.max_deflection_at = out.node_pos(dn);
    if peak_n != usize::MAX {
        out.safety = k_strength / peak;
        out.mode = peak_mode;
        out.safety_at = out.node_pos(peak_n);
    }
    if zone_peak > 0.0 {
        out.mount_zone_safety = k_strength / zone_peak;
    }
    if let Some((v, at)) = seat_worst {
        if v > peak {
            out.safety = k_strength / v;
            out.mode = Mode::ScrewSeat;
            out.safety_at = at;
        }
    }
    // Thinnest wall among the loaded places.
    let mut thin = (f32::INFINITY, 0usize);
    for c in 0..cells {
        if out.fill[c] < 0.5 {
            continue;
        }
        let loaded = topo.cell_nodes[c].iter().any(|n| ut[*n as usize] as f64 > 0.25 * peak);
        if loaded && peak > 0.0 && out.thick[c] < thin.0 {
            // Next to a convex edge the largest ball that fits is small though
            // nothing there is thin. A wall is thin only if the material also
            // ends soon along a grid axis (a slab of thickness T tilted any
            // way is at most T x sqrt(3) along the nearest axis).
            let mut t = out.thick[c].max((chord_cells(topo, &out.cindex, &out.fill, c) / 3f64.sqrt()) as f32);
            // A tapering edge of a thick body (a fillet's toe, the rim where a
            // curved surface meets a flat one) is not a wall either: a wall
            // has no thick material within three cells.
            if t < 3.0 && t < thin.0 {
                let q = topo.cell_ijk[c];
                'window: for dz in -3..=3i64 {
                    for dy in -3..=3i64 {
                        for dx in -3..=3i64 {
                            let w = [q[0] as i64 + dx, q[1] as i64 + dy, q[2] as i64 + dz];
                            if (0..3).any(|a| w[a] < 0 || w[a] >= frame.n[a] as i64) {
                                continue;
                            }
                            let m = out.cindex.get(Topo::cell_key(&frame.n, w.map(|x| x as u32)));
                            if m != NONE && out.thick[m as usize] >= 3.0 {
                                t = 3.0;
                                break 'window;
                            }
                        }
                    }
                }
            }
            if t < thin.0 {
                thin = (t, c);
            }
        }
    }
    if thin.0.is_finite() {
        out.thinnest_loaded_wall = thin.0 as f64 * h;
        let q = topo.cell_ijk[thin.1];
        out.thinnest_loaded_wall_at = frame.to_asm([q[0] as f64 + 0.5, q[1] as f64 + 0.5, q[2] as f64 + 0.5]);
    }
    out.safety_at_sharp_corner = out.safety.is_finite() && sharp_inner_corner(p.mesh, out.safety_at, 3.0 * h);
    out.stats.bytes += out.strain.len() * 48 + out.u.len() * 8 + recover.len() * 8;
    out.stats.post_s = t2.elapsed().as_secs_f64();
    // Limits of a linear solve.
    let (lo, hi) = p.mesh.bounds().unwrap();
    let size = norm(sub(hi, lo));
    if out.max_deflection > 0.1 * size {
        return Err(Unknown::OutsideValidRange {
            reason: format!("the part moves {:.1} mm, over a tenth of its size ({:.0} mm): it is far too soft for this load", out.max_deflection, size),
        });
    }
    if mat.flexible {
        if out.max_strain > STRAIN_LIMIT {
            return Err(Unknown::OutsideValidRange {
                reason: format!("\"{}\" stretches {:.0} %, over {:.0} %; reduce the load or stiffen the part", mat.name, 100.0 * out.max_strain, 100.0 * STRAIN_LIMIT),
            });
        }
        if out.max_strain > STRAIN_WARN {
            out.warnings.push(format!("\"{}\" stretches {:.1} %: over {:.0} % a linear result is rough", mat.name, 100.0 * out.max_strain, 100.0 * STRAIN_WARN));
        }
    }
    Ok(out)
}

/// Multigrid settings; `S1A_MG=degree,ratio` overrides them for experiments.
fn mg_opts() -> MgOpts {
    let mut o = MgOpts::default();
    if let Ok(v) = std::env::var("S1A_MG") {
        let p: Vec<f64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
        if p.len() == 2 {
            o.degree = p[0] as usize;
            o.ratio = p[1];
        }
    }
    o
}

/// Reactions and loads must cancel to this share of the summed sizes of the nodal loads.
pub const BALANCE: f64 = 1e-6;

/// A push-only support must face a grid axis this closely (cosine; about 2 degrees).
pub const REST_FLAT: f64 = 0.9994;

/// Up to this many cell faces bridging a gap narrower than a cell are a warning, more are `GapNotResolved`.
pub const GAP_FACES: usize = 4;

/// Most push-only rounds before `Unknown::RestNotSettled`.
pub const REST_ROUNDS: usize = 30;

/// Weight of the stiffness in the empty part of a cut cell.
pub const FILM: f64 = 1e-6;

/// Per sub-cell: the 8 node weights of its centre.
fn sub_shapes() -> Vec<[f64; 8]> {
    (0..64)
        .map(|s| shape([(s % 4) as f32 * 0.25 + 0.125, ((s / 4) % 4) as f32 * 0.25 + 0.125, (s / 16) as f32 * 0.25 + 0.125]))
        .collect()
}

fn solve3(m: [[f64; 3]; 3], b: V3) -> Option<V3> {
    let det = dot(m[0], cross(m[1], m[2]));
    let scale = norm(m[0]) * norm(m[1]) * norm(m[2]);
    if det.abs() <= 1e-9 * scale || scale == 0.0 {
        return None;
    }
    let col = |k: usize| [m[0][k], m[1][k], m[2][k]];
    let (c0, c1, c2) = (col(0), col(1), col(2));
    Some([dot(b, cross(c1, c2)) / det, dot(c0, cross(b, c2)) / det, dot(c0, cross(c1, b)) / det])
}

/// Does the material of cell `q` (all of it, and that of the neighbour `other`
/// when given) hang together through touching sub-cells within the 3 x 3 x 3
/// cells around `q`? A curved surface cuts corners off cells that join again
/// next door; the two banks of a slit do not.
fn joined_nearby(topo: &Topo, cindex: &Index, mask: &[u64], q: [u32; 3], own: u64, other: Option<([u32; 3], u64)>) -> bool {
    let n = topo.n;
    // Masks of the window, cell offsets -1..=1.
    let mut win = [0u64; 27];
    for (w, slot) in win.iter_mut().enumerate() {
        let o = [w % 3, (w / 3) % 3, w / 9];
        let mut t = [0u32; 3];
        let mut inside = true;
        for a in 0..3 {
            let v = q[a] as i64 + o[a] as i64 - 1;
            if v < 0 || v >= n[a] as i64 {
                inside = false;
                break;
            }
            t[a] = v as u32;
        }
        if inside {
            let c = cindex.get(Topo::cell_key(&n, t));
            if c != NONE {
                *slot = mask[c as usize];
            }
        }
    }
    let filled = |p: [usize; 3]| -> bool {
        let w = p[0] / 4 + 3 * (p[1] / 4) + 9 * (p[2] / 4);
        win[w] >> (p[0] % 4 + 4 * (p[1] % 4) + 16 * (p[2] % 4)) & 1 == 1
    };
    let id = |p: [usize; 3]| p[0] + 12 * (p[1] + 12 * p[2]);
    let pos = |o: [usize; 3], s: usize| [4 * o[0] + s % 4, 4 * o[1] + (s / 4) % 4, 4 * o[2] + s / 16];
    if own == 0 {
        return true;
    }
    let mut seen = vec![false; 1728];
    let start = pos([1, 1, 1], own.trailing_zeros() as usize);
    seen[id(start)] = true;
    let mut stack = vec![start];
    while let Some(p) = stack.pop() {
        for a in 0..3 {
            for up in [false, true] {
                if (up && p[a] == 11) || (!up && p[a] == 0) {
                    continue;
                }
                let mut t = p;
                t[a] = if up { p[a] + 1 } else { p[a] - 1 };
                if filled(t) && !seen[id(t)] {
                    seen[id(t)] = true;
                    stack.push(t);
                }
            }
        }
    }
    let all = |o: [usize; 3], m: u64| (0..64).filter(|s| m >> s & 1 == 1).all(|s| seen[id(pos(o, s))]);
    if !all([1, 1, 1], own) {
        return false;
    }
    match other {
        None => true,
        Some((t, m)) => all([0, 1, 2].map(|a| (t[a] + 1 - q[a]) as usize), m),
    }
}

/// The shortest run of material through cell `c` along a grid axis, in cells
/// (whole cells plus the filled shares of the end cells; long runs are cut at 24 cells each way).
pub(crate) fn chord_cells(topo: &Topo, cindex: &Index, fill: &[f32], c: usize) -> f64 {
    let n = topo.n;
    let q = topo.cell_ijk[c];
    let mut best = f64::INFINITY;
    for a in 0..3 {
        // Whole cells in the run, with the filled share of the two end cells.
        let mut run = 1.0;
        let mut ends = [fill[c] as f64; 2];
        for (e, dir) in [-1i64, 1].into_iter().enumerate() {
            let mut t = q;
            let mut steps = 0;
            loop {
                let v = t[a] as i64 + dir;
                if v < 0 || v >= n[a] as i64 {
                    break;
                }
                t[a] = v as u32;
                let m = cindex.get(Topo::cell_key(&n, t));
                if m == NONE || fill[m as usize] < 0.125 {
                    break;
                }
                run += 1.0;
                ends[e] = fill[m as usize] as f64;
                steps += 1;
                if steps == 24 {
                    ends[e] = 25.0;
                    break;
                }
            }
        }
        best = best.min(if run >= 2.0 { run - 2.0 + ends[0] + ends[1] } else { fill[c] as f64 });
    }
    best
}

/// Is there, within `r` of `at`, an edge where two faces of the mesh meet at
/// more than 30 degrees with the hollow side outwards?
pub fn sharp_inner_corner(m: &Mesh, at: V3, r: f64) -> bool {
    let near = |t: usize| -> bool {
        norm(sub(crate::voxel::closest_on_tri(at, &m.tri(t)), at)) <= r
    };
    // Edges of the triangles near the point, with the triangle on each side.
    let mut edges: std::collections::HashMap<(u32, u32), Vec<usize>> = std::collections::HashMap::new();
    let mut close: Vec<usize> = Vec::new();
    for t in 0..m.tris.len() {
        if near(t) {
            close.push(t);
        }
    }
    if close.is_empty() {
        return false;
    }
    let wanted: std::collections::HashSet<(u32, u32)> = close.iter().flat_map(|t| (0..3).map(|k| key(m.tris[*t][k], m.tris[*t][(k + 1) % 3]))).collect();
    fn key(a: u32, b: u32) -> (u32, u32) {
        (a.min(b), a.max(b))
    }
    for t in 0..m.tris.len() {
        for k in 0..3 {
            let e = key(m.tris[t][k], m.tris[t][(k + 1) % 3]);
            if wanted.contains(&e) {
                edges.entry(e).or_default().push(t);
            }
        }
    }
    let normal = |t: usize| {
        let [a, b, c] = m.tri(t);
        unit(cross(sub(b, a), sub(c, a)))
    };
    for (e, ts) in &edges {
        if ts.len() != 2 {
            continue;
        }
        let (pa, pb) = (m.verts[e.0 as usize], m.verts[e.1 as usize]);
        // The edge itself must pass near the point.
        let ab = sub(pb, pa);
        let t = (dot(sub(at, pa), ab) / dot(ab, ab).max(1e-300)).clamp(0.0, 1.0);
        if norm(sub(add(pa, mul(ab, t)), at)) > r {
            continue;
        }
        let (n0, n1) = (normal(ts[0]), normal(ts[1]));
        if dot(n0, n1) > (30f64).to_radians().cos() {
            continue;
        }
        // Hollow: the far corner of one face lies in front of the other.
        let far = m.tris[ts[1]].iter().copied().find(|v| *v != e.0 && *v != e.1);
        if let Some(v) = far {
            if dot(sub(m.verts[v as usize], pa), n0) > 1e-9 * norm(ab) {
                return true;
            }
        }
    }
    false
}

/// How many face-connected groups the inside sub-cells of a mask form.
fn sub_pieces(mask: u64) -> usize {
    let mut left = mask;
    let mut pieces = 0;
    while left != 0 {
        pieces += 1;
        let mut front = 1u64 << left.trailing_zeros();
        left &= !front;
        while front != 0 {
            let s = front.trailing_zeros() as usize;
            front &= front - 1;
            let q = [s % 4, (s / 4) % 4, s / 16];
            for a in 0..3 {
                let step = [1usize, 4, 16][a];
                for up in [false, true] {
                    if (up && q[a] == 3) || (!up && q[a] == 0) {
                        continue;
                    }
                    let t = if up { s + step } else { s - step };
                    if left >> t & 1 == 1 {
                        left &= !(1u64 << t);
                        front |= 1u64 << t;
                    }
                }
            }
        }
    }
    pieces
}

/// Piece number per cell: cells are one piece when their material meets
/// across the face they share. Also: the first pair of neighbours whose
/// material does not meet (a gap narrower than a cell runs between them, yet
/// they share nodes and would act as glued), and how many such faces there are.
fn components(topo: &Topo, cindex: &Index, mask: &[u64]) -> (Vec<u32>, Option<([u32; 3], usize)>) {
    let n = topo.n;
    let cells = topo.cell_ijk.len();
    let mut parent: Vec<u32> = (0..cells as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    // Per axis: the 16 sub-cells against the lower face; the upper ones are 3 steps on.
    let mut low = [0u64; 3];
    let step = [1u32, 4, 16];
    for a in 0..3 {
        for s in 0..64u32 {
            if (s / step[a]) % 4 == 0 {
                low[a] |= 1 << s;
            }
        }
    }
    let mut bridged: Option<([u32; 3], usize)> = None;
    for c in 0..cells {
        let q = topo.cell_ijk[c];
        for a in 0..3 {
            if q[a] as usize + 1 >= n[a] {
                continue;
            }
            let mut t = q;
            t[a] += 1;
            let m = cindex.get(Topo::cell_key(&n, t));
            if m == NONE {
                continue;
            }
            let here = (mask[c] >> (3 * step[a])) & low[a];
            let there = mask[m as usize] & low[a];
            if here & there != 0 {
                let (x, y) = (find(&mut parent, c as u32), find(&mut parent, m));
                if x != y {
                    parent[x.max(y) as usize] = x.min(y);
                }
            } else if !joined_nearby(topo, cindex, mask, q, mask[c], Some((t, mask[m as usize]))) {
                bridged = Some((bridged.map_or(q, |b| b.0), bridged.map_or(0, |b| b.1) + 1));
            }
        }
    }
    let mut label = vec![u32::MAX; cells];
    let mut next = 0;
    let mut out = vec![0u32; cells];
    for c in 0..cells {
        let r = find(&mut parent, c as u32) as usize;
        if label[r] == u32::MAX {
            label[r] = next;
            next += 1;
        }
        out[c] = label[r];
    }
    (out, bridged)
}
