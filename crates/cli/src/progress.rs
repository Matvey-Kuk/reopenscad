//! How far the simulations of a running command are, for the viewer to show.
//!
//! A command that solves keeps one small file, `.cache/progress/<id>.json` next to the
//! design, and rewrites it a few times a second. It holds a lock on `<id>.lock` until it
//! exits, however it exits: a record that says "running" and whose lock is free belongs to a
//! process that died. Written only when a viewer has opened the design (`activity::listen`),
//! by commands only. Nothing here may fail a command: every error is swallowed.

use crate::json::Json;
use crate::structure_host::Step;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Least time between two writes that only move numbers on.
const EVERY: Duration = Duration::from_millis(250);
/// Points kept of the falling error of one pass.
const CURVE: usize = 80;
/// Relative error the structural solver stops at (`Problem::tolerance` of the engine).
const TARGET: f64 = 1e-7;
/// Without a word for this long a running record is lost even if its lock cannot be tested.
const SILENT: f64 = 60.0;
/// Finished records are removed after this long.
const OLD: Duration = Duration::from_secs(600);

struct Entry {
    /// `structure`, `airflow` or `lighten`.
    solver: &'static str,
    setup: String,
    part: String,
    /// `queued`, `waiting` (for another solve), `running`, `solved`, `stored`, `no_answer`, `stopped`.
    status: &'static str,
    reason: Option<String>,
    started: Option<Instant>,
    seconds: f64,
    estimate: f64,
    push_only: bool,
    /// Solved again on a finer grid to settle a close call.
    again: bool,
    /// `grid`, `solve`, `results`.
    stage: &'static str,
    /// Counts the grids solved so far, the one in hand included.
    pass: usize,
    step: Option<Step>,
    curve: Vec<f64>,
    /// Only every n-th residual goes into the curve; doubles when the curve is full.
    stride: usize,
    seen: usize,
    /// What only an airflow solve has.
    flow: Option<Json>,
    /// What only a lightening has.
    lighten: Option<Json>,
    /// Where an airflow solve runs, `gpu` or `processor`, and why not on the graphics processor.
    ran_on: Option<&'static str>,
    fell_back: Option<String>,
    /// The picture of this moment already written, by its address.
    drawn: usize,
}

impl Entry {
    fn new(solver: &'static str, setup: &str, part: &str) -> Entry {
        Entry { solver, setup: setup.into(), part: part.into(), status: "queued", reason: None, started: None, seconds: 0.0, estimate: 0.0, push_only: false, again: false, stage: "grid", pass: 0, step: None, curve: Vec::new(), stride: 1, seen: 0, flow: None, lighten: None, ran_on: None, fell_back: None, drawn: 0 }
    }

    /// One more point of a falling error, thinned out when there are many.
    fn point(&mut self, error: f64) {
        if self.seen % self.stride == 0 {
            self.curve.push((error.log10() * 100.0).round() / 100.0);
        }
        self.seen += 1;
        if self.curve.len() > CURVE {
            self.curve = self.curve.iter().step_by(2).copied().collect();
            self.stride *= 2;
        }
    }

    fn json(&self) -> Json {
        let s = self.step.as_ref();
        Json::obj()
            .with("solver", Json::str(self.solver))
            .with("setup", Json::str(&self.setup))
            .with("part", Json::str(&self.part))
            .with("status", Json::str(self.status))
            .with("reason", Json::opt(self.reason.as_deref(), Json::str))
            .with("elapsed", Json::num(self.started.map_or(self.seconds, |t| t.elapsed().as_secs_f64())))
            .with("estimate", Json::num(self.estimate))
            .with("push_only", Json::Bool(self.push_only))
            .with("again", Json::Bool(self.again))
            .with("stage", Json::str(self.stage))
            .with("pass", Json::int(self.pass))
            .with("grid", Json::opt(s, |s| Json::num(s.grid)))
            .with("cells", Json::opt(s, |s| Json::int(s.cells)))
            .with("round", Json::opt(s, |s| Json::int(s.round + 1)))
            .with("iteration", Json::opt(s, |s| Json::int(s.iteration)))
            .with("residual", Json::opt(s, |s| Json::num(s.residual)))
            .with("target", Json::num(if self.flow.is_some() || self.solver == "airflow" { crate::airflow_host::TARGET } else { TARGET }))
            .with("curve", Json::nums(&self.curve))
            .with("flow", self.flow.clone().unwrap_or(Json::Null))
            .with("lighten", self.lighten.clone().unwrap_or(Json::Null))
            .with("ran_on", Json::opt(self.ran_on, Json::str))
            .with("fell_back", Json::opt(self.fell_back.as_deref(), Json::str))
    }
}

