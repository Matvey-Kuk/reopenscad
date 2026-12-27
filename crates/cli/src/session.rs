//! One run of the main loop: read a design, build it, run its checks, find collisions.
//! `check`, `measure` and `export` all start here.

use crate::build::{build_scene, BuildError, Built, Cache, Mesher, OpStats, Pool};
use crate::host::EngineHost;
use reopenscad_lang::{evaluate, CheckStatus, EvalOptions, FsLoader, Loader, Scene, Span};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

/// `case.reopenscad#Lid`, `case.reopenscad@HEAD~1`, or both: `case.reopenscad@HEAD~1#Lid`.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub path: String,
    pub part: Option<String>,
    pub rev: Option<String>,
}

impl Address {
    pub fn parse(text: &str) -> Address {
        if Path::new(text).is_file() {
            return Address { path: text.to_string(), part: None, rev: None };
        }
        let (rest, part) = match text.split_once('#') {
            Some((f, p)) if !p.is_empty() => (f, Some(p.to_string())),
            _ => (text, None),
        };
        if Path::new(rest).is_file() {
            return Address { path: rest.to_string(), part, rev: None };
        }
        match rest.rsplit_once('@') {
            Some((f, r)) if !f.is_empty() && !r.is_empty() => Address { path: f.to_string(), part, rev: Some(r.to_string()) },
            _ => Address { path: rest.to_string(), part, rev: None },
        }
    }
}

/// Reads every file of a design from one git revision.
pub struct GitLoader {
    pub rev: String,
}

impl Loader for GitLoader {
    fn resolve(&self, path: &str, from: Option<&str>) -> String {
        FsLoader.resolve(path, from)
    }
    fn load(&self, canonical: &str) -> Result<String, String> {
        let p = Path::new(canonical);
        let dir = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let name = p.file_name().and_then(|n| n.to_str()).ok_or("bad file name")?;
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .arg("show")
            .arg(format!("{}:./{name}", self.rev))
            .output()
            .map_err(|e| format!("cannot run git: {e}"))?;
        if !out.status.success() {
            let msg = String::from_utf8_lossy(&out.stderr);
            return Err(format!("git has no `{name}` at revision `{}`: {}", self.rev, msg.lines().next().unwrap_or("").trim_start_matches("fatal: ")));
        }
        String::from_utf8(out.stdout).map_err(|_| "the file is not UTF-8 text".to_string())
    }
}

