//! The flow half of the solve stage: every `flow()` setup becomes a job for the airflow
//! engine, is solved once (or read from `.cache/flows`), and the checks read numbers out of
//! the result. Judging a check over the bands of what it read is shared with the structural
//! half (`solving.rs`). How far a number can be trusted is decided in `airflow_host.rs`.
//!
//! In a [`Solver`] the setups are counted through: the `loads()` first, then the `flow()`s.

use crate::airflow_host::{self as ah, Body, Got, Job, Judged as Num, OpeningResult, PartResult, Polyline, ProbeResult, Quantity, RanOn, Slice, Solution, Step, Val};
use crate::json::Json;
use crate::report;
use crate::session::Failure;
use crate::solving::{about, cells, failure, tidy, trim, Hash, Missing, Reader, Reading, Solver, Trial, Writer, MEMORY, STORE_BYTES};
use crate::structure_host::{Unsolved, V3};
use crate::surface;
use reopenscad_airflow::api as af;
use reopenscad_analysis::{gap, MeshIndex};
use reopenscad_geom::Mesh;
use reopenscad_lang::{fmt_num, Flow, HostCall, HostReply, Mark, OpeningKind, Patch, Span};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Cells a box gets when the tool chooses the grid, and the most it chooses by itself to
/// resolve an opening or a body.
const CELLS: f64 = 250_000.0;
const MOST_CELLS: f64 = 700_000.0;
/// Cells wanted across the narrowest opening, and across a body in the wind.
const ACROSS_OPENING: f64 = 9.0;
const ACROSS_BODY: f64 = 12.0;
/// Cell updates per second of a whole run, assumed before a run of this design was timed (est., a
/// busy laptop).
fn usual_speed(on: RanOn) -> f64 {
    match on {
        RanOn::Processor => 1.0e7,
        RanOn::Gpu => 3.0e7,
    }
}
/// Runs remembered of each path. The one in the middle is the estimate.
const TIMED: usize = 3;
/// Shorter runs say nothing about the speed, s.
const TOO_SHORT: f64 = 0.15;
/// Results kept in memory. Each holds whole fields.
const KEPT: usize = 4;
/// Seconds between pictures of a run in progress.
const PREVIEW: f64 = 5.0;

pub(crate) type Outcome = Arc<Result<Solution, Unsolved>>;

/// Results on disk, one file each; the latest few stay in memory.
pub struct Store {
    pub engine: Box<dyn ah::Engine>,
    pub(crate) dir: Option<PathBuf>,
    mem: Mutex<VecDeque<(u128, Outcome)>>,
}

const MAGIC: &[u8; 8] = b"RSCFLOW2";

fn write_got(w: &mut Writer, g: &Got) {
    match g {
        Ok(v) => {
            w.int(1);
            w.nums(&[v.value, v.band, v.sem, v.swing]);
            w.int(v.class as usize);
        }
        Err(why) => {
            w.int(0);
            w.text(why);
        }
    }
}

fn read_got(r: &mut Reader) -> Option<Got> {
    if r.int()? == 0 {
        return Some(Err(r.text()?));
    }
    let v = [r.num()?, r.num()?, r.num()?, r.num()?];
    let class = [ah::Class::Smooth, ah::Class::Turbulent, ah::Class::Rough].get(r.int()?).copied()?;
    Some(Ok(Val { value: v[0], band: v[1], sem: v[2], swing: v[3], class }))
}

fn write_got3(w: &mut Writer, g: &ah::Got3) {
    match g {
        Ok(v) => {
            w.int(1);
            v.iter().for_each(|v| write_got(w, &Ok(*v)));
        }
        Err(why) => {
            w.int(0);
            w.text(why);
        }
    }
}

fn read_got3(r: &mut Reader) -> Option<ah::Got3> {
    if r.int()? == 0 {
        return Some(Err(r.text()?));
    }
    let mut one = || read_got(r)?.ok();
    Some(Ok([one()?, one()?, one()?]))
}

fn write_result(r: &Result<Solution, Unsolved>) -> Vec<u8> {
    let mut w = Writer(MAGIC.to_vec());
    match r {
        Err(u) => {
            w.int(0);
            w.text(&u.kind);
            w.text(&u.reason);
        }
        Ok(s) => {
            w.int(1);
            w.nums(&[s.grid, s.reynolds, s.across, s.passage, s.peak, s.squeeze]);
            for n in [s.cells, s.air_cells, s.steps, s.settled as usize, s.turbulent as usize] {
                w.int(n);
            }
            w.int(s.openings.len());
            for o in &s.openings {
                w.text(&o.name);
                write_got(&mut w, &o.rate);
                write_got(&mut w, &o.pressure);
                w.int(o.rise.is_some() as usize);
                o.rise.iter().for_each(|g| write_got(&mut w, g));
            }
            w.int(s.probes.len());
            for p in &s.probes {
                w.text(&p.name);
                write_got3(&mut w, &p.velocity);
                write_got(&mut w, &p.speed);
                w.int(p.temperature.is_some() as usize);
                p.temperature.iter().for_each(|g| write_got(&mut w, g));
            }
            w.int(s.parts.len());
            for p in &s.parts {
                w.text(&p.name);
                write_got3(&mut w, &p.force);
                w.int(p.temperature.is_some() as usize);
                p.temperature.iter().for_each(|g| write_got(&mut w, g));
            }
            let f = &s.field;
            f.n.iter().for_each(|n| w.int(*n));
            w.nums(&f.origin);
            w.num(f.dx);
            w.int(f.mean_samples);
            w.int(f.velocity.len());
            f.velocity.iter().flatten().for_each(|x| w.0.extend_from_slice(&x.to_le_bytes()));
            for l in [&f.speed, &f.pressure, &f.temperature] {
                w.int(l.len());
                l.iter().for_each(|x| w.0.extend_from_slice(&x.to_le_bytes()));
            }
            w.int(f.blocked.len());
            w.0.extend_from_slice(&f.blocked);
            let lines = ah::viz::streamlines_to_bytes(&s.lines);
            w.int(lines.len());
            w.0.extend_from_slice(&lines);
            // last, so that a file without it still reads
            w.int(match s.ran_on {
                None => 0,
                Some(RanOn::Processor) => 1,
                Some(RanOn::Gpu) => 2,
            });
            w.text(s.fell_back.as_deref().unwrap_or(""));
        }
    }
    let sum = Hash::of(&w.0);
    w.0.extend_from_slice(&sum.to_le_bytes());
    w.0
}

fn read_result(bytes: &[u8]) -> Option<Result<Solution, Unsolved>> {
    let (body, sum) = bytes.split_at_checked(bytes.len().checked_sub(16)?)?;
    if !body.starts_with(MAGIC) || Hash::of(body).to_le_bytes() != sum {
        return None;
    }
    let mut r = Reader(&body[MAGIC.len()..]);
    if r.int()? == 0 {
        return Some(Err(Unsolved { kind: r.text()?, reason: r.text()? }));
    }
    let maybe = |r: &mut Reader| -> Option<Option<Got>> { if r.int()? == 0 { Some(None) } else { read_got(r).map(Some) } };
    let (grid, reynolds, across, passage, peak, squeeze) = (r.num()?, r.num()?, r.num()?, r.num()?, r.num()?, r.num()?);
    let (cells, air_cells, steps, settled, turbulent) = (r.int()?, r.int()?, r.int()?, r.int()? != 0, r.int()? != 0);
    let openings = r.list(|r| Some(OpeningResult { name: r.text()?, rate: read_got(r)?, pressure: read_got(r)?, rise: maybe(r)? }))?;
    let probes = r.list(|r| Some(ProbeResult { name: r.text()?, velocity: read_got3(r)?, speed: read_got(r)?, temperature: maybe(r)? }))?;
    let parts = r.list(|r| Some(PartResult { name: r.text()?, force: read_got3(r)?, temperature: maybe(r)? }))?;
    let mut field = ah::Field { n: [r.int()?, r.int()?, r.int()?], origin: r.vec()?, dx: r.num()?, mean_samples: r.int()?, ..Default::default() };
    let singles = |r: &mut Reader| r.list(|r| r.take().map(f32::from_le_bytes));
    field.velocity = r.list(|r| Some([f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?)]))?;
    field.speed = singles(&mut r)?;
    field.pressure = singles(&mut r)?;
    field.temperature = singles(&mut r)?;
    let n = r.int()?;
    field.blocked = r.0.get(..n)?.to_vec();
    r.0 = &r.0[n..];
    let count = field.n[0].checked_mul(field.n[1])?.checked_mul(field.n[2])?;
    if field.velocity.len() != count || field.speed.len() != count || field.pressure.len() != count || !matches!(field.temperature.len(), 0) && field.temperature.len() != count || n != 0 && n != count {
        return None;
    }
    let n = r.int()?;
    let lines = ah::viz::streamlines_from_bytes(r.0.get(..n)?)?;
    r.0 = &r.0[n..];
    let ran_on = match r.int() {
        Some(1) => Some(RanOn::Processor),
        Some(2) => Some(RanOn::Gpu),
        _ => None,
    };
    let fell_back = r.text().filter(|t| !t.is_empty());
    Some(Ok(Solution { grid, cells, air_cells, steps, settled, turbulent, reynolds, across, passage, peak, squeeze, openings, probes, parts, field, lines, ran_on, fell_back }))
}

