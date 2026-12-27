//! `lighten()` statements: they run after the parts are built and before anything is checked,
//! and the lighter shape takes the place of the part. Results are kept like solved setups.

use crate::build::{xform, BuildError, BuiltPart, Mesher};
use crate::lighten_host::{self as host, LightenControl, LightenJob, Lightened};
use crate::report;
use crate::session::{build_failure, Failure, Run};
use crate::solving::{about, cells, failure, trim, tidy, Hash, Missing, Reader, Solver, Writer, STORE_BYTES};
use crate::structure_host::{Banded, Unsolved, V3};
use reopenscad_geom::Mesh;
use reopenscad_lang::{fmt_num, Lighten, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Outcome = Arc<Result<Lightened, Unsolved>>;

/// Share of the time limit after which the design so far is made the shape.
const EARLY: f64 = 0.9;
/// Rounds a design needs before a shape can be made of it.
const LEAST_ROUNDS: usize = 5;
/// Seconds a lightening may take per setup unless `--solve-limit` gives the time for all of it: it solves each many times.
const LIMIT: f64 = 1800.0;

/// Results kept in memory.
const KEPT: usize = 8;
/// Fewer cells than this are done faster by one thread than by several that wait for each
/// other. The result is the same for any number.
const SMALL: usize = 15_000;
const MAGIC: &[u8; 8] = b"RSCLITE2";

/// What the statement asks for, for reports.
#[derive(Clone, Debug)]
pub struct Asked {
    pub setups: Vec<String>,
    /// Share of the volume to keep.
    pub to: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub grid: Option<f64>,
    /// How many mirror planes.
    pub symmetry: usize,
    pub overhang: Option<f64>,
    pub worst: bool,
}

/// Safety of the part under one setup, as written and lightened.
#[derive(Clone, Debug)]
pub struct LoadSafety {
    pub load: String,
    pub before: Option<Banded>,
    pub after: Option<Banded>,
    /// The safety that is asked for.
    pub factor: f64,
}

/// One `lighten()` with its result.
#[derive(Clone)]
pub struct LightenSolve {
    /// `lighten Arm`.
    pub name: String,
    pub part: String,
    /// The part stays as written; the lighter shape is only shown.
    pub suggest: bool,
    /// The part that is drawn by hand after this shape (`within()`).
    pub over: Option<String>,
    /// The state its setups belong to.
    pub state: String,
    pub asked: Asked,
    /// The part as written, in its own coordinates.
    pub before: Arc<Mesh>,
    pub result: Outcome,
    /// Mass before and after, g; `None` without a material or a result.
    pub mass: [Option<f64>; 2],
    pub safety: Vec<LoadSafety>,
    /// Seconds spent in this run.
    pub seconds: f64,
    pub cached: bool,
    pub(crate) missing: Option<Missing>,
    /// The shape another version of the solver made of the same question. It is shown until this
    /// version has solved it, and nothing is judged on it.
    pub old: Option<Outcome>,
    pub location: String,
    /// The `keep()` solids, in the part's own coordinates.
    pub(crate) keep: Vec<Arc<Mesh>>,
    /// The part in `over` held against the shape, once somebody asked.
    pub(crate) held: Arc<std::sync::OnceLock<reopenscad_form::members::Held>>,
}

impl LightenSolve {
    pub fn not_simulated(&self) -> bool {
        self.result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved")
    }

    /// `never`, `changed` or `version`, as for a flow; `None` when it was solved, or cannot be.
    pub fn missing(&self) -> Option<&'static str> {
        self.missing.as_ref().map(|m| match m {
            Missing::Never => "never",
            Missing::Changed(_) => "changed",
            Missing::Version(_) => "version",
        })
    }

    /// Why the part is not what the design says it is: it should be lighter by now.
    pub fn pending(&self) -> Option<String> {
        match &*self.result {
            Err(u) if !self.suggest => Some(format!("\"{}\" is {}: {}", self.part, if self.old.is_some() { "out of date" } else { "not lightened yet" }, u.reason)),
            _ => None,
        }
    }

    /// How much is left inside a box, 0 to 1; `None` when no cell of the part is in it.
    pub fn density(&self, area: Option<(V3, V3)>) -> Result<Option<f64>, String> {
        let r = self.result.as_ref().as_ref().map_err(|u| u.reason.clone())?;
        let Some((lo, hi)) = area else { return Ok(Some(r.kept)) };
        let (mut sum, mut n) = (0.0, 0usize);
        for (p, d) in &r.field {
            if (0..3).all(|k| p[k] as f64 >= lo[k] && p[k] as f64 <= hi[k]) {
                sum += *d as f64 / 255.0;
                n += 1;
            }
        }
        Ok((n > 0).then(|| sum / n as f64))
    }
}

/// The largest `to` that `max=` leaves room for, by the engine's own rule: no neighbourhood in the
/// part may be fuller than what lets a round strut of the thickest size pass and a plate of the
/// thinnest size not. 0.15 at twice `min`, less for a larger `max`. keep() is not held to it.
pub fn most_kept(min: f64, max: f64) -> f64 {
    let wide = max * max / (2.0 * min);
    // the integral of the bell curve, by Simpson's rule
    let x = min / (8f64.sqrt() * wide);
    let bell = |t: f64| (-t * t).exp();
    let plate = 2.0 / std::f64::consts::PI.sqrt() * (0..20).map(|k| x / 120.0 * (bell(x * k as f64 / 20.0) + 4.0 * bell(x * (k as f64 + 0.5) / 20.0) + bell(x * (k as f64 + 1.0) / 20.0))).sum::<f64>();
    let strut = 1.0 - (-max * max / (8.0 * wide * wide)).exp();
    (plate * strut).sqrt()
}

/// What to say when `to` asks for more than `max` lets stay.
fn too_full(to: f64, min: f64, max: f64) -> Option<String> {
    let most = (100.0 * most_kept(min, max)).floor() / 100.0;
    let cure = if most > 0.0 { format!("the largest `to` that works with it is about {}", fmt_num(most)) } else { "no `to` works with it: ask for a smaller `max`".to_string() };
    (to > most_kept(min, max)).then(|| format!("max={} is struts only, so little of the space can stay full: to={} asks for more, and outside keep() the part comes out lighter than that; {cure} (min={}), or leave max= out", fmt_num(max), fmt_num(to), fmt_num(min)))
}