/// A build failure, ready to print: exit code 2.
#[derive(Clone, Debug, Default)]
pub struct Failure {
    pub message: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
    pub col: u32,
    /// `case.reopenscad:23`, or empty.
    pub location: String,
    pub at: Option<[f64; 3]>,
    /// Related places and hints: message, location.
    pub notes: Vec<(String, String)>,
    /// The source line and a caret line, for stderr.
    pub source: Option<String>,
    pub part: Option<String>,
    pub joint: Option<String>,
    pub unimplemented: bool,
    /// Every source file read before the failure, for the viewer's watch list.
    pub files: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct CheckResult {
    pub message: String,
    pub status: CheckStatus,
    pub detail: String,
    pub at: Option<[f64; 3]>,
    /// Every place the measurement refers to, with part names and labels: both sides of a
    /// gap, the contact of a travel and the part that blocks, both faces of the thinnest wall.
    /// Empty if none; otherwise the first one is `at`. The one with a `to` is a measured distance.
    pub marks: Vec<reopenscad_lang::Mark>,
    /// The parts the check's measurements named, in the order first named.
    pub parts: Vec<String>,
    /// How long the check took to evaluate.
    pub seconds: f64,
    pub state: String,
    /// Source text of the condition.
    pub text: String,
    pub file: String,
    pub line: u32,
    pub location: String,
    /// What a check that read a solved setup rests on.
    pub solver: Option<crate::solving::SolverNote>,
    /// The `loads()` and `flow()` setups it read.
    pub setups: Vec<String>,
    /// The measurements it asked for.
    pub calls: Vec<&'static str>,
    /// For a failed overhang check: what hangs, part by part.
    pub hangs: Vec<crate::host::Hangs>,
    /// For any overhang check: the parts of which nothing hangs because a printer manages what
    /// would (bridges, roofs of small holes), with what was not counted.
    pub managed: Vec<crate::host::Hangs>,
}

pub struct Run {
    pub scene: Scene,
    pub built: Built,
    pub checks: Vec<CheckResult>,
    /// Simulations that could not run and that no check reads: name, reason, location.
    pub errors: Vec<(String, String, String)>,
    /// The `loads()` setups, solved or not.
    pub solves: Vec<Arc<crate::solving::Solve>>,
    /// The `flow()` setups, solved or not.
    pub flows: Vec<Arc<crate::flowing::FlowSolve>>,
    /// The `lighten()` statements, run or not.
    pub lightened: Vec<Arc<crate::lightening::LightenSolve>>,
    /// What each part weighs, g, where that is known. Empty in a design without assemblies.
    pub masses: Vec<Option<f64>>,
    pub seconds: f64,
    pub timings: Timings,
}

#[derive(Clone, Debug, Default)]
pub struct Timings {
    pub evaluate: f64,
    pub build: f64,
    /// Seconds spent in the solver in this run, not counting stored results.
    pub solve: f64,
    pub checks: f64,
    pub ops: Vec<(&'static str, OpStats)>,
    pub memory_hits: usize,
    pub disk_hits: usize,
    pub built: usize,
    pub disk_writes: usize,
    pub disk_rejected: usize,
    pub disk_seconds: f64,
    /// Operations skipped by the developer switch: name, uses, location of the first.
    pub skipped: Vec<(String, usize, String)>,
}

impl Run {
    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|c| c.status == CheckStatus::Pass).count()
    }
    pub fn failed(&self) -> usize {
        self.checks.iter().filter(|c| c.status == CheckStatus::Fail).count()
    }
    pub fn unknown(&self) -> usize {
        self.checks.iter().filter(|c| c.status == CheckStatus::Unknown).count()
    }
    /// The flows left to be asked for (manual=true) that have no result.
    pub fn not_run(&self) -> impl Iterator<Item = &Arc<crate::flowing::FlowSolve>> {
        self.flows.iter().filter(|f| f.not_run())
    }
    /// True when every check passed and every simulation could run.
    pub fn ok(&self) -> bool {
        self.checks.iter().all(|c| c.status == CheckStatus::Pass) && self.errors.is_empty() && self.timings.skipped.is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub overrides: Vec<(String, String)>,
    pub expr: Option<String>,
    /// Leave the checks out.
    pub skip_checks: bool,
    /// The default solves nothing: setups without a stored result are unknown.
    pub solve: crate::solving::SolveOptions,
}

/// A loader whose main file has extra statements after its last line.
struct Appending {
    inner: Box<dyn Loader>,
    main: String,
    text: String,
}

impl Loader for Appending {
    fn resolve(&self, path: &str, from: Option<&str>) -> String {
        self.inner.resolve(path, from)
    }
    fn load(&self, canonical: &str) -> Result<String, String> {
        let text = self.inner.load(canonical)?;
        Ok(if canonical == self.main { format!("{}\n{}\n", text.trim_end_matches('\n'), self.text) } else { text })
    }
}

pub struct Session {
    pub address: Address,
    loader: Box<dyn Loader>,
    pub cache: Cache,
    pub pool: Pool,
    pub cancel: Arc<AtomicBool>,
    /// Solved setups.
    pub solves: crate::solving::Store,
    threads: usize,
    /// Problems that do not stop the run, for stderr.
    pub notices: Vec<String>,
    /// What `append` added.
    also: Option<String>,
}

fn file_of(scene_files: &reopenscad_lang::Files, span: Span) -> String {
    scene_files.path(span.file).to_string()
}

impl Session {
    /// Open a design by address. `disk_cache` turns the `.cache/` directory on.
    pub fn open(address: &str, disk_cache: bool, threads: Option<usize>) -> Session {
        let address = Address::parse(address);
        let loader: Box<dyn Loader> = match &address.rev {
            Some(rev) => Box::new(GitLoader { rev: rev.clone() }),
            None => Box::new(FsLoader),
        };
        let mut notices = Vec::new();
        let dir: PathBuf = Path::new(&address.path).parent().filter(|d| !d.as_os_str().is_empty()).map_or(PathBuf::from("."), |d| d.to_path_buf());
        let on_disk = disk_cache && std::env::var_os("REOPENSCAD_NO_CACHE").is_none();
        let solves = crate::solving::Store::new(on_disk.then_some(dir.as_path()));
        let cache = if on_disk {
            let (c, warn) = Cache::for_design_dir(&dir);
            notices.extend(warn);
            c
        } else {
            Cache::memory()
        };
        let pool = match threads {
            Some(n) => Pool::new(n),
            None => Pool::with_default_threads(),
        };
        Session { address, loader, cache, pool, cancel: Arc::new(AtomicBool::new(false)), solves, threads: threads.unwrap_or(0), notices, also: None }
    }

