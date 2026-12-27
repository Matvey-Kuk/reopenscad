//! The solve stage: every `loads()` setup of a design is turned into a job for the engine,
//! solved once (or read from `.cache/solves`), and the checks read numbers out of the result.
//!
//! A result is an estimate with a band. A check passes only when its condition is proved for
//! every number within the bands it read, and fails only when it holds for none of them
//! (`Scene::prove_check`, interval arithmetic); otherwise its setup is solved once more on a
//! finer grid, and if that does not settle it the answer is unknown.

use crate::build::{xform, Built};
use crate::host::{EngineHost, Recording};
use crate::json::Json;
use crate::report;
use crate::session::{lang_failure, Failure};
/// Pictures of airflow, beside [`field`].
pub use crate::flowing::{flow_lines, flow_planes, flow_slice, FlowLines, FlowSlice};
use crate::structure_host::{engine, movement_band, sharp_corner, stress_band, Banded, Control, Engine, Hold, Job, Place, Push, Reaction, Solution, Step, Unsolved, BYTES_PER_CELL, V3};
use crate::surface;
use reopenscad_analysis::MeshIndex;
use reopenscad_geom::Mesh;
use reopenscad_lang::{fmt_between, fmt_num, Check, CheckOutcome, CheckStatus, Diagnostic, ErrorKind, Host, HostCall, HostReply, LoadKind, Loads, Mark, Scene, Span, SupportKind, Value, Where};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Most solid cells a grid may have when the tool chooses it.
const CELLS: usize = 2_000_000;
/// Memory a solve may need without `--big`.
pub(crate) const MEMORY: f64 = 4.0 * 1024.0 * 1024.0 * 1024.0;
/// Seconds one setup may take unless `--solve-limit` says otherwise.
pub const LIMIT: f64 = 600.0;
/// Points on the surface whose movement is kept with a result.
const POINTS: usize = 20_000;
/// The store is trimmed to this size.
pub(crate) const STORE_BYTES: u64 = 512 << 20;
/// Results of another engine version are removed when nobody has used them for this long.
const STALE: Duration = Duration::from_secs(14 * 24 * 3600);
/// Results kept in memory; the store on disk has the others.
const KEPT: usize = 128;
/// Lock files. They are shared by all keys and never deleted: a lock on a file that another
/// process has removed would hold nobody back.
const LOCKS: u128 = 64;
/// How near a point must be to the surface to be on it, mm.
const ON_SURFACE: f64 = 0.05;

#[derive(Clone, Debug)]
pub struct SolveOptions {
    /// False: use stored results only, the rest is unknown.
    pub run: bool,
    /// Seconds one setup may take.
    pub limit: f64,
    /// The limit was asked for: then it is the time of a whole lighten() too.
    pub limited: bool,
    /// Allow a solve that needs more than 4 GiB.
    pub big: bool,
    /// Solve only the simulations with these names; empty: all of them. The others use stored
    /// results.
    pub only: Vec<String>,
    /// Solve only what shapes parts. Strength and airflow use stored results.
    pub shapes: Option<Shapes>,
    /// Airflow on the graphics processor (`--gpu`), or not (`--no-gpu`).
    pub gpu: Option<bool>,
}

#[derive(Clone, Debug)]
pub enum Shapes {
    /// Every lightening that replaces its part, and the suggested shapes with these names.
    Made(Vec<String>),
    /// The suggested ones too.
    All,
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions { run: false, limit: LIMIT, limited: false, big: false, only: Vec::new(), shapes: None, gpu: None }
    }
}

impl SolveOptions {
    pub fn on() -> SolveOptions {
        SolveOptions { run: true, ..SolveOptions::default() }
    }

    /// True if this simulation may be solved now.
    pub fn may(&self, name: &str) -> bool {
        self.run && (self.only.is_empty() || self.only.iter().any(|n| n == name))
    }

    /// The same for a flow(): one with manual=true has to be asked for by name.
    pub fn may_flow(&self, f: &reopenscad_lang::Flow) -> bool {
        self.may(&f.name) && (!f.manual || !self.only.is_empty())
    }

    /// True if this simulation was left out by name: `--only` named others.
    fn left_out(&self, name: &str) -> bool {
        !self.only.is_empty() && !self.only.iter().any(|n| n == name)
    }

    /// The first name in `only` that the design has no simulation for, and the names it has.
    pub fn unknown(&self, scene: &Scene) -> Option<(&str, Vec<String>)> {
        let have: Vec<String> = scene.loads.iter().map(|l| &l.name).chain(scene.flows.iter().map(|f| &f.name)).chain(scene.lightens.iter().map(|l| &l.name)).cloned().collect();
        self.only.iter().find(|n| !have.contains(n)).map(|n| (n.as_str(), have))
    }

    /// `only` with what those simulations need: the lightening of a loaded part (for a flow, of
    /// every part). A lightening alone comes without the strength of its result: that is slower
    /// than the lightening, and of no use while its settings are tried.
    pub fn with_needs(&self, scene: &Scene) -> SolveOptions {
        let mut all = self.clone();
        if let Some(shapes) = &self.shapes {
            let wanted = |part: &String| match shapes {
                Shapes::All => true,
                Shapes::Made(named) => named.contains(part),
            };
            all.only = scene.lightens.iter().filter(|l| !(l.suggest || l.over.is_some()) || wanted(&l.part)).map(|l| l.name.clone()).collect();
            all.run &= !all.only.is_empty();
            return all;
        }
        if self.only.is_empty() {
            return all;
        }
        let flows = scene.flows.iter().any(|f| self.only.contains(&f.name));
        for l in &scene.lightens {
            let loaded = scene.loads.iter().any(|s| s.part == l.part && self.only.contains(&s.name));
            if self.only.contains(&l.name) || (!l.suggest && (flows || loaded)) {
                all.only.push(l.name.clone());
            }
        }
        all
    }
}

// ---------- the store ----------

type Outcome = Arc<Result<Solution, Unsolved>>;

/// Results on disk, one file each, read when asked for. The latest ones stay in memory.
pub struct Store {
    pub engine: Box<dyn Engine>,
    pub(crate) dir: Option<PathBuf>,
    /// Newest last.
    mem: Mutex<VecDeque<(u128, Outcome)>>,
    /// One solve at a time in this process, however many runs share the session.
    gate: Mutex<()>,
    /// Results of `flow()` setups. They share the gate and the locks: both engines use every
    /// core.
    pub flows: crate::flowing::Store,
    /// Results of `lighten()` statements; the same gate and locks again.
    pub lightened: crate::lightening::Store,
}

const MAGIC: &[u8; 8] = b"RSCSOLV3";

pub(crate) struct Writer(pub Vec<u8>);
impl Writer {
    pub fn num(&mut self, x: f64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    pub fn nums(&mut self, v: &[f64]) {
        v.iter().for_each(|x| self.num(*x));
    }
    pub fn int(&mut self, n: usize) {
        self.0.extend_from_slice(&(n as u64).to_le_bytes());
    }
    pub fn text(&mut self, s: &str) {
        self.int(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
}
pub(crate) struct Reader<'a>(pub &'a [u8]);
impl Reader<'_> {
    pub fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (a, b) = self.0.split_at_checked(N)?;
        self.0 = b;
        a.try_into().ok()
    }
    pub fn num(&mut self) -> Option<f64> {
        self.take().map(f64::from_le_bytes)
    }
    pub fn vec(&mut self) -> Option<V3> {
        Some([self.num()?, self.num()?, self.num()?])
    }
    pub fn int(&mut self) -> Option<usize> {
        self.take().map(|b| u64::from_le_bytes(b) as usize)
    }
    pub fn text(&mut self) -> Option<String> {
        let n = self.int()?;
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        String::from_utf8(a.to_vec()).ok()
    }
    pub fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let n = self.int()?;
        // each entry is at least one byte: a broken length cannot ask for all memory
        if n > self.0.len() {
            return None;
        }
        (0..n).map(|_| f(self)).collect()
    }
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
            w.nums(&[s.grid, s.coarse_grid]);
            for n in [s.cells, s.iterations, s.rounds, s.memory] {
                w.int(n);
            }
            for b in [&s.safety, &s.deflection] {
                w.nums(&[b.value, b.low, b.high]);
            }
            w.text(&s.mode);
            w.nums(&s.safety_at);
            w.int(s.sharp as usize);
            w.nums(&s.deflection_at);
            w.int(s.reactions.len());
            for r in &s.reactions {
                w.text(&r.name);
                w.nums(&r.force);
                w.nums(&r.coarse);
                w.nums(&r.at);
            }
            for m in [&s.moves, &s.coarse_moves] {
                w.int(m.len());
                m.iter().flatten().for_each(|x| w.0.extend_from_slice(&x.to_le_bytes()));
            }
            for m in [&s.stress, &s.coarse_stress, &s.usage] {
                w.int(m.len());
                m.iter().for_each(|x| w.0.extend_from_slice(&x.to_le_bytes()));
            }
            w.nums(&[s.peak, s.coarse_peak]);
            w.nums(&s.coarse_safety_at);
            for l in [&s.notes, &s.warnings] {
                w.int(l.len());
                l.iter().for_each(|t| w.text(t));
            }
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
    let band = |r: &mut Reader| Some(Banded { value: r.num()?, low: r.num()?, high: r.num()? });
    let moves = |r: &mut Reader| r.list(|r| Some([f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?), f32::from_le_bytes(r.take()?)]));
    let singles = |r: &mut Reader| r.list(|r| r.take().map(f32::from_le_bytes));
    Some(Ok(Solution {
        grid: r.num()?,
        coarse_grid: r.num()?,
        cells: r.int()?,
        iterations: r.int()?,
        rounds: r.int()?,
        memory: r.int()?,
        safety: band(&mut r)?,
        deflection: band(&mut r)?,
        mode: r.text()?,
        safety_at: r.vec()?,
        sharp: r.int()? != 0,
        deflection_at: r.vec()?,
        reactions: r.list(|r| Some(Reaction { name: r.text()?, force: r.vec()?, coarse: r.vec()?, at: r.vec()? }))?,
        moves: moves(&mut r)?,
        coarse_moves: moves(&mut r)?,
        stress: singles(&mut r)?,
        coarse_stress: singles(&mut r)?,
        usage: singles(&mut r)?,
        peak: r.num()?,
        coarse_peak: r.num()?,
        coarse_safety_at: r.vec()?,
        notes: r.list(|r| r.text())?,
        warnings: r.list(|r| r.text())?,
    }))
}

/// Two 64-bit streams over the bytes: a content hash for keys and file checks.
pub(crate) struct Hash(u64, u64);
impl Hash {
    pub fn new() -> Hash {
        Hash(0xcbf2_9ce4_8422_2325, 0x9e37_79b9_7f4a_7c15)
    }
    pub fn word(&mut self, w: u64) {
        self.0 = (self.0 ^ w).wrapping_mul(0x0000_0100_0000_01b3).rotate_left(29);
        self.1 = (self.1.rotate_left(23) ^ w).wrapping_mul(0xff51_afd7_ed55_8ccd);
        self.1 ^= self.1 >> 32;
    }
    pub fn bytes(&mut self, b: &[u8]) {
        self.word(b.len() as u64);
        for c in b.chunks(8) {
            let mut w = [0; 8];
            w[..c.len()].copy_from_slice(c);
            self.word(u64::from_le_bytes(w));
        }
    }
    pub fn nums(&mut self, v: &[f64]) {
        v.iter().for_each(|x| self.word(x.to_bits()));
    }
    pub fn mesh(&mut self, m: &Mesh) {
        self.word(m.verts.len() as u64);
        m.verts.iter().for_each(|v| self.nums(v));
        self.word(m.tris.len() as u64);
        m.tris.iter().for_each(|t| t.iter().for_each(|i| self.word(*i as u64)));
    }
    fn place(&mut self, p: &Place) {
        match p {
            Place::Box { lo, hi } => {
                self.word(1);
                self.nums(lo);
                self.nums(hi);
            }
            Place::On(m) => {
                self.word(2);
                self.mesh(m);
            }
            Place::Near { points, r } => {
                self.word(3);
                self.nums(&[*r, points.len() as f64]);
                points.iter().for_each(|p| self.nums(p));
            }
        }
    }
    pub fn finish(&self) -> u128 {
        ((self.0 as u128) << 64) | self.1 as u128
    }
    pub fn of(b: &[u8]) -> u128 {
        let mut h = Hash::new();
        h.bytes(b);
        h.finish()
    }
}

/// Everything the answer depends on.
fn key(engine: &dyn Engine, job: &Job, budget: usize) -> u128 {
    key_for(&engine.id(), job, budget)
}

fn key_for(engine: &str, job: &Job, budget: usize) -> u128 {
    let mut h = Hash::new();
    h.bytes(engine.as_bytes());
    h.nums(&[job.grid.unwrap_or(0.0), budget as f64, POINTS as f64]);
    h.mesh(&job.mesh);
    h.nums(&job.build_z);
    // every number in effect; which of them the design gave does not matter
    let mut m = job.material.clone();
    m.overridden.clear();
    // the name is only told in messages: a suggested shape is the one that would replace the part
    let named = job.part.strip_suffix(&reopenscad_lang::suggested("")).unwrap_or(&job.part);
    h.bytes(format!("{m:?} {:?} {named}", job.lasting).as_bytes());
    for (name, hold) in &job.holds {
        h.bytes(name.as_bytes());
        match hold {
            Hold::Fix(p) => {
                h.word(11);
                h.place(p);
            }
            Hold::Rest(p) => {
                h.word(12);
                h.place(p);
            }
            Hold::Seat { at, out, head, d } => {
                h.word(13);
                h.nums(at);
                h.nums(out);
                h.nums(&[*head, *d]);
            }
        }
    }
    for (name, load) in &job.loads {
        h.bytes(name.as_bytes());
        match load {
            Push::Force(p, f) => {
                h.word(21);
                h.place(p);
                h.nums(f);
            }
            Push::Gravity => {
                h.word(22);
                h.nums(&[reopenscad_lang::GRAVITY]);
            }
            Push::Pressure(p, mpa) => {
                h.word(23);
                h.place(p);
                h.nums(&[*mpa]);
            }
            Push::Torque(p, m) => {
                h.word(24);
                h.place(p);
                h.nums(m);
            }
        }
    }
    h.finish()
}