struct Record {
    dir: PathBuf,
    head: Json,
    id: String,
    /// Held until the process ends.
    lock: Option<File>,
    solves: Vec<Entry>,
    written: Option<Instant>,
}

static RECORD: Mutex<Option<Record>> = Mutex::new(None);

pub fn dir(design: &Path) -> PathBuf {
    crate::activity::log_path(design).with_file_name("progress")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A command that the viewer hears about starts. Nothing is written before it solves.
/// `variant`: it does not look at the design as saved, so its results are not the page's.
pub(crate) fn begin(design: &Path, id: &str, command: &str, args: &str, variant: bool) {
    let head = Json::obj()
        .with("id", Json::str(id))
        .with("pid", Json::int(std::process::id() as usize))
        .with("file", Json::str(design.to_string_lossy()))
        .with("command", Json::str(command))
        .with("args", Json::str(args))
        .with("variant", Json::Bool(variant))
        .with("started", Json::num(now()));
    *RECORD.lock().unwrap() = Some(Record { dir: dir(design), head, id: id.to_string(), lock: None, solves: Vec::new(), written: None });
}

impl Record {
    fn path(&self, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", self.id))
    }

    fn write(&mut self, status: &str) {
        if self.lock.is_none() {
            if std::fs::create_dir_all(&self.dir).is_err() {
                return;
            }
            sweep(&self.dir);
            let Ok(f) = File::create(self.path("lock")) else { return };
            // a file system without locks still has the time of the last word
            let _ = f.lock();
            self.lock = Some(f);
        }
        self.written = Some(Instant::now());
        let text = self.head.clone().with("status", Json::str(status)).with("updated", Json::num(now())).with("solves", Json::Arr(self.solves.iter().map(Entry::json).collect())).to_string();
        // a reader sees the old record or the new one, never half of one
        let part = self.path("tmp");
        if std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, self.path("json"))).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }
}

/// Removes records of processes that ended a while ago.
fn sweep(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > OLD);
        if old && lock_is_free(&p.with_extension("lock")) != Some(false) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// `None` when there is no such file, or it cannot be tested.
fn lock_is_free(p: &Path) -> Option<bool> {
    let f = File::open(p).ok()?;
    match f.try_lock() {
        Ok(()) => Some(true),
        Err(TryLockError::WouldBlock) => Some(false),
        Err(_) => None,
    }
}

/// Changes the entry of a setup, made if it is new. Writes at once, or (`soon`) only when the
/// last write is long enough ago.
fn change(setup: &str, part: &str, soon: bool, f: impl FnOnce(&mut Entry)) {
    let Ok(mut all) = RECORD.lock() else { return };
    let Some(r) = all.as_mut() else { return };
    let i = r.solves.iter().position(|e| e.setup == setup).unwrap_or_else(|| {
        r.solves.push(Entry::new("structure", setup, part));
        r.solves.len() - 1
    });
    f(&mut r.solves[i]);
    // stored results alone are no news: the file appears with the first real solve
    let news = r.solves.iter().any(|e| !matches!(e.status, "queued" | "stored"));
    if news && !(soon && r.written.is_some_and(|t| t.elapsed() < EVERY)) {
        r.write("running");
    }
}

/// These setups are next, in this order.
pub fn queue(setups: &[(&str, &str)]) {
    for (setup, part) in setups {
        change(setup, part, true, |_| {});
    }
}

/// The result was already there.
pub fn stored(setup: &str) {
    change(setup, "", true, |e| {
        if e.status == "queued" || e.status == "waiting" {
            e.status = "stored";
        }
    });
}