    /// Adds statements after the last line of the design, as if they were written there: they
    /// see its variables, modules and parts, and its own parts and checks stay.
    pub fn append(&mut self, statements: &str) {
        let inner = std::mem::replace(&mut self.loader, Box::new(FsLoader));
        let main = inner.resolve(&self.address.path, None);
        self.loader = Box::new(Appending { inner, main, text: statements.to_string() });
        self.also = Some(statements.to_string());
    }

    pub fn loader(&self) -> &dyn Loader {
        &*self.loader
    }

    /// Evaluate only: what `info` needs.
    pub fn evaluate(&self, opts: &RunOptions) -> Result<Scene, Failure> {
        let eval = EvalOptions { overrides: opts.overrides.clone(), expr: opts.expr.clone(), cancel: Some(self.cancel.clone()), max_depth: 0 };
        evaluate(&self.address.path, &*self.loader, &EngineHost::before_build(), &eval).map_err(|f| lang_failure(&f.diagnostic, &f.files))
    }

    /// Reads solved setups for expressions and measurement files.
    pub fn solver<'a>(&'a self, scene: &'a Scene, built: &'a Built, opts: &RunOptions) -> crate::solving::Solver<'a> {
        let mut solver = crate::solving::Solver::new(scene, built, &self.solves, opts.solve.clone(), self.threads, &self.cancel);
        solver.check = self.check_command(opts);
        solver
    }

    /// `reopenscad check case.reopenscad -D wall=3`: with all that decides which results count.
    fn check_command(&self, opts: &RunOptions) -> String {
        use crate::report::word;
        let rev = self.address.rev.as_ref().map_or(String::new(), |r| format!("@{r}"));
        let mut c = format!("reopenscad check {}", word(&format!("{}{rev}", self.address.path)));
        opts.overrides.iter().for_each(|(name, value)| c.push_str(&format!(" -D {}", word(&format!("{name}={value}")))));
        opts.expr.iter().for_each(|e| c.push_str(&format!(" --expr {}", word(e))));
        self.also.iter().for_each(|e| c.push_str(&format!(" --also {}", word(e))));
        c.push_str(opts.solve.gpu.map_or("", |on| if on { " --gpu" } else { " --no-gpu" }));
        c
    }

    /// Evaluate, build, run the checks.
    pub fn run(&self, opts: &RunOptions) -> Result<Run, Failure> {
        let started = Instant::now();
        let mut timings = Timings::default();
        let scene = self.evaluate(opts)?;
        timings.evaluate = started.elapsed().as_secs_f64();
        let opts = &RunOptions { solve: opts.solve.with_needs(&scene), ..opts.clone() };

        let t = Instant::now();
        let mut mesher = Mesher::new(&self.cache, &self.pool, &self.cancel);
        mesher.skip_unimplemented = std::env::var_os("REOPENSCAD_DEV_SKIP_UNIMPLEMENTED").is_some();
        mesher.validate_all = std::env::var_os("REOPENSCAD_DEV_VALIDATE").is_some();
        let before = cache_counts(&self.cache);
        let mut built = crate::build::par::on_big_stack(|| build_scene(&scene, &mesher)).map_err(|e| build_failure(&e, &scene))?;
        timings.build = t.elapsed().as_secs_f64();
        timings.ops = mesher.stats();
        timings.skipped = mesher.skipped().into_iter().map(|(op, n, src)| (op.to_string(), n, scene.source_location(src))).collect();
        let after = cache_counts(&self.cache);
        timings.memory_hits = after.0 - before.0;
        timings.disk_hits = after.1 - before.1;
        timings.built = after.2 - before.2;
        timings.disk_writes = after.3 - before.3;
        timings.disk_rejected = after.4 - before.4;
        timings.disk_seconds = (after.5 - before.5) as f64 / 1e9;

        let mut lightening = 0.0;
        if !scene.lightens.is_empty() {
            let (lightened, parts) = {
                let mut original = self.solver(&scene, &built, opts);
                original.original = true;
                crate::lightening::stage(&original, &mesher)?
            };
            lightening = lightened.iter().map(|l| l.seconds).sum();
            built = crate::build::assemble(&scene, &mesher, parts, lightened).map_err(|e| build_failure(&e, &scene))?;
        }

        let host = EngineHost::new(&built).with_pool(&self.pool);
        let t = Instant::now();
        let mut checks = Vec::with_capacity(scene.checks.len());
        let (mut solves, mut flows, mut masses, mut errors) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        if !opts.skip_checks {
            let solver = self.solver(&scene, &built, opts);
            solver.solve_all()?;
            let judged = solver.judge_all(&host, &self.pool)?;
            errors = solver.errors(&judged);
            for (c, j) in scene.checks.iter().zip(judged) {
                if let Some(d) = &j.outcome.error {
                    // a mistake in the check itself, or a measurement the engine lacks: not a result
                    let mut f = lang_failure(d, &scene.files);
                    f.unimplemented = d.message.contains("not implemented yet");
                    f.notes.insert(0, (format!("in check \"{}\"", label(c)), String::new()));
                    return Err(f);
                }
                let mut r = result_of(&solver, j, label(c), c.text.clone(), c.span);
                if r.calls.iter().any(|c| matches!(*c, "overhang" | "overhangs")) {
                    let (hangs, managed) = host.found_hanging(&r.parts, r.at).into_iter().partition(|h| h.area > 0.0);
                    r.managed = managed;
                    if r.status != CheckStatus::Pass {
                        r.hangs = hangs;
                    }
                }
                checks.push(r);
            }
            solves = solver.solves();
            flows = solver.flow_solves();
            timings.solve = solves.iter().map(|s| s.seconds).chain(flows.iter().map(|s| s.seconds)).sum();
            if !scene.assemblies.is_empty() {
                masses = (0..built.parts.len()).map(|i| solver.mass(i).ok()).collect();
            }
        }
        timings.checks = (t.elapsed().as_secs_f64() - timings.solve).max(0.0);
        timings.solve += lightening;

        drop(host);
        let mut run = Run { scene, built, checks, errors, solves, flows, lightened: Vec::new(), masses, seconds: started.elapsed().as_secs_f64(), timings };
        run.lightened = crate::lightening::finished(&run);
        Ok(run)
    }
}