/// The functions that read a `lighten()`.
pub fn is_lighten_function(name: &str) -> bool {
    matches!(name, "saved" | "thinnest" | "density" | "covers" | "excess")
}

impl Lightened {
    /// `, struts of 6 to 12 mm asked, the thickest measures 14 mm`
    pub fn members_text(&self, max: Option<f64>) -> String {
        let Some(max) = max else { return String::new() };
        let most = self.thickest.map_or(String::new(), |t| format!(", the thickest measures {} mm", report::mm(t)));
        format!(", struts of {} to {} mm asked{most}", fmt_num(self.asked_min), fmt_num(max))
    }

    /// Made from a design that was still changing, because the run was told to finish.
    pub fn early(&self) -> bool {
        self.warnings.iter().any(|w| w.starts_with("stopped early"))
    }

    /// What everyone who reads the shape should know, not only who asks for all.
    pub fn doubts(&self) -> impl Iterator<Item = &String> {
        self.warnings.iter().filter(|w| w.starts_with("stopped early") || w.contains("had not settled") || w.contains("the thickest generated member") || w.starts_with("max=") || w.starts_with("keep() is ") || w.starts_with("thin skins ") || w.contains("ran out of iterations"))
    }
}

// ---------- the store ----------

pub struct Store {
    pub(crate) dir: Option<PathBuf>,
    mem: Mutex<VecDeque<(u128, Outcome)>>,
}

fn write_mesh(w: &mut Writer, m: &Mesh) {
    w.int(m.verts.len());
    m.verts.iter().for_each(|v| w.nums(v));
    w.int(m.tris.len());
    m.tris.iter().flatten().for_each(|i| w.0.extend_from_slice(&i.to_le_bytes()));
}

fn read_mesh(r: &mut Reader) -> Option<Mesh> {
    let verts = r.list(|r| r.vec())?;
    let index = |r: &mut Reader| r.take::<4>().map(u32::from_le_bytes).filter(|i| (*i as usize) < verts.len());
    let tris = r.list(|r| Some([index(r)?, index(r)?, index(r)?]))?;
    Some(Mesh { src: vec![0; tris.len()], verts, tris })
}

fn write_result(r: &Result<Lightened, Unsolved>) -> Vec<u8> {
    let mut w = Writer(MAGIC.to_vec());
    match r {
        Err(u) => {
            w.int(0);
            w.text(&u.kind);
            w.text(&u.reason);
        }
        Ok(s) => {
            w.int(1);
            write_mesh(&mut w, &s.mesh);
            w.nums(&[s.grid, s.kept, s.thinnest, s.asked_min]);
            w.nums(&s.thinnest_at);
            [s.cells, s.iterations, s.settled as usize, s.bodies].iter().for_each(|n| w.int(*n));
            w.int(s.warnings.len());
            s.warnings.iter().for_each(|t| w.text(t));
            w.int(s.snapshots.len());
            for (k, m) in &s.snapshots {
                w.int(*k);
                write_mesh(&mut w, m);
            }
            w.int(s.field.len());
            for (p, d) in &s.field {
                p.iter().for_each(|x| w.0.extend_from_slice(&x.to_le_bytes()));
                w.0.push(*d);
            }
            // the last thing, and not in files of before
            s.thickest.iter().for_each(|t| w.nums(&[*t]));
        }
    }
    let sum = Hash::of(&w.0);
    w.0.extend_from_slice(&sum.to_le_bytes());
    w.0
}

fn read_result(bytes: &[u8]) -> Option<Result<Lightened, Unsolved>> {
    let (body, sum) = bytes.split_at_checked(bytes.len().checked_sub(16)?)?;
    if u128::from_le_bytes(sum.try_into().ok()?) != Hash::of(body) || !body.starts_with(MAGIC) {
        return None;
    }
    let mut r = Reader(&body[8..]);
    if r.int()? == 0 {
        return Some(Err(Unsolved { kind: r.text()?, reason: r.text()? }));
    }
    let mesh = Arc::new(read_mesh(&mut r)?);
    let (grid, kept, thinnest, asked_min) = (r.num()?, r.num()?, r.num()?, r.num()?);
    let thinnest_at = [r.num()?, r.num()?, r.num()?];
    let (cells, iterations, settled, bodies) = (r.int()?, r.int()?, r.int()? == 1, r.int()?);
    let warnings = r.list(|r| r.text())?;
    let snapshots = r.list(|r| Some((r.int()?, Arc::new(read_mesh(r)?))))?;
    let single = |r: &mut Reader| r.take::<4>().map(f32::from_le_bytes);
    let field = r.list(|r| Some(([single(r)?, single(r)?, single(r)?], r.take::<1>()?[0])))?;
    let thickest = r.num();
    Some(Ok(Lightened { mesh, grid, cells, iterations, settled, kept, thinnest, thinnest_at, asked_min, thickest, bodies, warnings, snapshots, field }))
}

impl Store {
    pub fn new(design_dir: Option<&Path>) -> Store {
        let dir = design_dir.map(|d| {
            let root = d.join(".cache").join("lightened");
            let mine = root.join(format!("{:016x}", Hash::of(host::id().as_bytes()) as u64));
            tidy(&root, &mine);
            mine
        });
        Store { dir, mem: Mutex::new(VecDeque::new()) }
    }