fn speeds_of(all: &Json, on: RanOn) -> Vec<f64> {
    all.get(on.label()).and_then(|l| l.as_arr()).unwrap_or(&[]).iter().filter_map(|x| x.as_f64()).filter(|x| x.is_finite() && *x > 0.0).collect()
}

impl Store {
    pub fn new(design_dir: Option<&Path>) -> Store {
        let engine = ah::engine();
        let dir = design_dir.map(|d| {
            let root = d.join(".cache").join("flows");
            let mine = root.join(format!("{:016x}", Hash::of(engine.id().as_bytes()) as u64));
            tidy(&root, &mine);
            mine
        });
        Store { engine, dir, mem: Mutex::new(VecDeque::new()) }
    }

    /// Beside the notes on what was solved: speeds of the last runs in this folder, for each path.
    fn speeds_path(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.parent()?.parent()?.join("solved").join("airflow-speed.json"))
    }

    fn speeds(&self) -> Json {
        self.speeds_path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Json::parse(&t).ok()).filter(|j| matches!(j, Json::Obj(_))).unwrap_or_else(Json::obj)
    }

    /// Cell updates per second to expect.
    fn speed(&self, on: RanOn) -> f64 {
        let mut l = speeds_of(&self.speeds(), on);
        l.sort_by(f64::total_cmp);
        l.get(l.len() / 2).copied().unwrap_or(usual_speed(on))
    }

    fn timed(&self, on: RanOn, speed: f64, seconds: f64) {
        let Some(path) = self.speeds_path().filter(|_| seconds >= TOO_SHORT && speed.is_finite() && speed > 0.0) else { return };
        let mut all = self.speeds();
        let mut l = speeds_of(&all, on);
        l.push(speed);
        all.set(on.label(), Json::nums(&l[l.len().saturating_sub(TIMED)..]));
        // losing it costs an estimate, never a result
        let part = path.with_extension(format!("tmp{}", std::process::id()));
        let _ = path.parent().map(std::fs::create_dir_all);
        if std::fs::write(&part, all.to_string()).and_then(|_| std::fs::rename(&part, &path)).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }

    fn path(&self, key: u128) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{key:032x}.flow")))
    }

    fn load(&self, key: u128) -> Option<Outcome> {
        if let Some(hit) = self.mem.lock().unwrap().iter().find(|e| e.0 == key) {
            return Some(hit.1.clone());
        }
        let found = Arc::new(read_result(&std::fs::read(self.path(key)?).ok()?)?);
        // said of an open mesh and of a bad grid alike, before the two were told apart: ask again
        if found.as_ref().as_ref().is_err_and(|u| u.reason.contains("does not hold air at this grid")) {
            return None;
        }
        self.keep(key, found.clone());
        Some(found)
    }

    fn keep(&self, key: u128, r: Outcome) {
        let mut mem = self.mem.lock().unwrap();
        mem.retain(|e| e.0 != key);
        mem.push_back((key, r));
        if mem.len() > KEPT {
            mem.pop_front();
        }
    }

    fn save(&self, key: u128, r: Outcome) {
        if let Some(path) = self.path(key) {
            let part = path.with_extension(format!("tmp{}", std::process::id()));
            let _ = path.parent().map(std::fs::create_dir_all);
            if std::fs::write(&part, write_result(&r)).and_then(|_| std::fs::rename(&part, &path)).is_err() {
                let _ = std::fs::remove_file(&part);
            }
        }
        self.keep(key, r);
        if let Some(d) = &self.dir {
            trim(d, "flow", STORE_BYTES);
        }
    }
}

/// The options in a key. Those of the graphics processor are left out: both paths give the same
/// numbers, and results stored before there was a choice stay good.
fn option_words(o: &af::Options) -> String {
    let mut o = o.clone();
    (o.threads, o.preview_seconds) = (0, None);
    let all = format!("{o:?}");
    all.split_once(", gpu: ").map_or(all.clone(), |(before, _)| format!("{before} }}"))
}

/// Everything the answer depends on. The number of threads, the pictures of a run in progress
/// and where it runs do not change it.
fn key(engine: &dyn ah::Engine, job: &Job) -> u128 {
    let mut h = Hash::new();
    h.bytes(engine.id().as_bytes());
    let s = &job.setup;
    h.nums(&s.lo);
    h.nums(&s.hi);
    h.nums(&[s.grid, s.ambient]);
    h.bytes(format!("{:?} {:?} {} {:?}", s.faces, s.gravity, option_words(&s.options), job.target).as_bytes());
    // while it is only on trial, a result of the graphics processor never stands in for another
    if !GPU_BY_DEFAULT && s.options.gpu == ah::Gpu::Auto {
        h.bytes(b"gpu on trial");
    }
    h.word(job.natural as u64);
    h.word(s.parts.len() as u64);
    for p in &s.parts {
        h.bytes(p.name.as_bytes());
        h.mesh(&p.mesh);
        h.bytes(format!("{:?} {:?}", p.thermal, p.watts).as_bytes());
    }
    // flat patches: their Debug text holds every number in full
    h.bytes(format!("{:?} {:?}", s.openings, s.probes).as_bytes());
    h.finish()
}

/// Whether the graphics processor is used when nobody says.
pub const GPU_BY_DEFAULT: bool = true;

/// `--gpu` or `--no-gpu` (`asked`), else REOPENSCAD_NO_GPU or REOPENSCAD_GPU, else the default.
/// `Err`: why not.
pub fn gpu_wanted(asked: Option<bool>) -> Result<(), &'static str> {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    match asked {
        Some(true) => Ok(()),
        Some(false) => Err("turned off by --no-gpu"),
        None if set("REOPENSCAD_NO_GPU") => Err("turned off by REOPENSCAD_NO_GPU"),
        None if set("REOPENSCAD_GPU") || GPU_BY_DEFAULT => Ok(()),
        None => Err("the graphics processor is used only with --gpu or REOPENSCAD_GPU=1"),
    }
}

/// `on the graphics processor (Apple M2)`, `on the processor: no graphics processor on this computer`
fn path_words(on: RanOn, why: Option<&str>, device: Option<String>) -> String {
    match (on, why) {
        (RanOn::Gpu, _) => format!("on the graphics processor{}", device.map_or(String::new(), |d| format!(" ({d})"))),
        (RanOn::Processor, Some(why)) => format!("on the processor: {why}"),
        (RanOn::Processor, None) => "on the processor".into(),
    }
}

/// One `flow()` setup with its result.
pub struct FlowSolve {
    pub name: String,
    pub state: String,
    pub result: Outcome,
    /// The setup in the engine's terms; `None` when it could not be made.
    pub job: Option<Arc<Job>>,
    /// Seconds spent solving in this run.
    pub seconds: f64,
    /// True when nothing had to be solved in this run.
    pub cached: bool,
    /// Things to know, such as what was left out.
    pub notes: Vec<String>,
    /// Things to act on.
    pub warnings: Vec<String>,
    /// A fan that stands for a typical one of its size.
    pub typical: bool,
    /// Why there is no result, when the only thing missing is the solve itself.
    pub(crate) missing: Option<Missing>,
    /// It has manual=true: solved only when asked for by name.
    pub manual: bool,
    /// The command that runs it.
    pub command: String,
    pub location: String,
}

impl FlowSolve {
    /// Left to be asked for, and there is no result for the design as it is.
    pub fn not_run(&self) -> bool {
        self.manual && self.not_simulated()
    }

    pub fn not_simulated(&self) -> bool {
        self.result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved")
    }

    /// `never`, `changed` (the design is no longer what was solved) or `version` (of the
    /// solver); `None` when it was solved, or cannot be.
    pub fn missing(&self) -> Option<&'static str> {
        self.missing.as_ref().map(|m| match m {
            Missing::Never => "never",
            Missing::Changed(_) => "changed",
            Missing::Version(_) => "version",
        })
    }

    /// The solution, or why nothing can be read from it.
    fn usable(&self) -> Result<(&Job, &Solution), String> {
        let s = self.result.as_ref().as_ref().map_err(|u| u.reason.clone())?;
        let job = self.job.as_deref().ok_or("the setup could not be read")?;
        match ah::whole_run(job, s) {
            Some(why) => Err(why),
            None => Ok((job, s)),
        }
    }
}

type Box3 = (V3, V3);

fn join(a: Box3, b: Box3) -> Box3 {
    ([0, 1, 2].map(|k| a.0[k].min(b.0[k])), [0, 1, 2].map(|k| a.1[k].max(b.1[k])))
}

/// What an opening covers, as a box.
fn reach(o: &reopenscad_lang::Opening) -> Box3 {
    let half = match o.patch {
        Patch::Disc { d, .. } => [0, 1, 2].map(|k| 0.5 * d * (1.0 - o.at.z[k] * o.at.z[k]).max(0.0).sqrt()),
        Patch::Rect { size } => [0, 1, 2].map(|k| 0.5 * (size[0] * o.at.x[k].abs() + size[1] * o.at.y[k].abs())),
    };
    ([0, 1, 2].map(|k| o.at.origin[k] - half[k]), [0, 1, 2].map(|k| o.at.origin[k] + half[k]))
}