/// Tidies `root`, which holds one directory of results per engine version; `mine` is the one
/// in use. Another version of the program may be at work here: its results stay until nobody
/// has opened them for a while. Opening is noted in a file.
pub(crate) fn tidy(root: &Path, mine: &Path) {
    let age = |p: &Path| std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).unwrap_or(Duration::ZERO);
    if mine.is_dir() {
        let _ = std::fs::write(mine.join("used"), b"");
    }
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let p = e.path();
        if p != *mine && age(&p).min(age(&p.join("used"))) > STALE {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    // files that a killed run left half written
    for e in std::fs::read_dir(mine).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.starts_with("tmp")) && age(&p) > Duration::from_secs(3600) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Removes the oldest results until the directory holds at most `most` bytes.
pub(crate) fn trim(dir: &Path, ext: &str, most: u64) {
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == ext))
        .filter_map(|e| e.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len(), e.path()))))
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, size, path) in files {
        if total <= most {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= size;
        }
    }
}

impl Store {
    /// `design_dir`: where the design is; `None` keeps results in memory only.
    pub fn new(design_dir: Option<&Path>) -> Store {
        let engine = engine();
        let dir = design_dir.map(|d| {
            let root = d.join(".cache").join("solves");
            let mine = root.join(format!("{:016x}", Hash::of(engine.id().as_bytes()) as u64));
            tidy(&root, &mine);
            mine
        });
        Store { engine, dir, mem: Mutex::new(VecDeque::new()), gate: Mutex::new(()), flows: crate::flowing::Store::new(design_dir), lightened: crate::lightening::Store::new(design_dir) }
    }

    fn path(&self, key: u128, ext: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{key:032x}.{ext}")))
    }

    fn load(&self, key: u128) -> Option<Outcome> {
        if let Some(hit) = self.mem.lock().unwrap().iter().find(|e| e.0 == key) {
            return Some(hit.1.clone());
        }
        let found = Arc::new(read_result(&std::fs::read(self.path(key, "solve")?).ok()?)?);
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
        if let Some(path) = self.path(key, "solve") {
            let part = path.with_extension(format!("tmp{}", std::process::id()));
            let _ = path.parent().map(std::fs::create_dir_all);
            if std::fs::write(&part, write_result(&r)).and_then(|_| std::fs::rename(&part, &path)).is_err() {
                let _ = std::fs::remove_file(&part);
            }
        }
        self.keep(key, r);
        if let Some(d) = &self.dir {
            trim(d, "solve", STORE_BYTES);
        }
    }

    /// Waits until no other process solves this key, or `stop` says to give up. The lock ends
    /// with the process that holds it, so a killed run blocks nobody.
    pub(crate) fn lock(&self, key: u128, stop: &dyn Fn() -> bool, what: &str, waits: &dyn Fn()) -> Result<Option<std::fs::File>, Stopped> {
        let Some(root) = self.dir.as_ref().and_then(|d| Some(d.parent()?.with_file_name("solve-locks"))) else { return Ok(None) };
        let open = || {
            std::fs::create_dir_all(&root).ok()?;
            std::fs::OpenOptions::new().create(true).append(true).open(root.join(format!("{:02x}", key % LOCKS))).ok()
        };
        // a directory that cannot be written has no store to protect either
        let Some(file) = open() else { return Ok(None) };
        let mut said = false;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Some(file)),
                Err(std::fs::TryLockError::WouldBlock) => {
                    if stop() {
                        return Err(Stopped);
                    }
                    waits();
                    if !said {
                        eprintln!("solve  {what}: another process is solving; waiting for it");
                        said = true;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => return Ok(None),
            }
        }
    }

    /// The same between the runs of this process.
    pub(crate) fn gate(&self, stop: &dyn Fn() -> bool) -> Result<std::sync::MutexGuard<'_, ()>, Stopped> {
        loop {
            match self.gate.try_lock() {
                Ok(g) => return Ok(g),
                // a solve that panicked has stored nothing
                Err(std::sync::TryLockError::Poisoned(p)) => return Ok(p.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) if stop() => return Err(Stopped),
                Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

/// The way a pressure pushes on the whole: against the mean normal of the surface it acts on.
fn pushes_towards(mesh: &Mesh, place: &Place, mpa: f64) -> V3 {
    let inside = |p: V3| match place {
        Place::Box { lo, hi } => (0..3).all(|k| p[k] >= lo[k] - 1e-6 && p[k] <= hi[k] + 1e-6),
        Place::Near { points, r } => points.iter().any(|q| surface::distance(p, *q) <= *r),
        // its direction would take a contact search; the arrows then show no direction
        Place::On(_) => false,
    };
    let (mut sum, mut all) = ([0.0; 3], 0.0);
    for i in 0..mesh.tris.len() {
        let [a, b, c] = mesh.tri(i);
        if !inside([0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0)) {
            continue;
        }
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        all += surface::length(n);
        (0..3).for_each(|k| sum[k] -= n[k] * mpa.signum());
    }
    if surface::length(sum) < 0.05 * all || all == 0.0 { [0.0; 3] } else { surface::unit(sum) }
}

/// The time limit or a cancel ended the wait.
pub(crate) struct Stopped;

// ---------- one setup ----------

/// One setup with its result: an entry of `solves` in the JSON report.
pub struct Solve {
    pub name: String,
    pub part: String,
    pub lasting: &'static str,
    /// The arrangement of parts it was solved in.
    pub state: String,
    /// Numbers of the material that the design gave itself; `None` when it is not from the
    /// table at all.
    given: Option<Vec<String>>,
    /// Layers matter, and the part does not say how it is printed.
    pub no_print: bool,
    pub printed: bool,
    pub result: Outcome,
    /// Seconds spent solving in this run.
    pub seconds: f64,
    /// True when nothing had to be solved in this run.
    pub cached: bool,
    /// True when a close call made the tool solve it again on a finer grid.
    pub refined: bool,
    /// The governing place is at an inner corner that is not rounded: its stress has no
    /// limit, it grows with every finer grid.
    pub sharp: bool,
    /// The part's surface, cut small, where the setup's state puts it. The numbers per point
    /// in `result` belong to its vertices.
    skin: Arc<Mesh>,
    /// `skin` ready to be asked for the nearest place; made when first asked.
    index: OnceLock<MeshIndex>,
    /// Where each support holds the part.
    pub(crate) centres: Arc<Vec<(String, V3)>>,
    /// Patch centre and applied force, in assembly coordinates.
    pub(crate) forces: Vec<(V3, V3)>,
    /// The screw heads: the middle of each, out of the part, the head's size, and whether
    /// something stands behind the part (`into=`).
    seats: Vec<Seat>,
    /// Set when it is not simulated.
    pub(crate) missing: Option<Missing>,
    /// Everything that pulls on the part, for pictures.
    pub(crate) applied: Vec<Applied>,
    pub location: String,
}

#[derive(Clone, Copy, Debug)]
struct Seat {
    at: V3,
    out: V3,
    head: f64,
    backed: bool,
}

impl Seat {
    /// Is a place beside the head: no more than half a head beyond its rim, and not deep below.
    fn beside(&self, p: V3) -> bool {
        let out = surface::unit(self.out);
        let v = [0, 1, 2].map(|k| p[k] - self.at[k]);
        let up: f64 = (0..3).map(|k| v[k] * out[k]).sum();
        let across = (0..3).map(|k| (v[k] - up * out[k]).powi(2)).sum::<f64>().sqrt();
        across < self.head && up.abs() < self.head / 2.0
    }
}

/// What usually helps at the weakest place, told from the way it fails and what is beside it.
/// `None` when the line itself says it (a sharp inner corner).
fn what_helps(mode: &str, beside_screw: bool, sharp: bool) -> Option<&'static str> {
    Some(match mode {
        "screw seat" => "under a screw head: a washer (a larger head=), or more walls or infill",
        _ if sharp => return None,
        _ if beside_screw => "at the surface next to a screw head: a washer (a larger head=) or more walls help more than a thicker plate",
        "between layers" => "the layers come apart there: a print= that lays them along the pull, or a thicker section at that place",
        "along layers" => "the plastic tears along its layers there: a section that is deeper in the direction it bends, a larger radius, or more walls",
        "crushing" => "pressed together across the layers: spread the force over more surface, or more walls or infill",
        "yield" => "the material gives there: a deeper section, or a stronger material",
        _ => return None,
    })
}

/// One load of a setup, in assembly coordinates.
#[derive(Clone)]
pub(crate) struct Applied {
    /// `force`, `pressure`, `torque`, `gravity`.
    pub kind: &'static str,
    /// The middle of the surface it acts on; of the part, for its own weight.
    pub at: V3,
    /// N, or N mm for a torque. For a pressure the direction it pushes in, as a unit vector,
    /// zero when it pushes in all directions alike.
    pub vector: V3,
    /// MPa.
    pub pressure: Option<f64>,
}

/// The state of a setup's stored result, when there is none for the design as it is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Missing {
    Never,
    /// There was one for another shape, load or setting.
    Changed(Option<f64>),
    /// There was one from another version of the solver.
    Version(Option<f64>),
}

impl Solve {
    /// True when the only thing missing is the solve itself.
    pub fn not_simulated(&self) -> bool {
        self.result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved")
    }

    pub(crate) fn is_calibrated(&self) -> bool {
        self.calibrated("safety") && self.calibrated("deflection")
    }

    pub fn factor(&self, run: &crate::session::Run) -> f64 {
        run.checks.iter().filter_map(|c| c.solver.as_ref()).filter(|n| n.setup == self.name)
            .filter_map(|n| n.factor).reduce(f64::max).unwrap_or(run.scene.safety)
    }

    pub fn has_stress(&self) -> bool {
        self.result.as_ref().as_ref().is_ok_and(|s| stress_peak(&self.skin, s).is_some())
    }

    /// `sustained, grid 0.5 mm`
    fn terms(&self) -> String {
        match &*self.result {
            Ok(s) => format!("{}, grid {} mm", self.lasting, fmt_num(s.grid)),
            Err(_) => self.lasting.to_string(),
        }
    }

    /// Does the number this function gives rest on values the design measured itself? The
    /// strengths decide the safety, the stiffness every movement and, weakly, the stress.
    pub fn calibrated(&self, func: &str) -> bool {
        let need: &[&str] = match func {
            "safety" => &["S", "S_z"],
            _ => &["E", "E_z"],
        };
        let need = if self.printed { need } else { &need[..1] };
        self.given.as_ref().map_or(true, |g| need.iter().all(|n| g.iter().any(|x| x == n)))
    }

    /// The nearest place on the surface: its distance from `p`, and the numbers `list` holds
    /// for the vertices, interpolated within the one triangle it lies in. The other side of a
    /// slot is another triangle, so it never mixes in. NaN where a corner has no number.
    fn read<const N: usize>(&self, p: V3, list: &dyn Fn(usize) -> [f32; N]) -> Option<(f64, [f64; N])> {
        let near = self.index.get_or_init(|| MeshIndex::new(&self.skin)).nearest(p)?;
        let t = self.skin.tris[near.tri as usize];
        let w = surface::shares(&t.map(|i| self.skin.verts[i as usize]), near.point);
        let mut out = [0.0; N];
        for (i, w) in t.iter().zip(w) {
            // a corner that has no share has no say either
            if w > 1e-9 {
                let v = list(*i as usize);
                (0..N).for_each(|k| out[k] += w * v[k] as f64);
            }
        }
        Some((near.distance, out))
    }

    /// The movement at the surface nearest to `p` on the finer and on the coarser grid.
    fn moved(&self, s: &Solution, p: V3) -> Option<(f64, V3, V3)> {
        let (far, u) = self.read(p, &|i| s.moves[i])?;
        let (_, v) = self.read(p, &|i| s.coarse_moves[i])?;
        (!u[0].is_nan() && !v[0].is_nan()).then_some((far, u, v))
    }
}

/// A band round a vector: one per component.
#[derive(Clone, Debug, Default)]
pub(crate) struct Reading {
    pub key: String,
    pub func: &'static str,
    /// Counted through all setups: the loads first, then the flows.
    pub setup: usize,
    /// Empty when there is no answer.
    pub value: Vec<f64>,
    pub low: Vec<f64>,
    pub high: Vec<f64>,
    /// The governing place, for strength and stress.
    pub at: Option<V3>,
    /// How far a number of a flow can be trusted.
    pub class: Option<crate::airflow_host::Class>,
    /// Why a flow has no answer to this one call.
    pub why: Option<String>,
}

/// How an evaluation wants the readings answered.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Trial {
    /// With the whole band instead of the value.
    pub ranges: bool,
    /// As if this setup's safety were this number, solved or not.
    safety: Option<(usize, f64)>,
    /// As if the safety of every other setup were this number.
    others: Option<f64>,
}

impl Trial {
    /// The measured values, with their places.
    pub fn plain(&self) -> bool {
        !self.ranges && self.safety.is_none() && self.others.is_none()
    }
}

/// What a check's line says about the solve behind it.
#[derive(Clone, Debug)]
pub struct SolverNote {
    pub setup: String,
    pub function: &'static str,
    /// One number, or one per component.
    pub value: Vec<f64>,
    pub low: Vec<f64>,
    pub high: Vec<f64>,
    /// The value with its band: `2.8 ± 0.3`.
    pub shown: String,
    /// The strength over stress that was asked for.
    pub factor: Option<f64>,
    pub lasting: &'static str,
    pub mode: Option<String>,
    pub grid: f64,
    pub calibrated: bool,
    /// ` (factor 2, sustained, grid 0.5 mm), along layers`
    pub text: String,
    /// What kind of place the weakest one is and what usually helps there.
    pub helps: Option<&'static str>,
}

/// A check with its answer.
pub struct Judged {
    pub outcome: CheckOutcome,
    pub note: Option<SolverNote>,
    pub parts: Vec<String>,
    /// The measurements it asked for.
    pub calls: Vec<&'static str>,
    pub seconds: f64,
    /// The state the measurements were read in.
    pub state: String,
    /// Setups it read, by index.
    pub(crate) read: Vec<usize>,
    undecided: bool,
}