    fn path(&self, key: u128, ext: &str) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{key:032x}.{ext}")))
    }

    fn load(&self, key: u128) -> Option<Outcome> {
        self.read(key, "light")
    }

    /// The shape of a run that was told to finish before its design had settled. A run that may
    /// solve goes on from where that one stopped.
    fn load_early(&self, key: u128) -> Option<Outcome> {
        self.read(!key, "early")
    }

    fn read(&self, key: u128, ext: &str) -> Option<Outcome> {
        if let Some(hit) = self.mem.lock().unwrap().iter().find(|e| e.0 == key) {
            return Some(hit.1.clone());
        }
        let found = Arc::new(read_result(&std::fs::read(self.path(key, ext)?).ok()?)?);
        self.keep(key, found.clone());
        Some(found)
    }

    /// A result of another version of the engine, by its directory and name.
    fn of_another(&self, file: &str) -> Option<Outcome> {
        let path = self.dir.as_ref()?.parent()?.join(file);
        let key = Hash::of(file.as_bytes());
        if let Some(hit) = self.mem.lock().unwrap().iter().find(|e| e.0 == key) {
            return Some(hit.1.clone());
        }
        let found = Arc::new(read_result(&std::fs::read(&path).ok()?)?);
        // still of use: it is not to be tidied away
        let _ = path.parent().map(|d| std::fs::write(d.join("used"), b""));
        self.keep(key, found.clone());
        found.is_ok().then_some(found)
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
        if let Some(p) = self.path(!key, "early") {
            let _ = std::fs::remove_file(p);
        }
        self.mem.lock().unwrap().retain(|e| e.0 != !key);
        self.write(key, "light", r);
    }

    fn save_early(&self, key: u128, r: Outcome) {
        self.write(!key, "early", r);
    }

    fn write(&self, key: u128, ext: &str, r: Outcome) {
        if let Some(path) = self.path(key, ext) {
            let part = path.with_extension(format!("tmp{}", std::process::id()));
            let _ = path.parent().map(std::fs::create_dir_all);
            if std::fs::write(&part, write_result(&r)).and_then(|_| std::fs::rename(&part, &path)).is_err() {
                let _ = std::fs::remove_file(&part);
            }
        }
        self.keep(key, r);
        if let Some(d) = &self.dir {
            trim(d, ext, STORE_BYTES);
        }
    }
}

/// The share of the solid part that lies in what is kept.
fn kept_share(job: &LightenJob, grid: f64) -> Option<f64> {
    use reopenscad_analysis::{Location, MeshIndex};
    if job.keep.is_empty() {
        return None;
    }
    let part = &job.setups.first()?.1.mesh;
    let (lo, hi) = part.bounds()?;
    // about 20 000 places tell the share to a percent
    let step = (2.0 * grid).max(((hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]) / 20_000.0).cbrt());
    let (part, keep) = (MeshIndex::new(part), job.keep.iter().map(|m| MeshIndex::new(m)).collect::<Vec<_>>());
    let n = [0, 1, 2].map(|k| ((hi[k] - lo[k]) / step).ceil().max(1.0) as usize);
    let at = |k: usize, i: usize| lo[k] + (i as f64 + 0.5) * (hi[k] - lo[k]) / n[k] as f64;
    let (mut all, mut kept) = (0usize, 0usize);
    for x in 0..n[0] {
        for y in 0..n[1] {
            for z in 0..n[2] {
                let p = [at(0, x), at(1, y), at(2, z)];
                if part.locate(p) == Location::Inside {
                    all += 1;
                    kept += keep.iter().any(|m| m.locate(p) == Location::Inside) as usize;
                }
            }
        }
    }
    (all > 0).then(|| kept as f64 / all as f64)
}

/// Under this share of the free room a frame of members seldom forms; a rule of thumb.
const STARVED: f64 = 0.15;

/// What to say when keep() takes so much of `to` that little is left to design with.
fn starved(k: f64, to: f64) -> Option<String> {
    let free = (to - k) / (1.0 - k).max(1e-9);
    // a fifth of the free room is enough for a few members
    let enough = (100.0 * (k + 0.2 * (1.0 - k))).ceil() / 100.0;
    let left = if free > 0.0 { format!("leaves {:.0} % of the remaining room to design with", 100.0 * free) } else { "leaves nothing to design with".to_string() };
    (free < STARVED && enough < 1.0).then(|| format!("keep() is {:.0} % of the solid part, and to={} counts it: that {left}, which gives one thin member or none. Use to={} or more, or keep less", 100.0 * k, fmt_num(to), fmt_num(enough)))
}

/// Skins between clear() and the edge of what the solver may use, thinner than half of `min`:
/// the thinnest and its place. Those inside keep() are drawn that way.
fn thin_skin(job: &LightenJob, r: &Lightened) -> Option<(f64, V3)> {
    use reopenscad_analysis::{Location, MeshIndex};
    if job.clear.is_empty() {
        return None;
    }
    let index = MeshIndex::new(&r.mesh);
    let of = |l: &[Arc<Mesh>]| l.iter().map(|m| MeshIndex::new(m)).collect::<Vec<_>>();
    let (clear, keep) = (of(&job.clear), of(&job.keep));
    let limit = 0.5 * r.asked_min;
    let step = (r.mesh.tris.len() / 20_000).max(1);
    let (mut area, mut worst) = (0.0, None::<(f64, V3)>);
    for t in (0..r.mesh.tris.len()).step_by(step) {
        let c = r.mesh.tris[t].map(|i| r.mesh.verts[i as usize]);
        let p = [0, 1, 2].map(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0);
        if !clear.iter().any(|m| m.nearest_within(p, r.grid).is_some()) {
            continue;
        }
        let n = index.normal(t as u32);
        let Some(far) = index.ray(p, n.map(|x| -x), limit).into_iter().find(|h| h.tri != t as u32 && h.t > 1e-6 && !h.entering) else { continue };
        let m = index.normal(far.tri);
        let middle = [0, 1, 2].map(|k| (p[k] + far.point[k]) / 2.0);
        if (0..3).map(|k| n[k] * m[k]).sum::<f64>() > -0.8 || keep.iter().any(|k| k.locate(middle) != Location::Outside) {
            continue;
        }
        let (a, b) = ([0, 1, 2].map(|k| c[1][k] - c[0][k]), [0, 1, 2].map(|k| c[2][k] - c[0][k]));
        area += 0.5 * step as f64 * ((a[1] * b[2] - a[2] * b[1]).powi(2) + (a[2] * b[0] - a[0] * b[2]).powi(2) + (a[0] * b[1] - a[1] * b[0]).powi(2)).sqrt();
        if worst.map_or(true, |w| far.t < w.0) {
            worst = Some((far.t, p));
        }
    }
    // a crumb of an edge is no skin
    worst.filter(|_| area > r.asked_min * r.asked_min)
}

