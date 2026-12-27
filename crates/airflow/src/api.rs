//! The interface the language will call: describe a setup in physical units,
//! run it, ask for values. Every answer is `value ± band` with an accuracy
//! class, or a typed `Unknown` whose text says what to change.
use crate::boundary::{Builder, TAG_BC, TAG_FLUID, TAG_WALL};
use crate::collide::Model;
use crate::fan::{FanCurve, FanDisc};
use crate::heat::{Thermal, T_AIR};
use crate::lattice::{Bc, GHOST};
use crate::lattice::Lattice;
use crate::monitor::Monitor;
use crate::par::Par;
use crate::sim::Flow;
use crate::units::{Air, Limits, Units};
use crate::voxel::{voxelise, Grid, VoxelReport};
use reopenscad_geom::Mesh;
use std::fmt;
use std::time::Instant;

/// How much a number can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Slow, smooth flow on enough cells.
    Smooth,
    /// Turbulent flow without a wall model: ±30 % at best.
    Turbulent,
    /// A rough estimate only (coarse passage, drag of a rounded body).
    Rough,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Class::Smooth => "smooth",
            Class::Turbulent => "turbulent",
            Class::Rough => "rough estimate",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub value: f64,
    /// Half-width of the band: the larger of the statistical error of the
    /// time mean and the class share of the value.
    pub band: f64,
    /// Standard error of the time mean alone.
    pub sem: f64,
    /// How much the value swings in time (standard deviation).
    pub swing: f64,
    pub class: Class,
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.4} ± {:.2} ({})", self.value, self.band, self.class.label())
    }
}

/// Why there is no number. The text names what to change.
#[derive(Clone, Debug, PartialEq)]
pub enum Unknown {
    TooCoarse { what: String, cells: f64, need: f64, grid: f64, try_grid: f64 },
    ThinWall { part: String, thickness: f64, at: [f64; 3], grid: f64, try_grid: f64 },
    /// The mesh of the part is not a closed surface: some of its edges do
    /// not lie between exactly two triangles. No grid mends that.
    OpenMesh { part: String, edges: LooseEdges },
    /// The mesh is closed, yet on this grid the count of wall crossings
    /// between `links` pairs of neighbouring cells contradicts which of them
    /// is inside: a matter of the grid, not of the part. `at` is one such
    /// place.
    OpenSurface { part: String, links: usize, at: [f64; 3] },
    Blocked { opening: String },
    NotSettled { what: String, drift: f64, steps: usize },
    Unstable { step: usize, at: [f64; 3] },
    TooFast { speed: f64, expected: f64, at: [f64; 3] },
    TooLarge { cells: usize, limit: usize, try_grid: f64 },
    Cancelled { step: usize },
    NoSuch { name: String },
    InsideWall { name: String },
    StillAir { name: String, speed: f64 },
    NoThermal { name: String },
    BadSetup { why: String },
    /// A heated part whose heat has no way out: no steady temperature.
    NoHeatPath { part: String },
    /// The conduction solve in the solids did not reach its tolerance.
    HeatUnsolved { residual: f64 },
    /// The air was squeezed more than the solver's air may be (its density
    /// changed by `swing`, a share; pressure differences were too large
    /// for the time step).
    Compressed { swing: f64, limit: f64, at: [f64; 3], try_lattice_speed: f64 },
    /// The solver ran, but this kind of answer has not been shown to be
    /// right in this situation.
    Unvalidated { what: String, why: String },
    /// A fan works outside its datasheet curve (m3/h).
    OffCurve { fan: String, flow: f64, lo: f64, hi: f64 },
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unknown::TooCoarse { what, cells, need, grid, try_grid } => write!(f, "too coarse: {what} is {cells:.1} cells wide at grid {grid} mm; needs {need} (try grid {try_grid:.2} mm)"),
            Unknown::ThinWall { part, thickness, at, grid, try_grid } => {
                write!(f, "the wall of \"{part}\" at [{:.1}, {:.1}, {:.1}] is {thickness:.2} mm, grid {grid} mm: too thin to trust (try grid {try_grid:.2} mm or a thicker wall)", at[0], at[1], at[2])
            }
            Unknown::OpenMesh { part, edges } => {
                let e = edges;
                write!(f, "the mesh of \"{part}\" is not a closed surface: ")?;
                if e.open > 0 {
                    write!(f, "{} edge(s) belong to one triangle only (a hole or a tear)", e.open)?;
                }
                if e.shared > 0 {
                    write!(f, "{}{} edge(s) are shared by three or more triangles", if e.open > 0 { ", " } else { "" }, e.shared)?;
                }
                write!(f, "; one is at [{:.2}, {:.2}, {:.2}], all lie within [{:.2}, {:.2}, {:.2}] to [{:.2}, {:.2}, {:.2}] (close the mesh; another grid does not help)", e.at[0], e.at[1], e.at[2], e.lo[0], e.lo[1], e.lo[2], e.hi[0], e.hi[1], e.hi[2])
            }
            Unknown::OpenSurface { part, links, at } => write!(f, "inside and outside of \"{part}\" could not be told apart on this grid near [{:.1}, {:.1}, {:.1}] ({links} links disagree), although its mesh is closed (try a slightly different grid)", at[0], at[1], at[2]),
            Unknown::Blocked { opening } => write!(f, "opening \"{opening}\" has no air cell: it lies inside a wall or outside the box"),
            Unknown::NotSettled { what, drift, steps } => write!(f, "not settled: {what} still drifts by {:.1} % between windows after {steps} steps (raise the step limit or check for a slow oscillation)", 100.0 * drift),
            Unknown::Unstable { step, at } => write!(f, "the flow solver became unstable at step {step} near [{:.1}, {:.1}, {:.1}] (use a finer grid there, or move the box faces away from fast air)", at[0], at[1], at[2]),
            Unknown::TooFast { speed, expected, at } => {
                write!(f, "air reached {speed:.1} m/s near [{:.1}, {:.1}, {:.1}], far above the {expected:.1} m/s the time step was chosen for (set the expected speed to about {:.0} m/s)", at[0], at[1], at[2], 1.2 * speed)
            }
            Unknown::TooLarge { cells, limit, try_grid } => write!(f, "{cells} cells exceed the limit of {limit} (try grid {try_grid:.2} mm or a tighter box)"),
            Unknown::Cancelled { step } => write!(f, "cancelled at step {step}"),
            Unknown::NoSuch { name } => write!(f, "no opening, probe or part named \"{name}\" in this setup"),
            Unknown::InsideWall { name } => write!(f, "\"{name}\" lies inside a wall or outside the box"),
            Unknown::StillAir { name, speed } => write!(f, "air is still at \"{name}\" ({speed:.3} m/s): no direction"),
            Unknown::NoThermal { name } => write!(f, "\"{name}\" has no thermal data in this setup (give its conductivity, or a heat source)"),
            Unknown::BadSetup { why } => write!(f, "{why}"),
            Unknown::NoHeatPath { part } => write!(f, "the heat released in \"{part}\" has no way out (no air next to it that leaves the box, no radiation): it has no steady temperature"),
            Unknown::HeatUnsolved { residual } => write!(f, "the temperatures inside the solid parts were not solved (residual {residual:.1e})"),
            Unknown::Compressed { swing, limit, at, try_lattice_speed } => {
                write!(f, "the air's density changed by {:.1} % near [{:.1}, {:.1}, {:.1}] (limit {:.1} %): pressure differences are too large for the time step (set lattice_speed to {try_lattice_speed:.3}, or the expected speed higher)", 100.0 * swing, at[0], at[1], at[2], 100.0 * limit)
            }
            Unknown::Unvalidated { what, why } => write!(f, "no trusted number for {what}: {why}"),
            Unknown::OffCurve { fan, flow, lo, hi } => write!(f, "fan \"{fan}\" would work at {flow:.2} m3/h, outside its curve ({lo:.2} to {hi:.2} m3/h)"),
        }
    }
}

pub type Outcome = Result<Value, Unknown>;