pub struct Solver<'a> {
    pub(crate) scene: &'a Scene,
    pub(crate) built: &'a Built,
    pub(crate) store: &'a Store,
    pub(crate) options: SolveOptions,
    pub(crate) threads: usize,
    pub(crate) cancel: &'a AtomicBool,
    now: Mutex<Vec<Option<Arc<Solve>>>>,
    pub(crate) flows_now: Mutex<Vec<Option<Arc<crate::flowing::FlowSolve>>>>,
    masses: Mutex<HashMap<usize, Result<f64, String>>>,
    /// The parts are as written, before any lightening: what is solved is said to be so.
    pub(crate) original: bool,
    /// The command line that checks this design the way this run does.
    pub(crate) check: String,
}

pub(crate) fn failure(scene: &Scene, span: Span, message: String) -> Failure {
    lang_failure(&Diagnostic::new(ErrorKind::Scene, span, message), &scene.files)
}

/// Supports that share a name are numbered: `screw 1`, `screw 2`.
fn number_names(names: &mut [String]) {
    let all: Vec<String> = names.to_vec();
    for i in 0..all.len() {
        if all.iter().filter(|n| **n == all[i]).count() > 1 || all[i] == "screw" {
            let k = all[..=i].iter().filter(|n| **n == all[i]).count();
            names[i] = format!("{} {k}", all[i]);
        }
    }
}