/// Another process or run is solving; this one waits for it.
pub fn waiting(setup: &str) {
    change(setup, "", true, |e| e.status = "waiting");
}

pub fn started(setup: &str, estimate: f64, push_only: bool) {
    change(setup, "", false, |e| {
        let again = e.status == "solved" || e.status == "stored";
        *e = Entry { status: "running", started: Some(Instant::now()), estimate, push_only, again, ..Entry::new(e.solver, &e.setup, &e.part) }
    });
}

/// Where an airflow solve runs: expected at first, then as the engine says.
pub fn path(setup: &str, on: crate::airflow_host::RanOn, fell_back: Option<&str>) {
    change(setup, "", false, |e| {
        e.ran_on = Some(on.label());
        e.fell_back = fell_back.map(str::to_string);
    });
}

/// How long the whole solve takes, told again from the pace seen.
pub fn expect(setup: &str, seconds: f64) {
    change(setup, "", true, |e| e.estimate = seconds);
}

/// The engine is one step further. Cheap: called for every iteration.
pub fn step(setup: &str, s: &Step) {
    change(setup, "", true, |e| {
        if s.iteration == 0 && s.cells == 0 {
            // it starts on a grid
            e.stage = "grid";
            e.pass += 1;
            (e.curve, e.stride, e.seen) = (Vec::new(), 1, 0);
        } else if e.stage == "solve" && e.step.as_ref().is_some_and(|l| l.iteration == s.iteration && l.residual == s.residual) {
            // the solver's last word, said again: now the stresses are read
            e.stage = "results";
        } else {
            e.stage = "solve";
            if s.residual > 0.0 {
                e.point(s.residual);
            }
        }
        e.step = Some(s.clone());
    });
}

/// The same for `flow()` setups.
pub fn queue_flows(setups: &[&str]) {
    for setup in setups {
        change(setup, "", true, |e| e.solver = "airflow");
    }
}

/// Does a viewer look on? Pictures of a run in progress are made only then.
pub(crate) fn listening() -> bool {
    RECORD.lock().is_ok_and(|r| r.is_some())
}

/// The airflow engine is further. `stage` is `rough` for the quick run on a coarse grid, then
/// `solve`; the residual is the drift of the averages.
pub fn flow_step(setup: &str, s: &crate::airflow_host::Step) {
    // the picture first: who reads the record finds it
    let picture = s.preview.as_ref().and_then(|p| {
        let all = RECORD.lock().ok()?;
        let r = all.as_ref()?;
        let e = r.solves.iter().position(|e| e.setup == setup)?;
        r.lock.as_ref()?;
        let address = std::sync::Arc::as_ptr(p) as *const u8 as usize;
        (r.solves[e].drawn != address).then(|| (r.dir.clone(), format!("{}-{e}", r.id), address, p.clone()))
    });
    let mut drawn = None;
    if let Some((dir, name, address, p)) = picture {
        let put = |ext: &str, bytes: &[u8]| {
            let part = dir.join(format!("{name}.{ext}.tmp"));
            std::fs::write(&part, bytes).and_then(|_| std::fs::rename(&part, dir.join(format!("{name}.{ext}"))))
        };
        if put("slice", &p.0).and_then(|_| put("lines", &p.1)).is_ok() {
            drawn = Some((name, address));
        }
    }
    change(setup, "", true, |e| {
        let stage = if s.rough { "rough" } else { "solve" };
        if e.stage != stage {
            e.stage = stage;
            e.pass += 1;
            (e.curve, e.stride, e.seen) = (Vec::new(), 1, 0);
        }
        if s.drift.is_finite() && s.drift > 0.0 {
            e.point(s.drift);
        }
        let left = |to: usize| if s.cells_per_second > 0.0 { Json::num(to.saturating_sub(s.step) as f64 * s.cells as f64 / s.cells_per_second) } else { Json::Null };
        let before = e.flow.take();
        let preview = match drawn {
            Some((name, address)) => {
                e.drawn = address;
                Json::obj().with("slice", Json::str(format!("{name}.slice"))).with("lines", Json::str(format!("{name}.lines"))).with("time", Json::num(now()))
            }
            None => before.and_then(|j| j.get("preview").cloned()).unwrap_or(Json::Null),
        };
        let measures = s.measures.iter().map(|(name, mean, sem, settled)| Json::obj().with("name", Json::str(name)).with("mean", Json::num(*mean)).with("error", Json::num(*sem)).with("settled", Json::Bool(*settled)));
        e.flow = Some(
            Json::obj()
                .with("grid", Json::num(s.grid))
                .with("cells", Json::int(s.cells))
                .with("step", Json::int(s.step))
                .with("min_steps", Json::int(s.min_steps))
                .with("max_steps", Json::int(s.max_steps))
                .with("drift", if s.drift.is_finite() { Json::num(s.drift) } else { Json::Null })
                .with("least_seconds_left", left(s.min_steps))
                .with("most_seconds_left", left(s.max_steps))
                .with("measures", Json::Arr(measures.collect()))
                .with("preview", preview),
        );
    });
}