/// A set of cells chosen geometrically (mm).
#[derive(Clone, Debug)]
pub enum Region {
    Box { lo: [f64; 3], hi: [f64; 3] },
    /// Within `r` of a point.
    NearPoint { p: [f64; 3], r: f64 },
    /// Within `dist` of a mesh's surface.
    NearMesh { mesh: Mesh, dist: f64 },
    /// A flat ring: diameter `d`, hub diameter `hub` (0 for a full disc),
    /// `layers` cells thick, normal to `axis`.
    Disc { centre: [f64; 3], axis: [f64; 3], d: f64, hub: f64, layers: f64 },
    /// A flat rectangle `size[0]` along `across`, `size[1]` along
    /// `axis x across`, `layers` cells thick.
    Rect { centre: [f64; 3], axis: [f64; 3], across: [f64; 3], size: [f64; 2], layers: f64 },
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt().max(1e-300);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn point_tri_dist2(p: [f64; 3], t: &[[f64; 3]; 3]) -> f64 {
    // Ericson, Real-Time Collision Detection 5.1.5.
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let d = |q: [f64; 3]| dot(sub(p, q), sub(p, q));
    if d1 <= 0.0 && d2 <= 0.0 {
        return d(a);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return d(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return d([a[0] + v * ab[0], a[1] + v * ab[1], a[2] + v * ab[2]]);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return d(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return d([a[0] + w * ac[0], a[1] + w * ac[1], a[2] + w * ac[2]]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return d([b[0] + w * (c[0] - b[0]), b[1] + w * (c[1] - b[1]), b[2] + w * (c[2] - b[2])]);
    }
    let den = 1.0 / (va + vb + vc);
    let (v, w) = (vb * den, vc * den);
    d([a[0] + ab[0] * v + ac[0] * w, a[1] + ab[1] * v + ac[1] * w, a[2] + ab[2] * v + ac[2] * w])
}

impl Region {
    /// Half-thickness of a flat region of `layers` cells along `axis`.
    fn half(axis: [f64; 3], layers: f64, dx: f64) -> f64 {
        let n = unit(axis);
        0.5 * layers * dx * (n[0].abs() + n[1].abs() + n[2].abs())
    }

    pub fn contains(&self, p: [f64; 3], dx: f64) -> bool {
        match self {
            Region::Box { lo, hi } => (0..3).all(|a| p[a] >= lo[a] && p[a] <= hi[a]),
            Region::NearPoint { p: c, r } => dot(sub(p, *c), sub(p, *c)) <= r * r,
            Region::NearMesh { mesh, dist } => (0..mesh.tris.len()).any(|t| point_tri_dist2(p, &mesh.tri(t)) <= dist * dist),
            Region::Disc { centre, axis, d, hub, layers } => {
                let n = unit(*axis);
                let v = sub(p, *centre);
                let h = dot(v, n);
                let r2 = dot(v, v) - h * h;
                h.abs() <= Self::half(*axis, *layers, dx) && r2 <= 0.25 * d * d && r2 >= 0.25 * hub * hub
            }
            Region::Rect { centre, axis, across, size, layers } => {
                let n = unit(*axis);
                let a = unit(*across);
                let b = cross(n, a);
                let v = sub(p, *centre);
                dot(v, n).abs() <= Self::half(*axis, *layers, dx) && dot(v, a).abs() <= 0.5 * size[0] && dot(v, b).abs() <= 0.5 * size[1]
            }
        }
    }

    /// Bounding box (mm), grown by one cell.
    fn bounds(&self, dx: f64) -> ([f64; 3], [f64; 3]) {
        let (lo, hi) = match self {
            Region::Box { lo, hi } => (*lo, *hi),
            Region::NearPoint { p, r } => ([p[0] - r, p[1] - r, p[2] - r], [p[0] + r, p[1] + r, p[2] + r]),
            Region::NearMesh { mesh, dist } => {
                let (lo, hi) = mesh.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
                ([lo[0] - dist, lo[1] - dist, lo[2] - dist], [hi[0] + dist, hi[1] + dist, hi[2] + dist])
            }
            Region::Disc { centre, d, .. } => {
                let r = 0.5 * d + 2.0 * dx;
                ([centre[0] - r, centre[1] - r, centre[2] - r], [centre[0] + r, centre[1] + r, centre[2] + r])
            }
            Region::Rect { centre, size, .. } => {
                let r = 0.5 * (size[0] * size[0] + size[1] * size[1]).sqrt() + 2.0 * dx;
                ([centre[0] - r, centre[1] - r, centre[2] - r], [centre[0] + r, centre[1] + r, centre[2] + r])
            }
        };
        ([lo[0] - dx, lo[1] - dx, lo[2] - dx], [hi[0] + dx, hi[1] + dx, hi[2] + dx])
    }

    /// Thickness along `axis` (mm), for turning a cell sum into a flow rate.
    fn thickness(&self, axis: [f64; 3], dx: f64) -> f64 {
        let n = unit(axis);
        match self {
            Region::Box { lo, hi } => (0..3).map(|a| n[a].abs() * (hi[a] - lo[a])).sum(),
            Region::NearPoint { r, .. } => 2.0 * r,
            Region::NearMesh { dist, .. } => 2.0 * dist,
            Region::Disc { axis, layers, .. } | Region::Rect { axis, layers, .. } => 2.0 * Self::half(*axis, *layers, dx),
        }
    }

    /// Smallest width across the flow, mm.
    fn width(&self, axis: [f64; 3]) -> f64 {
        match self {
            Region::Disc { d, hub, .. } => {
                if *hub > 0.0 {
                    0.5 * (d - hub)
                } else {
                    *d
                }
            }
            Region::Rect { size, .. } => size[0].min(size[1]),
            Region::Box { lo, hi } => {
                let n = unit(axis);
                let main = (0..3).max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs())).unwrap();
                (0..3).filter(|a| *a != main).map(|a| hi[a] - lo[a]).fold(f64::MAX, f64::min)
            }
            Region::NearPoint { r, .. } => 2.0 * r,
            Region::NearMesh { dist, .. } => 2.0 * dist,
        }
    }
}

#[derive(Clone, Debug)]
pub enum OpeningKind {
    /// Air is fed in along the axis at a fixed rate (m3/h). Inside the box
    /// this is a fan with a fixed delivery.
    InletRate(f64),
    /// Air is fed in along the axis at a fixed speed (m/s).
    InletSpeed(f64),
    /// Air leaves (or enters) at ambient pressure.
    Outlet,
    /// A fan that follows its datasheet curve: points of (m3/h, Pa).
    Fan(Vec<[f64; 2]>),
    /// Measures only.
    Gate,
}

#[derive(Clone, Debug)]
pub struct Opening {
    pub name: String,
    pub region: Region,
    /// Direction counted as positive flow.
    pub axis: [f64; 3],
    pub kind: OpeningKind,
}

/// Thermal data of a part.
#[derive(Clone, Copy, Debug)]
pub struct Solid {
    /// Conductivity, W/(m K).
    pub k: f64,
    /// Emissivity for radiation to ambient; 0 for none.
    pub emissivity: f64,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    pub mesh: Mesh,
    /// `None`: the part passes no heat.
    pub thermal: Option<Solid>,
    /// Heat released inside the part, W.
    pub watts: f64,
}

#[derive(Clone, Debug)]
pub struct Probe {
    pub name: String,
    pub at: [f64; 3],
}

/// What the faces of the box are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Faces {
    /// Open to still air at ambient pressure.
    Open,
    /// Walls.
    Closed,
    /// The box sits in a stream of this velocity, m/s.
    Wind([f64; 3]),
}

#[derive(Clone, Debug)]
pub struct Options {
    pub threads: usize,
    pub model: Model,
    /// Smagorinsky constant.
    pub cs: f64,
    /// Fastest air expected, m/s. `None`: estimated from the openings.
    pub expected_speed: Option<f64>,
    /// Lattice speed given to the expected speed (Mach = 1.73 x this).
    pub lattice_speed: f64,
    /// Hard cap; past it the answers are `NotSettled`.
    pub max_steps: usize,
    /// Windows must agree within this share of the value.
    pub settle_tol: f64,
    pub max_cells: usize,
    /// Fewest cells across a named opening.
    pub min_cells_across: f64,
    /// Walls thinner than this many cells are refused.
    pub thin_wall_cells: f64,
    /// Steps between solid conduction solves.
    pub solid_every: usize,
    /// Interpolated bounce-back on walls (else half-way, stair-stepped).
    pub interpolated_walls: bool,
    /// Put back the mass interpolated walls would lose.
    pub conserve_mass: bool,
    /// Depth of the damping layer along open faces, cells.
    pub sponge_cells: usize,
    /// Experimental, off by default: cells at walls take their viscosity
    /// from a wall law (`collide::tau_cell`) and narrow turbulent passages
    /// a mixing length (`Lattice::set_mixing`). Brings the friction of a
    /// coarse turbulent duct from 3.5 times too high to about 30 % too
    /// low, but runs with fast inlets at walls went unstable with it.
    pub wall_law: bool,
    /// Whether the run waits for the forces on parts to settle. `None`:
    /// only with `Faces::Wind`. `force`, `drag` and `lift` judge their
    /// own series either way and answer NotSettled if it has not.
    pub settle_forces: Option<bool>,
    /// The run ends after this many passes of air through the box even if
    /// not settled; the answers then carry the error of their time mean.
    pub max_passes: f64,
    /// Run first on a grid twice as coarse and start from its flow.
    pub coarse_start: bool,
    /// Wall seconds between previews in the progress callback; `None`: none.
    pub preview_seconds: Option<f64>,
    /// Most lines in a preview.
    pub preview_lines: usize,
    /// Axis the preview slice is normal to; it passes through the middle
    /// of the box.
    pub preview_axis: usize,
    /// Largest difference between the highest and lowest air density
    /// (share) once the start-up is over; above it the run is `Compressed`.
    pub max_density_swing: f64,
    /// Whether the graphics processor may do the steps. The result is the
    /// same bits either way. (This and the next field stay the last two.)
    pub gpu: Gpu,
    /// Tests only: a failure of the graphics path to act out.
    #[doc(hidden)]
    pub gpu_fail: Option<GpuFail>,
}

pub use crate::sim::{gpu_available, gpu_touch_count, Gpu, GpuFail, RanOn};

/// What will do the steps of this setup: the graphics processor if there
/// is one and the grid fits its memory. No solve is done.
pub fn expected_path(s: &Setup) -> RanOn {
    if s.options.gpu == Gpu::Off || s.options.model != Model::Rr3b || matches!(s.options.gpu_fail, Some(GpuFail::NoDevice | GpuFail::Kernel | GpuFail::Memory | GpuFail::SelfCheck | GpuFail::KeepsTiny)) {
        return RanOn::Processor;
    }
    #[cfg(target_os = "macos")]
    {
        let g = Grid::covering(s.lo, s.hi, s.grid);
        let cells = ((g.n[0] + 2) * (g.n[1] + 2) * (g.n[2] + 2)) as u64;
        // Two copies of 19 numbers, kind, velocity, force: bytes per cell.
        if crate::gpu::Metal::room().map_or(false, |(share, one)| cells * 188 <= share && cells * 76 <= one) {
            return RanOn::Gpu;
        }
    }
    RanOn::Processor
}

impl Default for Options {
    fn default() -> Options {
        Options {
            threads: Par::hardware(),
            model: Model::Rr3b,
            cs: 0.16,
            expected_speed: None,
            lattice_speed: 0.08,
            max_steps: 400_000,
            settle_tol: 0.02,
            max_cells: 40_000_000,
            min_cells_across: 6.0,
            thin_wall_cells: 0.0,
            solid_every: 50,
            interpolated_walls: true,
            conserve_mass: true,
            sponge_cells: 4,
            wall_law: false,
            settle_forces: None,
            max_passes: 12.0,
            coarse_start: true,
            preview_seconds: None,
            preview_lines: 24,
            preview_axis: 1,
            max_density_swing: 0.03,
            // Auto after verification.
            gpu: Gpu::Off,
            gpu_fail: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Setup {
    /// The box of air, mm.
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// Cell size, mm.
    pub grid: f64,
    /// Ambient temperature, C.
    pub ambient: f64,
    pub faces: Faces,
    pub parts: Vec<Part>,
    pub openings: Vec<Opening>,
    pub probes: Vec<Probe>,
    /// Gravity, m/s2, to let warm air rise (Boussinesq); `None` for none.
    pub gravity: Option<[f64; 3]>,
    pub options: Options,
}

impl Setup {
    pub fn new(lo: [f64; 3], hi: [f64; 3], grid: f64) -> Setup {
        Setup { lo, hi, grid, ambient: 20.0, faces: Faces::Open, parts: Vec::new(), openings: Vec::new(), probes: Vec::new(), gravity: None, options: Options::default() }
    }

    /// Refuses setups that are not a setup: numbers that are not numbers,
    /// an empty box, names used twice, a fan curve that is not a curve,
    /// heat in a part with no thermal data.
    pub fn validate(&self) -> Result<(), Unknown> {
        let bad = |why: String| Err(Unknown::BadSetup { why });
        let fin = |v: &[f64]| v.iter().all(|x| x.is_finite());
        if !fin(&self.lo) || !fin(&self.hi) || !self.grid.is_finite() || self.grid <= 0.0 {
            return bad("the box and the cell size must be finite numbers, the cell size above zero".into());
        }
        for a in 0..3 {
            let n = (self.hi[a] - self.lo[a]) / self.grid;
            if !(n > 0.0) || n > 1e6 {
                return bad(format!("the box is {n:.3e} cells along axis {a}: it must have a positive size of at most a million cells"));
            }
        }
        if !self.ambient.is_finite() || self.ambient < -60.0 || self.ambient > 150.0 {
            return bad(format!("ambient {} C is outside -60 to 150 C, where the air properties are known", self.ambient));
        }
        let o = &self.options;
        if o.solid_every == 0 || o.threads == 0 || o.max_steps == 0 {
            return bad("options: solid_every, threads and max_steps must be at least 1".into());
        }
        if !(o.settle_tol > 0.0 && o.settle_tol < 1.0) || !(o.lattice_speed > 0.0 && o.lattice_speed <= 0.2) || !(o.cs >= 0.0 && o.cs < 1.0) || !(o.max_passes >= 3.0 && o.max_passes < 1e9) || !o.min_cells_across.is_finite() || !o.thin_wall_cells.is_finite() || !(o.max_density_swing > 0.0) || o.expected_speed.is_some_and(|v| !(v > 0.0 && v.is_finite())) || o.preview_seconds.is_some_and(|v| !(v >= 0.0)) {
            return bad("options: settle_tol in (0, 1), lattice_speed in (0, 0.2], cs in [0, 1), max_passes at least 3, expected_speed above 0".into());
        }
        if self.openings.len() > 200 {
            return bad(format!("{} openings: at most 200", self.openings.len()));
        }
        for (what, names) in [("opening", self.openings.iter().map(|o| &o.name).collect::<Vec<_>>()), ("probe", self.probes.iter().map(|o| &o.name).collect()), ("part", self.parts.iter().map(|o| &o.name).collect())] {
            let mut sorted = names.clone();
            sorted.sort();
            if let Some(w) = sorted.windows(2).find(|w| w[0] == w[1]) {
                return bad(format!("two {what}s are named \"{}\"", w[0]));
            }
        }
        let len = |v: [f64; 3]| dot(v, v).sqrt();
        for op in &self.openings {
            let n = &op.name;
            if !fin(&op.axis) || len(op.axis) < 1e-12 {
                return bad(format!("opening \"{n}\": its axis must be a direction"));
            }
            let ok = match &op.region {
                Region::Box { lo, hi } => fin(lo) && fin(hi) && (0..3).all(|a| hi[a] > lo[a]),
                Region::NearPoint { p, r } => fin(p) && *r > 0.0 && r.is_finite(),
                Region::NearMesh { dist, .. } => *dist > 0.0 && dist.is_finite(),
                Region::Disc { centre, axis, d, hub, layers } => fin(centre) && fin(axis) && len(*axis) > 1e-12 && *d > 0.0 && d.is_finite() && *hub >= 0.0 && hub < d && *layers >= 1.0 && *layers <= 64.0,
                Region::Rect { centre, axis, across, size, layers } => fin(centre) && fin(axis) && fin(across) && len(*axis) > 1e-12 && len(cross(unit(*axis), unit(*across))) > 1e-6 && size[0] > 0.0 && size[1] > 0.0 && fin(size) && *layers >= 1.0 && *layers <= 64.0,
            };
            if !ok {
                return bad(format!("opening \"{n}\": its region is not a region (sizes above zero, finite numbers, at least one layer, the hub smaller than the disc)"));
            }
            match &op.kind {
                OpeningKind::InletRate(v) | OpeningKind::InletSpeed(v) => {
                    if !v.is_finite() {
                        return bad(format!("opening \"{n}\": its rate or speed must be a number"));
                    }
                }
                OpeningKind::Fan(points) => {
                    let mut q: Vec<f64> = points.iter().map(|p| p[0]).collect();
                    q.sort_by(|a, b| a.total_cmp(b));
                    if points.is_empty() || points.iter().any(|p| !fin(p) || p[0] < 0.0) || q.windows(2).any(|w| w[0] == w[1]) || !points.iter().any(|p| p[1] > 0.0) {
                        return bad(format!("fan \"{n}\": its curve needs points (m3/h, Pa) with finite numbers, flows from zero up with no flow twice, and a pressure above zero"));
                    }
                }
                _ => {}
            }
        }
        for p in &self.probes {
            if !fin(&p.at) {
                return bad(format!("probe \"{}\": its place must be finite numbers", p.name));
            }
        }
        for p in &self.parts {
            if !p.watts.is_finite() || p.mesh.verts.iter().any(|v| !fin(v)) {
                return bad(format!("part \"{}\": its heat and its mesh must be finite numbers", p.name));
            }
            match p.thermal {
                None if p.watts != 0.0 => return bad(format!("part \"{}\" releases {} W but has no thermal data (give its conductivity)", p.name, p.watts)),
                Some(t) if !(t.k > 0.0 && t.k.is_finite() && (0.0..=1.0).contains(&t.emissivity)) => return bad(format!("part \"{}\": conductivity above zero and emissivity from 0 to 1", p.name)),
                _ => {}
            }
        }
        if let Faces::Wind(w) = self.faces {
            if !fin(&w) || len(w) < 1e-9 {
                return bad("the wind must be a velocity above zero".into());
            }
        }
        if self.gravity.is_some_and(|g| !fin(&g)) {
            return bad("gravity must be finite numbers".into());
        }
        let v = self.expected_speed();
        if !(v > 0.0) || v > 100.0 {
            return bad(format!("air at {v:.0} m/s is faster than Mach 0.3: it is compressible, which this solver does not do"));
        }
        Ok(())
    }

    fn has_heat(&self) -> bool {
        self.parts.iter().any(|p| p.thermal.is_some())
    }

    fn limits(&self) -> Limits {
        let width = self.openings.iter().map(|o| o.region.width(o.axis)).fold(f64::MAX, f64::min);
        let path = (0..3).map(|a| self.hi[a] - self.lo[a]).fold(0.0, f64::max);
        Limits { u_max: self.options.lattice_speed, passage: if width < f64::MAX { width * 1e-3 } else { 0.0 }, path: path * 1e-3, ..Limits::default() }
    }

    /// Fastest air to expect, m/s.
    pub fn expected_speed(&self) -> f64 {
        if let Some(v) = self.options.expected_speed {
            return v;
        }
        let mut v: f64 = 0.0;
        if let Faces::Wind(w) = self.faces {
            v = v.max(1.5 * dot(w, w).sqrt());
        }
        // Speeds through the openings; the narrowest carries the fastest air.
        let mut rate: f64 = 0.0;
        let mut area_min = f64::MAX;
        let mut fans: Vec<FanCurve> = Vec::new();
        for o in &self.openings {
            let area = match &o.region {
                Region::Disc { d, hub, .. } => std::f64::consts::PI * 0.25 * (d * d - hub * hub),
                Region::Rect { size, .. } => size[0] * size[1],
                r => {
                    let w = r.width(o.axis);
                    w * w
                }
            } * 1e-6;
            area_min = area_min.min(area);
            match &o.kind {
                OpeningKind::InletRate(q) => rate = rate.max(q.abs() / 3600.0),
                OpeningKind::InletSpeed(s) => rate = rate.max(s.abs() * area),
                OpeningKind::Fan(c) => fans.push(FanCurve::new(c.clone())),
                _ => {}
            }
        }
        // A fan works where its curve meets the loss of the narrowest
        // opening, taken as 1.2 dynamic pressures.
        for c in &fans {
            if area_min < f64::MAX {
                let q = c.meet(|q| 1.2 * 0.6 * (q / 3600.0 / area_min).powi(2));
                rate = rate.max(q / 3600.0);
            }
        }
        if rate > 0.0 && area_min < f64::MAX {
            v = v.max(1.5 * rate / area_min);
        }
        if let Some(g) = self.gravity {
            // Free convection: sqrt(g beta dT L) with a 40 K rise.
            let l = (0..3).map(|a| self.hi[a] - self.lo[a]).fold(0.0, f64::max) * 1e-3;
            v = v.max((dot(g, g).sqrt() * 40.0 / 293.0 * l).sqrt());
        }
        if v == 0.0 {
            v = 1.0;
        }
        v
    }
}

/// Size and time of a run before it starts.
#[derive(Clone, Copy, Debug)]
pub struct Estimate {
    pub cells: usize,
    /// Steps in one pass of air through the box at the expected speed.
    pub pass_steps: usize,
    /// Fewest steps a run takes (three windows), and its cap.
    pub min_steps: usize,
    pub max_steps: usize,
    pub bytes: usize,
    /// Seconds for `min_steps` at `cells_per_second`.
    pub seconds: f64,
    pub reynolds: f64,
    pub cell_reynolds: f64,
    pub mach: f64,
    pub tau: f64,
    pub time_step: f64,
    /// Steps and wall seconds from "settles as soon as it may" (three
    /// passes) to "runs to the cap" (`Options::max_passes`), the coarse
    /// start included. A steady slow flow ends near the low end; a jet, a
    /// wake or a heated part near the high end.
    pub steps_range: [usize; 2],
    pub seconds_range: [f64; 2],
}

/// Cell updates per second of the flow solver on this machine as it is
/// loaded now, with `threads` threads: a box of half a million cells is
/// stepped for about `seconds` of wall time. Feed the result to
/// `estimate`.
pub fn benchmark(threads: usize, seconds: f64) -> f64 {
    let n = 78;
    let b = Builder::new([n; 3], [true; 3]);
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.52, 0.16);
    f.lat.store_u();
    f.lat.init(|p| (0.0, [0.03 * (p[1] as f64 * 0.3).sin(), 0.02 * (p[2] as f64 * 0.2).sin(), 0.0]));
    let par = Par::new(threads.max(1));
    f.run(1, &par);
    let t = Instant::now();
    let mut steps = 0usize;
    while steps < 2 || (t.elapsed().as_secs_f64() < seconds && steps < 100_000) {
        f.run(1, &par);
        steps += 1;
    }
    f.lat.cells() as f64 * steps as f64 / t.elapsed().as_secs_f64().max(1e-9)
}

/// Wall time of a run over the bare solver's on the same cells and steps:
/// sampling, time means and health checks; with heat, the air temperature
/// step and the solid solves. Measured.
const OVERHEAD_FLOW: f64 = 1.15;
const OVERHEAD_HEAT: f64 = 2.2;

/// `cells_per_second`: measured speed of this machine (cell updates per
/// second); the spike measured 20 to 50 million on an Apple M2.
pub fn estimate(s: &Setup, cells_per_second: f64) -> Estimate {
    assert!(s.validate().is_ok(), "estimate: the setup is not valid (see Setup::validate)");
    let grid = Grid::covering(s.lo, s.hi, s.grid);
    let cells = grid.n[0] * grid.n[1] * grid.n[2];
    let air = Air::at(s.ambient);
    let u = s.expected_speed();
    let un = Units::choose(s.grid, u, &air, &s.limits());
    let lmax = *grid.n.iter().max().unwrap() as f64;
    let pass = ((lmax / un.u_lb * 1.5) as usize).max(200);
    let coarse = s.options.coarse_start && cells >= 40_000;
    let cap = s.options.max_steps.min(((s.options.max_passes * pass as f64) as usize).max(3 * pass + 1));
    let k = if s.has_heat() { OVERHEAD_HEAT } else { OVERHEAD_FLOW } * cells as f64 / cells_per_second;
    // The coarse start: an eighth of the cells, half the steps per pass,
    // three to five passes.
    let pre = |passes: f64| if coarse { passes * pass as f64 / 16.0 } else { 0.0 };
    let width = s.openings.iter().map(|o| o.region.width(o.axis)).fold(f64::MAX, f64::min);
    let length = if width < f64::MAX { width } else { lmax * s.grid } * 1e-3;
    let per_cell = 2 * 19 * 4 + 4 + 12 + if s.has_heat() { 16 + 4 + 4 + 2 + 4 + 12 + 1 } else { 0 };
    Estimate {
        cells,
        pass_steps: pass,
        min_steps: 3 * pass,
        max_steps: cap,
        bytes: cells * (per_cell + 48),
        seconds: k * (3.0 * pass as f64 + pre(3.0)),
        steps_range: [3 * pass, cap],
        seconds_range: [k * (3.0 * pass as f64 + pre(3.0)), k * (cap as f64 + pre(5.0))],
        reynolds: un.reynolds(length),
        cell_reynolds: un.cell_reynolds(),
        mach: un.mach(),
        tau: un.tau,
        time_step: un.dt,
    }
}

/// Which part of a run a progress report comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The quick run on the coarse grid that gives the starting flow.
    CoarseStart,
    /// The run on the asked grid.
    Running,
}

/// The running time mean of one watched quantity.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    /// `flow <opening>`, `fan pressure <opening>`, `speed <probe>`,
    /// `temperature rise <probe or part>`, `force <part>`.
    pub name: String,
    /// In the unit of the matching `Solution` query (a temperature is the
    /// rise above ambient).
    pub mean: f64,
    /// Standard error of the mean, and how much the value swings.
    pub sem: f64,
    pub swing: f64,
    /// Change between the two halves of the averaging window as a share of
    /// the value (0: none beyond noise).
    pub trend: f64,
    pub settled: bool,
}

/// Sent to the progress callback; return `false` from it to cancel.
#[derive(Clone, Debug)]
pub struct Progress {
    pub stage: Stage,
    pub step: usize,
    /// Fewest steps this stage will take, and the step at which it ends
    /// whether settled or not.
    pub min_steps: usize,
    pub max_steps: usize,
    /// Worst settle measure over the watched quantities (share of the
    /// value); the stage ends once it is below the tolerance.
    pub drift: f64,
    /// Wall seconds since the stage began.
    pub seconds: f64,
    /// Simulated seconds.
    pub sim_time: f64,
    /// Cells of the stage's grid.
    pub cells: usize,
    /// Cell updates per second so far in this stage.
    pub cells_per_second: f64,
    pub measures: Vec<Measure>,
    /// Present on the reports where a preview was due
    /// (`Options::preview_seconds`).
    pub preview: Option<crate::viz::Preview>,
    /// What does the steps now.
    pub ran_on: RanOn,
    /// Why not the graphics processor, if it was to be used, in plain words.
    pub fell_back: Option<String>,
}

#[derive(Clone, Debug)]
pub struct RunInfo {
    pub cells: usize,
    pub air_cells: usize,
    pub steps: usize,
    pub seconds: f64,
    pub settled: bool,
    pub time_step: f64,
    pub tau: f64,
    pub mach: f64,
    pub reynolds: f64,
    pub cell_reynolds: f64,
    pub y_plus: f64,
    pub turbulent: bool,
    /// Fewest cells across a named opening (infinite if none).
    pub cells_across: f64,
    /// Fastest air seen, m/s.
    pub peak_speed: f64,
    /// Largest density change seen (share): above about 0.03 the air is no
    /// longer incompressible to the solver.
    pub density_swing: f64,
    pub bytes: usize,
    pub voxel: Vec<VoxelReport>,
    /// Narrowest point, in cells, of the widest way from each opening to
    /// another opening or to an open face, smallest over the openings
    /// (infinite if none): measured on the grid, so a throat inside a duct
    /// counts. `cells_across` is the smaller of this and the openings.
    pub passage_cells: f64,
    /// Gates that do not close off a passage (they stand in open air):
    /// they meter their own region only.
    pub partial_gates: Vec<String>,
    /// Worst relative residual of the last solid conduction solves.
    pub heat_residual: f64,
    /// Heat leaving (through openings and by radiation) over heat released,
    /// time mean; 1 when the temperatures have reached their steady state.
    pub heat_balance: f64,
    /// What did the steps (the last of them, if the graphics processor
    /// stopped on the way).
    pub ran_on: RanOn,
    /// Why not the graphics processor, if it was to be used, in plain
    /// words; `None` when it ran, and when `Options::gpu` is `Off`.
    pub fell_back: Option<String>,
}

/// What the queries need to know about a part.
#[derive(Clone, Debug)]
struct PartInfo {
    name: String,
    thermal: bool,
    emissive: bool,
    /// The box cuts through it.
    clipped: bool,
    /// Smallest extent, cells; largest extent, m.
    extent_cells: f64,
    size: f64,
    /// Most of its edges are smooth bends: where air separates from it is
    /// not set by an edge.
    rounded: bool,
    /// Wind runs: share of the box's section it covers, and the free
    /// length ahead of and behind it in body sizes.
    blockage: f64,
    ahead: f64,
    behind: f64,
    /// Rise (K) its surface would have with all the air next to it at
    /// ambient: the least the grid can show. 0 if it releases no heat.
    floor_rise: f64,
}

/// Share of a mesh's edge length that bends gently (3 to 40 degrees
/// between the faces) against edges that bend sharply.
fn rounded(mesh: &Mesh) -> bool {
    use std::collections::HashMap;
    let key = |v: [f64; 3]| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
    let mut edges: HashMap<([u64; 3], [u64; 3]), ([f64; 3], f64, u8)> = HashMap::new();
    let (mut gentle, mut sharp) = (0.0, 0.0);
    for t in 0..mesh.tris.len() {
        let tri = mesh.tri(t);
        let n = cross(sub(tri[1], tri[0]), sub(tri[2], tri[0]));
        if dot(n, n) < 1e-300 {
            continue;
        }
        let n = unit(n);
        for e in 0..3 {
            let (a, b) = (tri[e], tri[(e + 1) % 3]);
            let (ka, kb) = (key(a), key(b));
            let k = if ka < kb { (ka, kb) } else { (kb, ka) };
            let len = dot(sub(b, a), sub(b, a)).sqrt();
            match edges.get_mut(&k) {
                None => {
                    edges.insert(k, (n, len, 1));
                }
                Some(first) => {
                    first.2 += 1;
                    let cosine = dot(first.0, n).clamp(-1.0, 1.0);
                    if cosine < 40f64.to_radians().cos() {
                        sharp += len;
                    } else if cosine < 3f64.to_radians().cos() {
                        gentle += len;
                    }
                }
            }
        }
    }
    gentle > sharp
}

/// Edges of a mesh that are not shared by exactly two triangles.
/// The edges of a mesh that do not lie between exactly two triangles, with
/// corners compared by position (so a mesh whose triangles do not share
/// vertex numbers still counts as closed).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseEdges {
    /// Edges of one triangle only: the rim of a hole or a tear.
    pub open: usize,
    /// Edges of three or more triangles: walls that meet in a line, or two
    /// bodies that touch along an edge.
    pub shared: usize,
    /// The middle of one such edge (the lowest in x, then y, then z), an
    /// open one if there is any.
    pub at: [f64; 3],
    /// The box round all of them.
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

/// `None` for a closed surface: every edge between exactly two triangles.
pub fn loose_edges(mesh: &Mesh) -> Option<LooseEdges> {
    use std::collections::HashMap;
    let key = |v: [f64; 3]| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
    let mut edges: HashMap<([u64; 3], [u64; 3]), (u32, [f64; 3], [f64; 3])> = HashMap::new();
    for t in 0..mesh.tris.len() {
        let tri = mesh.tri(t);
        for e in 0..3 {
            let (p, q) = (tri[e], tri[(e + 1) % 3]);
            let (a, b) = (key(p), key(q));
            if a != b {
                edges.entry(if a < b { (a, b) } else { (b, a) }).or_insert((0, p, q)).0 += 1;
            }
        }
    }
    let mut out = LooseEdges { open: 0, shared: 0, at: [0.0; 3], lo: [f64::INFINITY; 3], hi: [f64::NEG_INFINITY; 3] };
    // (not open, middle): the smallest is the one told.
    let mut first: Option<(bool, [f64; 3])> = None;
    for (n, p, q) in edges.values() {
        if *n == 2 {
            continue;
        }
        if *n == 1 {
            out.open += 1;
        } else {
            out.shared += 1;
        }
        let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, (p[2] + q[2]) / 2.0];
        for a in 0..3 {
            out.lo[a] = out.lo[a].min(p[a]).min(q[a]);
            out.hi[a] = out.hi[a].max(p[a]).max(q[a]);
        }
        let cand = (*n != 1, mid);
        let less = |x: &(bool, [f64; 3]), y: &(bool, [f64; 3])| x.0.cmp(&y.0).then(x.1[0].total_cmp(&y.1[0])).then(x.1[1].total_cmp(&y.1[1])).then(x.1[2].total_cmp(&y.1[2])).is_lt();
        if first.as_ref().map_or(true, |f| less(&cand, f)) {
            first = Some(cand);
        }
    }
    let (_, at) = first?;
    out.at = at;
    Some(out)
}