impl<'a> Solver<'a> {
    pub fn new(scene: &'a Scene, built: &'a Built, store: &'a Store, options: SolveOptions, threads: usize, cancel: &'a AtomicBool) -> Solver<'a> {
        Solver { scene, built, store, options, threads, cancel, now: Mutex::new(scene.loads.iter().map(|_| None).collect()), flows_now: Mutex::new(scene.flows.iter().map(|_| None).collect()), masses: Mutex::new(HashMap::new()), original: false, check: String::new() }
    }

    pub(crate) fn job_key(&self, job: &Job) -> u128 {
        key(&*self.store.engine, job, CELLS)
    }

    /// What is asked, whichever version of the solver answers.
    pub(crate) fn question(&self, job: &Job) -> u128 {
        key_for("", job, CELLS)
    }

    /// Why a part that lighten() should have changed is still as written.
    pub(crate) fn pending(&self, part: &str) -> Option<String> {
        self.built.pending(part)
    }

    fn setup_index(&self, name: &str) -> Result<usize, String> {
        if let Some(i) = self.scene.loads.iter().position(|l| l.name == name) {
            return Ok(i);
        }
        if self.scene.flows.iter().any(|f| f.name == name) {
            return Err(format!("\"{name}\" is a flow() setup, which has no loads; name a loads()"));
        }
        if self.scene.loads.is_empty() {
            return Err(format!("there is no loads(\"{name}\"): the design has no loads() block; write loads(\"{name}\", lasting=\"sustained\") {{ ... }} (`reopenscad guide loads`)"));
        }
        if self.scene.loads.iter().any(|l| reopenscad_lang::suggested(&l.name) == name) {
            return Err(format!("there is no loads(\"{name}\"): a suggested shape has a copy only of the setups its lighten() names in setup="));
        }
        Err(format!("there is no loads(\"{name}\"){}", reopenscad_lang::diag::did_you_mean(name, self.scene.loads.iter().map(|l| l.name.as_str()))))
    }

    /// Up, in print pose, as a direction in the assembly of a state.
    fn build_direction(&self, part: usize, state: usize) -> V3 {
        let turn = |m: &xform::M4| {
            let mut m = *m;
            (0..3).for_each(|k| m[k][3] = 0.0);
            m
        };
        let back = xform::inverse(&turn(&self.built.print_matrix(part))).unwrap_or(xform::IDENTITY);
        let v = xform::apply(&turn(&self.built.pose(part, state).m), xform::apply(&back, [0.0, 0.0, 1.0]));
        // a quarter turn leaves dust such as 6e-17, which would only blur the cache key
        surface::unit(v.map(|x| if x.abs() < 1e-12 { 0.0 } else { x }))
    }

    /// The setup in the engine's terms. An error stops the run; an unknown answers the checks.
    pub(crate) fn job(&self, l: &Loads, applied: &mut Vec<Applied>) -> Result<Result<(Job, Vec<(String, V3)>, Mesh), Unsolved>, Failure> {
        let fail = |span: Span, m: String| failure(self.scene, span, format!("{m} (loads \"{}\")", l.name));
        let (Some(part), Some(state)) = (self.built.part_index(&l.part), self.built.state_index(&l.state)) else {
            return Err(fail(l.span, format!("\"{}\" or its state was not built", l.part)));
        };
        let unknown = |kind: &str, m: String| Ok(Err(Unsolved::new(kind, m)));
        let touched = l.supports.iter().filter_map(|s| match &s.kind {
            SupportKind::Fix(Where::On(p)) | SupportKind::Rest(Where::On(p)) | SupportKind::Screw { into: Some(p), .. } => Some(p),
            _ => None,
        });
        let pushed = l.loads.iter().filter_map(|f| match f.kind.at() {
            Some(Where::On(p)) => Some(p),
            _ => None,
        });
        if let Some(why) = [&l.part].into_iter().chain(touched).chain(pushed).find_map(|p| self.pending(p)) {
            return unknown("not lightened", why);
        }
        // the shape a lighten() suggests is hidden, but stands where the drawn part does
        if self.built.pose(part, state).hidden && !self.scene.lightens.iter().any(|x| x.over.is_some() && x.part == l.part) {
            return Err(fail(l.span, format!("\"{}\" is hidden in state \"{}\", so it cannot carry a load there", l.part, l.state)));
        }
        let Some(mesh) = self.built.mesh_in_state(part, state) else {
            return unknown("not solid", format!("\"{}\" is not a solid", l.part));
        };
        if self.built.parts[part].scan {
            return unknown("not solid", format!("\"{}\" is a scan, and a scan is not a solid", l.part));
        }
        let other = |verb: &str, name: &str, span: Span| -> Result<Arc<Mesh>, Failure> {
            let i = self.built.part_index(name).ok_or_else(|| fail(span, format!("{verb}(): there is no part \"{name}\"")))?;
            if self.built.pose(i, state).hidden {
                return Err(fail(span, format!("{verb}(): \"{name}\" is hidden in state \"{}\", so \"{}\" cannot touch it there", l.state, l.part)));
            }
            self.built.mesh_in_state(i, state).ok_or_else(|| fail(span, format!("{verb}(): \"{name}\" has no solid to touch")))
        };
        let place = |verb: &str, w: &Where, span: Span| -> Result<Place, Failure> {
            Ok(match w {
                Where::Box { lo, hi } => Place::Box { lo: *lo, hi: *hi },
                Where::On(p) => Place::On(other(verb, p, span)?),
                Where::Near { points, d } => Place::Near { points: points.clone(), r: d / 2.0 },
            })
        };
        // the usual reason on a suggested shape: within() was drawn over the loaded face
        let buried = |p: V3| {
            if MeshIndex::new(&mesh).locate(p) != reopenscad_analysis::Location::Inside {
                String::new()
            } else if self.scene.lightens.iter().any(|x| x.over.is_some() && x.part == l.part) {
                ": that place is inside the solid, so the loaded face is buried in within(); end within() at that face, or take the room above it out with clear()".to_string()
            } else {
                ": that place is inside the solid, under its surface".to_string()
            }
        };
        let nothing = |verb: &str, w: &Where, why: surface::Miss| match w {
            Where::Box { lo, hi } if why == surface::Miss::Line => format!("{verb}() selects no surface: the box {} to {} meets \"{}\" in only a line, which has no area; give it some width, or lay it on a face", report::point(*lo), report::point(*hi), l.part),
            Where::Box { lo, hi } => format!("{verb}() selects no surface: \"{}\" has none in the box {} to {}{}", l.part, report::point(*lo), report::point(*hi), buried([0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k])))),
            Where::On(p) => format!("{verb}() selects no surface: \"{}\" does not touch \"{p}\" (within 0.05 mm)", l.part),
            Where::Near { points, d } => format!("{verb}() selects no surface: \"{}\" has none within {} mm of {}", l.part, fmt_num(d / 2.0), points.get(if let surface::Miss::Point(k) = why { k } else { 0 }).map_or(String::new(), |p| format!("{}{}", report::point(*p), buried(*p)))),
        };
        // what holds the part, each with its centre
        let index = MeshIndex::new(&mesh);
        let mut names: Vec<String> = Vec::new();
        let mut holds: Vec<(Hold, V3)> = Vec::new();
        for s in &l.supports {
            match &s.kind {
                SupportKind::Fix(w) | SupportKind::Rest(w) => {
                    let p = place(s.verb(), w, s.span)?;
                    let (_, centre) = surface::select(&mesh, &p).map_err(|why| fail(s.span, nothing(s.verb(), w, why)))?;
                    names.push(match w {
                        Where::On(other) => format!("{} on {other}", s.verb()),
                        _ => s.verb().to_string(),
                    });
                    holds.push((if matches!(s.kind, SupportKind::Fix(_)) { Hold::Fix(p) } else { Hold::Rest(p) }, centre));
                }
                SupportKind::Screw { at, head, d, into } => {
                    for f in at {
                        if !surface::seat_found(&index, f.origin, f.z, *head, *d) {
                            return Err(fail(s.span, format!("screw() finds no face of \"{}\" under the head at {}: put the frame on the face the head sits on, +Z pointing out of the part", l.part, report::point(f.origin))));
                        }
                        names.push("screw".into());
                        holds.push((Hold::Seat { at: f.origin, out: f.z, head: *head, d: *d }, f.origin));
                    }
                    if let Some(p) = into {
                        let on = Place::On(other("screw", p, s.span)?);
                        let (_, centre) = surface::select(&mesh, &on).map_err(|_| fail(s.span, format!("screw(into=\"{p}\"): \"{}\" does not touch \"{p}\" (within 0.05 mm), so it has nothing to rest on", l.part)))?;
                        names.push(format!("rest on {p}"));
                        holds.push((Hold::Rest(on), centre));
                    }
                }
            }
        }
        let mut loads: Vec<(String, Push)> = Vec::new();
        for f in &l.loads {
            loads.push(match &f.kind {
                LoadKind::Gravity => {
                    let middle = mesh.bounds().map_or([0.0; 3], |(lo, hi)| [0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k])));
                    // the part's weight, when its material says how heavy it is
                    let grams = self.mass(part).unwrap_or(0.0);
                    applied.push(Applied { kind: "gravity", at: middle, vector: [0.0, 0.0, -grams * 1e-3 * reopenscad_lang::GRAVITY], pressure: None });
                    ("gravity".into(), Push::Gravity)
                }
                LoadKind::Force { at, .. } | LoadKind::Pressure { at, .. } | LoadKind::Torque { at, .. } => {
                    let verb = f.kind.verb();
                    let p = place(verb, at, f.span)?;
                    let (_, centre) = surface::select(&mesh, &p).map_err(|why| fail(f.span, nothing(verb, at, why)))?;
                    applied.push(match &f.kind {
                        LoadKind::Pressure { mpa, .. } => Applied { kind: "pressure", at: centre, vector: pushes_towards(&mesh, &p, *mpa), pressure: Some(*mpa) },
                        LoadKind::Torque { moment, .. } => Applied { kind: "torque", at: centre, vector: *moment, pressure: None },
                        LoadKind::Force { force, .. } => Applied { kind: "force", at: centre, vector: *force, pressure: None },
                        LoadKind::Gravity => continue,
                    });
                    let push = match &f.kind {
                        LoadKind::Pressure { mpa, .. } => Push::Pressure(p, *mpa),
                        LoadKind::Torque { moment, .. } => Push::Torque(p, *moment),
                        LoadKind::Force { force, .. } => Push::Force(p, *force),
                        LoadKind::Gravity => Push::Gravity,
                    };
                    (verb.into(), push)
                }
            });
        }
        number_names(&mut names);
        if self.built.pieces_of(part).len() > 1 {
            return unknown("split", format!("\"{}\" is split: not supported yet", l.part));
        }
        let material = match self.material(&l.part) {
            Ok(m) => m,
            Err(why) => return unknown("no material", why),
        };
        let centres = names.iter().cloned().zip(holds.iter().map(|h| h.1)).collect();
        let skin = surface::skin(&mesh, POINTS);
        let job = Job {
            part: l.part.clone(),
            build_z: self.build_direction(part, state),
            mesh,
            material,
            holds: names.into_iter().zip(holds.into_iter().map(|h| h.0)).collect(),
            loads,
            lasting: l.lasting,
            grid: l.grid.or(self.scene.grid),
            points: skin.verts.clone(),
            lightened: self.built.lightened.iter().any(|x| x.part == l.part && !x.suggest && x.result.is_ok()),
        };
        Ok(Ok((job, centres, skin)))
    }

    /// The part's material with nothing missing, or why it cannot be used.
    fn material(&self, part: &str) -> Result<reopenscad_lang::Material, String> {
        match self.scene.part(part).and_then(|p| p.material.as_ref()) {
            None => Err(format!("part \"{part}\" has no material (part(\"{part}\", material=...), or $material for every part)")),
            Some(m) if !m.missing.is_empty() => Err(format!("material of \"{part}\" is printed and has no {}", m.missing.iter().map(|k| format!("{k}=")).collect::<Vec<_>>().join(" / "))),
            Some(m) => Ok((**m).clone()),
        }
    }

    /// The most cells a job may have.
    fn cells_for(&self, job: &Job) -> usize {
        match (job.grid, self.options.big) {
            (None, _) => CELLS,
            (_, false) => (MEMORY / BYTES_PER_CELL) as usize,
            (_, true) => 1 << 40,
        }
    }

    /// Solves a job, or reads its stored result. Says what it costs before it starts.
    fn solved(&self, name: &str, job: &Job) -> Result<(Outcome, f64, bool), Failure> {
        let engine = &*self.store.engine;
        let what = format!("loads \"{name}\"");
        let budget = self.cells_for(job);
        let key = key(engine, job, budget);
        if let Some(hit) = self.store.load(key) {
            return Ok((hit, 0.0, true));
        }
        // the part as it was before its lightening is told when known, not worth a solve
        if self.original || !self.options.may(name) {
            return Ok((Arc::new(Err(Unsolved::new("not solved", "not solved (`reopenscad check` solves it and keeps the result)"))), 0.0, false));
        }
        let cost = engine.estimate(job);
        let megabytes = cost.bytes / 1048576.0;
        let size = if megabytes >= 1024.0 { format!("{:.1} GB", megabytes / 1024.0) } else { format!("{megabytes:.0} MB") };
        if cost.bytes > MEMORY && !self.options.big {
            let l = self.scene.setup(name).map_or(Span::NONE, |l| l.span);
            return Err(failure(self.scene, l, format!("{what} at grid {} mm needs about {} and {size} of memory; use a larger $grid, or --big to do it anyway", fmt_num(cost.grid), cells(cost.cells))));
        }
        // the limit counts from here: waiting for another solve is part of it
        let asked = Instant::now();
        let give_up = || asked.elapsed().as_secs_f64() > self.options.limit || self.cancel.load(Ordering::Relaxed);
        let stopped = |over: bool, doing: &str| {
            let why = if over { format!("solve stopped after {} s{doing} (--solve-limit)", fmt_num(self.options.limit)) } else { "solve cancelled".to_string() };
            // a limit of this run says nothing about the next one: not stored
            eprintln!("solve  {what}: {why}");
            crate::progress::ended(name, "stopped", Some(&why));
            Ok((Arc::new(Err(Unsolved::new("stopped", why))), 0.0, false))
        };
        let waited = || stopped(!self.cancel.load(Ordering::Relaxed), " of waiting for another solve");
        let Ok(_one) = self.store.gate(&give_up) else { return waited() };
        // another run of this session, or another process, may have finished it meanwhile
        if let Some(hit) = self.store.load(key) {
            return Ok((hit, 0.0, true));
        }
        let Ok(_file) = self.store.lock(key, &give_up, &what, &|| crate::progress::waiting(name)) else { return waited() };
        if let Some(hit) = self.store.load(key) {
            return Ok((hit, 0.0, true));
        }
        let say = |t: String| {
            eprintln!("solve  {t}");
            crate::activity::progress(&t);
        };
        let slow = if cost.push_only { " (it rests on something, which takes 8 to 15 solves)" } else { "" };
        say(format!("{what}: {} at grid {} mm, about {} on an idle machine{slow}, {size}", cells(cost.cells), fmt_num(cost.grid), about(cost.seconds)));
        crate::progress::started(name, cost.seconds, cost.push_only);
        let started = Instant::now();
        let stop = AtomicBool::new(false);
        let over = AtomicBool::new(false);
        let last: Mutex<Option<Step>> = Mutex::new(None);
        let pace = Mutex::new(Pace::new(cost.grid, cost.push_only));
        let done = AtomicUsize::new(0);
        let result = std::thread::scope(|s| {
            let watcher = s.spawn(|| {
                let mut next = 5.0;
                while done.load(Ordering::Relaxed) == 0 {
                    let t = started.elapsed().as_secs_f64();
                    if asked.elapsed().as_secs_f64() > self.options.limit {
                        over.store(true, Ordering::Relaxed);
                    }
                    if over.load(Ordering::Relaxed) || self.cancel.load(Ordering::Relaxed) {
                        stop.store(true, Ordering::Relaxed);
                    }
                    if t >= next {
                        next += if t < 30.0 { 5.0 } else { 30.0 };
                        let step = last.lock().unwrap().clone();
                        let doing = match step {
                            None => String::new(),
                            Some(s) if s.iteration == 0 => format!(", grid {} mm: laying the grid", fmt_num(s.grid)),
                            Some(s) => format!(", grid {} mm, {}, round {}, residual {:.0e}", fmt_num(s.grid), cells(s.cells as f64), s.round + 1, s.residual),
                        };
                        let left = pace.lock().unwrap().left(t);
                        if let Some(left) = left {
                            crate::progress::expect(name, t + left);
                        }
                        let time = match left {
                            Some(left) => format!("{t:.0} s, about {} more at this pace", about(left)),
                            None if t < cost.seconds => format!("{t:.0} s of about {}", about(cost.seconds)),
                            None => format!("{t:.0} s"),
                        };
                        say(format!("{what}: {time}{doing}"));
                    }
                    crate::progress::alive(name);
                    std::thread::park_timeout(Duration::from_millis(100));
                }
            });
            let progress = |s: &Step| {
                crate::progress::step(name, s);
                pace.lock().unwrap().step(started.elapsed().as_secs_f64(), s);
                *last.lock().unwrap() = Some(s.clone());
            };
            let r = engine.solve(job, &Control { threads: self.threads, budget, cancel: &stop, progress: &progress });
            done.store(1, Ordering::Relaxed);
            watcher.thread().unpark();
            r
        });
        let took = started.elapsed().as_secs_f64();
        let result = match result {
            Err(u) if u.kind == "cancelled" => {
                let (r, _, _) = stopped(over.load(Ordering::Relaxed), "")?;
                return Ok((r, took, false));
            }
            r => Arc::new(r.map_err(with_cure)),
        };
        say(match &*result {
            Ok(s) => format!("{what}: solved in {}, grid {} mm", report::seconds(took), fmt_num(s.grid)),
            Err(u) => format!("{what}: no answer after {}: {}", report::seconds(took), u.reason),
        });
        self.store.save(key, result.clone());
        // after the result is on disk: who hears of the end can read it
        match &*result {
            Ok(_) => crate::progress::ended(name, "solved", None),
            Err(u) => crate::progress::ended(name, "no_answer", Some(&u.reason)),
        }
        Ok((result, took, false))
    }

    /// The result of a setup, solving it if this run has not yet.
    pub(crate) fn get(&self, i: usize) -> Result<Arc<Solve>, Failure> {
        if let Some(s) = &self.now.lock().unwrap()[i] {
            return Ok(s.clone());
        }
        let l = &self.scene.loads[i];
        let part = self.scene.part(&l.part);
        let material = part.and_then(|p| p.material.as_deref());
        let mut applied = Vec::new();
        let job = match self.job(l, &mut applied) {
            // `--only` asked for others: a part that is not drawn yet does not stop them
            Err(f) if !self.original && self.options.left_out(&l.name) => Err(Unsolved::new("not solved", format!("not solved (--only names others); as it is now it could not be: {}", f.message))),
            r => r?,
        };
        let (result, seconds, cached, skin, centres) = match job {
            Err(u) => (Arc::new(Err(u)), 0.0, false, Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() }, Vec::new()),
            Ok((job, centres, skin)) => {
                let name = if self.original { format!("{} (before lightening)", l.name) } else { l.name.clone() };
                let (r, t, c) = self.solved(&name, &job)?;
                if c {
                    crate::progress::stored(&name);
                }
                if !self.original {
                    self.remember(l, &r);
                }
                (r, t, c, skin, centres)
            }
        };
        let layered = material.map_or(false, |m| m.print.is_some());
        let missing = result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved").then(|| self.missing(l));
        let s = Arc::new(Solve {
            name: l.name.clone(),
            part: l.part.clone(),
            lasting: l.lasting.name(),
            state: l.state.clone(),
            given: material.filter(|m| m.builtin).map(|m| m.overridden.clone()),
            no_print: layered && part.map_or(false, |p| p.print.is_none()),
            printed: layered,
            sharp: sharp(&result),
            result,
            seconds,
            cached,
            refined: false,
            index: OnceLock::new(),
            skin: Arc::new(skin),
            centres: Arc::new(centres),
            forces: applied.iter().filter(|a| a.kind == "force").map(|a| (a.at, a.vector)).collect(),
            seats: l.supports.iter().filter_map(|s| match &s.kind { SupportKind::Screw { at, head, into, .. } => Some(at.iter().map(|f| Seat { at: f.origin, out: f.z, head: *head, backed: into.is_some() }).collect::<Vec<_>>()), _ => None }).flatten().collect(),
            applied,
            missing,
            location: self.scene.files.location(l.span),
        });
        let mut now = self.now.lock().unwrap();
        Ok(now[i].get_or_insert(s).clone())
    }

    /// Where the last result of a setup of this design is noted.
    fn note_path(&self, l: &Loads) -> Option<PathBuf> {
        let cache = self.store.dir.as_ref()?.parent()?.parent()?;
        let mut h = Hash::new();
        // by its bare name: the page and the command line may write the path differently
        [report::file_name(self.scene.files.path(1)).as_str(), &l.name, &l.part].iter().for_each(|t| h.bytes(t.as_bytes()));
        Some(cache.join("solved").join(format!("{:016x}.json", h.finish() as u64)))
    }

    /// Notes that this setup has had a result, so that an edit can be told from a design that
    /// was never simulated.
    fn remember(&self, l: &Loads, r: &Outcome) {
        let (Ok(s), Some(path)) = (&**r, self.note_path(l)) else { return };
        let text = Json::obj().with("engine", Json::str(self.store.engine.id())).with("safety", Json::num(s.safety.value)).to_string();
        if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
            return;
        }
        let _ = path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(path, text);
    }

    /// Why a setup that is not simulated has no result.
    fn missing(&self, l: &Loads) -> Missing {
        let Some(j) = self.note_path(l).and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| Json::parse(&t).ok()) else { return Missing::Never };
        let safety = j.get("safety").and_then(|x| x.as_f64());
        if j.get("engine").and_then(|x| x.as_str()) == Some(&self.store.engine.id()) { Missing::Changed(safety) } else { Missing::Version(safety) }
    }

    /// Solves every setup, in the order they are written.
    pub fn solve_all(&self) -> Result<(), Failure> {
        if self.options.run {
            crate::progress::queue(&self.scene.loads.iter().filter(|l| self.options.may(&l.name)).map(|l| (l.name.as_str(), l.part.as_str())).collect::<Vec<_>>());
            crate::progress::queue_flows(&self.scene.flows.iter().filter(|f| self.options.may_flow(f)).map(|f| f.name.as_str()).collect::<Vec<_>>());
        }
        (0..self.scene.loads.len()).try_for_each(|i| self.get(i).map(|_| ()))?;
        (0..self.scene.flows.len()).try_for_each(|k| self.flow(k).map(|_| ()))
    }

    /// Solves a setup once more on a finer grid. True if that changed its numbers. A design
    /// that sets `$grid` gets the grid it asked for, so it is never refined.
    fn refine(&self, i: usize) -> Result<bool, Failure> {
        let old = self.get(i)?;
        let Ok(s) = &*old.result else { return Ok(false) };
        if old.refined || self.scene.grid.or(self.scene.loads[i].grid).is_some() {
            return Ok(false);
        }
        let grid = self.store.engine.finer(s.grid);
        if s.cells as f64 * (s.grid / grid).powi(3) > CELLS as f64 {
            return Ok(false);
        }
        let Ok((mut job, _, _)) = self.job(&self.scene.loads[i], &mut Vec::new())? else { return Ok(false) };
        job.grid = Some(grid);
        let name = &self.scene.loads[i].name;
        if self.options.may(name) && self.store.load(key(&*self.store.engine, &job, self.cells_for(&job))).is_none() {
            let so_far = reopenscad_lang::fmt_between(s.safety.value, [s.safety.value - s.safety.low, s.safety.high - s.safety.value]);
            eprintln!("solve  loads \"{name}\": a check is too close to call (safety {so_far} at grid {} mm). That answer is kept; now it is solved again on a finer grid. More margin, or $grid={0}, saves that", fmt_num(s.grid));
        }
        let (result, seconds, cached) = self.solved(&self.scene.loads[i].name, &job)?;
        let better = result.is_ok();
        let next = Solve {
            name: old.name.clone(),
            part: old.part.clone(),
            lasting: old.lasting,
            state: old.state.clone(),
            given: old.given.clone(),
            no_print: old.no_print,
            printed: old.printed,
            sharp: if better { sharp(&result) } else { old.sharp },
            result: if better { result } else { old.result.clone() },
            seconds: old.seconds + seconds,
            cached: old.cached && cached,
            refined: better,
            skin: old.skin.clone(),
            index: OnceLock::new(),
            centres: old.centres.clone(),
            forces: old.forces.clone(),
            seats: old.seats.clone(),
            applied: old.applied.clone(),
            missing: None,
            location: old.location.clone(),
        };
        self.now.lock().unwrap()[i] = Some(Arc::new(next));
        Ok(better)
    }

    /// The setups solved so far, in the order they are written.
    pub fn solves(&self) -> Vec<Arc<Solve>> {
        self.now.lock().unwrap().iter().flatten().cloned().collect()
    }

    /// `loads "shelf"`, and the state it belongs to.
    fn setup_state(&self, i: usize) -> (String, &str) {
        match self.scene.loads.get(i) {
            Some(l) => (format!("loads \"{}\"", l.name), &l.state),
            None => {
                let f = &self.scene.flows[i - self.scene.loads.len()];
                (format!("flow \"{}\"", f.name), &f.state)
            }
        }
    }

    /// The name of a setup, by its place among all of them.
    pub fn setup_name(&self, i: usize) -> &str {
        self.scene.loads.get(i).map_or_else(|| &self.scene.flows[i - self.scene.loads.len()].name, |l| &l.name)
    }

    fn is_flow(&self, i: usize) -> bool {
        i >= self.scene.loads.len()
    }

    // ---------- answering ----------

    pub(crate) fn mass(&self, part: usize) -> Result<f64, String> {
        if let Some(hit) = self.masses.lock().unwrap().get(&part) {
            return hit.clone();
        }
        let p = &self.built.parts[part];
        let r = (|| {
            if p.mesh().is_none() || p.scan {
                return Err(format!("\"{}\" is not a solid, so it has no mass", p.name));
            }
            if let Some(why) = self.pending(&p.name) {
                return Err(why);
            }
            self.mass_of(part, p.mesh().unwrap())
        })();
        self.masses.lock().unwrap().insert(part, r.clone());
        r
    }

    /// What a shape would weigh if it were the part, g.
    pub(crate) fn mass_of(&self, part: usize, mesh: &Mesh) -> Result<f64, String> {
        let m = self.material(&self.built.parts[part].name)?;
        let share = match &m.print {
            Some(s) => {
                let mut up = xform::transform_mesh(mesh, &self.built.print_matrix(part))?;
                let low = up.verts.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
                up.verts.iter_mut().for_each(|v| v[2] -= low);
                surface::solid_share(&up, s)
            }
            None => 1.0,
        };
        Ok(mesh.volume() * m.density * 1e-3 * share)
    }

    /// Answers one of the functions that read a setup.
    fn answer(&self, call: &HostCall<'_>, trial: Trial, given: bool, readings: &Mutex<Vec<Reading>>) -> HostReply {
        let a = call.args;
        let name = a.str("part").unwrap_or("");
        if let (true, Some(all)) = (call.name == "mass", reopenscad_lang::ir::members(&self.built.assemblies, name)) {
            // an alternative stands in the place of another part, so it does not add to the sum
            let there = all.iter().filter_map(|p| self.built.part_index(p)).filter(|i| !self.built.states[0].poses[*i].hidden);
            return match there.map(|i| self.mass(i)).sum::<Result<f64, String>>() {
                Ok(m) => HostReply::Value(Value::Num(m)),
                Err(why) => HostReply::Unknown(why),
            };
        }
        // pieces of a split part are parts for `mass` only
        let Some(part) = self.built.part_index(name) else {
            return HostReply::Error(self.built.no_such_part(name));
        };
        if call.name == "mass" {
            return match self.mass(part) {
                Ok(m) => HostReply::Value(Value::Num(m)),
                Err(why) => HostReply::Unknown(why),
            };
        }
        let i = match self.setup_index(a.str("setup").unwrap_or("")) {
            Ok(i) => i,
            Err(e) => return HostReply::Error(e),
        };
        let l = &self.scene.loads[i];
        if l.part != name {
            return HostReply::Error(format!("loads \"{}\" loads \"{}\", not \"{name}\"; the other parts of a setup are rigid", l.name, l.part));
        }
        if given && call.state != l.state {
            return HostReply::Error(format!("this runs in state \"{}\", but loads \"{}\" belongs to state \"{}\"; a check without state= runs where its setup belongs, and `measure` takes --state \"{}\"", call.state, l.name, l.state, l.state));
        }
        let key = format!("{} {i} {:?}", call.name, a);
        if call.name == "safety" {
            if let Some(x) = trial.safety.map(|(k, x)| if k == i { Some(x) } else { trial.others }).unwrap_or(trial.others) {
                return if trial.ranges { HostReply::Within { low: vec![x], high: vec![x] } } else { HostReply::Value(Value::Num(x)) };
            }
        }
        if !trial.plain() {
            // the numbers are known, and nothing is drawn
            let known = readings.lock().unwrap().iter().find(|r| r.key == key && !r.value.is_empty()).cloned();
            if let Some(r) = known {
                return self.reply(r, trial, Vec::new(), readings);
            }
        }
        let solve = match self.get(i) {
            Ok(s) => s,
            Err(f) => return HostReply::Error(if f.location.is_empty() { f.message } else { format!("{}   {}", f.message, f.location) }),
        };
        let empty = |readings: &Mutex<Vec<Reading>>| {
            let mut all = readings.lock().unwrap();
            if !all.iter().any(|r| r.key == key) {
                all.push(Reading { key: key.clone(), func: call.name, setup: i, ..Reading::default() });
            }
        };
        let s = match &*solve.result {
            Ok(s) => s,
            Err(u) => {
                empty(readings);
                return HostReply::Unknown(u.reason.clone());
            }
        };
        let vec = |u: [f32; 3]| u.map(|x| x as f64);
        let mesh = || self.built.state_index(&l.state).and_then(|st| self.built.mesh_in_state(part, st)).ok_or_else(|| HostReply::Unknown(format!("\"{name}\" could not be moved into the state")));
        let boxed = |key: &str| -> Result<Option<(V3, V3)>, HostReply> {
            let Some(v) = a.get(key) else { return Ok(None) };
            match v.as_points3().as_deref() {
                Some([p, q]) => Ok(Some(([0, 1, 2].map(|k| p[k].min(q[k])), [0, 1, 2].map(|k| p[k].max(q[k]))))),
                _ => Err(HostReply::Error(format!("{}: {key}= is a box [[x0, y0, z0], [x1, y1, z1]], got {}", call.name, v.describe()))),
            }
        };
        let mut place = None;
        let (value, low, high, marks) = match call.name {
            "bend" => {
                let r = (|| {
                    let mesh = mesh()?;
                    // the turn on both grids, and the middle, of the surface in a box
                    let turned = |key: &str| -> Result<Option<(V3, V3, V3)>, HostReply> {
                        let Some((lo, hi)) = boxed(key)? else { return Ok(None) };
                        let places = surface::samples_in(&mesh, lo, hi, 300);
                        if places.is_empty() {
                            return Err(HostReply::Error(format!("bend: \"{name}\" has no surface in the box {key}= {} to {}", report::point(lo), report::point(hi))));
                        }
                        let moved: Option<Vec<(f64, V3, V3)>> = places.iter().map(|p| solve.moved(s, *p)).collect();
                        let Some(moved) = moved else {
                            return Err(HostReply::Unknown(format!("bend: the movement of the surface in {key}= could not be read")));
                        };
                        let turn = |pick: &dyn Fn(&(f64, V3, V3)) -> V3| surface::turn(&places, &moved.iter().map(pick).collect::<Vec<V3>>());
                        let (Some(u), Some(v)) = (turn(&|m| m.1), turn(&|m| m.2)) else {
                            return Err(HostReply::Error(format!("bend: the surface in {key}= is a line or a point, so it has no direction; take a wider box")));
                        };
                        let n = places.len() as f64;
                        Ok(Some((u, v, [0, 1, 2].map(|k| places.iter().map(|p| p[k]).sum::<f64>() / n))))
                    };
                    let (u, v, at) = turned("in")?.ok_or_else(|| HostReply::Error("bend: in= says which surface".into()))?;
                    let from = turned("from")?;
                    let (u0, v0) = from.map_or(([0.0; 3], [0.0; 3]), |f| (f.0, f.1));
                    let (x, y) = (surface::distance(u, u0).to_degrees(), surface::distance(v, v0).to_degrees());
                    let b = movement_band(x, y);
                    let mut marks = vec![Mark::on(at, name).labelled("turns")];
                    marks.extend(from.map(|f| Mark::on(f.2, name).labelled("against this")));
                    Ok((vec![x], vec![(x - b).max(0.0)], vec![x + b], marks))
                })();
                match r {
                    Ok(x) => x,
                    Err(e) => return e,
                }
            }
            "stress" => {
                let verts = &solve.skin.verts;
                let largest = |list: &[f32], keep: &dyn Fn(usize) -> bool| (0..verts.len()).filter(|k| !list[*k].is_nan() && keep(*k)).max_by(|x, y| list[*x].total_cmp(&list[*y])).map(|k| (list[k] as f64, verts[k]));
                let within = match boxed("in") {
                    Ok(b) => b,
                    Err(e) => return e,
                };
                let (fine, coarse) = match (a.vec3("at"), within) {
                    (Some(_), Some(_)) => return HostReply::Error("stress: give at= or in=, not both".into()),
                    (Some(p), None) => {
                        let one = |list: &[f32]| solve.read(p, &|i| [list[i]]);
                        let (Some((far, [x])), Some((_, [y]))) = (one(&s.stress), one(&s.coarse_stress)) else { return HostReply::Unknown("the part has no surface".into()) };
                        if far > ON_SURFACE {
                            return HostReply::Error(off_surface("stress", p, name, far));
                        }
                        ((!x.is_nan()).then_some((x, p)), (!y.is_nan()).then_some((y, p)))
                    }
                    (None, Some((lo, hi))) => {
                        let inside = |k: usize| (0..3).all(|i| verts[k][i] >= lo[i] - 1e-6 && verts[k][i] <= hi[i] + 1e-6);
                        let mut some: Vec<usize> = (0..verts.len()).filter(|k| inside(*k)).collect();
                        if some.is_empty() {
                            // smaller than the spacing of the points: the ones nearest to it
                            let mesh = match mesh() {
                                Ok(m) => m,
                                Err(e) => return e,
                            };
                            let places = surface::samples_in(&mesh, lo, hi, 20);
                            some = places.iter().filter_map(|p| (0..verts.len()).min_by(|x, y| surface::distance(verts[*x], *p).total_cmp(&surface::distance(verts[*y], *p)))).collect();
                        }
                        if some.is_empty() {
                            return HostReply::Error(format!("stress: \"{name}\" has no surface in that box"));
                        }
                        some.sort_unstable();
                        let keep = |k: usize| some.binary_search(&k).is_ok();
                        (largest(&s.stress, &keep), largest(&s.coarse_stress, &keep))
                    }
                    (None, None) => {
                        let [f, c] = stress_peaks(verts, s);
                        (f, c)
                    }
                };
                let (Some(fine), Some(coarse)) = (fine, coarse) else {
                    empty(readings);
                    return HostReply::Unknown("stress not judged there: it is too close to a support or a load patch (two cubes or two lines), where it depends on how the load is drawn".into());
                };
                let b = banded_stress(s, fine, coarse);
                place = Some(fine.1);
                (vec![b.value], vec![b.low], vec![b.high], vec![Mark::on(fine.1, name).labelled("most stressed")])
            }
            "safety" => (vec![s.safety.value], vec![s.safety.low], vec![s.safety.high], if s.safety.value.is_finite() { vec![Mark::on(s.safety_at, name).labelled(&s.mode)] } else { Vec::new() }),
            "deflection" => {
                let along = match a.vec3("along") {
                    Some(v) if surface::length(v) == 0.0 => return HostReply::Error("along= is a direction such as [0, 0, 1], not a zero vector".into()),
                    v => v.map(surface::unit),
                };
                let ends = |at: V3, u: V3| {
                    let end = [0, 1, 2].map(|k| at[k] + u[k]);
                    vec![Mark::on(at, name).labelled("moves most").reaching(end), Mark::on(end, name).labelled("ends up here")]
                };
                let moved = |p: V3| solve.moved(s, p).map_or([0.0; 3], |m| m.1);
                match a.get("in") {
                    None if along.is_none() => {
                        let d = &s.deflection;
                        (vec![d.value], vec![d.low.max(0.0)], vec![d.high], ends(s.deflection_at, moved(s.deflection_at)))
                    }
                    _ => {
                        let corners = match boxed("in") {
                            Ok(b) => b,
                            Err(e) => return e,
                        };
                        let size = |u: V3| along.map_or(surface::length(u), |d| u[0] * d[0] + u[1] * d[1] + u[2] * d[2]);
                        // (place, movement on the fine grid, on the coarse one)
                        let mut seen: Vec<(V3, V3, V3)> = Vec::new();
                        let inside = |p: &V3| corners.map_or(true, |(lo, hi)| (0..3).all(|k| p[k] >= lo[k] - 1e-6 && p[k] <= hi[k] + 1e-6));
                        for (k, p) in solve.skin.verts.iter().enumerate() {
                            if inside(p) && !s.moves[k][0].is_nan() && !s.coarse_moves[k][0].is_nan() {
                                seen.push((*p, vec(s.moves[k]), vec(s.coarse_moves[k])));
                            }
                        }
                        if let (Some((lo, hi)), true) = (corners, seen.len() < 200) {
                            // a small box holds few of the stored points: ask at its own corners
                            let mesh = match mesh() {
                                Ok(m) => m,
                                Err(e) => return e,
                            };
                            for p in surface::corners_in(&mesh, lo, hi).into_iter().take(500) {
                                if let Some((_, u, v)) = solve.moved(s, p) {
                                    seen.push((p, u, v));
                                }
                            }
                        }
                        let Some(top) = seen.iter().max_by(|x, y| size(x.1).abs().total_cmp(&size(y.1).abs())) else {
                            return HostReply::Error(format!("deflection: \"{name}\" has no surface in that box"));
                        };
                        let coarse = seen.iter().map(|x| size(x.2)).max_by(|x, y| x.abs().total_cmp(&y.abs())).unwrap_or(0.0);
                        let v = size(top.1);
                        let b = movement_band(v, coarse);
                        (vec![v], vec![if along.is_none() { (v - b).max(0.0) } else { v - b }], vec![v + b], ends(top.0, top.1))
                    }
                }
            }
            "displacement" => {
                let p = a.vec3("at").unwrap_or([0.0; 3]);
                let Some((far, u, v)) = solve.moved(s, p) else {
                    return HostReply::Unknown(format!("the movement at {} could not be read", report::point(p)));
                };
                if far > ON_SURFACE {
                    return HostReply::Error(off_surface("displacement", p, name, far));
                }
                // small components are as uncertain as the whole movement is
                let least = 0.07 * surface::length(u);
                let band = [0, 1, 2].map(|k| movement_band(u[k], v[k]).max(least * 0.1));
                ((0..3).map(|k| u[k]).collect(), (0..3).map(|k| u[k] - band[k]).collect(), (0..3).map(|k| u[k] + band[k]).collect(), {
                    let end = [0, 1, 2].map(|k| p[k] + u[k]);
                    vec![Mark::on(p, name).labelled("this point").reaching(end), Mark::on(end, name).labelled("ends up here")]
                })
            }
            _ => {
                let chosen: Vec<(&Reaction, V3)> = s.reactions.iter().filter_map(|r| solve.centres.iter().find(|c| c.0 == r.name).map(|c| (r, c.1))).collect();
                let near = a.vec3("at");
                let list: Vec<(&Reaction, V3)> = match near {
                    None => chosen.clone(),
                    Some(p) => {
                        let mut by: Vec<(f64, (&Reaction, V3))> = chosen.iter().map(|c| (surface::distance(c.1, p), *c)).collect();
                        by.sort_by(|x, y| x.0.total_cmp(&y.0));
                        if let [a, b, ..] = by.as_slice() {
                            if b.0 - a.0 < 1e-3 {
                                return HostReply::Error(format!("reaction: {} is as near to \"{}\" as to \"{}\"; take at= nearer to the one you mean", report::point(p), a.1 .0.name, b.1 .0.name));
                            }
                        }
                        by.iter().take(1).map(|c| c.1).collect()
                    }
                };
                let sum = |f: &dyn Fn(&Reaction) -> V3| list.iter().fold([0.0; 3], |t, (r, _)| [0, 1, 2].map(|k| t[k] + f(r)[k]));
                let (u, v) = (sum(&|r| r.force), sum(&|r| r.coarse));
                // all mounts together carry the load exactly; one of them is an estimate, and
                // never better than the balance of the whole
                let whole = 0.005 * chosen.iter().map(|(r, _)| surface::length(r.force)).sum::<f64>();
                let floor = if near.is_some() { whole.max(0.07 * surface::length(u)) } else { whole };
                let band = [0, 1, 2].map(|k| (u[k] - v[k]).abs().max(floor));
                let marks = list.iter().map(|(r, _)| Mark::on(r.at, name).labelled(&format!("{} {} N", r.name, report::amount((surface::length(r.force) * 10.0).round() / 10.0)))).collect();
                (u.to_vec(), (0..3).map(|k| u[k] - band[k]).collect(), (0..3).map(|k| u[k] + band[k]).collect(), marks)
            }
        };
        if call.name == "safety" && s.safety.value.is_finite() {
            place = Some(s.safety_at);
        }
        let reading = Reading { key: key.clone(), func: call.name, setup: i, value, low, high, at: place, ..Reading::default() };
        self.reply(reading, trial, marks, readings)
    }

    /// The value with its band, or the whole band. Remembers the reading.
    pub(crate) fn reply(&self, reading: Reading, trial: Trial, marks: Vec<Mark>, readings: &Mutex<Vec<Reading>>) -> HostReply {
        let mut all = readings.lock().unwrap();
        if !all.iter().any(|r| r.key == reading.key) {
            all.push(reading.clone());
        }
        drop(all);
        if trial.ranges {
            return HostReply::Within { low: reading.low, high: reading.high };
        }
        let band = (0..reading.value.len()).map(|k| sides(&reading, k)).map(|b| if b.iter().all(|x| x.is_finite()) { b } else { [0.0; 2] }).collect();
        let value = match reading.value.as_slice() {
            [x] => Value::Num(*x),
            v => Value::vec3([v[0], v[1], v[2]]),
        };
        HostReply::Estimate { value, band, marks }
    }

    /// The state the parts stand in while something is evaluated that was not told one: that
    /// of the setups it reads. `touch` asks for everything it could read, in any order. The
    /// message says why there is no such state.
    pub fn bind_state(&self, asking: &Asking<'_, '_>, state: &str, touch: &dyn Fn(&str)) -> Result<String, String> {
        if asking.given || self.scene.loads.iter().map(|l| &l.state).chain(self.scene.flows.iter().map(|f| &f.state)).all(|s| s == state) {
            return Ok(state.to_string());
        }
        touch(state);
        let found = self.one_state(asking);
        asking.clear();
        Ok(found?.unwrap_or_else(|| state.to_string()))
    }

    /// The one state of the setups read so far; `None` when there is none, or several and no
    /// part was measured.
    fn one_state(&self, asking: &Asking<'_, '_>) -> Result<Option<String>, String> {
        let mut read: Vec<usize> = asking.readings().iter().map(|r| r.setup).collect();
        read.dedup();
        let Some(first) = read.first() else { return Ok(None) };
        let (one, own) = self.setup_state(*first);
        match read.iter().map(|i| self.setup_state(*i)).find(|s| s.1 != own) {
            None => Ok(Some(own.to_string())),
            Some(_) if !asking.asked_geometry() => Ok(None),
            Some((other, state)) => Err(format!("this measures parts and reads {one} of state \"{own}\" and {other} of state \"{state}\"; the parts stand in one state at a time: write one check for each")),
        }
    }

    // ---------- checks ----------

    /// Evaluates a check at its measured values, then proves it over the bands behind them.
    pub fn judge(&self, check: &Check, host: &EngineHost<'_>) -> Judged {
        let started = Instant::now();
        let asking = Asking::new(host, Some(self), check.state_given);
        let wrong = |state: String, why: String| Judged {
            outcome: CheckOutcome { status: CheckStatus::Unknown, detail: why.clone(), at: None, marks: Vec::new(), error: Some(*Diagnostic::new(ErrorKind::Scene, check.span, why)) },
            note: None,
            parts: Vec::new(),
            calls: Vec::new(),
            seconds: started.elapsed().as_secs_f64(),
            state,
            read: Vec::new(),
            undecided: false,
        };
        let mut state = match self.bind_state(&asking, &check.state, &|st| self.scene.touch_check(check, &asking, st)) {
            Ok(s) => s,
            Err(why) => return wrong(check.state.clone(), why),
        };
        let mut again = false;
        let (mut outcome, calls, parts) = loop {
            let recording = Recording::with(host, &asking);
            let outcome = self.scene.eval_check_in(check, &recording, &state);
            // a function of the design may have read a setup that could not be foreseen
            if !asking.given && asking.asked_geometry() {
                match self.one_state(&asking) {
                    Err(why) => return wrong(state, why),
                    Ok(Some(own)) if own != state && !again => {
                        (state, again) = (own, true);
                        asking.clear();
                        continue;
                    }
                    Ok(Some(own)) if own != state => return wrong(state, format!("which setup this reads depends on the state, and the setup it reads belongs to \"{own}\"; say state=")),
                    Ok(_) => {}
                }
            }
            break (outcome, recording.calls(), recording.into_parts());
        };
        let mut undecided = false;
        if outcome.error.is_none() && outcome.status != CheckStatus::Unknown && asking.readings().iter().any(|r| !r.value.is_empty()) {
            asking.set(Trial { ranges: true, ..Trial::default() });
            undecided = self.scene.prove_check(check, &asking, &state) != Some(outcome.status == CheckStatus::Pass);
        }
        let readings = asking.readings();
        let banded: Vec<&Reading> = readings.iter().filter(|r| !r.value.is_empty()).collect();
        let mut covers = Vec::new();
        let mut factors: Vec<(usize, f64)> = Vec::new();
        for r in readings.iter().filter(|r| r.func == "safety") {
            if outcome.error.is_some() || covers.contains(&r.setup) {
                continue;
            }
            asking.set(Trial { ranges: true, safety: Some((r.setup, 0.0)), ..Trial::default() });
            if self.scene.prove_check(check, &asking, &state) == Some(false) {
                covers.push(r.setup);
                if !r.value.is_empty() {
                    factors.extend(self.factor(check, &asking, &state, r.setup).map(|f| (r.setup, f)));
                }
            }
        }
        let note = self.note(&banded, undecided, &factors);
        if undecided {
            outcome.status = CheckStatus::Unknown;
            // a reading that the measured values did not need, and that has no answer
            let missing = readings.iter().find(|r| r.value.is_empty()).and_then(|r| if self.is_flow(r.setup) { r.why.clone() } else { self.get(r.setup).ok()?.result.as_ref().as_ref().err().map(|u| u.reason.clone()) });
            outcome.detail = missing.unwrap_or_else(|| self.too_close(&outcome.detail, &banded));
        }
        let mut read: Vec<usize> = readings.iter().map(|r| r.setup).collect();
        read.sort_unstable();
        read.dedup();
        Judged { outcome, note, parts, calls, seconds: started.elapsed().as_secs_f64(), state, read, undecided }
    }

    /// The least safety of setup `i` with which the check holds, the other safeties being
    /// ample and everything else as measured. `None` when it has no such limit.
    fn factor(&self, check: &Check, asking: &Asking<'_, '_>, state: &str, i: usize) -> Option<f64> {
        const AMPLE: f64 = 1e6;
        let holds = |x: f64| {
            asking.set(Trial { ranges: false, safety: Some((i, x)), others: Some(AMPLE) });
            self.scene.eval_check_in(check, asking, state).status == CheckStatus::Pass
        };
        if holds(0.0) || !holds(AMPLE) {
            return None;
        }
        let (mut lo, mut hi) = (0.0, AMPLE);
        for _ in 0..70 {
            let x = 0.5 * (lo + hi);
            if holds(x) {
                hi = x;
            } else {
                lo = x;
            }
        }
        // the limit as it was written, not as the halving found it
        Some(format!("{hi:.7e}").parse().unwrap_or(hi))
    }

    /// `too close to call: safety 2.1 ± 0.3 against 2 at grid 0.4 mm`
    fn too_close(&self, detail: &str, readings: &[&Reading]) -> String {
        let mut said: Vec<String> = detail
            .split("; ")
            .filter(|c| c.contains('±') || c.contains("/+"))
            .map(|c| both_sides(c, readings))
            .map(|c| [" >= ", " <= ", " == ", " != ", " > ", " < "].iter().find(|op| c.contains(**op)).map_or(c.to_string(), |op| c.replacen(op, " against ", 1)))
            .collect();
        if said.is_empty() {
            said = readings.iter().map(|r| format!("{} {}", r.func, show_reading(r))).collect();
        }
        let mut grids: Vec<String> = Vec::new();
        for r in readings {
            let grid = if self.is_flow(r.setup) { self.flow(r.setup - self.scene.loads.len()).ok().and_then(|s| Some(s.result.as_ref().as_ref().ok()?.grid)) } else { self.get(r.setup).ok().and_then(|s| Some(s.result.as_ref().as_ref().ok()?.grid)) };
            if let Some(grid) = grid {
                let g = format!("{} mm", fmt_num(grid));
                if !grids.contains(&g) {
                    grids.push(g);
                }
            }
        }
        // the band of a flow is a share of its value: a finer grid seldom helps
        let flows = readings.iter().all(|r| self.is_flow(r.setup));
        // the two grids disagree by a lot: the place is a few cubes across
        let wide = readings.iter().any(|r| r.value.iter().zip(r.low.iter().zip(&r.high)).any(|(v, (lo, hi))| hi - lo > 0.6 * v.abs()));
        let more = if flows {
            "; an airflow number is only this good, leave more room"
        } else if wide {
            "; the two grids disagree about that place, often because a corner there is tight: a larger radius helps more than a finer grid or plastic elsewhere"
        } else {
            ""
        };
        format!("too close to call: {} at grid {}{more}", said.join("; "), grids.join(" and "))
    }

    /// What the check's line adds: factor, load duration, grid, and what the numbers rest on.
    fn note(&self, readings: &[&Reading], undecided: bool, factors: &[(usize, f64)]) -> Option<SolverNote> {
        // strength first: it is what the line is about when several numbers were read
        let main = readings.iter().filter(|r| r.func == "safety").min_by(|a, b| a.value[0].total_cmp(&b.value[0])).or(readings.first())?;
        let all = readings;
        let (flows, loads): (Vec<&Reading>, Vec<&Reading>) = all.iter().partition(|r| self.is_flow(r.setup));
        let mut flow_terms: Vec<String> = Vec::new();
        for r in &flows {
            for t in self.flow_terms(r.setup, r.class, r.func) {
                if !flow_terms.contains(&t) {
                    flow_terms.push(t);
                }
            }
        }
        if self.is_flow(main.setup) && loads.is_empty() {
            let s = self.flow(main.setup - self.scene.loads.len()).ok()?;
            return Some(SolverNote {
                setup: s.name.clone(),
                function: main.func,
                value: main.value.clone(),
                low: main.low.clone(),
                high: main.high.clone(),
                shown: show_reading(main),
                factor: None,
                lasting: "",
                mode: main.class.map(|c| c.name().to_string()),
                grid: s.result.as_ref().as_ref().ok()?.grid,
                calibrated: false,
                text: format!(" ({})", flow_terms.join(", ")),
                helps: None,
            });
        }
        let main = if self.is_flow(main.setup) { loads[0] } else { main };
        let readings = &loads[..];
        let mut terms: Vec<String> = Vec::new();
        let factor = factors.iter().find(|f| main.func == "safety" && f.0 == main.setup).map(|f| f.1);
        if matches!(main.func, "safety" | "stress") {
            terms.push("estimated".into());
        }
        if let Some(f) = factor {
            terms.push(format!("factor {}", fmt_num(f)));
        }
        let mut setups: Vec<usize> = Vec::new();
        for r in readings {
            if !setups.contains(&r.setup) {
                setups.push(r.setup);
            }
        }
        let solves: Vec<Arc<Solve>> = setups.iter().filter_map(|i| self.get(*i).ok()).collect();
        if undecided {
            // the reason has said the grid
            let mut l: Vec<&str> = solves.iter().map(|s| s.lasting).collect();
            l.dedup();
            terms.push(l.join(" and "));
        } else if solves.len() == 1 {
            terms.push(solves[0].terms());
        } else {
            terms.extend(solves.iter().map(|s| format!("\"{}\" {}", s.name, s.terms())));
        }
        if solves.iter().any(|s| s.no_print) {
            terms.push("layers along Z (no print=)".into());
        }
        let calibrated = readings.iter().all(|r| self.get(r.setup).map_or(true, |s| s.calibrated(r.func)));
        if !calibrated {
            terms.push("table values, not calibrated".into());
        }
        if !flow_terms.is_empty() {
            terms.push(format!("airflow {}", flow_terms.join(", ")));
        }
        let solve = self.get(main.setup).ok()?;
        let s = solve.result.as_ref().as_ref().ok()?;
        let mode = (main.func == "safety" && main.value[0].is_finite()).then(|| s.mode.clone());
        let corner = main.at.is_some_and(|p| (main.func == "stress" || mode.as_deref().is_some_and(|m| m != "screw seat")) && sharp_corner(&solve.skin, p, 3.0 * s.grid));
        let helps = mode.as_deref().and_then(|m| what_helps(m, main.at.is_some_and(|p| solve.seats.iter().any(|x| x.beside(p))), corner));
        Some(SolverNote {
            setup: solve.name.clone(),
            function: main.func,
            value: main.value.clone(),
            low: main.low.clone(),
            high: main.high.clone(),
            shown: show_reading(main),
            factor,
            lasting: solve.lasting,
            grid: s.grid,
            calibrated,
            text: format!(" ({}){}{}", terms.join(", "), mode.as_ref().map_or(String::new(), |m| format!(", {m}")), if corner { if main.func == "stress" { ", in a sharp inner corner (round it: this number grows with every finer grid; if it is round, the member is too thin there)" } else { ", in a sharp inner corner (round it: this number falls with every finer grid; if it is round, the member is too thin there)" } } else { "" }),
            mode,
            helps,
        })
    }

    /// Every check of the design. Close calls are solved once more on a finer grid.
    pub fn judge_all(&self, host: &EngineHost<'_>, pool: &crate::build::Pool) -> Result<Vec<Judged>, Failure> {
        self.solve_all()?;
        let mut checks = pool.map(&self.scene.checks, |c| self.judge(c, host));
        if checks.iter().any(|j| j.outcome.error.is_some()) {
            return Ok(checks);
        }
        // at a sharp inner corner every finer grid reads more stress: it settles nothing
        let hopeless = |j: &Judged| j.note.as_ref().is_some_and(|n| n.text.contains("in a sharp inner corner"));
        let mut close: Vec<usize> = checks.iter().filter(|j| j.undecided && !hopeless(j)).flat_map(|j| j.read.clone()).filter(|i| !self.is_flow(*i)).collect();
        close.sort_unstable();
        close.dedup();
        let mut changed = Vec::new();
        for i in close {
            if self.refine(i)? {
                changed.push(i);
            }
        }
        if !changed.is_empty() {
            let again: Vec<usize> = (0..checks.len()).filter(|k| checks[*k].read.iter().any(|i| changed.contains(i))).collect();
            for (k, j) in again.iter().zip(pool.map(&again, |k| self.judge(&self.scene.checks[*k], host))) {
                checks[*k] = j;
            }
        }
        Ok(checks)
    }

    /// The simulations that could not run, when no check reads them: name, reason, location. A
    /// check that reads one is unknown and says why itself.
    pub fn errors(&self, checks: &[Judged]) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        let mut add = |name: &str, u: Option<&Unsolved>, at: &str, read: bool| {
            if let Some(u) = u.filter(|u| !read && !matches!(u.kind.as_str(), "not solved" | "not lightened")) {
                out.push((name.to_string(), u.reason.clone(), at.to_string()));
            }
        };
        for s in &self.built.lightened {
            let read = checks.iter().any(|j| j.outcome.status == CheckStatus::Unknown && j.parts.contains(&s.part));
            add(&s.name, s.result.as_ref().as_ref().err(), &s.location, read);
        }
        let read = |i: usize| checks.iter().any(|j| j.read.contains(&i));
        for (i, s) in self.solves().iter().enumerate() {
            if self.options.left_out(&s.name) {
                continue;
            }
            // the copy of a setup on a suggested shape is only to compare with: a note tells it
            add(&s.name, s.result.as_ref().as_ref().err(), &s.location, read(i) || self.built.lightened.iter().any(|l| l.over.is_some() && l.part == s.part));
        }
        for (k, s) in self.flow_solves().iter().enumerate() {
            add(&s.name, s.result.as_ref().as_ref().err(), &s.location, read(self.scene.loads.len() + k));
        }
        out
    }
}