fn key(engine: &str, job: &LightenJob, setups: &[u128], budget: usize) -> u128 {
    let mut h = Hash::new();
    h.bytes(engine.as_bytes());
    setups.iter().for_each(|k| h.bytes(&k.to_le_bytes()));
    h.bytes(format!("{:?} {:?} {:?} {:?} {:?} {} {budget}", job.to, job.min, job.symmetry, job.overhang, job.grid, job.worst).as_bytes());
    // left out, the key is that of a result from before there was a `max`
    if let Some(m) = job.max {
        h.bytes(format!("max {m:?}").as_bytes());
    }
    for (word, list) in [(1, &job.keep), (2, &job.clear)] {
        for m in list {
            h.word(word);
            h.mesh(m);
        }
    }
    h.finish()
}

// ---------- the stage ----------

/// Runs every `lighten()` of a design, or reads its stored result, and puts the lighter shapes
/// in the place of their parts. `original` solves setups on the parts as written.
pub fn stage(original: &Solver<'_>, mesher: &Mesher) -> Result<(Vec<Arc<LightenSolve>>, Vec<BuiltPart>), Failure> {
    let (scene, built) = (original.scene, original.built);
    if original.options.run {
        crate::progress::queue_lighten(&scene.lightens.iter().filter(|l| original.options.may(&l.name)).map(|l| (l.name.as_str(), l.part.as_str())).collect::<Vec<_>>());
    }
    let mut parts = built.parts.clone();
    let mut all = Vec::new();
    for l in &scene.lightens {
        let index = built.part_index(&l.part).ok_or_else(|| failure(scene, l.span, format!("lighten(): there is no part \"{}\"", l.part)))?;
        let s = one(original, l, index, mesher)?;
        if let (Ok(r), false) = (&*s.result, s.suggest) {
            parts[index] = built.parts[index].with_mesh(r.mesh.clone());
        }
        if let (Some(Ok(r)), false) = (s.old.as_deref(), s.suggest) {
            parts[index] = built.parts[index].with_mesh(r.mesh.clone());
        }
        all.push(Arc::new(s));
    }
    Ok((all, parts))
}

fn one(solver: &Solver<'_>, l: &Lighten, index: usize, mesher: &Mesher) -> Result<LightenSolve, Failure> {
    let (scene, built) = (solver.scene, solver.built);
    let part = &built.parts[index];
    let fail = |m: String| failure(scene, l.span, format!("lighten(\"{}\"): {m}", l.part));
    let before = part.mesh().cloned().ok_or_else(|| fail("the part is not a solid".into()))?;
    let setups: Vec<usize> = l.setups.iter().filter_map(|n| scene.loads.iter().position(|x| x.name == *n)).collect();
    let state = scene.loads[setups[0]].state.clone();
    let mut s = LightenSolve {
        name: l.name.clone(),
        part: l.part.clone(),
        suggest: l.suggest,
        over: l.over.clone(),
        state: state.clone(),
        asked: Asked { setups: l.setups.clone(), to: l.to, min: l.min, max: l.max, grid: l.grid, symmetry: l.symmetry.len(), overhang: l.overhang, worst: l.worst },
        before,
        result: Arc::new(Err(Unsolved::new("not solved", ""))),
        mass: [solver.mass(index).ok(), None],
        safety: Vec::new(),
        seconds: 0.0,
        cached: false,
        missing: None,
        old: None,
        location: scene.files.location(l.span),
        keep: Vec::new(),
        held: Default::default(),
    };
    // all setups in one place: the engine sees one part
    let pose = |i: &usize| built.state_index(&scene.loads[*i].state).map_or(xform::IDENTITY, |st| built.pose(index, st).m);
    let m = pose(&setups[0]);
    if let Some(i) = setups.iter().find(|i| pose(i) != m) {
        return Err(fail(format!("loads \"{}\" and \"{}\" have the part in different places; name setups in which it does not move", scene.loads[setups[0]].name, scene.loads[*i].name)));
    }
    let mut jobs = Vec::new();
    let (mut keys, mut questions) = (Vec::new(), Vec::new());
    for i in &setups {
        match solver.job(&scene.loads[*i], &mut Vec::new())? {
            Ok((mut job, _, _)) => {
                // `$grid` is for judging a shape; finding one has its own
                job.grid = None;
                keys.push(solver.job_key(&job));
                questions.push(solver.question(&job));
                jobs.push((scene.loads[*i].name.clone(), job));
            }
            Err(u) => {
                s.result = Arc::new(Err(u));
                return Ok(s);
            }
        }
    }
    let at = &m;
    let solids = |nodes: &[reopenscad_lang::Node], verb: &str, m: &xform::M4| -> Result<Vec<Arc<Mesh>>, Failure> {
        let wrong = |e: BuildError| build_failure(&e.at_span(l.span), scene);
        mesher.load_imports(nodes.iter()).map_err(wrong)?;
        nodes
            .iter()
            .map(|n| {
                let g = mesher.build(n).map_err(wrong)?;
                let mesh = g.mesh().filter(|m| !m.is_empty()).ok_or_else(|| fail(format!("{verb}() holds no solid")))?;
                if *m == xform::IDENTITY { Ok(mesh.clone()) } else { xform::transform_mesh(mesh, m).map(Arc::new).map_err(&fail) }
            })
            .collect()
    };
    s.keep = solids(&l.keep, "keep", &xform::IDENTITY)?;
    let turned = |v: V3| {
        let (a, b) = (xform::apply(&m, v), xform::apply(&m, [0.0; 3]));
        [0, 1, 2].map(|k| a[k] - b[k])
    };
    let job = LightenJob {
        setups: jobs,
        to: l.to,
        min: l.min,
        max: l.max,
        symmetry: l.symmetry.iter().map(|f| (xform::apply(&m, f.origin), turned(f.z))).collect(),
        overhang: l.overhang,
        grid: l.grid,
        worst: l.worst,
        keep: solids(&l.keep, "keep", at)?,
        clear: solids(&l.clear, "clear", at)?,
    };
    let budget = if solver.options.big { 1 << 40 } else { 2_000_000 };
    let key_now = key(&host::id(), &job, &keys, budget);
    let question = key("", &job, &questions, budget);
    let (result, seconds, cached) = solved(solver, l, &job, key_now, budget, &m, part.src)?;
    if cached {
        crate::progress::stored(&l.name);
    }
    let mut result = result;
    note(solver, l, &result, key_now, question);
    if result.as_ref().as_ref().is_err_and(|u| matches!(u.kind.as_str(), "not solved" | "stopped")) {
        let (why, from, old) = missing(solver, l, question);
        s.old = old.map(|r| of_part(r, part.src));
        if s.old.is_some() {
            let stopped = result.as_ref().as_ref().err().filter(|u| u.kind == "stopped");
            result = Arc::new(Err(Unsolved::new(
                stopped.map_or("not solved", |u| &u.kind),
                format!("the stored result is from another solver version ({from}); {}", stopped.map_or("solve it again (`reopenscad check`), or read it with that version", |u| &u.reason)),
            )));
        }
        if result.as_ref().as_ref().is_err_and(|u| u.kind == "not solved") {
            s.missing = Some(why);
        }
    }
    if let (Ok(r), Some(b)) = (&*result, s.mass[0]) {
        s.mass[1] = solver.mass_of(index, &r.mesh).ok();
        debug_assert!(b > 0.0);
    }
    (s.result, s.seconds, s.cached) = (result, seconds, cached);
    // what the part carried before; after is known when the setups are solved on the new shape
    if l.over.is_some() {
        // the solid it starts from is no design; the drawn part is what it is held against
        return Ok(s);
    }
    for i in &setups {
        let was = solver.get(*i)?;
        s.safety.push(LoadSafety { load: scene.loads[*i].name.clone(), before: was.result.as_ref().as_ref().ok().map(|r| r.safety), after: None, factor: scene.safety });
        s.seconds += was.seconds;
    }
    Ok(s)
}