pub use crate::viz::Field;

pub struct Solution {
    pub info: RunInfo,
    pub units: Units,
    pub grid: Grid,
    /// The fields at the last step, for pictures.
    pub field: Field,
    /// Points on the openings where smoke lines start (`flow_lines`).
    pub seeds: Vec<[f64; 3]>,
    ambient: f64,
    mon: Monitor,
    tol: f64,
    wind: Option<[f64; 3]>,
    gravity: bool,
    parts: Vec<PartInfo>,
    /// Fans: name and the flow range of the curve, m3/h.
    fans: Vec<(String, f64, f64)>,
    /// Why no temperature can be given, if so.
    heat_err: Option<Unknown>,
}

impl Solution {
    fn id(&self, key: &str) -> Option<usize> {
        self.mon.series.iter().position(|s| s.name == key)
    }

    /// Class and share of the value for flow rates, pressures and speeds,
    /// from the resolution measured on the grid.
    fn class_fraction(&self, _kind: char) -> (Class, f64) {
        let across = self.info.cells_across;
        if self.info.turbulent {
            // No wall model: validated to 30 % only on 16 cells and more.
            if across >= 16.0 {
                (Class::Turbulent, 0.3)
            } else {
                (Class::Rough, 0.4)
            }
        } else if across >= 12.0 {
            (Class::Smooth, 0.05)
        } else if across >= 8.0 {
            // A sudden expansion on 8 cells measured 11 % low.
            (Class::Smooth, 0.15)
        } else {
            (Class::Rough, 0.3)
        }
    }