impl Solve {
    /// What the model of the mount makes of the result: a screw without `into=` on which the part
    /// presses towards what it is screwed to. In truth that carries it, over the whole back; here
    /// the ring under the head has to pull, which makes a hot spot that is not there.
    pub fn doubts(&self) -> Vec<String> {
        let Ok(r) = &*self.result else { return Vec::new() };
        let most = r.reactions.iter().map(|x| surface::length(x.force)).fold(0.0, f64::max);
        let held = |s: &Seat| {
            let i = self.centres.iter().position(|(n, p)| n.starts_with("screw") && *p == s.at)?;
            let x = r.reactions.iter().find(|x| x.name == self.centres[i].0)?;
            let out = surface::unit(s.out);
            Some((0..3).map(|k| x.force[k] * out[k]).sum::<f64>())
        };
        self.seats
            .iter()
            .filter(|s| !s.backed)
            .filter_map(|s| Some((s, held(s)?)))
            .filter(|(_, f)| *f > 1.0 && *f > 0.1 * most)
            .map(|(s, f)| {
                let near = if s.beside(r.safety_at) { "the weakest place is beside it, and may be false" } else { "stress around it is false" };
                format!("at the screw at {} the part presses against what is behind it ({} N), and without into= nothing is there: the screw head holds it back instead; {near}. screw(..., into=\"Wall\") lets that part carry it (5 to 15 times slower to solve)", report::point(s.at), report::amount(f.round()))
            })
            .collect()
    }
}