/// Marks a part of the engine's setup that the design does not have.
pub(crate) const PLUG: &str = "\u{1}behind ";

/// A thin wall right behind an opening, half a cell wider than it.
fn plug(o: &reopenscad_lang::Opening, grid: f64) -> Mesh {
    let rim: Vec<[f64; 2]> = match o.patch {
        Patch::Disc { d, .. } => (0..48).map(|k| std::f64::consts::TAU * k as f64 / 48.0).map(|t| [(0.5 * d + 0.5 * grid) * t.cos(), (0.5 * d + 0.5 * grid) * t.sin()]).collect(),
        Patch::Rect { size: [w, h] } => [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|s: [f64; 2]| [s[0] * 0.5 * (w + grid), s[1] * 0.5 * (h + grid)]).to_vec(),
    };
    let n = rim.len() as u32;
    let mut m = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
    for z in [-3.0 * grid, -0.5 * grid] {
        m.verts.extend(rim.iter().map(|p| o.at.apply([p[0], p[1], z])));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        m.tris.extend([[i, j, n + j], [i, n + j, n + i]]);
    }
    for i in 1..n - 1 {
        m.tris.extend([[0, i + 1, i], [n, n + i, n + i + 1]]);
    }
    m.src = vec![0; m.tris.len()];
    m
}

fn width(p: &Patch) -> f64 {
    match p {
        Patch::Disc { d, hub } if *hub > 0.0 => 0.5 * (d - hub),
        Patch::Disc { d, .. } => *d,
        Patch::Rect { size } => size[0].min(size[1]),
    }
}