    fn state(&self, key: &str, what: &str) -> Result<crate::monitor::MeanState, Unknown> {
        let id = self.id(key).ok_or_else(|| Unknown::NoSuch { name: what.to_string() })?;
        let m = self.mon.mean_state(id);
        self.judged(m, what)
    }

    fn judged(&self, m: crate::monitor::MeanState, what: &str) -> Result<crate::monitor::MeanState, Unknown> {
        if !m.mean.is_finite() {
            return Err(Unknown::Unstable { step: self.info.steps, at: [f64::NAN; 3] });
        }
        if !(m.trend <= self.tol) {
            return Err(Unknown::NotSettled { what: what.to_string(), drift: m.trend, steps: self.info.steps });
        }
        Ok(m)
    }

    fn value(&self, key: &str, what: &str, kind: char) -> Outcome {
        let m = self.state(key, what)?;
        let (class, frac) = self.class_fraction(kind);
        // The band covers the error of the mean, the class share, and the
        // difference between the two halves of the averaging time.
        Ok(Value { value: m.mean, band: m.sem.max(frac * m.mean.abs()).max(0.5 * m.diff), sem: m.sem, swing: m.swing, class })
    }

    /// Smoke lines for a wind-tunnel picture of a `Faces::Wind` run: a rake
    /// of `count[0] x count[1]` lines from the upwind face, drawn in around
    /// `body` (bounding box, mm) when given, plus `near` lines seeded just
    /// behind the body and traced both ways so the wake shows. See
    /// `viz::Field::streamlines` for what a line carries.
    pub fn wind_tunnel_lines(&self, count: [usize; 2], body: Option<([f64; 3], [f64; 3])>, near: usize, options: &crate::viz::StreamOptions) -> Result<Vec<crate::viz::Polyline>, Unknown> {
        let wind = self.wind.ok_or_else(|| Unknown::BadSetup { why: "wind-tunnel lines need Faces::Wind".to_string() })?;
        let (rake, wake) = self.field.wind_tunnel_seeds(wind, count, body, near);
        let mut lines = self.field.streamlines(&rake, options);
        lines.extend(self.field.streamlines(&wake, &crate::viz::StreamOptions { both_ways: true, ..*options }));
        Ok(lines)
    }

    /// Smoke lines for any setup, at most `count`: they start on the
    /// openings (inlets, fans, outlets, gates), on a rake at the upwind
    /// face when there is a wind, and in slow air (wakes, corners,
    /// recirculation), and are traced both ways. Vertices the eye would
    /// not miss are dropped, and the whole set is held to 60 000 vertices
    /// (1.2 MB as bytes).
    pub fn flow_lines(&self, count: usize) -> Vec<crate::viz::Polyline> {
        let seeds = flow_seeds(&self.field, &self.seeds, self.wind, count);
        let size = (0..3).map(|a| self.grid.n[a] as f64 * self.grid.dx).fold(0.0, f64::max);
        let o = crate::viz::StreamOptions { step_cells: 0.5, max_points: 3000, max_length: 3.0 * size, min_speed: (0.01 * self.units.u_ref) as f32 as f64, both_ways: true };
        crate::viz::compact(&self.field.streamlines(&seeds, &o), 0.1 * self.grid.dx, 60_000)
    }

    fn off_curve(&self, name: &str) -> Result<(), Unknown> {
        if let Some((_, lo, hi)) = self.fans.iter().find(|f| f.0 == name) {
            let q = self.state(&format!("q:{name}"), name)?.mean;
            let slack = 0.02 * hi.max(1e-12);
            if q < lo - slack || q > hi + slack {
                return Err(Unknown::OffCurve { fan: name.to_string(), flow: q, lo: *lo, hi: *hi });
            }
        }
        Ok(())
    }

    /// m3/h through a named opening, positive along its axis: the mass
    /// that crosses it, at ambient density.
    pub fn flow_rate(&self, opening: &str) -> Outcome {
        self.off_curve(opening)?;
        self.value(&format!("q:{opening}"), opening, 'q')
    }

    /// Mean pressure over an opening against ambient, Pa.
    pub fn pressure(&self, opening: &str) -> Outcome {
        self.value(&format!("p:{opening}"), opening, 'p')
    }

    /// Pressure rise a fan is giving at its working point, Pa.
    pub fn fan_pressure(&self, fan: &str) -> Outcome {
        self.off_curve(fan)?;
        // The pressure is read off the curve at the flow, so it is only as
        // settled as the flow.
        self.state(&format!("q:{fan}"), fan)?;
        self.value(&format!("dp:{fan}"), fan, 'p')
    }

    /// Pa between two openings: pressure at `from` minus pressure at `to`.
    /// The statistics are those of the difference itself, sample by
    /// sample; the class share is taken of the larger reading, since each
    /// reading carries its own error.
    pub fn pressure_drop(&self, from: &str, to: &str) -> Outcome {
        let (a, b) = (self.pressure(from)?, self.pressure(to)?);
        let ia = self.id(&format!("p:{from}")).unwrap();
        let ib = self.id(&format!("p:{to}")).unwrap();
        let floor = a.value.abs().max(b.value.abs());
        let m = self.judged(self.mon.combo_state(&[(ia, 1.0), (ib, -1.0)], floor), &format!("{from} - {to}"))?;
        let (class, frac) = self.class_fraction('p');
        Ok(Value { value: m.mean, band: m.sem.max(frac * floor).max(0.5 * m.diff), sem: m.sem, swing: m.swing, class })
    }

    /// m/s at a named probe.
    pub fn velocity(&self, probe: &str) -> Result<[Value; 3], Unknown> {
        // The three parts are judged together against the speed.
        let sp = self.state(&format!("s:{probe}"), probe)?;
        let (class, frac) = self.class_fraction('u');
        let mut out = [Value { value: 0.0, band: 0.0, sem: 0.0, swing: 0.0, class }; 3];
        for a in 0..3 {
            let id = self.id(&format!("u{a}:{probe}")).ok_or_else(|| Unknown::NoSuch { name: probe.to_string() })?;
            let m = self.mon.mean_state(id);
            if !m.mean.is_finite() {
                return Err(Unknown::Unstable { step: self.info.steps, at: [f64::NAN; 3] });
            }
            out[a] = Value { value: m.mean, band: m.sem.max(frac * sp.mean.abs()).max(0.5 * m.diff), sem: m.sem, swing: m.swing, class };
        }
        Ok(out)
    }

    /// Mean of the speed at a named probe, m/s.
    pub fn speed(&self, probe: &str) -> Outcome {
        self.value(&format!("s:{probe}"), probe, 'u')
    }

    /// Unit vector of the mean velocity at a probe.
    pub fn direction(&self, probe: &str) -> Result<[f64; 3], Unknown> {
        Ok(self.direction_cone(probe)?.0)
    }

    /// Unit vector of the mean velocity at a probe and the half-angle
    /// (radians) within which the true direction lies: from the bands of
    /// the three velocity parts. Decide "the air goes this way" only if
    /// the whole cone agrees.
    pub fn direction_cone(&self, probe: &str) -> Result<([f64; 3], f64), Unknown> {
        let v = self.velocity(probe)?;
        let m = (v[0].value.powi(2) + v[1].value.powi(2) + v[2].value.powi(2)).sqrt();
        if m < 0.02 * self.units.u_ref.max(0.05) {
            return Err(Unknown::StillAir { name: probe.to_string(), speed: m });
        }
        let err = (v[0].band.powi(2) + v[1].band.powi(2) + v[2].band.powi(2)).sqrt();
        let angle = if err >= m { std::f64::consts::PI } else { (err / m).asin() };
        Ok(([v[0].value / m, v[1].value / m, v[2].value / m], angle))
    }

    fn temperature(&self, key: &str, what: &str, part: Option<&PartInfo>) -> Outcome {
        if let Some(e) = &self.heat_err {
            return Err(e.clone());
        }
        // Tracked as the rise above ambient, so that a drift is judged
        // against the rise and not against the Celsius reading.
        let m = self.state(key, what)?;
        let rise = m.mean;
        let (mut class, mut frac): (Class, f64) = if self.info.turbulent {
            (Class::Turbulent, 0.4)
        } else if self.info.cells_across >= 16.0 {
            (Class::Smooth, 0.15)
        } else {
            (Class::Smooth, 0.3)
        };
        let mut least = 0.0;
        if let Some(p) = part {
            if p.floor_rise > 0.0 && !p.emissive {
                // How many times the rise exceeds the least the grid can
                // show: below 1.5 the warm layer on the part is thinner
                // than a cell and the reading is the grid's, not the air's.
                let ratio = rise / p.floor_rise;
                if ratio < 1.5 {
                    return Err(Unknown::TooCoarse { what: format!("the warm air layer on part \"{}\" ({:.0} K of its {:.0} K rise is the first half cell)", p.name, p.floor_rise, rise), cells: 0.5 * ratio, need: 0.75, grid: self.grid.dx, try_grid: self.grid.dx * ratio / 3.0 });
                }
                if ratio < 3.0 {
                    class = Class::Rough;
                    frac = frac.max(0.3);
                    least = 0.5 * p.floor_rise;
                }
            }
        }
        if self.gravity && rise.abs() > 60.0 {
            // Warm air is taken as lighter in proportion to its rise; that
            // holds to about 60 K.
            class = Class::Rough;
            frac = frac.max(0.3);
        }
        Ok(Value { value: self.ambient + rise, band: m.sem.max(frac * rise.abs()).max(0.5 * m.diff).max(least), sem: m.sem, swing: m.swing, class })
    }

    /// C at a named probe (in air).
    pub fn temperature_at(&self, probe: &str) -> Outcome {
        if self.id(&format!("u0:{probe}")).is_none() {
            return Err(Unknown::NoSuch { name: probe.to_string() });
        }
        let key = format!("t:{probe}");
        if self.id(&key).is_none() {
            return Err(Unknown::NoThermal { name: probe.to_string() });
        }
        self.temperature(&key, probe, None)
    }

    /// C: hottest point of a part.
    pub fn temperature_of(&self, part: &str) -> Outcome {
        match self.parts.iter().find(|p| p.name == part) {
            None => Err(Unknown::NoSuch { name: part.to_string() }),
            Some(p) if !p.thermal => Err(Unknown::NoThermal { name: part.to_string() }),
            Some(p) => self.temperature(&format!("T:{part}"), part, Some(p)),
        }
    }