/// Does an unrounded inner corner govern the strength?
fn sharp(r: &Result<Solution, Unsolved>) -> bool {
    r.as_ref().is_ok_and(|s| s.safety.value.is_finite() && s.sharp)
}

/// How far the truth may lie from the value. The side that decides whether a part is safe is
/// the low one.
fn half_band(r: &Reading, k: usize) -> f64 {
    if r.func == "safety" {
        r.value[k] - r.low[k]
    } else {
        (r.high[k] - r.low[k]) / 2.0
    }
}

fn off_surface(what: &str, p: V3, part: &str, far: f64) -> String {
    format!("{what}: {} is not on the surface of \"{part}\", which is {} mm away (at most {ON_SURFACE} mm)", report::point(p), report::mm(far))
}

/// How far below and above a value the truth may lie. Airflow bands can be lopsided.
fn sides(r: &Reading, k: usize) -> [f64; 2] {
    if crate::flowing::is_flow_function(r.func) { [r.value[k] - r.low[k], r.high[k] - r.value[k]] } else { [half_band(r, k); 2] }
}

/// `safety 1.1 ± 0.4 >= 2` shows only how far down the truth may lie. An open question is told
/// with both sides: `safety 1.1 -0.4/+1.1 >= 2`.
fn both_sides(clause: &str, readings: &[&Reading]) -> String {
    let words: Vec<&str> = clause.split(' ').collect();
    let mut same = readings.iter().filter(|r| r.func == words[0] && r.value.len() == 1);
    match (words.iter().position(|w| *w == "±"), same.next(), same.next()) {
        (Some(2), Some(r), None) if words.len() > 4 => format!("{} {} {}", words[0], fmt_between(r.value[0], [r.value[0] - r.low[0], r.high[0] - r.value[0]]), words[4..].join(" ")),
        _ => clause.to_string(),
    }
}