/// The source of the triangles is the part, whatever number it has in this run.
fn of_part(r: Outcome, src: u32) -> Outcome {
    match &*r {
        Ok(x) if x.mesh.src.first() != Some(&src) => {
            let mut x = x.clone();
            let mut mesh = (*x.mesh).clone();
            mesh.src = vec![src; mesh.tris.len()];
            x.mesh = Arc::new(mesh);
            Arc::new(Ok(x))
        }
        _ => r,
    }
}

fn solved(solver: &Solver<'_>, l: &Lighten, job: &LightenJob, key: u128, budget: usize, pose: &xform::M4, src: u32) -> Result<(Outcome, f64, bool), Failure> {
    let store = &solver.store.lightened;
    let what = format!("lighten \"{}\"", l.part);
    let ours = |r: Outcome| of_part(r, src);
    if let Some(hit) = store.load(key) {
        return Ok((ours(hit), 0.0, true));
    }
    if !solver.options.may(&l.name) {
        if let Some(hit) = store.load_early(key) {
            return Ok((ours(hit), 0.0, true));
        }
        return Ok((Arc::new(Err(Unsolved::new("not solved", "not solved (`reopenscad check` solves it and keeps the result)"))), 0.0, false));
    }
    // its guess of the seconds is off by up to ten times: the pace of the first rounds tells better
    let (grid, count, _) = match host::estimate(job) {
        Ok(e) => e,
        Err(u) => return Ok((Arc::new(Err(u)), 0.0, false)),
    };
    // a limit that was given is for the whole of it
    let limit = if solver.options.limited { solver.options.limit } else { LIMIT * job.setups.len() as f64 };
    let asked = Instant::now();
    let give_up = || asked.elapsed().as_secs_f64() > limit || solver.cancel.load(Ordering::Relaxed);
    let checkpoint = store.path(key, "half");
    let stopped = |over: bool, doing: &str| {
        let on = if checkpoint.as_ref().is_some_and(|p| p.exists()) { "; the next run goes on from there" } else { "" };
        let why = if over { format!("lightening stopped after {} s{doing} (--solve-limit; a larger one lets it finish, a larger grid= is faster){on}", fmt_num(limit)) } else { "lightening cancelled".to_string() };
        eprintln!("solve  {what}: {why}");
        crate::progress::ended(&l.name, "stopped", Some(&why));
        Ok((Arc::new(Err(Unsolved::new("stopped", why))), 0.0, false))
    };
    let waited = || stopped(!solver.cancel.load(Ordering::Relaxed), " of waiting for another solve");
    let Ok(_one) = solver.store.gate(&give_up) else { return waited() };
    if let Some(hit) = store.load(key) {
        return Ok((ours(hit), 0.0, true));
    }
    let Ok(_file) = solver.store.lock(key, &give_up, &what, &|| crate::progress::waiting(&l.name)) else { return waited() };
    if let Some(hit) = store.load(key) {
        return Ok((ours(hit), 0.0, true));
    }
    let say = |t: String| {
        eprintln!("solve  {t}");
        crate::activity::progress(&t);
    };
    let share = kept_share(job, grid);
    if let Some(k) = share {
        say(format!("{what}: {}", starved(k, job.to).unwrap_or_else(|| format!("keep() is {:.0} % of the solid part, and to={} counts it", 100.0 * k, fmt_num(job.to)))));
    }
    say(format!("{what}: {} at grid {} mm, {}, {}; the time it needs is told once the first rounds are timed, and after {} at the latest the shape is made from the design so far (--solve-limit)", cells(count as f64), fmt_num(grid), report::plural(job.setups.len(), "setup"), report::plural(if count < SMALL { 1 } else { solver.threads }, "thread"), about(EARLY * limit)));
    if let Some(max) = job.max {
        say(format!("{what}: with max= the search takes smaller steps and often runs all its rounds: count on several times the usual time"));
        if let Some(t) = job.min.and_then(|min| too_full(job.to, min, max)) {
            say(format!("{what}: {t}"));
        }
    }
    crate::progress::started(&l.name, 0.0, false);
    if let Some(d) = checkpoint.as_ref().and_then(|p| p.parent()) {
        let _ = std::fs::create_dir_all(d);
    }
    let started = Instant::now();
    let (over, stop, done) = (AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false));
    let finish = AtomicBool::new(false);
    crate::interrupt::watch(true);
    let last: Mutex<Option<reopenscad_lighten::LightenProgress>> = Mutex::new(None);
    let result = std::thread::scope(|s| {
        let watcher = s.spawn(|| {
            let mut next = 10.0;
            // the pace of this machine now, counted from the second round on
            let mut from: Option<(f64, usize)> = None;
            while !done.load(Ordering::Relaxed) {
                let t = started.elapsed().as_secs_f64();
                // near the limit the design so far becomes the shape: that takes a little time too
                let waited = asked.elapsed().as_secs_f64();
                let designed = last.lock().unwrap().is_some_and(|p| p.stage == "optimise" && p.iteration >= LEAST_ROUNDS);
                if (waited > EARLY * limit || crate::interrupt::asked()) && designed && !finish.swap(true, Ordering::Relaxed) {
                    let why = if crate::interrupt::asked() { "interrupted; press Ctrl-C again to leave at once" } else { "the time limit is near (--solve-limit)" };
                    say(format!("{what}: {why}: the shape is made from the design so far"));
                }
                if waited > if finish.load(Ordering::Relaxed) { 1.5 * limit + 60.0 } else { limit } {
                    over.store(true, Ordering::Relaxed);
                }
                if over.load(Ordering::Relaxed) || solver.cancel.load(Ordering::Relaxed) {
                    stop.store(true, Ordering::Relaxed);
                }
                if t >= next {
                    next += if t < 60.0 { 10.0 } else { 30.0 };
                    let doing = last.lock().unwrap().map_or(String::new(), |p| match p.stage {
                        "optimise" => {
                            let (t0, i0) = *from.get_or_insert((t, p.iteration));
                            let more = if p.iteration >= i0 + 2 { format!(", at most {} more at this pace", about((t - t0) / (p.iteration - i0) as f64 * p.of.saturating_sub(p.iteration) as f64)) } else { String::new() };
                            format!(", round {} of at most {}, {:.0} % left{more}", p.iteration, p.of, 100.0 * p.kept)
                        }
                        "envelope" => ", first the solid part: its cells, what keep() and clear() cover, its strength".to_string(),
                        stage => format!(", {stage}"),
                    });
                    say(format!("{what}: {t:.0} s{doing}"));
                }
                crate::progress::alive(&l.name);
                std::thread::park_timeout(Duration::from_millis(100));
            }
        });
        let progress = |p: reopenscad_lighten::LightenProgress| {
            crate::progress::lighten_step(&l.name, p.stage, p.iteration, p.of, p.kept, Some(l.to));
            *last.lock().unwrap() = Some(p);
        };
        let control = LightenControl { threads: if count < SMALL { 1 } else { solver.threads }, budget, cancel: &stop, progress: &progress, checkpoint: checkpoint.clone(), finish: &finish };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| host::run(job, &control)));
        done.store(true, Ordering::Relaxed);
        watcher.thread().unpark();
        r
    });
    let result = result.unwrap_or_else(|p| std::panic::resume_unwind(p));
    crate::interrupt::watch(false);
    let took = started.elapsed().as_secs_f64();
    let mut result = match result {
        Err(u) if u.kind == "cancelled" => {
            let (r, _, _) = stopped(over.load(Ordering::Relaxed), "")?;
            return Ok((r, took, false));
        }
        r => r.map_err(crate::solving::with_cure),
    };
    if let (Err(u), Some(t)) = (&mut result, share.and_then(|k| starved(k, job.to))) {
        u.reason.push_str(&format!(" ({t})"));
    }
    if let Ok(r) = &mut result {
        r.warnings.extend(share.and_then(|k| starved(k, job.to)));
        let back = xform::inverse(pose).unwrap_or(xform::IDENTITY);
        r.warnings.extend(thin_skin(job, r).map(|(t, p)| format!("thin skins of {} mm are left beside clear(), under half of min={}, one at {}: too thin to print or to solve for strength. Draw within() so that it either ends at clear() or leaves min= of room beside it", report::amount((t * 100.0).round() / 100.0), fmt_num(r.asked_min), report::point(xform::apply(&back, p)))));
    }
    if let (Ok(r), false) = (&mut result, *pose == xform::IDENTITY) {
        // back to where the part is written
        let back = xform::inverse(pose).ok_or_else(|| failure(solver.scene, l.span, "the state squashes the part flat".into()))?;
        let home = |m: &Mesh| xform::transform_mesh(m, &back).map(Arc::new).map_err(|e| failure(solver.scene, l.span, e));
        r.mesh = home(&r.mesh)?;
        for s in &mut r.snapshots {
            s.1 = home(&s.1)?;
        }
        r.thinnest_at = xform::apply(&back, r.thinnest_at);
        for p in &mut r.field {
            p.0 = xform::apply(&back, p.0.map(|x| x as f64)).map(|x| x as f32);
        }
    }
    // a run that went on from a stored one counts only its own rounds; the design has had them all
    if let (Ok(r), Some(p)) = (&mut result, *last.lock().unwrap()) {
        r.iterations = r.iterations.max(p.iteration);
    }
    if let (Ok(r), Some(max)) = (&mut result, job.max) {
        r.warnings.extend(too_full(job.to, r.asked_min, max));
    }
    let result = Arc::new(result);
    say(match &*result {
        Ok(r) => format!("{what}: done in {}, {} rounds, {:.0} % of the volume left", report::seconds(took), r.iterations, 100.0 * r.kept),
        Err(u) => format!("{what}: no answer after {}: {}", report::seconds(took), u.reason),
    });
    if result.as_ref().as_ref().is_ok_and(|r| r.early()) {
        store.save_early(key, result.clone());
    } else {
        store.save(key, result.clone());
        if let Some(p) = &checkpoint {
            let _ = std::fs::remove_file(p);
        }
    }
    match &*result {
        Ok(_) => crate::progress::ended(&l.name, "solved", None),
        Err(u) => crate::progress::ended(&l.name, "no_answer", Some(&u.reason)),
    }
    Ok((ours(result), took, false))
}