fn result_of(solver: &crate::solving::Solver<'_>, j: crate::solving::Judged, message: String, text: String, span: Span) -> CheckResult {
    let (o, scene) = (j.outcome, solver.scene);
    let mut parts = j.parts;
    let overlaps = j.calls.contains(&"overlaps");
    for p in o.marks.iter().filter(|_| overlaps).filter_map(|m| m.part.as_ref()) {
        if !parts.contains(p) {
            parts.push(p.clone());
        }
    }
    // it asked about all parts
    let all = overlaps && o.status == CheckStatus::Unknown;
    let mut setups: Vec<String> = j.read.iter().map(|i| solver.setup_name(*i).to_string()).collect();
    // it reads a lightening, or waits for one
    let reads = j.calls.iter().any(|c| crate::lightening::is_lighten_function(c));
    setups.extend(solver.built.lightened.iter().filter(|l| (all || parts.contains(&l.part)) && (reads || l.pending().is_some())).map(|l| l.name.clone()));
    CheckResult { message, status: o.status, detail: o.detail, at: o.at, marks: o.marks, parts, seconds: j.seconds, state: j.state, text, file: file_of(&scene.files, span), line: span.line, location: scene.files.location(span), solver: j.note, setups, calls: j.calls, hangs: Vec::new(), managed: Vec::new() }
}

fn label(c: &reopenscad_lang::Check) -> String {
    if c.message.is_empty() {
        c.text.clone()
    } else {
        c.message.clone()
    }
}

fn cache_counts(c: &Cache) -> (usize, usize, usize, usize, usize, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    let s = &c.stats;
    (s.memory_hits.load(Relaxed), s.disk_hits.load(Relaxed), s.built.load(Relaxed), s.disk_writes.load(Relaxed), s.disk_rejected.load(Relaxed), s.disk_nanos.load(Relaxed))
}