/// A round number not above `g`.
fn round_down(g: f64) -> f64 {
    let ten = 10f64.powf(g.log10().floor());
    let steps = [1.0, 1.2, 1.5, 1.8, 2.0, 2.5, 3.0, 3.5, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
    let m = g / ten * (1.0 + 1e-9);
    let k = steps.iter().rev().find(|s| **s <= m).copied().unwrap_or(1.0);
    // no 0.30000000000000004 in what people read
    format!("{:.6e}", k * ten).parse().unwrap_or(k * ten)
}

/// The box of air when the setup does not say: the parts with room around them. In a wind the
/// room is what the engine needs for a force: the parts fill 4 % of the box, with two of their
/// widths in front and four behind.
fn choose_box(f: &Flow, parts: Option<Box3>) -> Option<Box3> {
    let mut all = parts;
    for b in f.openings.iter().map(reach).chain(f.probes.iter().map(|p| (p.at, p.at))) {
        all = Some(all.map_or(b, |a| join(a, b)));
    }
    let (lo, hi) = all?;
    let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
    let most = size.into_iter().fold(0.0, f64::max).max(1.0);
    let (mut before, mut after) = ([0.0; 3], [0.0; 3]);
    match f.wind {
        None => {
            let room = (0.3 * most).max(10.0);
            (before, after) = ([room; 3], [room; 3]);
        }
        Some(w) => {
            let d = surface::unit(w);
            let main = (0..3).max_by(|a, b| d[*a].abs().total_cmp(&d[*b].abs())).unwrap_or(0);
            let across: Vec<f64> = (0..3).filter(|k| *k != main).map(|k| size[k]).collect();
            let wide = (across[0] * across[1]).sqrt().max(1.0);
            for k in 0..3 {
                let side = (2.0 * size[k]).max(1.0 * wide);
                (before[k], after[k]) = (side, side);
                // the air also goes this way when the wind is at an angle
                let along = (d[k].abs() / d[main].abs()).min(1.0);
                let (front, back) = (2.0 * wide * along, 4.0 * wide * along);
                let (a, b) = if d[k] >= 0.0 { (front, back) } else { (back, front) };
                if k == main {
                    (before[k], after[k]) = (a, b);
                } else {
                    (before[k], after[k]) = (side.max(a), side.max(b));
                }
            }
        }
    }
    Some(([0, 1, 2].map(|k| lo[k] - before[k]), [0, 1, 2].map(|k| hi[k] + after[k])))
}

fn choose_grid(f: &Flow, (lo, hi): Box3, bodies: Option<Box3>) -> f64 {
    let volume: f64 = (0..3).map(|k| hi[k] - lo[k]).product();
    let mut g = (volume / CELLS).cbrt();
    for o in &f.openings {
        g = g.min(width(&o.patch) / ACROSS_OPENING);
    }
    if let (Some(w), Some((a, b))) = (f.wind, bodies) {
        let main = (0..3).max_by(|x, y| w[*x].abs().total_cmp(&w[*y].abs())).unwrap_or(0);
        g = g.min((0..3).filter(|k| *k != main).map(|k| b[k] - a[k]).fold(f64::MAX, f64::min) / ACROSS_BODY);
    }
    round_down(g.max((volume / MOST_CELLS).cbrt()).max(1e-3))
}

impl Solver<'_> {
    fn flow_failure(&self, f: &Flow, span: Span, m: String) -> Failure {
        failure(self.scene, span, format!("{m} (flow \"{}\")", f.name))
    }

    /// The setup in the engine's terms, with what is worth knowing. An error stops the run.
    fn flow_job(&self, f: &Flow, notes: &mut Vec<String>) -> Result<Result<Job, Unsolved>, Failure> {
        let Some(state) = self.built.state_index(&f.state) else { return Err(self.flow_failure(f, f.span, "its state was not built".into())) };
        let hot = !f.heat.is_empty();
        let mut solids: Vec<(usize, Arc<Mesh>, Box3)> = Vec::new();
        let mut left: Vec<String> = Vec::new();
        for (i, p) in self.built.parts.iter().enumerate() {
            if p.piece_of.is_some() || self.built.pose(i, state).hidden || f.ignore.iter().any(|x| x.0 == p.name) {
                continue;
            }
            match self.built.mesh_in_state(i, state).filter(|_| !p.scan) {
                Some(m) => {
                    if let Some(b) = m.bounds() {
                        solids.push((i, m, b));
                    }
                }
                None => left.push(format!("\"{}\"", p.name)),
            }
        }
        if !left.is_empty() {
            notes.push(format!("{} {} no solid, so the air passes through", left.join(", "), if left.len() == 1 { "is" } else { "are" }));
        }
        let parts = solids.iter().map(|s| s.2).reduce(join);
        let area = match f.area.or_else(|| choose_box(f, parts)) {
            Some(b) => b,
            None => return Err(self.flow_failure(f, f.span, "there is nothing to put a box of air around: name one with in=, or add a part".into())),
        };
        // a part outside the box is not there for the air
        let (lo, hi) = area;
        solids.retain(|s| (0..3).all(|k| s.2 .0[k] < hi[k] && s.2 .1[k] > lo[k]) || {
            notes.push(format!("\"{}\" lies outside the box, so it is not there for the air", self.built.parts[s.0].name));
            false
        });
        if let Some(why) = solids.iter().find_map(|s| self.pending(&self.built.parts[s.0].name)) {
            return Ok(Err(Unsolved::new("not lightened", why)));
        }
        for (name, _, span) in &f.heat {
            let Some(s) = solids.iter().find(|s| self.built.parts[s.0].name == *name) else {
                return Err(self.flow_failure(f, *span, format!("heat(\"{name}\"): the part is hidden in state \"{}\", ignored, no solid, or outside the box", f.state)));
            };
            if (0..3).any(|k| s.2 .0[k] < lo[k] - 1e-6 || s.2 .1[k] > hi[k] + 1e-6) {
                return Err(self.flow_failure(f, *span, format!("heat(\"{name}\"): the box cuts the part, so where its watts go is not known; make in= larger")));
            }
        }
        let grid = f.grid.or(self.scene.grid).unwrap_or_else(|| choose_grid(f, area, solids.iter().map(|s| s.2).reduce(join)));
        if (0..3).any(|k| hi[k] - lo[k] < 4.0 * grid) {
            return Err(self.flow_failure(f, f.span, format!("the box of air is less than 4 cells of {} mm across", fmt_num(grid))));
        }
        let mut setup = af::Setup::new(lo, hi, grid);
        setup.ambient = f.ambient;
        if self.threads > 0 {
            setup.options.threads = self.threads;
        }
        if let Some(w) = f.wind {
            setup.faces = af::Faces::Wind(w);
        }
        if f.gravity {
            setup.gravity = Some([0.0, 0.0, -reopenscad_lang::GRAVITY]);
        }
        // walls and what they conduct
        let mut sealed: Vec<String> = Vec::new();
        let mut conducts: Vec<usize> = Vec::new();
        for (i, mesh, _) in &solids {
            let name = &self.built.parts[*i].name;
            let watts = f.heat.iter().find(|h| h.0 == *name).map_or(0.0, |h| h.1);
            let mut thermal = None;
            if hot {
                match self.conduction(*i, name) {
                    Ok(k) => {
                        thermal = Some(af::Solid { k, emissivity: 0.0 });
                        conducts.push(*i);
                    }
                    Err(why) if watts > 0.0 => return Ok(Err(Unsolved::new("no conductivity", format!("\"{name}\" gives off heat, but {why}")))),
                    Err(_) => sealed.push(format!("\"{name}\"")),
                }
            }
            setup.parts.push(af::Part { name: name.clone(), mesh: (**mesh).clone(), thermal, watts });
        }
        if !sealed.is_empty() {
            notes.push(format!("{} {} no heat (no material with k=, or printed without infill= and walls=): the temperatures read high", sealed.join(", "), if sealed.len() == 1 { "takes" } else { "take" }));
        }
        if hot {
            notes.push("radiation is not counted (reads high); parts that touch count as one piece there (reads low)".into());
        }
        for o in &f.openings {
            let n = o.at.z;
            // off a plane between two layers of cells, so that exactly one is taken
            let centre = [0, 1, 2].map(|k| o.at.origin[k] + 1e-4 * grid * n[k]);
            let fan = matches!(o.kind, OpeningKind::Fan { .. });
            let layers = if fan { 3.0 } else { 1.0 };
            let region = match o.patch {
                Patch::Disc { d, hub } => af::Region::Disc { centre, axis: n, d, hub, layers },
                Patch::Rect { size } => af::Region::Rect { centre, axis: n, across: o.at.x, size, layers },
            };
            let r = reach(o);
            if (0..3).any(|k| r.0[k] < lo[k] - grid || r.1[k] > hi[k] + grid) {
                return Err(self.flow_failure(f, o.span, format!("{}(\"{}\") reaches out of the box {} to {}", o.verb(), o.name, report::point(lo), report::point(hi))));
            }
            // the engine feeds air out of both sides of a layer: close the back of an inlet
            // that stands inside the box
            let inside = (0..3).all(|k| n[k].abs() < 0.5 || (o.at.origin[k] > lo[k] + 1.5 * grid && o.at.origin[k] < hi[k] - 1.5 * grid));
            if inside && o.verb() == "inlet" {
                setup.parts.push(af::Part { name: format!("{PLUG}{}", o.name), mesh: plug(o, grid), thermal: None, watts: 0.0 });
            }
            if o.verb() == "fan" && (0..3).any(|k| n[k].abs() > 0.1 && (r.0[k] < lo[k] + 3.0 * grid || r.1[k] > hi[k] - 3.0 * grid)) {
                return Ok(Err(Unsolved::new("fan at the side", format!("fan \"{}\" stands at the side of the box, where it has no air to draw from; make in= larger by a fan's diameter there, or leave in= out", o.name))));
            }
            let kind = match &o.kind {
                OpeningKind::Fan { curve, .. } => af::OpeningKind::Fan(curve.clone()),
                OpeningKind::FanRate(q) | OpeningKind::InletRate(q) => af::OpeningKind::InletRate(*q),
                OpeningKind::InletSpeed(v) => af::OpeningKind::InletSpeed(*v),
                OpeningKind::Outlet => af::OpeningKind::Outlet,
                OpeningKind::Gate => af::OpeningKind::Gate,
            };
            if let OpeningKind::Fan { typical: Some(t), .. } = o.kind {
                notes.push(format!("fan \"{}\" is a typical {t} fan; the one you fit has its own curve (curve= from its data sheet)", o.name));
            }
            setup.openings.push(af::Opening { name: o.name.clone(), region, axis: n, kind });
        }
        for p in &f.probes {
            setup.probes.push(af::Probe { name: p.name.clone(), at: p.at });
        }
        let index: Vec<MeshIndex> = if f.wind.is_some() || hot { solids.iter().map(|s| MeshIndex::new(&s.1)).collect() } else { Vec::new() };
        let touch = |a: usize, b: usize, d: f64| -> bool {
            a < index.len() && b < index.len() && ah::near_boxes(solids[a].2, solids[b].2, d) && gap(&index[a], &index[b]).map_or(true, |g| g.distance < d)
        };
        let bodies = solids
            .iter()
            .enumerate()
            .map(|(a, (i, m, b))| Body {
                name: self.built.parts[*i].name.clone(),
                lo: b.0,
                hi: b.1,
                round: if f.wind.is_some() { ah::roundness(m) } else { 0.0 },
                beside: if f.wind.is_some() { (0..solids.len()).find(|c| *c != a && touch(a, *c, 2.0 * grid)).map(|c| self.built.parts[solids[c].0].name.clone()) } else { None },
            })
            .collect();
        let warm: Vec<usize> = (0..solids.len()).filter(|a| conducts.contains(&solids[*a].0)).collect();
        let joined = warm.iter().enumerate().any(|(k, a)| warm[k + 1..].iter().any(|b| touch(*a, *b, grid)));
        Ok(Ok(Job { setup, bodies, natural: f.gravity, sealed: !sealed.is_empty(), joined, target: f.wind.and(solids.iter().map(|s| s.2).reduce(join)) }))
    }

    /// How a part conducts, W/(m K): sparse infill conducts less than solid plastic.
    fn conduction(&self, part: usize, name: &str) -> Result<f64, String> {
        let m = self.scene.part(name).and_then(|p| p.material.as_ref()).ok_or("it has no material (part(..., material=...) with k=)")?;
        let k = m.k.ok_or_else(|| format!("nothing is known of how \"{}\" conducts; give k= (W/(m K)) in material()", m.name))?;
        if !m.missing.is_empty() {
            return Err(format!("its material is printed and has no {}", m.missing.iter().map(|k| format!("{k}=")).collect::<Vec<_>>().join(" / ")));
        }
        let share = match &m.print {
            Some(p) if p.infill < 100.0 => surface::solid_share(&self.built.print_mesh(part).ok_or("it has no print pose")?, p),
            _ => 1.0,
        };
        const AIR: f64 = 0.026;
        // full digits would make the key depend on dust
        Ok(((AIR + share * (k - AIR).max(0.0)) * 1e6).round() / 1e6)
    }

    /// Solves a job, or reads its stored result. Says what it costs before it starts.
    fn flow_solved(&self, f: &Flow, job: &Job) -> Result<(Outcome, f64, bool), Failure> {
        let store = &self.store.flows;
        let name = f.name.as_str();
        let what = format!("flow \"{name}\"");
        let key = key(&*store.engine, job);
        if let Some(hit) = store.load(key) {
            return Ok((hit, 0.0, true));
        }
        if f.manual && !self.options.may_flow(f) {
            return Ok((Arc::new(Err(Unsolved::new("not solved", self.not_run(f)))), 0.0, false));
        }
        if !self.options.may(name) {
            return Ok((Arc::new(Err(Unsolved::new("not solved", "not solved (`reopenscad check` solves it and keeps the result)"))), 0.0, false));
        }
        let expected = store.engine.expected(job);
        let speed = store.speed(expected);
        let cost = af::estimate(&job.setup, speed);
        // the run's own fields and averages come on top of what the engine counts
        let bytes = cost.bytes as f64 * 1.4;
        let megabytes = bytes / 1048576.0;
        let size = if megabytes >= 1024.0 { format!("{:.1} GB", megabytes / 1024.0) } else { format!("{megabytes:.0} MB") };
        if bytes > MEMORY && !self.options.big {
            return Err(self.flow_failure(f, f.span, format!("{what} at grid {} mm needs {} and {size} of memory; use a larger grid= or a tighter in=, or --big to do it anyway", fmt_num(job.setup.grid), cells(cost.cells as f64))));
        }
        let per_step = cost.cells as f64 / speed;
        let passes = job.setup.options.max_passes;
        let (least, most) = (per_step * 3.0 * cost.pass_steps as f64, per_step * (passes * cost.pass_steps as f64).min(job.setup.options.max_steps as f64));
        let asked = Instant::now();
        let give_up = || asked.elapsed().as_secs_f64() > self.options.limit || self.cancel.load(Ordering::Relaxed);
        let stopped = |over: bool, doing: &str| {
            let why = if over { format!("solve stopped after {} s{doing} (--solve-limit); a larger grid= or a tighter in= is faster", fmt_num(self.options.limit)) } else { "solve cancelled".to_string() };
            eprintln!("solve  {what}: {why}");
            crate::progress::ended(name, "stopped", Some(&why));
            (Arc::new(Err(Unsolved::new("stopped", why))), 0.0, false)
        };
        let waited = || Ok(stopped(!self.cancel.load(Ordering::Relaxed), " of waiting for another solve"));
        let Ok(_one) = self.store.gate(&give_up) else { return waited() };
        if let Some(hit) = store.load(key) {
            return Ok((hit, 0.0, true));
        }
        let Ok(_file) = self.store.lock(key, &give_up, &what, &|| crate::progress::waiting(name)) else { return waited() };
        if let Some(hit) = store.load(key) {
            return Ok((hit, 0.0, true));
        }
        let say = |t: String| {
            eprintln!("solve  {t}");
            crate::activity::progress(&t);
        };
        say(format!("{what}: {} at grid {} mm, {}; it ends when the averages stop drifting, {size}", cells(cost.cells as f64), fmt_num(job.setup.grid), between(least, most)));
        crate::progress::started(name, most, false);
        crate::progress::path(name, expected, None);
        // told once, and again only when it changes in the middle
        let told: Mutex<Option<RanOn>> = Mutex::new(None);
        let tell_path = |on: RanOn, why: Option<&str>| {
            let mut told = told.lock().unwrap();
            if *told == Some(on) {
                return;
            }
            if told.is_some() || on != expected {
                crate::progress::expect(name, most * speed / store.speed(on));
            }
            crate::progress::path(name, on, why);
            *told = Some(on);
            say(format!("{what}: {}", path_words(on, why, store.engine.device())));
        };
        let started = Instant::now();
        let (over, done) = (AtomicBool::new(false), AtomicBool::new(false));
        let last: Mutex<Option<Step>> = Mutex::new(None);
        let result = std::thread::scope(|s| {
            let watcher = s.spawn(|| {
                let mut next = 10.0;
                while !done.load(Ordering::Relaxed) {
                    let t = started.elapsed().as_secs_f64();
                    if asked.elapsed().as_secs_f64() > self.options.limit {
                        over.store(true, Ordering::Relaxed);
                    }
                    if t >= next {
                        next += if t < 60.0 { 10.0 } else { 30.0 };
                        let doing = last.lock().unwrap().as_ref().map_or(String::new(), how_far);
                        say(format!("{what}: {t:.0} s{doing}"));
                    }
                    crate::progress::alive(name);
                    std::thread::park_timeout(Duration::from_millis(100));
                }
            });
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                store.engine.solve(job, &mut |step| {
                    if let Some(on) = step.ran_on {
                        tell_path(on, step.fell_back.as_deref());
                    }
                    crate::progress::flow_step(name, &step);
                    *last.lock().unwrap() = Some(step);
                    !(over.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed))
                })
            }));
            done.store(true, Ordering::Relaxed);
            watcher.thread().unpark();
            r
        });
        let result = match result {
            Ok(r) => r,
            Err(p) => std::panic::resume_unwind(p),
        };
        let took = started.elapsed().as_secs_f64();
        let result: Outcome = match result {
            Err(u) if u.kind == "cancelled" => {
                let (r, _, _) = stopped(over.load(Ordering::Relaxed), "");
                return Ok((r, took, false));
            }
            r => Arc::new(r),
        };
        if let Ok(s) = &*result {
            if let Some(on) = s.ran_on {
                tell_path(on, s.fell_back.as_deref());
                crate::progress::path(name, on, s.fell_back.as_deref());
                // one that changed in the middle is the pace of neither
                if s.fell_back.is_none() || !matches!(expected, RanOn::Gpu) {
                    store.timed(on, s.cells as f64 * s.steps as f64 / took.max(1e-9), took);
                }
            }
        }
        say(match &*result {
            Ok(s) => format!("{what}: solved in {}, {} steps, {}", report::seconds(took), s.steps, if s.settled { "settled" } else { "not everything settled: it ran to its cap" }),
            Err(u) => format!("{what}: no answer after {}: {}", report::seconds(took), u.reason),
        });
        store.save(key, result.clone());
        match &*result {
            Ok(_) => crate::progress::ended(name, "solved", None),
            Err(u) => crate::progress::ended(name, "no_answer", Some(&u.reason)),
        }
        Ok((result, took, false))
    }

    /// The result of the `k`-th flow, solving it if this run has not yet.
    pub(crate) fn flow(&self, k: usize) -> Result<Arc<FlowSolve>, Failure> {
        if let Some(s) = &self.flows_now.lock().unwrap()[k] {
            return Ok(s.clone());
        }
        let f = &self.scene.flows[k];
        let mut notes = Vec::new();
        let (result, seconds, cached, job) = match self.flow_job(f, &mut notes)? {
            Err(u) => (Arc::new(Err(u)), 0.0, false, None),
            Ok(mut job) => {
                // not part of the key: pictures of a run in progress, if a viewer looks on
                job.setup.options.preview_seconds = crate::progress::listening().then_some(PREVIEW);
                job.setup.options.gpu = if gpu_wanted(self.options.gpu).is_ok() { ah::Gpu::Auto } else { ah::Gpu::Off };
                let (r, t, c) = self.flow_solved(f, &job)?;
                if c {
                    crate::progress::stored(&f.name);
                }
                self.remember_flow(f, &r);
                (r, t, c, Some(Arc::new(job)))
            }
        };
        let mut warnings = Vec::new();
        if let (Ok(s), Some(job)) = (&*result, &job) {
            if let Some(why) = ah::whole_run(job, s) {
                warnings.push(why);
            } else if !s.settled {
                notes.push("not everything settled before the cap: each number says for itself whether it did, and nothing is read from points without a probe()".into());
            }
        }
        let missing = result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved").then(|| self.flow_missing(f));
        let typical = f.openings.iter().any(|o| matches!(o.kind, OpeningKind::Fan { typical: Some(_), .. }));
        let s = Arc::new(FlowSolve { name: f.name.clone(), state: f.state.clone(), result, job, seconds, cached, notes, warnings, typical, missing, manual: f.manual, command: self.flow_command(f), location: self.scene.files.location(f.span) });
        Ok(self.flows_now.lock().unwrap()[k].get_or_insert(s).clone())
    }

    fn flow_note_path(&self, f: &Flow) -> Option<PathBuf> {
        let cache = self.store.flows.dir.as_ref()?.parent()?.parent()?;
        let mut h = Hash::new();
        [report::file_name(self.scene.files.path(1)).as_str(), &f.name, "flow"].iter().for_each(|t| h.bytes(t.as_bytes()));
        Some(cache.join("solved").join(format!("{:016x}.json", h.finish() as u64)))
    }

    /// Notes that this setup has had a result.
    fn remember_flow(&self, f: &Flow, r: &Outcome) {
        let (Ok(_), Some(path)) = (&**r, self.flow_note_path(f)) else { return };
        let text = Json::obj().with("engine", Json::str(self.store.flows.engine.id())).to_string();
        if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return;
        }
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, text);
    }

    /// The command that runs one flow of this design, as it is in this run.
    fn flow_command(&self, f: &Flow) -> String {
        format!("{} --only {}", self.check, report::word(&f.name))
    }

    /// Why a flow with manual=true has no result, and what gives it one.
    fn not_run(&self, f: &Flow) -> String {
        let since = match self.flow_missing(f) {
            Missing::Never => "",
            Missing::Changed(_) => " since the design changed",
            Missing::Version(_) => " with this version of the solver",
        };
        format!("not run{since}, flow \"{}\" is manual=true; to run it: {}", f.name, self.flow_command(f))
    }

    fn flow_missing(&self, f: &Flow) -> Missing {
        let Some(j) = self.flow_note_path(f).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Json::parse(&t).ok()) else { return Missing::Never };
        if j.get("engine").and_then(|x| x.as_str()) == Some(&self.store.flows.engine.id()) { Missing::Changed(None) } else { Missing::Version(None) }
    }

    /// The flows solved so far, in the order they are written.
    pub fn flow_solves(&self) -> Vec<Arc<FlowSolve>> {
        self.flows_now.lock().unwrap().iter().flatten().cloned().collect()
    }

    fn flow_index(&self, name: &str) -> Result<usize, String> {
        if let Some(i) = self.scene.flows.iter().position(|l| l.name == name) {
            return Ok(i);
        }
        if self.scene.loads.iter().any(|l| l.name == name) {
            return Err(format!("\"{name}\" is a loads() setup, which has no air; name a flow()"));
        }
        if self.scene.flows.is_empty() {
            return Err(format!("there is no flow(\"{name}\"): the design has no flow() block (`reopenscad guide airflow`)"));
        }
        Err(format!("there is no flow(\"{name}\"){}", reopenscad_lang::diag::did_you_mean(name, self.scene.flows.iter().map(|l| l.name.as_str()))))
    }

    /// Answers one of the functions that read a flow.
    pub(crate) fn answer_flow(&self, call: &HostCall<'_>, trial: Trial, given: bool, readings: &Mutex<Vec<Reading>>) -> HostReply {
        let a = call.args;
        let k = match self.flow_index(a.str("setup").unwrap_or("")) {
            Ok(k) => k,
            Err(e) => return HostReply::Error(e),
        };
        let i = self.scene.loads.len() + k;
        let f = &self.scene.flows[k];
        if given && call.state != f.state {
            return HostReply::Error(format!("this runs in state \"{}\", but flow \"{}\" belongs to state \"{}\"; a check without state= runs where its setup belongs, and `measure` takes --state \"{}\"", call.state, f.name, f.state, f.state));
        }
        let key = format!("{} {i} {:?}", call.name, a);
        let known = readings.lock().unwrap().iter().find(|r| r.key == key && !r.value.is_empty()).cloned();
        if let Some(r) = known.filter(|_| !trial.plain()) {
            return self.reply(r, trial, Vec::new(), readings);
        }
        // a mistake in the call is one whether or not anything is solved
        if let Err(e) = self.flow_call(f, call) {
            return HostReply::Error(format!("{}: {e}", call.name));
        }
        let solve = match self.flow(k) {
            Ok(s) => s,
            Err(f) => return HostReply::Error(if f.location.is_empty() { f.message } else { format!("{}   {}", f.message, f.location) }),
        };
        match solve.usable().and_then(|(job, s)| self.flow_value(f, job, s, call)) {
            Ok((nums, marks)) => {
                let nums = if solve.typical { nums.iter().map(|n| typical(n, call.name, f.ambient)).collect() } else { nums };
                let reading = Reading {
                    key,
                    func: call.name,
                    setup: i,
                    value: nums.iter().map(|n| n.value).collect(),
                    low: nums.iter().map(|n| n.low).collect(),
                    high: nums.iter().map(|n| n.high).collect(),
                    class: nums.iter().map(|n| n.class).max(),
                    ..Reading::default()
                };
                self.reply(reading, trial, marks, readings)
            }
            Err(why) => {
                let mut all = readings.lock().unwrap();
                if !all.iter().any(|r| r.key == key) {
                    all.push(Reading { key, func: call.name, setup: i, why: Some(why.clone()), ..Reading::default() });
                }
                HostReply::Unknown(why)
            }
        }
    }

    /// Does the call name what the setup has?
    fn flow_call(&self, f: &Flow, call: &HostCall<'_>) -> Result<(), String> {
        let a = call.args;
        let near = |name: &str, list: Vec<&str>| reopenscad_lang::diag::did_you_mean(name, list.into_iter());
        let opening = |name: &str| -> Result<(), String> {
            if f.openings.iter().any(|o| o.name == name) {
                return Ok(());
            }
            let all: Vec<&str> = f.openings.iter().map(|o| o.name.as_str()).collect();
            Err(format!("flow \"{}\" has no fan, inlet, outlet or gate named \"{name}\"{}{}", f.name, near(name, all.clone()), if all.is_empty() { "; add gate(\"...\", at=, d=) where you want to measure".to_string() } else { String::new() }))
        };
        match call.name {
            "flow_rate" => opening(a.str("opening").unwrap_or("")),
            "pressure_drop" => opening(a.str("from").unwrap_or("")).and_then(|_| opening(a.str("to").unwrap_or(""))),
            "fan_pressure" => {
                let name = a.str("fan").unwrap_or("");
                opening(name)?;
                match f.openings.iter().find(|o| o.name == name).map(|o| &o.kind) {
                    Some(OpeningKind::Fan { .. }) => Ok(()),
                    Some(OpeningKind::FanRate(_)) => Err(format!("fan \"{name}\" always blows its rate=, whatever the pressure; give it a curve= to find its working point")),
                    _ => Err(format!("\"{name}\" is not a fan")),
                }
            }
            "speed" | "velocity" | "direction" => match a.get("at") {
                Some(v) if v.as_str().is_some() => {
                    let name = v.as_str().unwrap_or("");
                    if f.probes.iter().any(|p| p.name == name) {
                        return Ok(());
                    }
                    Err(format!("flow \"{}\" has no probe named \"{name}\"{}; add probe(\"{name}\", at=[x, y, z]) to it, or give a point", f.name, near(name, f.probes.iter().map(|p| p.name.as_str()).collect())))
                }
                Some(v) if v.as_vec3().is_some() || v.as_frame().is_some() => Ok(()),
                v => Err(format!("at= is the name of a probe or a point [x, y, z], got {}", v.map_or("nothing".into(), |v| v.describe()))),
            },
            "max_speed" | "min_speed" => match a.get("in") {
                Some(v) if v.as_points3().is_none_or(|p| p.len() != 2) => Err(format!("in= is a box [[x0, y0, z0], [x1, y1, z1]], got {}", v.describe())),
                _ => Ok(()),
            },
            "temperature" | "max_temperature" => {
                if f.heat.is_empty() {
                    return Err(format!("flow \"{}\" has no heat(\"Part\", watts), so everything stays at {} C", f.name, fmt_num(f.ambient)));
                }
                let Some(name) = a.str("of") else { return Ok(()) };
                if f.probes.iter().any(|p| p.name == name) || self.built.part_index(name).is_some() {
                    return Ok(());
                }
                Err(format!("there is no part and no probe \"{name}\"{}", near(name, self.built.parts.iter().map(|p| p.name.as_str()).chain(f.probes.iter().map(|p| p.name.as_str())).collect())))
            }
            _ => {
                let name = a.str("part").unwrap_or("");
                if self.built.part_index(name).is_none() {
                    return Err(format!("there is no part \"{name}\"{}", near(name, self.built.parts.iter().map(|p| p.name.as_str()).collect())));
                }
                let Some(w) = f.wind else { return Err(format!("flow \"{}\" has no wind([x, y, z])", f.name)) };
                if let Some(up) = a.vec3("up").or((call.name == "lift").then_some([0.0, 0.0, 1.0])) {
                    if surface::length(square_to(up, w)) < 0.1 * surface::length(up).max(1e-300) {
                        return Err("up= points along the wind; lift is the force square to it".into());
                    }
                }
                Ok(())
            }
        }
    }

    /// The number, its band and where it was read.
    fn flow_value(&self, f: &Flow, job: &Job, s: &Solution, call: &HostCall<'_>) -> Result<(Vec<Num>, Vec<Mark>), String> {
        let a = call.args;
        let opening = |key: &str| -> Result<(&OpeningResult, Mark), String> {
            let name = a.str(key).unwrap_or("");
            let o = s.openings.iter().find(|o| o.name == name).ok_or_else(|| format!("nothing was measured at \"{name}\""))?;
            let at = f.openings.iter().find(|o| o.name == name).map_or([0.0; 3], |o| o.at.origin);
            Ok((o, Mark::new(at).labelled(name)))
        };
        let body = |name: &str| -> V3 { job.bodies.iter().find(|b| b.name == name).map_or([0.0; 3], |b| [0, 1, 2].map(|k| 0.5 * (b.lo[k] + b.hi[k]))) };
        let ok = |g: &Got| g.clone();
        Ok(match call.name {
            "flow_rate" => {
                let (o, m) = opening("opening")?;
                (vec![ah::rate(job, s, &ok(&o.rate)?)], vec![m])
            }
            "fan_pressure" => {
                let (o, m) = opening("fan")?;
                (vec![ah::pressure(job, s, &ok(o.rise.as_ref().ok_or("it is not a fan")?)?)], vec![m])
            }
            "pressure_drop" => {
                let ((x, m), (y, n)) = (opening("from")?, opening("to")?);
                (vec![ah::drop_between(job, s, &ok(&x.pressure)?, &ok(&y.pressure)?)], vec![m, n])
            }
            "speed" | "velocity" | "direction" => {
                let at = a.get("at").ok_or("at= is missing")?;
                let (speed, v, place) = match at.as_str() {
                    Some(name) => {
                        let p = s.probes.iter().find(|p| p.name == name).ok_or_else(|| format!("nothing was measured at \"{name}\""))?;
                        let place = Mark::new(f.probes.iter().find(|p| p.name == name).map_or([0.0; 3], |p| p.at)).labelled(name);
                        (if call.name == "speed" { Some(ah::speed(job, s, &ok(&p.speed)?)) } else { None }, if call.name == "speed" { None } else { Some(p.velocity.clone()?) }, place)
                    }
                    None => {
                        let p = at.as_vec3().or_else(|| at.as_frame().map(|x| x.origin)).ok_or("at= is a point")?;
                        let (v, jitter) = ah::at_point(s, p)?;
                        (Some(ah::field_speed(job, s, surface::length(v), jitter)), Some(ah::as_values(v, jitter)), Mark::new(p).labelled("this point"))
                    }
                };
                let nums = match call.name {
                    "speed" => vec![speed.ok_or("no speed")?],
                    "velocity" => ah::velocity(job, s, &v.ok_or("no velocity")?).to_vec(),
                    _ => ah::direction(job, s, &v.ok_or("no velocity")?)?.to_vec(),
                };
                (nums, vec![place])
            }
            "max_speed" | "min_speed" => {
                let within = a.get("in").and_then(|v| v.as_points3()).map(|p| ([0, 1, 2].map(|k| p[0][k].min(p[1][k])), [0, 1, 2].map(|k| p[0][k].max(p[1][k]))));
                let slowest = call.name == "min_speed";
                let (v, at, jitter) = ah::extreme(s, within, slowest)?;
                (vec![ah::field_speed(job, s, v, jitter)], vec![Mark::new(at).labelled(if slowest { "slowest air" } else { "fastest air" })])
            }
            "temperature" => {
                let name = a.str("of").unwrap_or("");
                if let Some(p) = s.probes.iter().find(|p| p.name == name) {
                    let v = ok(p.temperature.as_ref().ok_or("nothing is heated")?)?;
                    let at = f.probes.iter().find(|p| p.name == name).map_or([0.0; 3], |p| p.at);
                    (vec![ah::temperature(job, s, &v, None)?], vec![Mark::new(at).labelled(name)])
                } else {
                    let p = s.parts.iter().find(|p| p.name == name).ok_or_else(|| format!("\"{name}\" is not in the air of flow \"{}\"", f.name))?;
                    let v = ok(p.temperature.as_ref().ok_or_else(|| format!("\"{name}\" takes no heat in this flow(): {}", self.built.part_index(name).and_then(|i| self.conduction(i, name).err()).unwrap_or_default()))?)?;
                    (vec![ah::temperature(job, s, &v, Some(name))?], vec![Mark::on(body(name), name)])
                }
            }
            "max_temperature" => {
                let mut best: Option<(Num, &str)> = None;
                for p in s.parts.iter() {
                    let Some(t) = &p.temperature else { continue };
                    let n = ah::temperature(job, s, &ok(t)?, Some(&p.name))?;
                    let (low, high, class) = best.map_or((n.low, n.high, n.class), |b| (b.0.low.max(n.low), b.0.high.max(n.high), b.0.class.max(n.class)));
                    let (value, name) = best.filter(|b| b.0.value >= n.value).map_or((n.value, p.name.as_str()), |b| (b.0.value, b.1));
                    best = Some((Num { value, low, high, class }, name));
                }
                let (n, name) = best.ok_or("no part takes heat in this flow()")?;
                (vec![n], vec![Mark::on(body(name), name).labelled("hottest")])
            }
            _ => {
                let name = a.str("part").unwrap_or("");
                let p = s.parts.iter().find(|p| p.name == name).ok_or_else(|| format!("\"{name}\" is not in the air of flow \"{}\"", f.name))?;
                let force = p.force.clone()?;
                let wind = surface::unit(f.wind.ok_or("no wind")?);
                let nums = match call.name {
                    "drag" => vec![ah::force_along(job, s, name, &force, wind)?],
                    "lift" => vec![ah::force_along(job, s, name, &force, surface::unit(square_to(a.vec3("up").unwrap_or([0.0, 0.0, 1.0]), wind)))?],
                    _ => ah::force(job, s, name, &force)?.to_vec(),
                };
                (nums, vec![Mark::on(body(name), name)])
            }
        })
    }

    /// What a check's line says about the flow behind it: `(turbulent, grid 1.5 mm)`.
    pub(crate) fn flow_terms(&self, i: usize, class: Option<ah::Class>, func: &str) -> Vec<String> {
        let mut t = vec!["estimated".to_string()];
        t.extend(class.map(|c| c.name().to_string()));
        if let Ok(s) = self.flow(i - self.scene.loads.len()) {
            if s.typical {
                t.push("typical fan, not yours".into());
            }
            if func.ends_with("temperature") {
                if s.job.as_ref().is_some_and(|j| j.joined) {
                    t.push("parts joined perfectly".into());
                }
                t.push("no radiation".into());
            }
            if let Ok(r) = &*s.result {
                t.push(format!("grid {} mm", fmt_num(r.grid)));
            }
        }
        t
    }
}