fn note_path(solver: &Solver<'_>, l: &Lighten) -> Option<PathBuf> {
    let cache = solver.store.lightened.dir.as_ref()?.parent()?.parent()?;
    let mut h = Hash::new();
    [report::file_name(solver.scene.files.path(1)).as_str(), &l.name, "lighten"].iter().for_each(|t| h.bytes(t.as_bytes()));
    Some(cache.join("solved").join(format!("{:016x}.txt", h.finish() as u64)))
}

/// Notes the latest result of this lightening: the engine, the file, and what was asked.
fn note(solver: &Solver<'_>, l: &Lighten, r: &Outcome, key: u128, question: u128) {
    let (Ok(shape), Some(path)) = (&**r, note_path(solver, l)) else { return };
    let (key, ext) = if shape.early() { (!key, "early") } else { (key, "light") };
    let Some(file) = solver.store.lightened.path(key, ext) else { return };
    let tail: PathBuf = file.components().rev().take(2).collect::<Vec<_>>().into_iter().rev().collect();
    let text = format!("{}\n{}\n{question:032x}\n", host::id(), tail.display());
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    let _ = path.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(path, text);
}

/// Why there is no result, which engine made the last one, and that one if it answers the same
/// question.
fn missing(solver: &Solver<'_>, l: &Lighten, question: u128) -> (Missing, String, Option<Outcome>) {
    let Some(text) = note_path(solver, l).and_then(|p| std::fs::read_to_string(p).ok()) else { return (Missing::Never, String::new(), None) };
    let mut lines = text.lines();
    let from = lines.next().unwrap_or("").to_string();
    if from == host::id() {
        return (Missing::Changed(None), from, None);
    }
    let (file, asked) = (lines.next(), lines.next());
    let old = file.filter(|_| asked == Some(&format!("{question:032x}"))).and_then(|f| solver.store.lightened.of_another(f));
    (Missing::Version(None), from, old)
}