/// A language diagnostic as a printable failure.
pub fn lang_failure(d: &reopenscad_lang::Diagnostic, files: &reopenscad_lang::Files) -> Failure {
    let source = files.line_text(d.span).map(|line| {
        let shown = line.trim_end();
        let mut caret = String::new();
        for (i, c) in shown.chars().enumerate() {
            if i + 1 >= d.span.col as usize {
                break;
            }
            caret.push(if c == '\t' { '\t' } else { ' ' });
        }
        format!("    | {shown}\n    | {caret}^")
    });
    Failure {
        message: d.message.clone(),
        kind: d.kind.as_str().to_string(),
        file: files.path(d.span.file).to_string(),
        line: d.span.line,
        col: d.span.col,
        location: files.location(d.span),
        at: None,
        notes: d.notes.iter().map(|n| (n.message.clone(), files.location(n.span))).collect(),
        source,
        files: files.files.iter().map(|f| f.path.clone()).collect(),
        ..Failure::default()
    }
}

/// Lines of some source ids as a short list: `case.reopenscad:12, :14, :15 and 9 more lines`.
fn lines_of(scene: &Scene, ids: &[u32]) -> String {
    let mut spans: Vec<Span> = ids.iter().map(|i| scene.source(*i)).filter(|s| s.is_known()).collect();
    spans.sort_by_key(|s| (s.file, s.line));
    spans.dedup_by_key(|s| (s.file, s.line));
    if spans.is_empty() {
        return String::new();
    }
    const SHOWN: usize = 6;
    let mut out = String::new();
    let mut last_file = 0;
    for s in spans.iter().take(SHOWN) {
        if !out.is_empty() {
            out.push_str(", ");
        }
        if s.file != last_file {
            out.push_str(&scene.files.location(*s));
            last_file = s.file;
        } else {
            out.push_str(&format!(":{}", s.line));
        }
    }
    if spans.len() > SHOWN {
        out.push_str(&format!(" and {} more lines", spans.len() - SHOWN));
    }
    out
}

/// A build error as a printable failure, with source ids turned into lines.
pub fn build_failure(e: &BuildError, scene: &Scene) -> Failure {
    let span = match scene.source(e.src) {
        s if s.is_known() => s,
        _ => e.span.unwrap_or(Span::NONE),
    };
    let mut message = e.message.clone();
    match (&e.part, &e.joint) {
        (Some(p), Some(j)) => message.push_str(&format!(" (part \"{p}\", joint \"{j}\")")),
        (Some(p), None) => {
            if !message.contains(&format!("\"{p}\"")) && !scene.parts.iter().any(|x| x.implicit) {
                message.push_str(&format!(" (part \"{p}\")"));
            }
        }
        (None, Some(j)) => message.push_str(&format!(" (joint \"{j}\")")),
        (None, None) => {}
    }
    let mut notes = Vec::new();
    for (what, ids) in &e.related {
        let lines = lines_of(scene, ids);
        if !lines.is_empty() {
            notes.push((what.clone(), lines));
        }
    }
    let d = reopenscad_lang::Diagnostic::new(reopenscad_lang::ErrorKind::Geometry, span, "");
    let mut f = lang_failure(&d, &scene.files);
    f.message = message;
    f.at = e.at;
    f.notes = notes;
    f.part = e.part.clone();
    f.joint = e.joint.clone();
    f.unimplemented = e.unimplemented;
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = Address::parse("case.reopenscad#Lid");
        assert_eq!((a.path.as_str(), a.part.as_deref(), a.rev.as_deref()), ("case.reopenscad", Some("Lid"), None));
        let a = Address::parse("dir/case.reopenscad@HEAD~1");
        assert_eq!((a.path.as_str(), a.part.as_deref(), a.rev.as_deref()), ("dir/case.reopenscad", None, Some("HEAD~1")));
        let a = Address::parse("case.reopenscad@v1.2#Clip 3");
        assert_eq!((a.path.as_str(), a.part.as_deref(), a.rev.as_deref()), ("case.reopenscad", Some("Clip 3"), Some("v1.2")));
        let a = Address::parse("plain.reopenscad");
        assert_eq!((a.path.as_str(), a.part, a.rev), ("plain.reopenscad", None, None));
    }
}