/// The part of `v` that is square to `w`.
fn square_to(v: V3, w: V3) -> V3 {
    let d = surface::unit(w);
    let along: f64 = (0..3).map(|k| v[k] * d[k]).sum();
    [0, 1, 2].map(|k| v[k] - along * d[k])
}

/// A typical fan stands for the one that is bought: a tenth more doubt on everything it
/// drives (est.). A direction hardly depends on how strong the fan is.
fn typical(n: &Num, func: &str, ambient: f64) -> Num {
    let share = match func {
        "direction" => return *n,
        "temperature" | "max_temperature" => 0.1 * (n.value - ambient).abs(),
        // all components move with the whole speed, of which each is at most one
        "velocity" => 0.1 * n.value.abs().max(0.5 * (n.high - n.low)),
        _ => 0.1 * n.value.abs(),
    };
    let low = if matches!(func, "speed" | "max_speed" | "min_speed") { (n.low - share).max(0.0) } else { n.low - share };
    Num { low, high: n.high + share, ..*n }
}

fn between(least: f64, most: f64) -> String {
    let (a, b) = (about(least), about(most));
    if a == b { format!("about {a}") } else { format!("about {a} to {b}") }
}

/// `, step 4200 (at least 5700, at most 38000), drifting 4 %, 1 to 9 min more`
fn how_far(s: &Step) -> String {
    if s.rough {
        return format!(", a quick run at grid {} mm to start from, step {} of at most {}", fmt_num(s.grid), s.step, s.max_steps);
    }
    let left = |to: usize| if s.cells_per_second > 0.0 { to.saturating_sub(s.step) as f64 * s.cells as f64 / s.cells_per_second } else { 0.0 };
    let drift = if s.drift.is_finite() { format!("the averages drift by {:.1} % (done at {:.0} %)", 100.0 * s.drift, 100.0 * ah::TARGET) } else { "too early to average".to_string() };
    let more = if s.step < s.min_steps { format!("{} more", between(left(s.min_steps), left(s.max_steps))) } else { format!("at most {} more", about(left(s.max_steps))) };
    format!(", step {} (at least {}, at most {}): {drift}, {more}", s.step, s.min_steps, s.max_steps)
}