// ---------- after the solves ----------

/// The lightenings with what the setups of the design say about the new shapes.
pub fn finished(run: &Run) -> Vec<Arc<LightenSolve>> {
    let one = |l: &Arc<LightenSolve>| {
        let mut l = (**l).clone();
        for s in &mut l.safety {
            let Some(x) = run.solves.iter().find(|x| x.name == s.load) else { continue };
            s.factor = x.factor(run);
            // a suggestion is not in the design, so nothing is solved on it
            if !l.suggest && l.result.is_ok() {
                s.after = x.result.as_ref().as_ref().ok().map(|r| r.safety);
            }
        }
        Arc::new(l)
    };
    run.built.lightened.iter().map(one).collect()
}

/// The marks of a thinnest wall, as `thickness` gives them: its middle, then the two points of
/// the surface it was measured between. The engine keeps the point it measured from; its line
/// went straight into the plastic there, so the far point is where that line comes out. It reads
/// the line off its cubes: more than a cell from the surfaces themselves, the label says so.
fn wall_marks(solver: &Solver<'_>, state: &str, name: &str, mesh: &Mesh, (value, cell): (f64, f64), at: [f64; 3]) -> Vec<reopenscad_lang::Mark> {
    use reopenscad_lang::Mark;
    let built = solver.built.measured();
    let pose = built.part_index(name).and_then(|i| Some(built.pose(i, built.state_index(if state.is_empty() { "assembled" } else { state })?).m)).unwrap_or(xform::IDENTITY);
    let place = |p: [f64; 3]| xform::apply(&pose, p);
    let index = reopenscad_analysis::MeshIndex::new(mesh);
    // a part with no thin wall at all has no such place
    let Some(near) = index.nearest(at).filter(|n| n.distance < 1e-3) else { return Vec::new() };
    let inward = index.normal(near.tri).map(|x| -x);
    let reach = index.bounds().map_or(0.0, |(lo, hi)| surface_diagonal(lo, hi));
    let Some(out) = index.ray(near.point, inward, reach).into_iter().find(|h| h.tri != near.tri && h.t > 1e-6 && !h.entering) else {
        return vec![Mark::on(place(at), name).labelled("thinnest member")];
    };
    let middle = [0, 1, 2].map(|k| (at[k] + out.point[k]) / 2.0);
    let what = if (out.t - value).abs() <= cell + 1e-9 { "thinnest member".to_string() } else { format!("thinnest by the solver's cubes; the plastic here measures {} mm", report::amount((out.t * 100.0).round() / 100.0)) };
    vec![
        Mark::on(place(middle), name).labelled(&what),
        Mark::on(place(at), name).labelled("wall face").reaching(place(out.point)),
        Mark::on(place(out.point), name).labelled("opposite wall face"),
    ]
}

fn surface_diagonal(lo: [f64; 3], hi: [f64; 3]) -> f64 {
    (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt()
}

/// The thinnest wall of a part drawn by hand, measured as the engine measures its own shapes:
/// folds of less than a square millimetre, where a rounding runs out on a face, do not count.
fn drawn_thinnest(solver: &Solver<'_>, state: &str, l: &LightenSolve, name: &str) -> reopenscad_lang::HostReply {
    use reopenscad_lang::HostReply as R;
    let built = solver.built.measured();
    let Some(mesh) = built.part_index(name).and_then(|i| built.parts[i].mesh()) else {
        return R::Unknown(format!("\"{name}\" is not a solid"));
    };
    let least = l.asked.min.or(l.result.as_ref().as_ref().ok().map(|r| r.asked_min)).unwrap_or(4.0);
    let (d, at) = reopenscad_lighten::thinnest_wall(mesh, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], least / 4.0, least, &|_| false);
    R::ValueMarks(Value::Num(d), wall_marks(solver, state, name, mesh, (d, least / 4.0), at))
}