    /// Whether a force on this part can be given, and with what class and
    /// share.
    fn force_class(&self, part: &str) -> Result<(Class, f64), Unknown> {
        let p = self.parts.iter().find(|p| p.name == part).ok_or_else(|| Unknown::NoSuch { name: part.to_string() })?;
        let what = format!("the force on \"{part}\"");
        if p.clipped {
            return Err(Unknown::Unvalidated { what, why: "the box cuts through the part, so the force on the cut is missing".to_string() });
        }
        if p.extent_cells < 6.0 {
            return Err(Unknown::TooCoarse { what: format!("part \"{part}\""), cells: p.extent_cells, need: 6.0, grid: self.grid.dx, try_grid: self.grid.dx * p.extent_cells / 6.0 * 0.999 });
        }
        let speed = self.wind.map_or(self.units.u_ref, |w| dot(w, w).sqrt());
        let re = speed * p.size / self.units.nu;
        if p.rounded && re > 300.0 {
            return Err(Unknown::Unvalidated { what, why: format!("it is a rounded body at Reynolds {re:.0}: where the air lets go of its surface is not resolved without a wall model (a sphere at 10 000 came out 45 % high)") });
        }
        if self.wind.is_some() {
            if p.blockage > 0.10 {
                return Err(Unknown::Unvalidated { what, why: format!("the part covers {:.0} % of the box's section; above 10 % the box faces squeeze the flow (make the box wider)", 100.0 * p.blockage) });
            }
            if p.ahead < 1.5 || p.behind < 3.0 {
                return Err(Unknown::Unvalidated { what, why: format!("the box ends {:.1} body sizes ahead of the part and {:.1} behind it; it needs 1.5 and 3", p.ahead, p.behind) });
            }
        }
        Ok(if re > 2000.0 || self.info.turbulent || p.blockage > 0.05 { (Class::Rough, 0.3) } else { (Class::Smooth, 0.15) })
    }

    /// N on a part from the air. The run waits for the size of the force,
    /// and so does this query: a side force near zero may wander by many
    /// times its own size.
    pub fn force(&self, part: &str) -> Result<[Value; 3], Unknown> {
        let (class, frac) = self.force_class(part)?;
        let mag = self.state(&format!("F:{part}"), part)?;
        let mut out = [Value { value: 0.0, band: 0.0, sem: 0.0, swing: 0.0, class }; 3];
        for a in 0..3 {
            let id = self.id(&format!("f{a}:{part}")).ok_or_else(|| Unknown::NoSuch { name: part.to_string() })?;
            let m = self.mon.mean_state(id);
            if !m.mean.is_finite() {
                return Err(Unknown::Unstable { step: self.info.steps, at: [f64::NAN; 3] });
            }
            out[a] = Value { value: m.mean, band: m.sem.max(frac * mag.mean).max(0.5 * m.diff), sem: m.sem, swing: m.swing, class };
        }
        Ok(out)
    }

    /// N along the wind.
    pub fn drag(&self, part: &str) -> Outcome {
        let w = self.wind.ok_or_else(|| Unknown::BadSetup { why: "drag needs a wind: the box has none".to_string() })?;
        self.along(part, unit(w))
    }

    /// N along `up`. With a wind, the part of `up` across the wind is used
    /// (lift is across the wind by definition).
    pub fn lift(&self, part: &str, up: [f64; 3]) -> Outcome {
        if !up.iter().all(|v| v.is_finite()) || dot(up, up) < 1e-24 {
            return Err(Unknown::BadSetup { why: "lift needs a direction".to_string() });
        }
        let mut d = unit(up);
        if let Some(w) = self.wind {
            let w = unit(w);
            let along = dot(d, w);
            d = sub(d, [along * w[0], along * w[1], along * w[2]]);
            if dot(d, d).sqrt() < 0.1 {
                return Err(Unknown::BadSetup { why: "lift is across the wind: the direction given is along it".to_string() });
            }
            d = unit(d);
        }
        self.along(part, d)
    }

    fn along(&self, part: &str, d: [f64; 3]) -> Outcome {
        let (class, frac) = self.force_class(part)?;
        let mag = self.state(&format!("F:{part}"), part)?;
        let ids: Vec<(usize, f64)> = (0..3).map(|a| (self.id(&format!("f{a}:{part}")).unwrap(), d[a])).collect();
        let m = self.mon.combo_state(&ids, mag.mean);
        if !m.mean.is_finite() {
            return Err(Unknown::Unstable { step: self.info.steps, at: [f64::NAN; 3] });
        }
        Ok(Value { value: m.mean, band: m.sem.max(frac * mag.mean).max(0.5 * m.diff), sem: m.sem, swing: m.swing, class })
    }
}

struct OpenState {
    /// An inlet or outlet: cells that hold no air.
    is_bc: bool,
    /// Air cells next to an inlet or outlet, downstream and upstream of it
    /// along its axis.
    front: Vec<u32>,
    back: Vec<u32>,
    /// Cells of one layer of the region.
    layer_cells: f64,
    cells: Vec<u32>,
    /// m3/h per summed lattice speed along the axis.
    q_scale: f64,
    axis: [f64; 3],
    bc: Option<usize>,
    target: [f64; 3],
    fan: Option<FanDisc>,
    /// Links that leave the cells along the axis (gates and fans on a
    /// grid axis): the flow is counted on these, exactly.
    links: Vec<(u32, u8)>,
}

/// Runs a setup. `progress` is called a few times per window; returning
/// `false` cancels. An error means the whole run has no answer; otherwise
/// each query on the `Solution` answers for itself.
pub fn run(s: &Setup, progress: &mut dyn FnMut(&Progress) -> bool) -> Result<Solution, Unknown> {
    // The whole solve, from the setup to the last sums, takes numbers too
    // small for full precision as zero; the caller's `progress` runs in the
    // caller's own mode.
    let own = crate::tiny::as_zero_now();
    crate::tiny::within(true, || run_all(s, &mut |p: &Progress| crate::tiny::within(own, || progress(p))))
}

fn run_all(s: &Setup, progress: &mut dyn FnMut(&Progress) -> bool) -> Result<Solution, Unknown> {
    s.validate()?;
    let grid = Grid::covering(s.lo, s.hi, s.grid);
    let mut start = None;
    if s.options.coarse_start && grid.n[0] * grid.n[1] * grid.n[2] >= 40_000 {
        let mut c = s.clone();
        c.grid = 2.0 * s.grid;
        c.options.coarse_start = false;
        c.options.max_passes = c.options.max_passes.min(5.0);
        c.options.min_cells_across = 2.0;
        c.options.thin_wall_cells = 0.0;
        c.options.preview_lines = c.options.preview_lines.min(12);
        match run_stage(&c, progress, None, Stage::CoarseStart) {
            Ok(sol) => start = Some(sol.field),
            Err(Unknown::Cancelled { step }) => return Err(Unknown::Cancelled { step }),
            // The coarse grid may be too coarse to run at all: start cold.
            Err(_) => {}
        }
    }
    run_stage(s, progress, start.as_ref(), Stage::Running)
}

fn wind_of(s: &Setup) -> Option<[f64; 3]> {
    if let Faces::Wind(w) = s.faces {
        Some(w)
    } else {
        None
    }
}

/// Seeds for smoke lines of any setup, most useful first: points on the
/// openings, a rake from the upwind face when there is a wind, then slow
/// air (wakes and corners). At most `max`.
fn flow_seeds(fld: &Field, opening_pts: &[[f64; 3]], wind: Option<[f64; 3]>, max: usize) -> Vec<[f64; 3]> {
    let mut seeds = Vec::new();
    let share = if wind.is_some() { max / 4 } else { max * 3 / 4 };
    if !opening_pts.is_empty() {
        for m in 0..share.min(opening_pts.len()) {
            seeds.push(opening_pts[m * opening_pts.len() / share.min(opening_pts.len())]);
        }
    }
    if let Some(w) = wind {
        let n = ((max / 2) as f64).sqrt().ceil() as usize;
        seeds.extend(fld.wind_tunnel_seeds(w, [n.max(2), (max / 2 / n.max(2)).max(1)], None, 0).0);
    }
    let left = max.saturating_sub(seeds.len());
    seeds.extend(fld.slow_seeds(left));
    seeds.truncate(max);
    seeds
}

/// Present state of the lattice as a `Field`; `mean` is (sum over the
/// current window, sum over the previous one, samples in both).
fn snapshot(lat: &Lattice<f32>, grid: &Grid, un: &Units, th: Option<&Thermal>, mean: (&[[f32; 3]], &[[f32; 3]], usize)) -> Field {
    let samples = mean.2;
    let mut field = Field { n: grid.n, origin: grid.origin, dx: grid.dx, mean_samples: samples.max(1), ..Field::default() };
    for k in 0..grid.n[2] {
        for j in 0..grid.n[1] {
            for i in 0..grid.n[0] {
                let c = lat.cell(i, j, k);
                let m = field.speed.len();
                if lat.kind[c] < GHOST {
                    let u = lat.u[c];
                    let now = [(u[0] as f64 * un.vel()) as f32, (u[1] as f64 * un.vel()) as f32, (u[2] as f64 * un.vel()) as f32];
                    field.speed.push((now[0] * now[0] + now[1] * now[1] + now[2] * now[2]).sqrt());
                    field.pressure.push((lat.drho_at(c) * un.pressure()) as f32);
                    field.velocity.push(if samples == 0 {
                        now
                    } else {
                        let scale = (un.vel() / samples as f64) as f32;
                        [(mean.0[m][0] + mean.1[m][0]) * scale, (mean.0[m][1] + mean.1[m][1]) * scale, (mean.0[m][2] + mean.1[m][2]) * scale]
                    });
                } else {
                    field.speed.push(f32::NAN);
                    field.pressure.push(f32::NAN);
                    field.velocity.push([0.0; 3]);
                }
                // Faces a line must not cross (also walls thinner than a cell).
                let mut bits = 0u8;
                for a in 0..3 {
                    if lat.kind[c] >= GHOST || !lat.link_open(c, 1 + 2 * a) {
                        bits |= 1 << a;
                    }
                }
                field.blocked.push(bits);
                if let Some(th) = th {
                    field.temperature.push(if th.kind[c] == T_AIR || th.kind[c] == crate::heat::T_SOLID { th.t[c] as f32 } else { f32::NAN });
                }
            }
        }
    }
    field
}

/// For each set of air cells, the narrowest point (in cells across) of the
/// widest way through the air from that set to another set, or to an open
/// face of the box when `outside`; infinite when there is no such way.
/// A cell's width is twice its distance to the nearest wall (in steps
/// along the axes) less one.
fn narrowest(lat: &Lattice<f32>, sets: &[&[u32]], outside: bool) -> Vec<f64> {
    use crate::lattice::{L_BC, L_WALL};
    let n = lat.cells();
    let mut result = vec![f64::INFINITY; sets.len()];
    if sets.is_empty() || sets.len() > 62 {
        return result;
    }
    // Distance to the nearest wall, breadth first from the cells at walls.
    let mut dist = vec![0u8; n];
    let mut mask = vec![0u64; n];
    let mut queue: Vec<u32> = Vec::new();
    for e in &lat.bcells {
        let c = e.cell as usize;
        if e.link[1..7].iter().any(|l| *l == L_WALL) {
            dist[c] = 1;
            queue.push(c as u32);
        }
        if outside && e.link.iter().any(|l| *l >= L_BC) {
            mask[c] |= 1 << 63;
        }
    }
    // Openings on faces are terminals themselves, not "outside".
    for (k, set) in sets.iter().enumerate() {
        for c in *set {
            mask[*c as usize] = (mask[*c as usize] & !(1 << 63)) | 1 << k;
        }
    }
    let mut head = 0;
    while head < queue.len() {
        let c = queue[head] as usize;
        head += 1;
        if dist[c] == 255 {
            continue;
        }
        for i in 1..=6 {
            if lat.link_open(c, i) {
                let nb = (c as isize + lat.off[i]) as usize;
                if dist[nb] == 0 {
                    dist[nb] = dist[c] + 1;
                    queue.push(nb as u32);
                }
            }
        }
    }
    // Air no wall was reached from is as wide as can be.
    let mut order: Vec<Vec<u32>> = vec![Vec::new(); 256];
    for c in 0..n {
        if lat.kind[c] < GHOST {
            if dist[c] == 0 {
                dist[c] = 255;
            }
            order[dist[c] as usize].push(c as u32);
        }
    }
    // Join cells from the widest down; a set's answer is the width at
    // which its part of the air first holds another set.
    let mut root: Vec<u32> = (0..n as u32).collect();
    let mut live = vec![false; n];
    fn find(root: &mut [u32], mut i: u32) -> u32 {
        while root[i as usize] != i {
            root[i as usize] = root[root[i as usize] as usize];
            i = root[i as usize];
        }
        i
    }
    let mut open_sets = sets.len();
    let mut done = vec![false; sets.len()];
    for d in (1..=255usize).rev() {
        let width = if d == 255 { f64::INFINITY } else { 2.0 * d as f64 - 1.0 };
        for &c in &order[d] {
            live[c as usize] = true;
            let mut r = c;
            for i in 1..=6 {
                if lat.link_open(c as usize, i) {
                    let nb = (c as isize + lat.off[i]) as u32;
                    if live[nb as usize] {
                        let o = find(&mut root, nb);
                        if o != r {
                            let (keep, gone) = (r.min(o), r.max(o));
                            root[gone as usize] = keep;
                            mask[keep as usize] |= mask[gone as usize];
                            r = keep;
                        }
                    }
                }
            }
            let m = mask[r as usize];
            if m.count_ones() >= 2 {
                for k in 0..sets.len() {
                    if m >> k & 1 == 1 && !done[k] {
                        done[k] = true;
                        result[k] = width;
                        open_sets -= 1;
                    }
                }
            }
        }
        if open_sets == 0 {
            break;
        }
    }
    result
}