/// The functions that read a `flow()` setup.
pub fn is_flow_function(name: &str) -> bool {
    matches!(name, "flow_rate" | "fan_pressure" | "pressure_drop" | "speed" | "velocity" | "direction" | "max_speed" | "min_speed" | "temperature" | "max_temperature" | "drag" | "lift" | "air_force")
}

// ---------- for pictures ----------

/// Smoke lines of a solved flow, in assembly coordinates of `state`.
pub struct FlowLines {
    pub setup: String,
    /// Index into `Built::states`.
    pub state: usize,
    /// Points mm, speed m/s, and seconds since the seed along each line.
    pub lines: Vec<Polyline>,
    /// Slowest and fastest air on the lines, m/s.
    pub range: (f32, f32),
    /// `estimated, turbulent, grid 1.5 mm`
    pub note: String,
}

/// A plane of cells through a solved flow.
pub struct FlowSlice {
    pub setup: String,
    pub state: usize,
    pub slice: Slice,
    pub unit: &'static str,
    /// Smallest and largest value of the whole field, so that slices share one scale.
    pub range: (f32, f32),
    pub note: String,
}

fn solved<'a>(run: &'a crate::session::Run, setup: &str) -> Option<(&'a FlowSolve, &'a Job, &'a Solution, usize, String)> {
    let f = run.flows.iter().find(|f| f.name == setup)?;
    let (job, s) = (f.job.as_deref()?, f.result.as_ref().as_ref().ok()?);
    let state = run.built.state_index(&f.state)?;
    let mut note = format!("estimated, {}, grid {} mm", if s.turbulent { "turbulent" } else { "smooth flow" }, fmt_num(s.grid));
    if !s.settled {
        note.push_str(", not settled");
    }
    if ah::whole_run(job, s).is_some() {
        note.push_str(", do not trust its numbers");
    }
    Some((f, job, s, state, note))
}