fn show_reading(r: &Reading) -> String {
    let show = |k: usize| fmt_between(r.value[k], sides(r, k));
    if r.value.len() == 1 {
        return show(0);
    }
    format!("[{}]", (0..r.value.len()).map(show).collect::<Vec<_>>().join(", "))
}

/// A wedge that thins out to nothing is a gap at every grid: the drawing is what to change.
pub(crate) fn with_cure(mut u: Unsolved) -> Unsolved {
    if u.reason.contains("a gap narrower than one cell") {
        u.reason = u.reason.replace("; use a smaller grid", "; let the two faces there overlap or move them apart (a smaller grid only helps where the gap stays open)");
    }
    // three cells are needed, and what falls short by less than the last digit shown reads as three
    if u.reason.starts_with("too coarse: the wall at ") {
        u.reason = u.reason.replacen(" mm, 3.0 cells at grid", " mm, just under 3 cells at grid", 1).replacen(" cells at grid", " cells (3 are needed) at grid", 1);
    }
    u
}

pub(crate) fn cells(n: f64) -> String {
    if n >= 999_500.0 {
        format!("{:.1}M cells", n / 1e6)
    } else if n >= 1000.0 {
        format!("{:.0}k cells", n / 1e3)
    } else {
        format!("{n:.0} cells")
    }
}

/// How long a solve still takes, from the rounds seen so far. It runs on a coarse grid first,
/// then on the one asked for. What rests on something is solved in rounds, about as many on the
/// one as on the other.
struct Pace {
    asked: f64,
    rounds: bool,
    /// Grid, when it started, the round in hand (from 0).
    now: Option<(f64, f64, usize)>,
    /// The grid before: its size, how long it took, its rounds.
    before: Option<(f64, f64, usize)>,
}

impl Pace {
    /// Expected before any grid is done.
    const ROUNDS: f64 = 15.0;

    fn new(asked: f64, rounds: bool) -> Pace {
        Pace { asked, rounds, now: None, before: None }
    }

    fn step(&mut self, t: f64, s: &Step) {
        match &mut self.now {
            Some((grid, _, round)) if *grid == s.grid => *round = s.round,
            now => {
                if let Some((grid, start, round)) = *now {
                    self.before = Some((grid, t - start, round + 1));
                }
                *now = Some((s.grid, t, s.round));
            }
        }
    }

    /// How much more a finer grid costs, for each round.
    fn dearer(from: f64, to: f64) -> f64 {
        1.2 * (from / to).powi(3)
    }

    fn left(&self, t: f64) -> Option<f64> {
        let (grid, start, k) = self.now?;
        let spent = t - start;
        // two rounds, so that laying the grid does not count for much
        let each = (self.rounds && k >= 2).then(|| spent / k as f64);
        if grid > 1.05 * self.asked {
            let each = each?;
            let all = Self::ROUNDS.max(k as f64 + 2.0);
            return Some(each * (all - k as f64) + each * all * Self::dearer(grid, self.asked));
        }
        let (h, took, rounds) = self.before?;
        let left = match each {
            Some(each) => each * (1.2 * rounds as f64 - k as f64).max(1.0),
            None => took * Self::dearer(h, grid) * if self.rounds { 1.2 } else { 1.0 } - spent,
        };
        (left > 0.0).then_some(left)
    }
}

pub(crate) fn about(s: f64) -> String {
    if s < 1.0 {
        "a second".into()
    } else if s < 90.0 {
        format!("{s:.0} s")
    } else {
        format!("{:.0} min", s / 60.0)
    }
}

// ---------- fields for pictures ----------

/// What a [`Field`] shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// How far each place moves, mm; `Field::moves` has the directions.
    Movement,
    /// Von Mises stress, MPa.
    Stress,
    /// Stress over strength for the load's duration: 1 is where it fails, 0.5 is safety 2.
    Usage,
}

/// One number per vertex of a part's surface, to colour it with.
pub struct Field {
    pub kind: FieldKind,
    pub setup: String,
    /// Index into `Built::parts`, and into `Built::states`: the arrangement it was solved in.
    pub part: usize,
    pub state: usize,
    /// The part's surface cut into small triangles, in the coordinates of the part's own mesh
    /// (`Built::parts[part].mesh()`): `Built::pose(part, state)` places both alike.
    pub mesh: Mesh,
    /// One per vertex of `mesh`; NaN where it is not judged (next to supports and load patches).
    pub values: Vec<f32>,
    /// Movement of each vertex in the same coordinates, mm, true to scale.
    pub moves: Vec<[f32; 3]>,
    pub unit: &'static str,
    /// Smallest and largest of `values`, NaN left out.
    pub range: (f32, f32),
    /// The governing value with its band, as the checks read it.
    pub band: Banded,
    /// The governing place, in the coordinates of `mesh`, with a label such as `along layers`.
    pub marks: Vec<Mark>,
    /// `estimated, sustained, grid 0.5 mm, table values, not calibrated`
    pub note: String,
}

/// The numbers of a solved setup over the surface of its part. Never solves: `None` when the
/// run has no result for it, or `part` is not the part it loads.
pub fn field(run: &crate::session::Run, setup: &str, part: &str, kind: FieldKind) -> Option<Field> {
    let solve = run.solves.iter().find(|s| s.name == setup && s.part == part)?;
    let s = solve.result.as_ref().as_ref().ok()?;
    let (p, state) = (run.built.part_index(part)?, run.built.state_index(&solve.state)?);
    // from the setup's state back to where the part was drawn
    let back = xform::inverse(&run.built.pose(p, state).m)?;
    let zero = xform::apply(&back, [0.0; 3]);
    let along = |v: V3| {
        let w = xform::apply(&back, v);
        [0, 1, 2].map(|k| w[k] - zero[k])
    };
    let mut mesh = (*solve.skin).clone();
    mesh.verts.iter_mut().for_each(|v| *v = xform::apply(&back, *v));
    let moves: Vec<[f32; 3]> = s.moves.iter().map(|u| along(u.map(|x| x as f64)).map(|x| x as f32)).collect();
    let (values, unit, band, at, label): (Vec<f32>, _, _, _, String) = match kind {
        FieldKind::Movement => (s.moves.iter().map(|u| surface::length(u.map(|x| x as f64)) as f32).collect(), "mm", s.deflection, s.deflection_at, "moves most".into()),
        FieldKind::Stress => {
            let (band, at) = stress_peak(&solve.skin, s)?;
            (s.stress.clone(), "MPa", band, at, "most stressed".into())
        }
        FieldKind::Usage => (s.usage.clone(), "", Banded { value: 1.0 / s.safety.value, low: 1.0 / s.safety.high, high: 1.0 / s.safety.low }, s.safety_at, s.mode.clone()),
    };
    let seen = values.iter().filter(|x| !x.is_nan());
    let range = seen.fold((f32::INFINITY, f32::NEG_INFINITY), |r, x| (r.0.min(*x), r.1.max(*x)));
    let mut note = solve.terms();
    if kind != FieldKind::Movement {
        note = format!("estimated, {note}");
    }
    if kind != FieldKind::Movement && !solve.calibrated(if kind == FieldKind::Usage { "safety" } else { "stress" }) || kind == FieldKind::Movement && !solve.calibrated("deflection") {
        note.push_str(", table values, not calibrated");
    }
    let marks = if band.value.is_finite() { vec![Mark::on(xform::apply(&back, at), part).labelled(&label)] } else { Vec::new() };
    Some(Field { kind, setup: setup.into(), part: p, state, mesh, values, moves, unit, range, band, marks, note })
}

/// The largest judged stress and where it is, on the finer and on the coarser grid.
fn stress_peaks(verts: &[V3], s: &Solution) -> [Option<(f64, V3)>; 2] {
    // the place that governs the strength may lie between the points
    let top = |list: &[f32], peak: f64, at: V3| {
        let on = (0..verts.len()).filter(|k| !list[*k].is_nan()).max_by(|x, y| list[*x].total_cmp(&list[*y])).map(|k| (list[k] as f64, verts[k]));
        on.into_iter().chain((!peak.is_nan()).then_some((peak, at))).max_by(|x, y| x.0.total_cmp(&y.0))
    };
    [top(&s.stress, s.peak, s.safety_at), top(&s.coarse_stress, s.coarse_peak, s.coarse_safety_at)]
}

/// A stress read on both grids, with its band.
fn banded_stress(s: &Solution, fine: (f64, V3), coarse: (f64, V3)) -> Banded {
    let b = stress_band(fine.0, coarse.0, s.coarse_grid / s.grid, surface::distance(fine.1, coarse.1) > 4.0 * s.coarse_grid);
    Banded { value: fine.0, low: (fine.0 - b).max(0.0), high: fine.0 + b }
}