fn run_stage(s: &Setup, progress: &mut dyn FnMut(&Progress) -> bool, from: Option<&Field>, stage: Stage) -> Result<Solution, Unknown> {
    let o = &s.options;
    let grid = Grid::covering(s.lo, s.hi, s.grid);
    let cells = grid.n[0] * grid.n[1] * grid.n[2];
    if cells > o.max_cells {
        return Err(Unknown::TooLarge { cells, limit: o.max_cells, try_grid: s.grid * (cells as f64 / o.max_cells as f64).cbrt() * 1.01 });
    }
    let dx = s.grid;
    let air = Air::at(s.ambient);
    let u_ref = s.expected_speed();
    let un = Units::choose(dx, u_ref, &air, &s.limits());
    let par = Par::new(o.threads);

    // Resolution of the named openings.
    let mut cells_across = f64::INFINITY;
    for op in &s.openings {
        let w = op.region.width(op.axis) / dx;
        if w < o.min_cells_across {
            return Err(Unknown::TooCoarse { what: format!("opening \"{}\"", op.name), cells: w, need: o.min_cells_across, grid: dx, try_grid: dx * w / o.min_cells_across * 0.999 });
        }
        cells_across = cells_across.min(w);
    }

    let mut b = Builder::new(grid.n, [false; 3]);
    b.bouzidi = o.interpolated_walls;
    // Faces of the box.
    let mut wind_lb = [0.0; 3];
    match s.faces {
        Faces::Closed => {}
        Faces::Open => {
            let amb = b.add_bc(Bc::Pressure(0.0));
            for a in 0..3 {
                b.set_face(a, false, amb);
                b.set_face(a, true, amb);
            }
            // A thin sponge along every open face: a jet or an eddy that
            // crosses an open face would otherwise break the solver there.
            let st = b.s;
            let sp = o.sponge_cells as f64;
            if sp > 0.0 {
                b.sponge = vec![0.0; st[0] * st[1] * st[2]];
                for c in 0..b.sponge.len() {
                    let p = [c % st[0], (c / st[0]) % st[1], c / (st[0] * st[1])];
                    let d = (0..3).map(|a| p[a].min(st[a] - 1 - p[a])).min().unwrap() as f64 - 1.0;
                    if d < sp {
                        b.sponge[c] = (0.3 * (1.0 - d / sp).powi(2)) as f32;
                    }
                }
            }
        }
        Faces::Wind(w) => {
            for a in 0..3 {
                wind_lb[a] = w[a] * un.dt / un.dx;
            }
            let far = b.add_bc(Bc::Velocity(wind_lb));
            let out = b.add_bc(Bc::Pressure(0.0));
            // The face the wind leaves through most directly is the outlet.
            let main = (0..3).max_by(|x, y| w[*x].abs().total_cmp(&w[*y].abs())).unwrap();
            for a in 0..3 {
                for high in [false, true] {
                    let leaving = a == main && (w[a] > 0.0) == high;
                    b.set_face(a, high, if leaving { out } else { far });
                }
            }
            // Sponge in front of the outlet.
            let sp = (*grid.n.iter().max().unwrap() / 12).clamp(4, 24) as f64;
            let st = b.s;
            b.sponge = vec![0.0; st[0] * st[1] * st[2]];
            for c in 0..b.sponge.len() {
                let p = [c % st[0], (c / st[0]) % st[1], c / (st[0] * st[1])];
                let d = if w[main] > 0.0 { (st[main] - 1 - p[main]) as f64 } else { p[main] as f64 };
                if d < sp {
                    b.sponge[c] = (0.3 * (1.0 - d / sp).powi(2)) as f32;
                }
            }
        }
    }
    // Walls.
    let mut voxel = Vec::new();
    let mut parts: Vec<PartInfo> = Vec::new();
    let top = [s.lo[0] + grid.n[0] as f64 * dx, s.lo[1] + grid.n[1] as f64 * dx, s.lo[2] + grid.n[2] as f64 * dx];
    for (i, p) in s.parts.iter().enumerate() {
        // Every edge of a closed surface is shared by two triangles; an
        // open sheet may still cut an even number of links everywhere.
        if let Some(edges) = loose_edges(&p.mesh) {
            return Err(Unknown::OpenMesh { part: p.name.clone(), edges });
        }
        let rep = voxelise(&mut b, &grid, &p.mesh, 2 + i as u16);
        if rep.odd_links > 0 {
            return Err(Unknown::OpenSurface { part: p.name.clone(), links: rep.odd_links, at: rep.odd_at });
        }
        if rep.thin_links > 0 && rep.thinnest < o.thin_wall_cells * dx {
            return Err(Unknown::ThinWall { part: p.name.clone(), thickness: rep.thinnest, at: rep.thin_at, grid: dx, try_grid: rep.thinnest / o.thin_wall_cells.max(1e-9) * 0.999 });
        }
        let (lo, hi) = p.mesh.bounds().ok_or_else(|| Unknown::BadSetup { why: format!("part \"{}\" has no surface", p.name) })?;
        let ext = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        if rep.solid_cells == 0 && rep.cut_links == 0 {
            if (0..3).any(|a| hi[a] < s.lo[a] || lo[a] > top[a]) {
                return Err(Unknown::BadSetup { why: format!("part \"{}\" lies outside the box", p.name) });
            }
            let cells = ext.iter().fold(f64::MAX, |m, e| m.min(*e)) / dx;
            return Err(Unknown::TooCoarse { what: format!("part \"{}\"", p.name), cells, need: 1.0, grid: dx, try_grid: dx * cells * 0.5 });
        }
        let clipped = (0..3).any(|a| lo[a] < s.lo[a] - 0.01 * dx || hi[a] > top[a] + 0.01 * dx);
        if p.thermal.is_some() {
            // A part that passes heat needs cells of its own to pass it in.
            if rep.solid_cells == 0 || rep.thin_links > 0 {
                return Err(Unknown::ThinWall { part: p.name.clone(), thickness: rep.thinnest.min(ext.iter().fold(f64::MAX, |m, e| m.min(*e))), at: rep.thin_at, grid: dx, try_grid: 0.5 * rep.thinnest.min(ext.iter().fold(f64::MAX, |m, e| m.min(*e))) });
            }
            if clipped && p.watts != 0.0 {
                return Err(Unknown::BadSetup { why: format!("part \"{}\" releases heat but the box cuts through it: all of it must be inside", p.name) });
            }
        }
        let mut info = PartInfo {
            name: p.name.clone(),
            thermal: p.thermal.is_some(),
            emissive: p.thermal.is_some_and(|t| t.emissivity > 0.0),
            clipped,
            extent_cells: ext.iter().fold(f64::MAX, |m, e| m.min(*e)) / dx,
            size: ext.iter().fold(0.0f64, |m, e| m.max(*e)) * 1e-3,
            rounded: rounded(&p.mesh),
            blockage: 0.0,
            ahead: f64::INFINITY,
            behind: f64::INFINITY,
            floor_rise: 0.0,
        };
        if let Faces::Wind(w) = s.faces {
            let main = (0..3).max_by(|x, y| w[*x].abs().total_cmp(&w[*y].abs())).unwrap();
            let (a1, a2) = ((main + 1) % 3, (main + 2) % 3);
            info.blockage = ext[a1] * ext[a2] / ((top[a1] - s.lo[a1]) * (top[a2] - s.lo[a2]));
            let body = ext[a1].max(ext[a2]).max(1e-9);
            let (before, after) = (lo[main] - s.lo[main], top[main] - hi[main]);
            (info.ahead, info.behind) = if w[main] > 0.0 { (before / body, after / body) } else { (after / body, before / body) };
            info.size = body * 1e-3;
        }
        parts.push(info);
        voxel.push(rep);
    }
    // Heat needs a way out.
    if let Some(p) = s.parts.iter().find(|p| p.watts != 0.0) {
        let way = !matches!(s.faces, Faces::Closed) || s.openings.iter().any(|o| !matches!(o.kind, OpeningKind::Gate | OpeningKind::Fan(_))) || s.parts.iter().any(|p| p.thermal.is_some_and(|t| t.emissivity > 0.0));
        if !way {
            return Err(Unknown::NoHeatPath { part: p.name.clone() });
        }
    }
    // Openings.
    let st = b.s;
    let pos = |c: u32| [c as usize % st[0], (c as usize / st[0]) % st[1], c as usize / (st[0] * st[1])];
    let mut open: Vec<OpenState> = Vec::new();
    let mut fan_hubs: Vec<u32> = Vec::new();
    let mut fan_seen: Vec<u32> = Vec::new();
    for op in &s.openings {
        let axis = unit(op.axis);
        let main = (0..3).max_by(|p, q| axis[*p].abs().total_cmp(&axis[*q].abs())).unwrap();
        let aligned = axis[main].abs() > 0.999;
        let is_fan = matches!(op.kind, OpeningKind::Fan(_));
        // A flat opening on a face of the box selects the halo layer there.
        // A fan pushes on air, so it stays in the first layer of air.
        let mut region = op.region.clone();
        if !is_fan {
            if let Region::Disc { centre, .. } | Region::Rect { centre, .. } = &mut region {
                for a in 0..3 {
                    if (centre[a] - s.lo[a]).abs() < 0.01 * dx {
                        centre[a] = s.lo[a] - 0.5 * dx;
                    } else if (centre[a] - top[a]).abs() < 0.01 * dx || (centre[a] - s.hi[a]).abs() < 0.01 * dx {
                        centre[a] = s.lo[a] + (grid.n[a] as f64 + 0.5) * dx;
                    }
                }
            }
        }
        let (lo, hi) = region.bounds(dx);
        let mut r = [[0i64; 2]; 3];
        for a in 0..3 {
            r[a][0] = (((lo[a] - grid.origin[a]) / dx).floor() as i64).clamp(-1, grid.n[a] as i64);
            r[a][1] = (((hi[a] - grid.origin[a]) / dx).ceil() as i64).clamp(-1, grid.n[a] as i64);
        }
        let mut sel: Vec<u32> = Vec::new();
        for k in r[2][0]..=r[2][1] {
            for j in r[1][0]..=r[1][1] {
                for i in r[0][0]..=r[0][1] {
                    if region.contains(grid.centre([i, j, k]), dx) {
                        let c = b.cell(i, j, k);
                        let halo = i < 0 || j < 0 || k < 0 || i >= grid.n[0] as i64 || j >= grid.n[1] as i64 || k >= grid.n[2] as i64;
                        // Air cells, or the open halo for an opening on a face.
                        if (b.tag[c] == TAG_FLUID && !halo) || (!is_fan && halo && (b.tag[c] >= TAG_BC || b.tag[c] == TAG_WALL)) {
                            sel.push(c as u32);
                        }
                    }
                }
            }
        }
        if sel.is_empty() {
            return Err(Unknown::Blocked { opening: op.name.clone() });
        }
        // Layers actually taken: a flat region centred between two layers
        // of cell centres takes both.
        let flat = matches!(region, Region::Disc { .. } | Region::Rect { .. });
        let thick = if aligned && flat {
            let mut layers: Vec<usize> = sel.iter().map(|c| pos(*c)[main]).collect();
            layers.sort_unstable();
            layers.dedup();
            layers.len() as f64
        } else {
            (region.thickness(axis, dx) / dx).max(1e-9)
        };
        // Summed lattice speed -> m3/h.
        let q_scale = un.flow_m3h() / thick;
        let mut state = OpenState { is_bc: false, front: Vec::new(), back: Vec::new(), layer_cells: sel.len() as f64 / thick, cells: sel.clone(), q_scale, axis, bc: None, target: [0.0; 3], fan: None, links: Vec::new() };
        match &op.kind {
            OpeningKind::InletRate(_) | OpeningKind::InletSpeed(_) => {
                let area = sel.len() as f64 / thick * dx * dx * 1e-6;
                let speed = match &op.kind {
                    OpeningKind::InletRate(q) => q / 3600.0 / area,
                    OpeningKind::InletSpeed(v) => *v,
                    _ => unreachable!(),
                };
                let ulb = speed * un.dt / un.dx;
                state.target = [axis[0] * ulb, axis[1] * ulb, axis[2] * ulb];
                let tag = b.add_bc(Bc::Velocity([0.0; 3]));
                state.bc = Some((tag - TAG_BC) as usize);
                state.is_bc = true;
                for c in &sel {
                    b.tag[*c as usize] = tag;
                }
            }
            OpeningKind::Outlet => {
                let tag = b.add_bc(Bc::Pressure(0.0));
                state.is_bc = true;
                for c in &sel {
                    b.tag[*c as usize] = tag;
                }
            }
            OpeningKind::Fan(points) => {
                // Curve in lattice units: cells^3 per step, lattice pressure.
                let pts = points.iter().map(|p| [p[0] / un.flow_m3h(), p[1] / un.pressure() / 3.0]).collect();
                let area = sel.len() as f64 / thick;
                state.fan = Some(FanDisc::new(sel.clone(), axis, area, FanCurve::new(pts)));
                fan_seen.extend(&sel);
                if let Region::Disc { centre, axis: ax, hub, layers, .. } = &region {
                    if *hub > 0.0 {
                        let hubr = Region::Disc { centre: *centre, axis: *ax, d: *hub, hub: 0.0, layers: *layers };
                        for k in r[2][0]..=r[2][1] {
                            for j in r[1][0]..=r[1][1] {
                                for i in r[0][0]..=r[0][1] {
                                    if hubr.contains(grid.centre([i, j, k]), dx) && !sel.contains(&(b.cell(i, j, k) as u32)) {
                                        fan_hubs.push(b.cell(i, j, k) as u32);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            OpeningKind::Gate => {}
        }
        open.push(state);
    }
    // Two fans in the same cells would overwrite each other's push.
    let fans_total = fan_seen.len();
    fan_seen.sort_unstable();
    fan_seen.dedup();
    if fan_seen.len() != fans_total {
        return Err(Unknown::BadSetup { why: "two fans share cells: move them apart".to_string() });
    }
    for c in fan_hubs {
        if b.tag[c as usize] == TAG_FLUID {
            b.tag[c as usize] = TAG_WALL;
        }
    }
    let tags = b.tag.clone();
    let air_cells = b.air_cells();
    let mut f = Flow::<f32>::new(b.build(), o.model, un.tau, o.cs);
    f.lat.store_u();
    f.lat.mass_fix = o.conserve_mass;
    f.lat.wall_law = o.wall_law;
    if open.iter().any(|x| x.fan.is_some()) || s.gravity.is_some() {
        f.lat.enable_force();
    }
    if wind_lb != [0.0; 3] {
        f.lat.init(|_| (0.0, wind_lb));
    }
    use crate::collide::{C, Q, W};
    // An inlet delivers through the links that reach it from the air on
    // its downstream side (with air on both sides it is a fan with a fixed
    // delivery: it takes in behind what it gives out in front). At its rim
    // some links end on walls: a rate is scaled so that it is delivered
    // exactly; a speed is the speed, through whatever is open.
    for (x, op) in open.iter_mut().zip(&s.openings) {
        if let Some(k) = x.bc {
            let (mut down, mut up) = (0.0, 0.0);
            for e in &f.lat.bcells {
                for i in 1..Q {
                    if e.link[i] == crate::lattice::L_BC + k as u8 {
                        let along = C[i][0] as f64 * x.axis[0] + C[i][1] as f64 * x.axis[1] + C[i][2] as f64 * x.axis[2];
                        if along < 0.0 {
                            down -= 6.0 * W[i] * along;
                        } else {
                            up += 6.0 * W[i] * along;
                        }
                    }
                }
            }
            // With air only behind it, the inlet draws air out of the box.
            let feed = if down > 1e-9 { down } else { up };
            if feed < 1e-9 {
                return Err(Unknown::Blocked { opening: op.name.clone() });
            }
            if matches!(op.kind, OpeningKind::InletRate(_)) {
                if feed < 0.25 * x.layer_cells {
                    return Err(Unknown::Blocked { opening: op.name.clone() });
                }
                let scale = x.layer_cells / feed;
                for a in 0..3 {
                    x.target[a] *= scale;
                }
            }
        }
    }
    // Inlets and outlets hold no air: they are metered in the air cells
    // next to them, by the mass that crosses into or out of those cells.
    for (x, op) in open.iter_mut().zip(&s.openings) {
        if !x.is_bc {
            continue;
        }
        let main = (0..3).max_by(|p, q| x.axis[*p].abs().total_cmp(&x.axis[*q].abs())).unwrap();
        let stride = [1isize, st[0] as isize, (st[0] * st[1]) as isize][main] * if x.axis[main] > 0.0 { 1 } else { -1 };
        for c in &x.cells {
            for (d, list) in [(stride, &mut x.front), (-stride, &mut x.back)] {
                let nb = *c as isize + d;
                if nb >= 0 && (nb as usize) < f.lat.cells() && f.lat.kind[nb as usize] < GHOST {
                    list.push(nb as u32);
                }
            }
        }
        for list in [&mut x.front, &mut x.back] {
            list.sort_unstable();
            list.dedup();
        }
        if x.front.is_empty() && x.back.is_empty() {
            return Err(Unknown::Blocked { opening: op.name.clone() });
        }
        if matches!(op.kind, OpeningKind::Outlet) && !x.front.is_empty() && !x.back.is_empty() {
            return Err(Unknown::BadSetup { why: format!("outlet \"{}\" has air on both sides: put it on a face of the box or against a wall", op.name) });
        }
        x.cells = x.front.iter().chain(&x.back).copied().collect();
        x.cells.sort_unstable();
        x.cells.dedup();
    }
    // A gate meters the passage it stands in: it grows, in its own layers,
    // over the air its region is connected to. In open air that has no
    // end; then it meters its region only and is listed as partial.
    let mut partial_gates = Vec::new();
    let mut mark = vec![false; f.lat.cells()];
    for (x, op) in open.iter_mut().zip(&s.openings) {
        let main = (0..3).max_by(|p, q| x.axis[*p].abs().total_cmp(&x.axis[*q].abs())).unwrap();
        let aligned = x.axis[main].abs() > 0.999;
        if aligned && matches!(op.kind, OpeningKind::Gate) {
            x.cells.retain(|c| f.lat.kind[*c as usize] < GHOST);
            for c in &x.cells {
                mark[*c as usize] = true;
            }
            let limit = 4 * x.cells.len() + 64;
            let mut queue = x.cells.clone();
            let mut added: Vec<u32> = Vec::new();
            'grow: while let Some(c) = queue.pop() {
                for i in 1..=6 {
                    if C[i][main] == 0 && f.lat.link_open(c as usize, i) {
                        let nb = (c as isize + f.lat.off[i]) as u32;
                        if !mark[nb as usize] {
                            mark[nb as usize] = true;
                            added.push(nb);
                            queue.push(nb);
                            if added.len() > limit {
                                break 'grow;
                            }
                        }
                    }
                }
            }
            for c in x.cells.iter().chain(&added) {
                mark[*c as usize] = false;
            }
            if added.len() > limit {
                partial_gates.push(op.name.clone());
            } else {
                x.cells.extend(added);
                x.cells.sort_unstable();
            }
        }
        if aligned && matches!(op.kind, OpeningKind::Gate | OpeningKind::Fan(_)) {
            let mut inside = x.cells.clone();
            inside.sort_unstable();
            for &c in &x.cells {
                for i in 1..Q {
                    let along = (0..3).map(|a| C[i][a] as f64 * x.axis[a]).sum::<f64>();
                    if along > 0.5 && f.lat.link_open(c as usize, i) {
                        let nb = (c as isize + f.lat.off[i]) as u32;
                        if inside.binary_search(&nb).is_err() {
                            x.links.push((c, i as u8));
                        }
                    }
                }
            }
            // The fan reads the flow it answers to on the same links.
            if let Some(fan) = &mut x.fan {
                fan.links = x.links.clone();
            }
        }
    }
    drop(mark);
    for (x, op) in open.iter().zip(&s.openings) {
        if !x.cells.iter().any(|c| f.lat.kind[*c as usize] < GHOST) {
            return Err(Unknown::Blocked { opening: op.name.clone() });
        }
    }
    // Resolution measured on the grid: the narrowest point of the widest
    // way from each opening to another opening or to an open face.
    let mut passage_cells = f64::INFINITY;
    {
        let sets: Vec<&[u32]> = open.iter().map(|x| x.cells.as_slice()).collect();
        let narrow = narrowest(&f.lat, &sets, !matches!(s.faces, Faces::Closed));
        for (k, n) in narrow.iter().enumerate() {
            if *n < passage_cells {
                passage_cells = *n;
            }
            // Clearly narrower than what the openings say: it counts.
            if *n + 1.5 < cells_across {
                if *n < o.min_cells_across {
                    return Err(Unknown::TooCoarse { what: format!("the narrowest passage on the way from opening \"{}\"", s.openings[k].name), cells: *n, need: o.min_cells_across, grid: dx, try_grid: dx * *n / o.min_cells_across * 0.999 });
                }
                cells_across = *n;
            }
        }
    }
    // Heat.
    let heat = s.has_heat();
    let mut th = None;
    if heat {
        f.lat.store_tau();
        let mut t = Thermal::new(&tags, f.lat.s, [false; 3], s.ambient, un.dx, un.dt, air.k, air.rho * air.cp, un.tau);
        for (i, p) in s.parts.iter().enumerate() {
            if let Some(sol) = p.thermal {
                t.set_solid(2 + i as u16, sol.k);
                if p.watts != 0.0 && t.set_power(2 + i as u16, p.watts) == 0 {
                    return Err(Unknown::TooCoarse { what: format!("part \"{}\"", p.name), cells: 0.0, need: 1.0, grid: dx, try_grid: dx * 0.5 });
                }
                if sol.emissivity > 0.0 {
                    t.set_emissivity(2 + i as u16, sol.emissivity);
                }
                if p.watts != 0.0 {
                    let g = t.air_conductance(Some(&f.lat), 2 + i as u16);
                    parts[i].floor_rise = if g > 0.0 { p.watts.abs() / g } else { 0.0 };
                }
            }
        }
        th = Some(t);
    }
    let g_lb = s.gravity.map(|g| [g[0] * un.dt * un.dt / un.dx, g[1] * un.dt * un.dt / un.dx, g[2] * un.dt * un.dt / un.dx]);
    if let Some(fld) = from {
        // Start from the coarse run: its mean velocity, pressure and air
        // temperature, sampled at this grid's cell centres.
        let near = |p: [f64; 3]| fld.cell_of(p).map(|c| fld.at(c[0], c[1], c[2]));
        f.lat.init(|ijk| {
            let p = grid.centre([ijk[0] as i64, ijk[1] as i64, ijk[2] as i64]);
            let mut u = fld.velocity_at(p).unwrap_or([0.0; 3]);
            let size = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt() / un.vel();
            let k = if size > 0.15 { 0.15 / size } else { 1.0 } / un.vel();
            u = [u[0] * k, u[1] * k, u[2] * k];
            let dr = near(p).map(|c| fld.pressure[c] as f64 / un.pressure()).filter(|d| d.is_finite()).unwrap_or(0.0);
            (dr.clamp(-0.02, 0.02), u)
        });
        if let Some(t) = &mut th {
            for k in 0..grid.n[2] {
                for j in 0..grid.n[1] {
                    for i in 0..grid.n[0] {
                        let c = f.lat.cell(i, j, k);
                        if t.kind[c] == T_AIR {
                            if let Some(v) = near(grid.centre([i as i64, j as i64, k as i64])).and_then(|m| fld.temperature.get(m)).filter(|v| v.is_finite()) {
                                t.t[c] = *v as f64;
                            }
                        }
                    }
                }
            }
        }
    }

    // What is tracked.
    let lmax = *grid.n.iter().max().unwrap() as f64;
    let pass = ((lmax / un.u_lb * 1.5) as usize).max(200);
    let every = (pass / 100).max(1);
    let mut mon = Monitor::new(100, o.settle_tol);
    let p_floor = 0.01 * 0.5 * un.rho * u_ref * u_ref;
    let q_floor = |x: &OpenState| 0.01 * u_ref * (x.cells.len() as f64 * dx * dx * 1e-6) * 3600.0;
    let mut ids_q = Vec::new();
    // A temperature rise counts as steady once it moves less than half
    // a kelvin, however small it is.
    let t_floor = 0.5 / o.settle_tol;
    for (x, op) in open.iter().zip(&s.openings) {
        ids_q.push((mon.add_primary(&format!("q:{}", op.name), q_floor(x)), mon.add(&format!("p:{}", op.name), p_floor)));
    }
    let mut ids_fan = Vec::new();
    for (k, (x, op)) in open.iter().zip(&s.openings).enumerate() {
        if x.fan.is_some() {
            ids_fan.push((k, mon.add_primary(&format!("dp:{}", op.name), p_floor)));
        }
    }
    let mut ids_probe = Vec::new();
    for p in &s.probes {
        let c = grid.cell_of(p.at).map(|c| f.lat.cell(c[0], c[1], c[2]));
        let c = match c {
            Some(c) if f.lat.kind[c] < GHOST => c,
            _ => return Err(Unknown::InsideWall { name: p.name.clone() }),
        };
        let u = [mon.add(&format!("u0:{}", p.name), 0.02 * u_ref), mon.add(&format!("u1:{}", p.name), 0.02 * u_ref), mon.add(&format!("u2:{}", p.name), 0.02 * u_ref)];
        let sp = mon.add_primary(&format!("s:{}", p.name), 0.05 * u_ref);
        let t = heat.then(|| mon.add_primary(&format!("t:{}", p.name), t_floor));
        ids_probe.push((c, u, sp, t));
    }
    let f_floor = 0.01 * 0.5 * un.rho * u_ref * u_ref * (lmax * dx * 1e-3 * 0.1).powi(2);
    let mut ids_part = Vec::new();
    for (i, p) in s.parts.iter().enumerate() {
        let fo = [mon.add(&format!("f0:{}", p.name), f_floor), mon.add(&format!("f1:{}", p.name), f_floor), mon.add(&format!("f2:{}", p.name), f_floor)];
        let t = p.thermal.is_some().then(|| mon.add_primary(&format!("T:{}", p.name), t_floor));
        // The size of the force is what the run waits for.
        // Forces are waited for where they are asked for: in wind.
        let wait = o.settle_forces.unwrap_or(matches!(s.faces, Faces::Wind(_)));
        let fm = if wait { mon.add_primary(&format!("F:{}", p.name), 10.0 * f_floor) } else { mon.add(&format!("F:{}", p.name), 10.0 * f_floor) };
        ids_part.push((2 + i as u16, fo, t, fm));
    }
    // Heat leaving over heat released: 1 once the air has warmed up.
    let watts_total: f64 = s.parts.iter().map(|p| p.watts).sum();
    let id_heat = (heat && watts_total != 0.0).then(|| mon.add_primary("hb", 1.0));
    let (mut solves, mut radiated) = (0usize, 0.0f64);
    let mut residuals = [0.0f64; 3];

    let mut mean_a = vec![[0.0f32; 3]; cells];
    let mut mean_b = vec![[0.0f32; 3]; cells];
    let mut mean_n = (0usize, 0usize);
    // Where smoke lines start: points spread over every opening.
    let mut seed_pts = Vec::new();
    for x in &open {
        let n = x.cells.len();
        let take = n.min(48);
        for m in 0..take {
            seed_pts.push(grid.centre(f.lat.ijk(x.cells[m * n / take] as usize)));
        }
    }
    let start = Instant::now();
    let ramp = if from.is_some() { 1 } else { (pass / 4).max(50) };
    let cap = o.max_steps.min(((o.max_passes * pass as f64) as usize).max(3 * pass + 1));
    let mut last_preview = Instant::now();
    let label = |name: &str| -> Option<String> {
        let (k, rest) = name.split_once(':')?;
        let what = match k {
            "q" => "flow",
            "dp" => "fan pressure",
            "s" => "speed",
            "t" | "T" => "temperature rise",
            "F" => "force",
            _ => return None,
        };
        Some(format!("{what} {rest}"))
    };
    let mut step = 0usize;
    let (mut sample_k, mut next_sample) = (0u64, every);
    let width = if cells_across.is_finite() { cells_across * dx * 1e-3 } else { s.parts.iter().filter_map(|p| p.mesh.bounds()).map(|(lo, hi)| (0..3).map(|a| hi[a] - lo[a]).fold(f64::MAX, f64::min)).fold(lmax * dx, f64::min) * 1e-3 };
    // Turbulent and narrow: mixing length in the passages.
    if un.reynolds(width) > 2000.0 && o.wall_law && o.cs > 0.0 {
        f.lat.set_mixing(o.cs);
    }
    // Every field of the lattice exists by now.
    if o.gpu == Gpu::Auto {
        f.use_gpu(o.gpu_fail);
    }
    let mut swings: Vec<(usize, f64, usize)> = Vec::new();
    let mut settled = false;
    let mut peak: f64 = 0.0;
    let mut dens: f64 = 0.0;
    let min_steps = 3 * pass;
    while step < cap {
        // Inlets ramp up smoothly.
        let r = ((step as f64 + 1.0) / ramp as f64).min(1.0);
        let r = r * r * (3.0 - 2.0 * r);
        for x in &open {
            if let Some(k) = x.bc {
                f.lat.bcs[k] = Bc::Velocity([x.target[0] * r, x.target[1] * r, x.target[2] * r]);
            }
        }
        if let (Some(t), Some(g)) = (&th, g_lb) {
            t.buoyancy(&mut f.lat, g, air.beta, s.ambient, &par);
        }
        let add = g_lb.is_some() && th.is_some();
        for x in open.iter_mut() {
            if let Some(fan) = &mut x.fan {
                fan.apply(&mut f.lat, add);
            }
        }
        f.step(&par);
        if let Some(t) = &mut th {
            t.step_air(&f.lat, &par);
            if step % o.solid_every == o.solid_every - 1 {
                let r = t.solve_solids(Some(&f.lat), 1e-7, 2000, 1.0);
                if r.no_path > 0 {
                    let i = (t.body[r.no_path_at] as usize).saturating_sub(2);
                    return Err(Unknown::NoHeatPath { part: s.parts.get(i).map_or(String::new(), |p| p.name.clone()) });
                }
                residuals[solves % 3] = if r.rel_res.is_finite() { r.rel_res } else { f64::INFINITY };
                solves += 1;
                radiated = r.radiated;
            }
        }
        step += 1;
        if step < next_sample {
            continue;
        }
        // Samples are not evenly spaced, so that a flow that repeats (an
        // eddy street) cannot stay in step with them.
        sample_k += 1;
        let mut z = sample_k.wrapping_mul(0x9E3779B97F4A7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
        z ^= z >> 27;
        next_sample = (sample_k as usize + 1) * every - (z % (every as u64 / 2).max(1)) as usize;
        // Samples.
        for (x, (iq, ip)) in open.iter().zip(&ids_q) {
            let (mut q, mut p, mut n) = (0.0, 0.0, 0);
            for c in &x.cells {
                let c = *c as usize;
                if f.lat.kind[c] < GHOST {
                    // Mass flow, so the rate is at ambient density and the
                    // same at every section.
                    let u = f.lat.u[c];
                    let dr = f.lat.drho_at(c);
                    q += (1.0 + dr) * (u[0] as f64 * x.axis[0] + u[1] as f64 * x.axis[1] + u[2] as f64 * x.axis[2]);
                    p += dr;
                    n += 1;
                }
            }
            // One definition everywhere: mass that crosses the opening.
            if x.is_bc {
                let lb = if !x.front.is_empty() { -f.lat.boundary_outflow(&x.front) } else { f.lat.boundary_outflow(&x.back) };
                mon.push(*iq, lb * un.flow_m3h());
            } else if x.links.is_empty() {
                mon.push(*iq, q * x.q_scale);
            } else {
                mon.push(*iq, f.lat.link_flux(&x.links) * un.flow_m3h());
            }
            mon.push(*ip, p / n.max(1) as f64 * un.pressure());
        }
        for (c, u, sp, t) in &ids_probe {
            let v = f.lat.u[*c];
            let mut m = 0.0;
            for a in 0..3 {
                let x = v[a] as f64 * un.vel();
                mon.push(u[a], x);
                m += x * x;
            }
            mon.push(*sp, m.sqrt());
            if let (Some(t), Some(th)) = (t, &th) {
                mon.push(*t, th.t[*c] - s.ambient);
            }
        }
        for (tag, fo, t, fm) in &ids_part {
            let v = f.lat.body_force(*tag);
            for a in 0..3 {
                mon.push(fo[a], v[a] * un.force());
            }
            mon.push(*fm, (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * un.force());
            if let (Some(t), Some(th)) = (t, &th) {
                mon.push(*t, th.max_of(*tag).map_or(f64::NAN, |m| m.0 - s.ambient));
            }
        }
        for (k, id) in &ids_fan {
            // Lattice pressure is drho / 3.
            mon.push(*id, open[*k].fan.as_ref().map_or(0.0, |fan| fan.dp * 3.0 * un.pressure()));
        }
        if let (Some(id), Some(t)) = (id_heat, &th) {
            mon.push(id, (t.open_heat + radiated) / watts_total);
        }
        // Running mean of the velocity over the current and the previous
        // window, for pictures.
        if mean_n.0 == mon.window {
            std::mem::swap(&mut mean_a, &mut mean_b);
            mean_n = (0, mean_n.0);
            mean_a.iter_mut().for_each(|v| *v = [0.0; 3]);
        }
        {
            let mut m = 0;
            for k in 0..grid.n[2] {
                for j in 0..grid.n[1] {
                    let row = f.lat.cell(0, j, k);
                    for i in 0..grid.n[0] {
                        if f.lat.kind[row + i] < GHOST {
                            let u = f.lat.u[row + i];
                            mean_a[m][0] += u[0];
                            mean_a[m][1] += u[1];
                            mean_a[m][2] += u[2];
                        }
                        m += 1;
                    }
                }
            }
            mean_n.0 += 1;
        }
        if mon.samples() % 25 == 0 {
            // Health, over every air cell.
            let mut vmax: f64 = 0.0;
            let (mut dlo, mut dhi) = (f64::INFINITY, f64::NEG_INFINITY);
            let (mut worst, mut densest) = (0usize, 0usize);
            for c in 0..f.lat.cells() {
                if f.lat.kind[c] < GHOST {
                    let u = f.lat.u[c];
                    let v2 = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]) as f64;
                    if v2 > vmax || !v2.is_finite() {
                        vmax = if v2.is_finite() { v2 } else { f64::INFINITY };
                        worst = c;
                    }
                    let d = f.lat.drho_at(c);
                    if !d.is_finite() {
                        dhi = f64::INFINITY;
                        densest = c;
                    } else {
                        dlo = dlo.min(d);
                        if d > dhi {
                            dhi = d;
                            densest = c;
                        }
                    }
                }
            }
            let vmax = vmax.sqrt();
            let at = grid.centre(f.lat.ijk(worst));
            let dmax = dhi.abs().max(dlo.abs());
            if !vmax.is_finite() || !dmax.is_finite() || dmax > 0.5 || vmax > 0.4 {
                return Err(Unknown::Unstable { step, at });
            }
            peak = peak.max(vmax * un.vel());
            if vmax > 0.2 {
                return Err(Unknown::TooFast { speed: vmax * un.vel(), expected: u_ref, at });
            }
            // The air must stay close to one density everywhere over the
            // time the answers are averaged over (the start-up may swing
            // more). Far beyond the limit after the start-up: stop now.
            swings.push((step, dhi - dlo, densest));
            if step >= 2 * min_steps && dhi - dlo > 3.0 * o.max_density_swing && stage == Stage::Running {
                return Err(Unknown::Compressed { swing: dhi - dlo, limit: o.max_density_swing, at: grid.centre(f.lat.ijk(densest)), try_lattice_speed: (o.lattice_speed.min(un.u_lb) * (0.8 * o.max_density_swing / (dhi - dlo)).sqrt()).max(0.005) });
            }
            let (ok, drift) = mon.settled_on_mean();
            let mut measures = Vec::new();
            for (id, sr) in mon.series.iter().enumerate() {
                if sr.primary {
                    if let Some(name) = label(&sr.name) {
                        let m = mon.mean_state(id);
                        measures.push(Measure { name, mean: m.mean, sem: m.sem, swing: m.swing, trend: m.trend, settled: m.trend <= o.settle_tol && 0.5 * m.rel_sem <= o.settle_tol });
                    }
                }
            }
            let mut preview = None;
            if let Some(every) = o.preview_seconds {
                if last_preview.elapsed().as_secs_f64() >= every {
                    last_preview = Instant::now();
                    // Reads only: the run's numbers do not depend on it.
                    let fld = snapshot(&f.lat, &grid, &un, th.as_ref(), (&[], &[], 0));
                    let ax = o.preview_axis.min(2);
                    let slice = fld.slice(ax, 0.5 * (s.lo[ax] + s.hi[ax]), crate::viz::Quantity::Speed).decimated(64);
                    let seeds = flow_seeds(&fld, &seed_pts, wind_of(s), o.preview_lines);
                    let lines = fld.streamlines(&seeds, &crate::viz::StreamOptions { step_cells: 1.0, max_points: 600, min_speed: 0.01 * u_ref, both_ways: true, ..Default::default() });
                    preview = Some(crate::viz::Preview { slice, lines: crate::viz::compact(&lines, 0.25 * dx, 4000) });
                }
            }
            let secs = start.elapsed().as_secs_f64();
            if !progress(&Progress { stage, step, min_steps, max_steps: cap, drift, seconds: secs, sim_time: step as f64 * un.dt, cells, cells_per_second: cells as f64 * step as f64 / secs.max(1e-9), measures, preview, ran_on: f.ran_on(), fell_back: f.fell_back.clone() }) {
                return Err(Unknown::Cancelled { step });
            }
            // A heated run must have coupled air and solids a few times.
            let coupled = th.is_none() || solves >= 10;
            if ok && step >= min_steps && coupled {
                settled = true;
                break;
            }
        }
    }
    // Density swing over the averaging time (the second half of the run).
    for &(at_step, swing, c) in &swings {
        if 2 * at_step >= step && swing > dens {
            dens = swing;
            // A run that did not settle answers NotSettled anyway.
            if swing > o.max_density_swing && stage == Stage::Running && settled {
                return Err(Unknown::Compressed { swing, limit: o.max_density_swing, at: grid.centre(f.lat.ijk(c)), try_lattice_speed: (o.lattice_speed.min(un.u_lb) * (0.8 * o.max_density_swing / swing).sqrt()).max(0.005) });
            }
        }
    }
    // Heat: is there an answer at all?
    let mut heat_err = None;
    let mut heat_balance = f64::NAN;
    if let Some(t) = &th {
        let res = residuals.iter().take(solves.min(3)).fold(0.0f64, |m, r| m.max(*r));
        if solves < 10 {
            heat_err = Some(Unknown::NotSettled { what: format!("heat (air and solids were brought together {solves} times; it takes 10)"), drift: f64::INFINITY, steps: step });
        } else if !(res <= 1e-5) {
            heat_err = Some(Unknown::HeatUnsolved { residual: res });
        } else if let Some(id) = id_heat {
            let m = mon.mean_state(id);
            heat_balance = m.mean;
            if !((m.mean - 1.0).abs() <= 0.1) {
                heat_err = Some(Unknown::NotSettled { what: format!("heat ({:.0} % of the heat released is leaving the box so far)", 100.0 * m.mean), drift: (m.mean - 1.0).abs(), steps: step });
            }
        }
        let _ = t;
    }
    let re = un.reynolds(width);
    let info = RunInfo {
        cells,
        air_cells,
        steps: step,
        seconds: start.elapsed().as_secs_f64(),
        settled,
        time_step: un.dt,
        tau: un.tau,
        mach: un.mach(),
        reynolds: re,
        cell_reynolds: un.cell_reynolds(),
        y_plus: un.y_plus(width),
        turbulent: re > 2000.0,
        cells_across,
        peak_speed: peak,
        density_swing: dens,
        bytes: (f.lat.bytes_per_cell() * f.lat.cells() as f64) as usize + if heat { f.lat.cells() * 43 } else { 0 } + cells * (24 + 24 + if heat { 4 } else { 0 }),
        voxel,
        passage_cells,
        partial_gates,
        heat_residual: residuals.iter().take(solves.min(3)).fold(0.0f64, |m, r| m.max(*r)),
        heat_balance,
        ran_on: f.ran_on(),
        fell_back: f.fell_back.clone(),
    };
    let field = snapshot(&f.lat, &grid, &un, th.as_ref(), (&mean_a, &mean_b, mean_n.0 + mean_n.1));
    let fans = s.openings.iter().filter_map(|op| if let OpeningKind::Fan(p) = &op.kind { Some((op.name.clone(), p.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min), p.iter().map(|p| p[0]).fold(0.0, f64::max))) } else { None }).collect();
    Ok(Solution {
        info,
        field,
        seeds: seed_pts,
        ambient: s.ambient,
        units: un,
        grid,
        mon,
        tol: o.settle_tol,
        wind: if let Faces::Wind(w) = s.faces { Some(w) } else { None },
        gravity: s.gravity.is_some(),
        parts,
        fans,
        heat_err,
    })
}