/// The smoke lines stored with a solved flow: a wind-tunnel rake round the parts in a wind,
/// else lines through every opening and past warm parts. Never solves: `None` when the run has
/// no result for it.
pub fn flow_lines(run: &crate::session::Run, setup: &str) -> Option<FlowLines> {
    let (_, _, s, state, note) = solved(run, setup)?;
    let range = s.lines.iter().flat_map(|l| &l.speed).fold((f32::INFINITY, f32::NEG_INFINITY), |r, v| (r.0.min(*v), r.1.max(*v)));
    Some(FlowLines { setup: setup.into(), state, lines: s.lines.clone(), range, note })
}

/// The plane of cells square to `axis` (0, 1, 2) that holds `position` mm. `None` as for
/// [`flow_lines`], and for the temperature of a flow without heat.
pub fn flow_slice(run: &crate::session::Run, setup: &str, axis: usize, position: f64, what: Quantity) -> Option<FlowSlice> {
    let (_, _, s, state, note) = solved(run, setup)?;
    if axis > 2 || !position.is_finite() || what == Quantity::Temperature && s.field.temperature.is_empty() {
        return None;
    }
    let slice = s.field.slice(axis, position, what);
    let unit = match what {
        Quantity::MeanSpeed | Quantity::Speed => "m/s",
        Quantity::Pressure => "Pa",
        Quantity::Temperature => "C",
    };
    let mut range = (f32::INFINITY, f32::NEG_INFINITY);
    let mut see = |v: f32| {
        if v.is_finite() {
            range = (range.0.min(v), range.1.max(v));
        }
    };
    match what {
        Quantity::MeanSpeed => s.field.velocity.iter().for_each(|v| see((v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())),
        Quantity::Speed => s.field.speed.iter().for_each(|v| see(*v)),
        Quantity::Pressure => s.field.pressure.iter().for_each(|v| see(*v)),
        Quantity::Temperature => s.field.temperature.iter().for_each(|v| see(*v)),
    }
    Some(FlowSlice { setup: setup.into(), state, slice, unit, range, note })
}

/// Where the standard slices of a flow lie: `(axis, position)`, the most telling first. They go
/// through the first opening along its axis, else through the middle of the parts in the wind,
/// else through the first heated part.
pub fn flow_planes(run: &crate::session::Run, setup: &str) -> Vec<(usize, f64)> {
    let Some((_, job, _, _, _)) = solved(run, setup) else { return Vec::new() };
    let set = &job.setup;
    let mut middle = [0, 1, 2].map(|k| 0.5 * (set.lo[k] + set.hi[k]));
    let mut along = [0.0, 0.0, 1.0];
    if let Some(o) = set.openings.first() {
        along = o.axis;
        if let af::Region::Disc { centre, .. } | af::Region::Rect { centre, .. } = &o.region {
            middle = *centre;
        }
    } else if let (af::Faces::Wind(w), Some((lo, hi))) = (set.faces, job.target) {
        along = w;
        middle = [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
    } else if let Some((lo, hi)) = set.parts.iter().find(|p| p.watts > 0.0).and_then(|p| p.mesh.bounds()) {
        middle = [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k]));
    }
    let main = (0..3).max_by(|a, b| along[*a].abs().total_cmp(&along[*b].abs())).unwrap_or(2);
    // both planes that hold the axis, seen from the front first
    let mut planes: Vec<usize> = [1, 0, 2].into_iter().filter(|k| *k != main).collect();
    planes.push(main);
    planes.into_iter().map(|k| (k, middle[k])).collect()
}