fn stress_peak(skin: &Mesh, s: &Solution) -> Option<(Banded, V3)> {
    let [Some(fine), Some(coarse)] = stress_peaks(&skin.verts, s) else { return None };
    Some((banded_stress(s, fine, coarse), fine.1))
}

// ---------- the host ----------

/// The functions that read a `loads()` setup or a material.
pub fn is_solver_function(name: &str) -> bool {
    matches!(name, "safety" | "deflection" | "displacement" | "bend" | "stress" | "reaction" | "mass")
}

/// Answers a check: solver functions from the solver, the rest from the finished parts. It
/// remembers what was read, and can answer again with whole bands.
pub struct Asking<'a, 'b> {
    host: &'a EngineHost<'b>,
    solver: Option<&'a Solver<'a>>,
    /// The state was named by the person who asks: a setup of another state is a mistake.
    given: bool,
    trial: Mutex<Trial>,
    readings: Mutex<Vec<Reading>>,
    /// Geometry does not change between evaluations: measured once.
    known: Mutex<HashMap<String, HostReply>>,
    /// A part was measured where the state puts it, since the last `clear`.
    placed: AtomicBool,
}

/// A value and the band it has.
pub struct Shown {
    /// `1.6 ± 0.1`
    pub text: String,
    /// One end per component; empty when the band could not be followed through.
    pub low: Vec<f64>,
    pub high: Vec<f64>,
}

impl<'a, 'b> Asking<'a, 'b> {
    pub fn new(host: &'a EngineHost<'b>, solver: Option<&'a Solver<'a>>, given: bool) -> Self {
        Asking { host, solver, given, trial: Mutex::new(Trial::default()), readings: Mutex::new(Vec::new()), known: Mutex::new(HashMap::new()), placed: AtomicBool::new(false) }
    }
    fn set(&self, trial: Trial) {
        *self.trial.lock().unwrap() = trial;
    }
    /// Answer with whole bands from now on, or with values again.
    pub fn ranges(&self, on: bool) {
        self.set(Trial { ranges: on, ..Trial::default() });
    }
    /// Forgets what was read, before something else is evaluated.
    pub fn clear(&self) {
        self.set(Trial::default());
        self.readings.lock().unwrap().clear();
        self.placed.store(false, Ordering::Relaxed);
    }
    fn readings(&self) -> Vec<Reading> {
        self.readings.lock().unwrap().clone()
    }
    fn asked_geometry(&self) -> bool {
        self.placed.load(Ordering::Relaxed)
    }
    /// A value with its band, from everything it can be (`Scene::eval_expr_ranges`). `None`
    /// for a value that rests on no estimate.
    pub fn banded(&self, value: &Value, range: &Value) -> Option<Shown> {
        let flat = |v: &Value| -> Option<Vec<(f64, f64)>> {
            match v {
                Value::List(_) | Value::Nums(_) => v.elements()?.iter().map(|x| x.ends()).collect(),
                v => Some(vec![v.ends()?]),
            }
        };
        let now = flat(value)?;
        let (value, all) = (now.iter().map(|x| x.0).collect::<Vec<f64>>(), self.readings.lock().unwrap());
        let Some(ends) = flat(range).filter(|r| r.len() == value.len()) else {
            let read = all.iter().any(|r| !r.value.is_empty()) && !matches!(range, Value::Num(_));
            return read.then(|| Shown { text: format!("{} (an estimate; its band could not be followed)", crate::cmd::measure::show(&if value.len() == 1 { Value::Num(value[0]) } else { Value::nums(value) })), low: Vec::new(), high: Vec::new() });
        };
        if ends.iter().all(|(lo, hi)| lo == hi) {
            return None;
        }
        let (low, high): (Vec<f64>, Vec<f64>) = ends.into_iter().unzip();
        let own = all.iter().find(|r| r.value == value && r.low == low && r.high == high);
        let text = own.map_or_else(
            || {
                let each: Vec<String> = (0..value.len()).map(|k| fmt_between(value[k], [value[k] - low[k], high[k] - value[k]])).collect();
                if each.len() == 1 { each[0].clone() } else { format!("[{}]", each.join(", ")) }
            },
            show_reading,
        );
        Some(Shown { text, low, high })
    }
}

/// Measurements that do not depend on where the parts stand.
fn placeless(name: &str) -> bool {
    matches!(name, "volume" | "textmetrics" | "section" | "points" | "ray" | "heights" | "profile" | "features") || name.starts_with("fit_")
}

impl Host for Asking<'_, '_> {
    fn call(&self, call: &HostCall<'_>) -> HostReply {
        // over every state, unless the check names one
        if call.name == "overlaps" {
            let key = format!("overlaps {:?}", call.args);
            if let Some(hit) = self.known.lock().unwrap().get(&key) {
                return hit.clone();
            }
            let r = self.host.overlaps(call.args, self.given.then_some(call.state));
            self.known.lock().unwrap().insert(key, r.clone());
            return r;
        }
        let trial = *self.trial.lock().unwrap();
        match self.solver {
            Some(s) if crate::flowing::is_flow_function(call.name) => s.answer_flow(call, trial, self.given, &self.readings),
            Some(s) if crate::lightening::is_lighten_function(call.name) => crate::lightening::answer(s, call),
            Some(s) if is_solver_function(call.name) => s.answer(call, trial, self.given, &self.readings),
            // nothing will be asked twice
            Some(s) if s.scene.loads.is_empty() && s.scene.flows.is_empty() => self.host.call(call),
            Some(_) => {
                if !placeless(call.name) {
                    self.placed.store(true, Ordering::Relaxed);
                }
                let key = format!("{} {} {} {} {:?}", call.name, call.state, call.fe, call.fn_, call.args);
                if let Some(hit) = self.known.lock().unwrap().get(&key) {
                    return hit.clone();
                }
                let r = self.host.call(call);
                self.known.lock().unwrap().insert(key, r.clone());
                r
            }
            None => self.host.call(call),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weak_place_says_what_helps() {
        let s = Seat { at: [7.0, 0.0, -30.0], out: [1.0, 0.0, 0.0], head: 8.0, backed: false };
        assert!(s.beside([7.0, 0.0, -24.0]) && !s.beside([7.0, 0.0, -20.0]) && !s.beside([0.0, 0.0, -26.0]));
        assert!(what_helps("along layers", true, false).unwrap().contains("washer"));
        assert!(what_helps("along layers", false, false).unwrap().contains("deeper"));
        assert!(what_helps("between layers", false, false).unwrap().contains("print="));
        assert_eq!(what_helps("along layers", true, true), None, "the line says to round the corner");
        assert!(what_helps("screw seat", true, true).unwrap().contains("washer"));
    }

    #[test]
    fn too_coarse_does_not_say_three_cells_are_too_few() {
        let say = |cells: &str| with_cure(Unsolved::new("too coarse", format!("too coarse: the wall at [1, 2, 3] is 2.1 mm, {cells} cells at grid 0.7 mm (try $grid=0.5)"))).reason;
        assert_eq!(say("3.0"), "too coarse: the wall at [1, 2, 3] is 2.1 mm, just under 3 cells (3 are needed) at grid 0.7 mm (try $grid=0.5)");
        assert!(say("2.4").contains("2.4 cells (3 are needed) at grid 0.7 mm"));
    }

    #[test]
    fn a_result_survives_the_file_bit_for_bit() {
        let s = Solution {
            grid: 0.5,
            coarse_grid: 0.8,
            cells: 302_000,
            iterations: 60,
            rounds: 3,
            memory: 1 << 27,
            safety: Banded { value: 2.8, low: 2.5, high: f64::INFINITY },
            mode: "between layers".into(),
            safety_at: [1.0, -2.0, 0.1],
            sharp: true,
            deflection: Banded { value: 1.6, low: 1.5, high: 1.7 },
            deflection_at: [106.0, 0.0, 10.0],
            reactions: vec![Reaction { name: "screw 1".into(), force: [-37.0, 0.0, 9.8], coarse: [-36.0, 0.0, 9.8], at: [0.0, 1.0, 2.0] }],
            moves: vec![[0.0, 0.1, -1.6], [f32::MIN_POSITIVE, 0.0, 0.0]],
            coarse_moves: vec![[0.0, 0.1, -1.5], [0.0; 3]],
            stress: vec![3.0, f32::MIN_POSITIVE],
            coarse_stress: vec![2.5, 0.0],
            usage: vec![0.1, 0.0],
            peak: 3.5,
            coarse_peak: 3.0,
            coarse_safety_at: [1.0, -2.0, 0.0],
            notes: vec!["a note".into()],
            warnings: vec![],
        };
        for r in [Ok(s), Err(Unsolved::new("not held", "\"Arm\" is not held"))] {
            let bytes = write_result(&r);
            assert_eq!(read_result(&bytes), Some(r));
            let mut broken = bytes.clone();
            broken[40] ^= 1;
            assert_eq!(read_result(&broken), None, "a damaged file is not read");
            assert_eq!(read_result(&bytes[..bytes.len() - 5]), None);
        }
        assert_eq!(read_result(b""), None);
    }

    #[test]
    fn an_open_question_shows_both_sides_of_its_band() {
        let r = |func: &'static str| Reading { func, value: vec![1.1], low: vec![0.7], high: vec![2.2], ..Reading::default() };
        let (safety, bend) = (r("safety"), r("bend"));
        assert_eq!(both_sides("safety 1.1 ± 0.4 >= 2", &[&safety]), "safety 1.1 -0.4/+1.1 >= 2");
        // which reading is meant is not known, or the clause is about something else
        for (clause, readings) in [("safety 1.1 ± 0.4 >= 2", vec![&safety, &safety]), ("deflection 1.1 ± 0.4 <= 2", vec![&safety, &bend]), ("max 1.1", vec![&safety])] {
            assert_eq!(both_sides(clause, &readings), clause);
        }
    }

    #[test]
    fn the_time_left_follows_the_pace_seen() {
        let step = |grid: f64, round: usize| Step { grid, cells: 1, round, iteration: 1, residual: 1e-3 };
        // a bracket on screws, as it ran: 17 rounds in 56 s at 1 mm, then 20 in 160 s at 0.7 mm
        let mut p = Pace::new(0.7, true);
        assert_eq!(p.left(1.0), None);
        p.step(0.0, &step(1.0, 0));
        assert_eq!(p.left(2.0), None, "nothing is timed yet");
        for k in 0..17 {
            p.step(3.3 * k as f64, &step(1.0, k));
        }
        let near = |p: &Pace, t: f64| {
            let all = t + p.left(t).unwrap();
            assert!((140.0..330.0).contains(&all), "at {t} s: {all}");
        };
        near(&p, 54.0);
        p.step(56.0, &step(0.7, 0));
        near(&p, 57.0);
        for k in 0..20 {
            p.step(56.0 + 8.0 * k as f64, &step(0.7, k));
        }
        near(&p, 210.0);
        // one round only: nothing to go by before the coarse grid is done
        let mut p = Pace::new(0.5, false);
        p.step(0.0, &step(0.8, 0));
        assert_eq!(p.left(9.0), None);
        p.step(10.0, &step(0.5, 0));
        assert!((p.left(12.0).unwrap() - 47.0).abs() < 1.0);
        assert_eq!(p.left(100.0), None, "longer than thought: no number rather than a wrong one");
    }

    #[test]
    fn waiting_ends_with_the_other_solve_or_with_a_cancel() {
        let root = std::env::temp_dir().join(format!("reopenscad-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (Store::new(Some(&root)), Store::new(Some(&root)));
        let held = a.lock(7, &|| false, "a", &|| {}).ok().flatten().expect("nobody else has it");
        assert!(b.lock(8, &|| false, "b", &|| {}).ok().flatten().is_some(), "another key does not wait");
        let cancel = AtomicBool::new(false);
        std::thread::scope(|s| {
            let w = s.spawn(|| b.lock(7, &|| cancel.load(Ordering::Relaxed), "b", &|| {}).is_err());
            std::thread::sleep(Duration::from_millis(200));
            assert!(!w.is_finished(), "it waits");
            cancel.store(true, Ordering::Relaxed);
            assert!(w.join().unwrap(), "a cancel ends the wait");
        });
        drop(held);
        assert!(b.lock(7, &|| false, "b", &|| {}).ok().flatten().is_some(), "free again");
        // two runs of one process
        let g = a.gate(&|| false).ok();
        assert!(a.gate(&|| true).is_err());
        drop(g);
        assert!(a.gate(&|| true).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn memory_keeps_the_latest_results_only() {
        let store = Store::new(None);
        for k in 0..3 * KEPT as u128 {
            store.save(k, Arc::new(Err(Unsolved::new("x", "x"))));
        }
        assert!(store.mem.lock().unwrap().len() == KEPT && store.load(0).is_none() && store.load(3 * KEPT as u128 - 1).is_some());
    }

    #[test]
    fn a_calibration_covers_only_what_was_measured() {
        let s = |given: Option<&[&str]>, printed: bool| Solve {
            name: String::new(),
            part: String::new(),
            lasting: "short",
            state: String::new(),
            given: given.map(|g| g.iter().map(|x| x.to_string()).collect()),
            no_print: false,
            printed,
            result: Arc::new(Err(Unsolved::new("x", "x"))),
            seconds: 0.0,
            cached: false,
            refined: false,
            sharp: false,
            skin: Arc::new(Mesh { verts: vec![], tris: vec![], src: vec![] }),
            index: OnceLock::new(),
            centres: Arc::new(vec![]),
            forces: vec![],
            seats: vec![],
            applied: vec![],
            missing: None,
            location: String::new(),
        };
        for (given, printed, safety, sag) in [
            (Some(&[][..]), true, false, false),
            (Some(&["E"][..]), true, false, false),
            (Some(&["E", "E_z"][..]), true, false, true),
            (Some(&["S", "S_z"][..]), true, true, false),
            (Some(&["S"][..]), true, false, false),
            (Some(&["S"][..]), false, true, false),
            (None, true, true, true),
        ] {
            let x = s(given, printed);
            assert_eq!((x.calibrated("safety"), x.calibrated("deflection")), (safety, sag), "{given:?}");
        }
    }
}