/// The same for `lighten()`.
pub fn queue_lighten(setups: &[(&str, &str)]) {
    for (setup, part) in setups {
        change(setup, part, true, |e| e.solver = "lighten");
    }
}

/// The lightening engine is further. `stage` is the engine's word: `envelope` (the part as
/// drawn), `optimise`, `shape`, `verify`. `kept` and `target` are shares of the original volume.
pub fn lighten_step(setup: &str, stage: &'static str, iteration: usize, of: usize, kept: f64, target: Option<f64>) {
    change(setup, "", true, |e| {
        if e.stage != stage {
            e.stage = stage;
            e.pass += 1;
        }
        e.lighten = Some(
            Json::obj()
                .with("iteration", Json::int(iteration))
                .with("of", Json::int(of))
                .with("kept", if kept.is_finite() { Json::num(kept) } else { Json::Null })
                .with("target", Json::opt(target, Json::num)),
        );
    });
}

/// Nothing new, but still alive.
pub fn alive(setup: &str) {
    change(setup, "", true, |_| {});
}

pub fn ended(setup: &str, status: &'static str, reason: Option<&str>) {
    change(setup, "", false, |e| {
        if let Some(t) = e.started.take() {
            e.seconds = t.elapsed().as_secs_f64();
        }
        e.status = status;
        e.reason = reason.map(str::to_string);
    });
}

/// The command is over.
pub(crate) fn end() {
    if let Some(mut r) = RECORD.lock().ok().and_then(|mut r| r.take()) {
        if r.lock.is_some() {
            r.write("done");
        }
    }
}

/// The records of a design, oldest first. One that says "running" without a living process
/// comes back as "lost".
pub fn recent(design: &Path) -> Json {
    let design = std::fs::canonicalize(design).unwrap_or_else(|_| design.to_path_buf());
    let want = design.to_string_lossy();
    let dir = dir(&design);
    let time = |j: &Json, key: &str| j.get(key).and_then(|x| x.as_f64()).unwrap_or(0.0);
    let mut found: Vec<Json> = Vec::new();
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.extension().map_or(true, |x| x != "json") {
            continue;
        }
        let Some(mut j) = std::fs::read_to_string(&p).ok().and_then(|t| Json::parse(&t).ok()) else { continue };
        if j.get("file").and_then(|f| f.as_str()) != Some(&want) {
            continue;
        }
        if j.get("status").and_then(|s| s.as_str()) == Some("running") {
            let dead = match lock_is_free(&p.with_extension("lock")) {
                Some(free) => free,
                None => now() - time(&j, "updated") > SILENT,
            };
            if dead {
                // it may have finished between the two looks
                match std::fs::read_to_string(&p).ok().and_then(|t| Json::parse(&t).ok()) {
                    Some(k) if k.get("status").and_then(|s| s.as_str()) == Some("done") => j = k,
                    _ => j.set("status", Json::str("lost")),
                }
            }
        }
        found.push(j);
    }
    found.sort_by(|a, b| time(a, "started").total_cmp(&time(b, "started")));
    let from = found.len().saturating_sub(4);
    Json::Arr(found.split_off(from))
}