/// Smoke lines as thin rods with a speed at every vertex, for pictures drawn as meshes.
pub fn lines_mesh(l: &FlowLines, radius: f64) -> (Mesh, Vec<f32>) {
    const SIDES: usize = 5;
    let (mut m, mut values) = (Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() }, Vec::new());
    for line in &l.lines {
        let p: Vec<V3> = line.points.iter().map(|p| p.map(|x| x as f64)).collect();
        if p.len() < 2 {
            continue;
        }
        let first = m.verts.len() as u32;
        for i in 0..p.len() {
            let (a, b) = (p[i.saturating_sub(1)], p[(i + 1).min(p.len() - 1)]);
            let (x, y) = ah::beside(surface::unit([0, 1, 2].map(|k| b[k] - a[k])));
            for s in 0..SIDES {
                let t = std::f64::consts::TAU * s as f64 / SIDES as f64;
                m.verts.push([0, 1, 2].map(|k| p[i][k] + radius * (t.cos() * x[k] + t.sin() * y[k])));
                values.push(line.speed[i]);
            }
        }
        let n = SIDES as u32;
        for i in 0..p.len() as u32 - 1 {
            for s in 0..n {
                let (a, b) = (first + i * n + s, first + i * n + (s + 1) % n);
                m.tris.extend([[a, b, a + n], [b, b + n, a + n]]);
            }
        }
    }
    m.src = vec![0; m.tris.len()];
    (m, values)
}

/// A slice as a sheet seen from both sides, with a value at every corner; walls are left out.
pub fn slice_mesh(f: &FlowSlice) -> (Mesh, Vec<f32>) {
    let s = &f.slice;
    let (a, b) = ah::viz::other_axes(s.axis);
    let across = s.n[0] + 1;
    let mut sums = vec![(0.0f64, 0u32); across * (s.n[1] + 1)];
    let corners = |i: usize, j: usize| [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)].map(|(x, y)| x + y * across);
    let shown = |i: usize, j: usize| s.values[i + s.n[0] * j].is_finite() && s.solid[i + s.n[0] * j] == 0;
    let cells: Vec<(usize, usize)> = (0..s.n[1]).flat_map(|j| (0..s.n[0]).map(move |i| (i, j))).filter(|c| shown(c.0, c.1)).collect();
    for (i, j) in &cells {
        for c in corners(*i, *j) {
            sums[c].0 += s.values[i + s.n[0] * j] as f64;
            sums[c].1 += 1;
        }
    }
    let mut place = vec![u32::MAX; sums.len()];
    let (mut m, mut values) = (Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() }, Vec::new());
    for (i, j) in &cells {
        let q = corners(*i, *j).map(|c| {
            if place[c] == u32::MAX {
                place[c] = m.verts.len() as u32;
                let mut p = [0.0; 3];
                p[s.axis] = s.position;
                p[a] = s.origin[0] + (c % across) as f64 * s.dx;
                p[b] = s.origin[1] + (c / across) as f64 * s.dx;
                m.verts.push(p);
                values.push((sums[c].0 / sums[c].1 as f64) as f32);
            }
            place[c]
        });
        m.tris.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]], [q[0], q[2], q[1]], [q[0], q[3], q[2]]]);
    }
    m.src = vec![0; m.tris.len()];
    (m, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Solution {
        let v = |x: f64| Val { value: x, band: 0.1 * x, sem: 0.01, swing: 0.02, class: ah::Class::Turbulent };
        let field = ah::Field { n: [2, 1, 1], origin: [0.0, -1.0, 2.0], dx: 0.5, velocity: vec![[1.0, 0.0, -2.0], [0.0; 3]], mean_samples: 3, speed: vec![2.5, 7.0], pressure: vec![1.0, -3.0], temperature: vec![], blocked: vec![1, 0] };
        Solution {
            grid: 0.5,
            cells: 2,
            air_cells: 1,
            steps: 900,
            settled: true,
            turbulent: true,
            reynolds: 5e3,
            across: 12.0,
            passage: f64::INFINITY,
            peak: 7.0,
            squeeze: 0.01,
            openings: vec![OpeningResult { name: "fan".into(), rate: Ok(v(4.0)), pressure: Err("why".into()), rise: Some(Ok(v(20.0))) }],
            probes: vec![ProbeResult { name: "p".into(), velocity: Ok([v(1.0), v(2.0), v(3.0)]), speed: Ok(v(4.0)), temperature: None }],
            parts: vec![PartResult { name: "Duct".into(), force: Err("no".into()), temperature: Some(Ok(v(40.0))) }],
            field,
            lines: vec![Polyline { points: vec![[0.0; 3], [1.0; 3]], speed: vec![1.0, 2.0], time: vec![0.0, 0.1] }],
            ran_on: Some(RanOn::Processor),
            fell_back: Some("no graphics processor on this computer".into()),
        }
    }

    #[test]
    fn where_it_runs_is_no_part_of_the_key() {
        let mut o = af::Options::default();
        let words = option_words(&o);
        assert!(words.starts_with("Options { threads: 0") && words.ends_with(" }") && !words.contains("gpu"), "{words}");
        (o.gpu, o.gpu_fail) = (ah::Gpu::Off, Some(ah::GpuFail::MidRun(3)));
        assert_eq!(option_words(&o), words);
        // every other option is in it
        let fields = |t: &str| t.matches(": ").count();
        assert_eq!(fields(&format!("{o:?}")), fields(&words) + 2);
    }

    #[test]
    fn a_file_from_before_the_graphics_processor_still_reads() {
        let mut s = sample();
        (s.ran_on, s.fell_back) = (None, None);
        let new = write_result(&Ok(s.clone()));
        // the two last words: which path, and the length of the reason
        let mut old = new[..new.len() - 16 - 16].to_vec();
        let sum = Hash::of(&old);
        old.extend_from_slice(&sum.to_le_bytes());
        assert_eq!(read_result(&old), Some(Ok(s)));
    }

    #[test]
    fn a_flow_survives_the_file_bit_for_bit() {
        for r in [Ok(sample()), Err(Unsolved::new("unstable", "it broke"))] {
            let bytes = write_result(&r);
            assert_eq!(read_result(&bytes), Some(r));
            let mut broken = bytes.clone();
            broken[30] ^= 1;
            assert_eq!(read_result(&broken), None, "a damaged file is not read");
            assert_eq!(read_result(&bytes[..bytes.len() - 5]), None);
        }
        assert_eq!(read_result(b""), None);
    }

    #[test]
    fn a_chosen_grid_is_a_round_number_that_is_not_larger() {
        for (g, want) in [(1.63, 1.5), (0.099, 0.09), (2.0, 2.0), (3.74, 3.5), (0.3, 0.3), (12.4, 12.0)] {
            assert_eq!(round_down(g), want, "{g}");
        }
    }

    #[test]
    fn a_plug_is_a_closed_solid_behind_its_opening() {
        for patch in [Patch::Disc { d: 20.0, hub: 0.0 }, Patch::Rect { size: [20.0, 10.0] }] {
            let at = reopenscad_lang::Frame { origin: [5.0, 0.0, 0.0], ..reopenscad_lang::Frame::IDENTITY };
            let o = reopenscad_lang::Opening { name: "x".into(), at, patch, kind: OpeningKind::Outlet, span: Span::NONE };
            let m = plug(&o, 1.0);
            let want = match patch { Patch::Disc { .. } => 346.0 * 2.5, _ => 21.0 * 11.0 * 2.5 };
            assert!((m.volume() - want).abs() < 0.01 * want, "{} {want}", m.volume());
            assert_eq!(m.bounds().unwrap().1[2], -0.5);
        }
    }

    #[test]
    fn lift_is_square_to_the_wind() {
        let up = square_to([0.0, 0.0, 1.0], [0.0, 5.0, 5.0]);
        assert!((up[1] + 0.5).abs() < 1e-12 && (up[2] - 0.5).abs() < 1e-12, "{up:?}");
    }
}