/// Answers `saved`, `thinnest` and `density`.
pub(crate) fn answer(solver: &Solver<'_>, call: &reopenscad_lang::HostCall<'_>) -> reopenscad_lang::HostReply {
    use reopenscad_lang::HostReply as R;
    let name = call.args.str("part").unwrap_or("");
    if matches!(call.name, "covers" | "excess") {
        let Some(l) = solver.built.lightened.iter().find(|l| l.over.as_deref() == Some(name)) else {
            return R::Error(format!("{}(\"{name}\"): no lighten(\"{name}\") has a within(), so there is no suggested shape to hold it against (`reopenscad guide lighten`)", call.name));
        };
        if let Err(u) = &*l.result {
            return R::Unknown(l.pending().unwrap_or_else(|| u.reason.clone()));
        }
        let built = solver.built.measured();
        let Some(h) = built.part_index(name).and_then(|i| crate::drawn::held(l, built.parts[i].mesh()?)) else {
            return R::Unknown(format!("\"{name}\" is not a solid"));
        };
        let (value, places, verb) = if call.name == "covers" { (h.covers, &h.lacking, "lacks") } else { (h.excess, &h.extra, "extra") };
        return R::ValueMarks(Value::Num(value), crate::drawn::marks(places, name, verb));
    }
    let Some(l) = solver.built.lightened.iter().find(|l| l.part == name) else {
        if let Some(l) = solver.built.lightened.iter().find(|l| l.over.as_deref() == Some(name)) {
            if call.name == "thinnest" {
                return drawn_thinnest(solver, call.state, l, name);
            }
            return R::Error(format!("{}(\"{name}\"): \"{name}\" is drawn by hand; the lightened shape is \"{}\"", call.name, l.part));
        }
        return R::Error(format!("{}(\"{name}\"): nothing lightens a part of this name (`reopenscad guide lighten`)", call.name));
    };
    let r = match &*l.result {
        Ok(r) => r,
        Err(u) => return R::Unknown(l.pending().unwrap_or_else(|| u.reason.clone())),
    };
    match call.name {
        "thinnest" => R::ValueMarks(Value::Num(r.thinnest), wall_marks(solver, call.state, name, &r.mesh, (r.thinnest, r.grid), r.thinnest_at)),
        "saved" => match l.mass {
            [Some(a), Some(b)] => R::Value(Value::Num(1.0 - b / a)),
            _ => R::Unknown(format!("the mass of \"{name}\" is not known")),
        },
        _ => {
            let area = match call.args.get("in").map(|v| (v.as_points3(), v)) {
                None => None,
                Some((Some(b), _)) if b.len() == 2 => Some(([0, 1, 2].map(|k| b[0][k].min(b[1][k])), [0, 1, 2].map(|k| b[0][k].max(b[1][k])))),
                Some((_, v)) => return R::Error(format!("density: in= is a box [[x0, y0, z0], [x1, y1, z1]], got {}", v.describe())),
            };
            match l.density(area) {
                Ok(Some(d)) => R::Value(Value::Num(d)),
                Ok(None) => R::Unknown(format!("no cell of \"{name}\" is in the box")),
                Err(why) => R::Unknown(why),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skin_beside_clear_is_found_unless_it_is_kept() {
        let slab = |lo: [f64; 3], hi: [f64; 3]| {
            let v = (0..8).map(|i| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]).collect();
            let t = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
            Arc::new(Mesh { verts: v, tris: t, src: vec![0; 12] })
        };
        let job = |keep: Vec<Arc<Mesh>>| LightenJob { setups: Vec::new(), to: 0.3, min: Some(4.0), max: None, symmetry: Vec::new(), overhang: None, grid: None, worst: false, keep, clear: vec![slab([0.0, 0.0, 0.6], [20.0, 20.0, 9.0])] };
        let of = |mesh: Arc<Mesh>| Lightened { mesh, grid: 0.5, cells: 9, iterations: 3, settled: true, kept: 0.5, thinnest: 1.6, thinnest_at: [0.0; 3], asked_min: 4.0, thickest: None, bodies: 1, warnings: Vec::new(), snapshots: Vec::new(), field: Vec::new() };
        let skin = of(slab([0.0; 3], [20.0, 20.0, 0.6]));
        assert!(thin_skin(&job(Vec::new()), &skin).is_some_and(|(t, _)| (t - 0.6).abs() < 1e-6));
        assert!(thin_skin(&job(vec![slab([-1.0; 3], [21.0, 21.0, 1.0])]), &skin).is_none(), "drawn that way");
        assert!(thin_skin(&job(Vec::new()), &of(slab([0.0, 0.0, -9.0], [20.0, 20.0, 0.6]))).is_none(), "thick below");
    }

    #[test]
    fn keep_that_takes_most_of_to_is_a_warning() {
        // the trial: 15 % kept, to=0.25 gave one arm, 0.42 a frame
        assert!(starved(0.15, 0.25).unwrap().contains("Use to=0.32 or more"));
        assert_eq!(starved(0.15, 0.42), None);
        assert!(starved(0.3, 0.25).unwrap().contains("leaves nothing"));
    }

    #[test]
    fn a_thickest_member_leaves_little_full() {
        // as the engine's own numbers: 0.15 at twice the thinnest, and less from there, at any size
        assert!((most_kept(6.0, 12.0) - 0.1523).abs() < 0.0005, "{}", most_kept(6.0, 12.0));
        assert!((most_kept(3.0, 6.0) - most_kept(6.0, 12.0)).abs() < 1e-12);
        assert!((most_kept(6.0, 18.0) - 0.069).abs() < 0.001, "{}", most_kept(6.0, 18.0));
        assert_eq!(too_full(0.12, 6.0, 12.0), None);
        assert!(too_full(0.3, 6.0, 12.0).unwrap().contains("the largest `to` that works with it is about 0.15 (min=6)"));
    }

    #[test]
    fn a_shape_survives_the_file_bit_for_bit() {
        let mesh = Arc::new(Mesh { verts: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.1]], tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]], src: vec![0; 4] });
        let r = Ok(Lightened { mesh: mesh.clone(), grid: 0.8, cells: 9, iterations: 3, settled: true, kept: 0.5, thinnest: 1.6, thinnest_at: [1.0, 2.0, 3.0], asked_min: 2.4, thickest: Some(4.5), bodies: 1, warnings: vec!["thin".into()], snapshots: vec![(5, mesh)], field: vec![([0.1, 0.2, 0.3], 200)] });
        let bytes = write_result(&r);
        assert_eq!(read_result(&bytes), Some(r.clone()));
        // a file from before the thickest member was measured
        let old = r.map(|r| Lightened { thickest: None, ..r });
        assert_eq!(read_result(&write_result(&old)), Some(old));
        let mut broken = bytes.clone();
        broken[40] ^= 1;
        assert_eq!(read_result(&broken), None);
        assert_eq!(read_result(&bytes[..30]), None);
        let no = Err(Unsolved::new("target", "unreachable"));
        assert_eq!(read_result(&write_result(&no)), Some(no));
    }
}
