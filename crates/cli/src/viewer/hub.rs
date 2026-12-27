//! One viewer for many designs.
//!
//! `reopenscad open FILE` finds the viewer that runs and gives it the file; only when there is
//! none does it serve the page itself. A request names its design with `?file=/abs/path`. Only
//! designs given through `open` are served: the list is kept in the person's cache folder, so an
//! address still works after a restart, and a page can never add to it.
//!
//! What a running viewer leaves for the next `open` is `viewer-PORT.json`, readable by its owner
//! only. The secret in it is what lets `open` add a design; nobody else on the machine can.

use super::http::{Request, Response};
use super::refuse::Refusal;
use super::{watch, Shared, State, Status};
use crate::comments::Store;
use crate::json::Json;
use crate::session::Session;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Designs kept in the list, the newest first.
const KEEP: usize = 40;
/// A design that no page has shown for this long is put down; the next request builds it again.
const IDLE: Duration = Duration::from_secs(600);
/// The header that carries the secret.
const TOKEN: &str = "x-viewer-token";

/// How a design is built, as its `open` asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct How {
    pub disk_cache: bool,
    pub threads: Option<usize>,
}

struct Known {
    path: String,
    /// Seconds since 1970 of the last `open`.
    opened: f64,
    how: How,
    /// What the last build came to, for the list.
    last: Json,
    awake: Option<Arc<Shared>>,
}

pub struct Hub {
    pub port: u16,
    pub assets: Option<PathBuf>,
    pub connections: AtomicUsize,
    token: String,
    /// Where the list is kept; `None` for a viewer on any free port, which nobody can find again.
    list: Option<PathBuf>,
    designs: Mutex<Vec<Known>>,
    /// What the designs include, to put a study under its design.
    files: Mutex<super::related::Files>,
    /// The answer about what runs, for all the tabs that ask within a second.
    running: Mutex<Option<(Instant, Json)>>,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

fn folder() -> Option<PathBuf> {
    let set = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|h| h.join(".cache"))).or_else(|| set("LOCALAPPDATA"))?;
    Some(dir.join("reopenscad"))
}

/// Whole or not at all, and for the owner's eyes only.
fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension(format!("{}.part", std::process::id()));
    let _ = std::fs::remove_file(&part);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&part)?.write_all(text.as_bytes())?;
    std::fs::rename(&part, path)
}

/// 128 bits nobody can guess: the standard library seeds its hashers from the system.
fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    let one = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", one(), one())
}

/// When this program was built, seconds since 1970. It is in the program itself: the file on the
/// disk may be another one by now, and a copy of an old program has a new file time.
pub fn built() -> u64 {
    env!("REOPENSCAD_BUILT").parse().unwrap_or(0)
}

/// The start of what `reopenscad --version` prints after the number.
fn short() -> &'static str {
    let id = env!("REOPENSCAD_ENGINE_HASH");
    &id[..id.len().min(7)]
}

/// Which build serves, for the page: it loads itself anew when that changes.
pub fn program_json() -> Json {
    Json::obj().with("id", Json::str(short())).with("built", Json::num(built() as f64))
}

/// The versions of everything that computes a result.
fn engines() -> String {
    [crate::ENGINE_VERSION, env!("REOPENSCAD_SOLVER_HASH"), env!("REOPENSCAD_FLOW_HASH"), env!("REOPENSCAD_LIGHTEN_HASH")].join(" ")
}

/// `http://127.0.0.1:7373/?file=/Users/me/case.reopenscad`
pub fn url(port: u16, design: &Path) -> String {
    let mut s = format!("http://127.0.0.1:{port}/?file=");
    for b in design.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

impl Hub {
    pub fn new(port: u16, assets: Option<PathBuf>, shared: bool, findable: bool) -> Hub {
        let dir = folder().filter(|_| findable);
        let hub = Hub {
            port,
            token: secret(),
            list: dir.as_ref().map(|d| d.join(if shared { "designs.json".to_string() } else { format!("designs-{port}.json") })),
            designs: Mutex::new(Vec::new()),
            files: Mutex::default(),
            running: Mutex::default(),
            connections: AtomicUsize::new(0),
            assets,
        };
        if let Some(text) = hub.list.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            let old = Json::parse(&text).ok();
            let rows = old.as_ref().and_then(|j| j.get("designs")).and_then(|d| d.as_arr()).unwrap_or(&[]);
            *hub.designs.lock().unwrap() = rows
                .iter()
                .filter_map(|r| {
                    let threads = r.get("threads").and_then(|t| t.as_f64()).map(|n| n as usize);
                    let how = How { disk_cache: r.get("cache").and_then(|c| c.as_bool()).unwrap_or(true), threads };
                    Some(Known { path: r.get("path")?.as_str()?.to_string(), opened: r.get("opened")?.as_f64()?, how, last: r.get("last").cloned().unwrap_or(Json::Null), awake: None })
                })
                .collect();
        }
        if let Some(dir) = dir {
            let card = Json::obj()
                .with("token", Json::str(&hub.token))
                .with("shared", Json::Bool(shared))
                .with("built", Json::num(built() as f64))
                .with("pid", Json::num(std::process::id() as f64))
                .with("engines", Json::str(engines()))
                .with("assets", Json::opt(hub.assets.as_ref(), |a| Json::str(a.to_string_lossy())));
            if let Err(e) = write_private(&dir.join(format!("viewer-{port}.json")), &card.to_string()) {
                crate::viewer::say!("  warn   the next `open` will not find this viewer: {e}");
            }
        }
        hub
    }

    fn save(&self, designs: &[Known]) {
        let Some(path) = &self.list else { return };
        let row = |k: &Known| Json::obj().with("path", Json::str(&k.path)).with("opened", Json::num(k.opened)).with("cache", Json::Bool(k.how.disk_cache)).with("threads", Json::opt(k.how.threads, Json::int)).with("last", k.last.clone());
        // losing the list costs a second `open`, never a request
        let _ = write_private(path, &Json::obj().with("designs", Json::Arr(designs.iter().map(row).collect())).to_string());
    }

    /// `open` gives a design: from now on it is served.
    pub fn add(self: &Arc<Hub>, design: &Path, how: How) {
        let path = design.to_string_lossy().to_string();
        let mut all = self.designs.lock().unwrap();
        let mut known = match all.iter().position(|k| k.path == path) {
            Some(i) => all.remove(i),
            None => Known { path, opened: 0.0, how, last: Json::Null, awake: None },
        };
        known.opened = now();
        if known.awake.is_none() {
            known.how = how;
        }
        self.wake(&mut known);
        all.insert(0, known);
        while all.len() > KEEP {
            // the oldest that no page shows
            let Some(i) = all.iter().rposition(|k| k.awake.is_none()) else { break };
            all.remove(i);
        }
        self.save(&all);
    }

    /// Takes in a study of a design that is open, built the same way.
    pub fn take(self: &Arc<Hub>, study: &Path, design: &str) {
        let how = {
            let all = self.designs.lock().unwrap();
            let path = study.to_string_lossy();
            if all.iter().any(|k| k.path == path) {
                return;
            }
            let Some(k) = all.iter().find(|k| k.path == design) else { return };
            k.how
        };
        crate::viewer::say!("  added  {}  a study of {}", crate::report::file_name(&study.to_string_lossy()), crate::report::file_name(design));
        self.add(study, how);
    }

    /// What the last build of an opened design came to; `None` for a file that is not open.
    pub fn last(&self, path: &str) -> Option<Json> {
        self.designs.lock().unwrap().iter().find(|k| k.path == path).map(|k| k.last.clone())
    }

    fn wake(self: &Arc<Hub>, known: &mut Known) -> Arc<Shared> {
        if let Some(s) = &known.awake {
            s.touch();
            return s.clone();
        }
        let design = PathBuf::from(&known.path);
        let shared = Arc::new(Shared {
            comments: Store::for_design(&design),
            pace: super::pace::Pace::of(&design, known.how.disk_cache),
            design,
            state: Mutex::new(State { run: format!("{:x}", (now() * 1e6) as u64), revision: 0, status: Status::Starting, building: true, build: None, error: None, model: None, comments_revision: 1, activity_revision: 1, progress: "[]".into(), related: "[]".into(), seq: 1 }),
            changed: Condvar::new(),
            used: Mutex::new(Instant::now()),
        });
        let (hub, s, how) = (self.clone(), shared.clone(), known.how);
        std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || {
                let session = Session::open(&s.design.to_string_lossy(), how.disk_cache, how.threads);
                for n in &session.notices {
                    crate::viewer::say!("  warn   {n}");
                }
                watch(hub, s, session)
            })
            .expect("the watcher thread starts");
        known.awake = Some(shared.clone());
        shared
    }

    /// The design a request is about: the one it names, or the only one there is.
    pub fn design(self: &Arc<Hub>, req: &Request) -> Result<Arc<Shared>, Response> {
        let mut all = self.designs.lock().unwrap();
        let known = match req.param("file") {
            Some(want) => all.iter_mut().find(|k| k.path == want).ok_or_else(|| Refusal::of(want, self.named_port()).api())?,
            None if all.len() == 1 => &mut all[0],
            None => return Err(Response::error(400, "no_file", "say which design: add `file=` with its path as listed by /api/designs")),
        };
        if known.awake.is_none() && !Path::new(&known.path).is_file() {
            return Err(Refusal::gone().api());
        }
        Ok(self.wake(known))
    }

    /// The port, where `open` needs it to find this viewer: a viewer apart has a list of its own.
    fn named_port(&self) -> Option<u16> {
        self.list.as_ref().filter(|p| !p.ends_with("designs.json")).map(|_| self.port)
    }

    /// Why the page of this address shows no design; `None` when it does, or when it is the list.
    pub fn refusal(&self, req: &Request) -> Option<Refusal> {
        let want = req.param("file")?;
        match self.designs.lock().unwrap().iter().find(|k| k.path == want) {
            None => Some(Refusal::of(want, self.named_port())),
            Some(k) if k.awake.is_none() && !Path::new(&k.path).is_file() => Some(Refusal::gone()),
            Some(_) => None,
        }
    }

    /// What a build came to, for the list.
    pub fn note(&self, shared: &Shared, last: Json) {
        let mut all = self.designs.lock().unwrap();
        let path = shared.design.to_string_lossy();
        if let Some(k) = all.iter_mut().find(|k| k.path == path) {
            k.last = last;
        }
        self.save(&all);
    }

    /// True when nobody has looked at the design for a while: it is put down, and its watcher ends.
    pub fn rests(&self, shared: &Arc<Shared>) -> bool {
        if shared.used.lock().unwrap().elapsed() < IDLE {
            return false;
        }
        let mut all = self.designs.lock().unwrap();
        // a request may have come in between
        if shared.used.lock().unwrap().elapsed() < IDLE {
            return false;
        }
        for k in all.iter_mut().filter(|k| k.awake.as_ref().is_some_and(|a| Arc::ptr_eq(a, shared))) {
            k.awake = None;
        }
        true
    }

    fn list_json(&self) -> Json {
        let rows = self.designs.lock().unwrap();
        let mut files = self.files.lock().unwrap();
        // the nearest opened design that it includes; a library without parts is none
        let mut of = |k: &Known| {
            let has_parts = |j: &Known| j.last.get("summary").and_then(|s| s.get("parts")).and_then(|n| n.as_f64()) != Some(0.0);
            files.under(&k.path).into_iter().find(|p| rows.iter().any(|j| j.path == *p && has_parts(j)))
        };
        let mut row = |k: &Known| {
            let path = Path::new(&k.path);
            Json::obj()
                .with("path", Json::str(&k.path))
                .with("name", Json::str(crate::report::file_name(&k.path)))
                .with("folder", Json::str(path.parent().map_or(String::new(), |p| p.to_string_lossy().to_string())))
                .with("opened", Json::str(crate::comments::iso_time(k.opened as u64)))
                .with("building", Json::Bool(k.awake.as_ref().is_some_and(|s| s.state.lock().unwrap().building)))
                .with("of", Json::opt(of(k), Json::str))
                .with("last", k.last.clone())
        };
        Json::obj().with("program", program_json()).with("designs", Json::Arr(rows.iter().filter(|k| Path::new(&k.path).is_file()).map(&mut row).collect()))
    }

    /// The opened designs with a simulation that runs, for the titles of tabs that nobody sees.
    /// Reads the records of the solvers only: no design is woken or kept awake by it.
    fn running_json(&self) -> Json {
        let mut kept = self.running.lock().unwrap();
        if let Some((at, j)) = &*kept {
            if at.elapsed() < Duration::from_secs(1) {
                return j.clone();
            }
        }
        let paths: Vec<String> = self.designs.lock().unwrap().iter().map(|k| k.path.clone()).collect();
        let is = |j: &Json| j.get("status").and_then(|s| s.as_str()) == Some("running");
        let mut found = Vec::new();
        for p in &paths {
            let runs: Vec<Json> = crate::progress::recent(Path::new(p)).as_arr().unwrap_or(&[]).iter().filter(|r| is(r)).cloned().collect();
            if !runs.is_empty() {
                let about = self.files.lock().unwrap().under(p).into_iter().filter(|q| paths.contains(q));
                found.push(Json::obj().with("path", Json::str(p)).with("about", Json::Arr(about.map(Json::str).collect())).with("runs", Json::Arr(runs)));
            }
        }
        let j = Json::obj().with("running", Json::Arr(found));
        *kept = Some((Instant::now(), j.clone()));
        j
    }

    /// The addresses that are about the viewer and not about one design. `Some(true)`: stop after
    /// the answer.
    pub fn route(self: &Arc<Hub>, req: &Request) -> Option<(Response, bool)> {
        let read = matches!(req.method.as_str(), "GET" | "HEAD");
        let done = |r: Response| Some((r, false));
        match (req.path.as_str(), read) {
            ("/api/viewer", true) => done(Response::json(200, &Json::obj().with("viewer", Json::str("reopenscad")))),
            ("/api/designs", true) => done(Response::json(200, &self.list_json())),
            ("/api/running", true) => done(Response::json(200, &self.running_json())),
            ("/api/open" | "/api/quit", false) => {
                // a page always says where it comes from, and no page may do this, not even ours
                let page = req.header("origin").is_some() || req.header("sec-fetch-site").is_some();
                if page || req.header(TOKEN) != Some(self.token.as_str()) {
                    return done(Response::error(403, "forbidden", "designs are added by `reopenscad open`, not by a page"));
                }
                if req.path == "/api/quit" {
                    return Some((Response::json(200, &Json::obj()), true));
                }
                let body = std::str::from_utf8(&req.body).ok().and_then(|t| Json::parse(t).ok()).unwrap_or(Json::Null);
                let Some(path) = body.get("path").and_then(|p| p.as_str()).and_then(|p| Path::new(p).canonicalize().ok()).filter(|p| p.is_file()) else {
                    return done(super::api::bad("give `path`, the design's file"));
                };
                self.add(&path, How { disk_cache: body.get("cache").and_then(|c| c.as_bool()).unwrap_or(true), threads: body.get("threads").and_then(|t| t.as_f64()).map(|n| n as usize) });
                done(Response::json(200, &Json::obj().with("url", Json::str(url(self.port, &path)))))
            }
            ("/api/open" | "/api/quit" | "/api/viewer" | "/api/designs" | "/api/running", _) => done(Response::error(405, "method_not_allowed", "not with this method")),
            _ => None,
        }
    }
}

// ---------- the side of `open` ----------

/// Whether the person can look at a design now.
pub enum Shown {
    /// No viewer runs.
    NoViewer,
    /// At this address.
    At(String),
    /// A viewer runs, and the design was not opened in it. `Some`: it is a separate one, on this port.
    Not(Option<u16>),
}

/// Asks the viewers that run, or the one on `port`, which designs they show. Starts nothing, adds
/// nothing, and waits a moment at most.
pub fn shown(design: &Path, port: Option<u16>) -> Shown {
    const WAIT: Duration = Duration::from_millis(300);
    let Ok(design) = design.canonicalize() else { return Shown::NoViewer };
    let Some(dir) = folder() else { return Shown::NoViewer };
    let mut cards: Vec<(bool, u16)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p: u16 = e.file_name().to_str()?.strip_prefix("viewer-")?.strip_suffix(".json")?.parse().ok()?;
            let j = Json::parse(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            Some((!j.get("shared")?.as_bool()?, p))
        })
        .filter(|c| port.is_none() || port == Some(c.1))
        .collect();
    // the one viewer for all designs first
    cards.sort_unstable();
    let started = Instant::now();
    let mut found = Shown::NoViewer;
    for (apart, p) in cards {
        if started.elapsed() > 2 * WAIT {
            break;
        }
        let Some(j) = ask_within(WAIT, p, "GET", "/api/designs", "", "") else { continue };
        let Some(rows) = j.get("designs").and_then(|d| d.as_arr()) else { continue };
        if rows.iter().any(|r| r.get("path").and_then(|p| p.as_str()) == Some(&*design.to_string_lossy())) {
            return Shown::At(url(p, &design));
        }
        if matches!(found, Shown::NoViewer) {
            found = Shown::Not(apart.then_some(p));
        }
    }
    found
}

/// The command that opens a design, ready to paste into a shell.
pub fn open_command(file: &str, port: Option<u16>) -> String {
    let plain = !file.is_empty() && !file.starts_with('-') && file.chars().all(|c| c.is_alphanumeric() || "/-_.,+:@".contains(c));
    let file = if plain { file.to_string() } else { format!("'{}'", file.replace('\'', "'\\''")) };
    format!("reopenscad open {file} --no-browser{}", port.map_or(String::new(), |p| format!(" --port {p}")))
}

/// A viewer that runs, as its card says.
pub struct Running {
    pub port: u16,
    token: String,
    shared: bool,
    /// 0 for one from before viewers said it: older than any that does.
    pub built: u64,
    pid: Option<u64>,
    engines: String,
    pub assets: Option<PathBuf>,
}

/// One request to a viewer on this machine; `None` when it does not answer as one.
fn ask(port: u16, method: &str, path: &str, token: &str, body: &str) -> Option<Json> {
    ask_within(Duration::from_secs(5), port, method, path, token, body)
}

fn ask_within(wait: Duration, port: u16, method: &str, path: &str, token: &str, body: &str) -> Option<Json> {
    let mut s = TcpStream::connect_timeout(&SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into(), wait.min(Duration::from_secs(1))).ok()?;
    s.set_read_timeout(Some(wait)).ok()?;
    s.set_write_timeout(Some(wait)).ok()?;
    write!(s, "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nX-Viewer-Token: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
    let mut all = Vec::new();
    s.take(1 << 20).read_to_end(&mut all).ok()?;
    let text = String::from_utf8(all).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    if head.split(' ').nth(1) != Some("200") {
        return None;
    }
    Json::parse(body).ok()
}

impl Running {
    /// The viewer on a port, when one of ours answers there.
    pub fn on(port: u16) -> Option<Running> {
        let j = Json::parse(&std::fs::read_to_string(folder()?.join(format!("viewer-{port}.json"))).ok()?).ok()?;
        let r = Running {
            port,
            token: j.get("token")?.as_str()?.to_string(),
            shared: j.get("shared")?.as_bool()?,
            built: j.get("built").and_then(|b| b.as_f64()).unwrap_or(0.0) as u64,
            pid: j.get("pid").and_then(|p| p.as_f64()).map(|p| p as u64),
            engines: j.get("engines")?.as_str()?.to_string(),
            assets: j.get("assets").and_then(|a| a.as_str()).map(PathBuf::from),
        };
        r.answers().then_some(r)
    }
    pub fn answers(&self) -> bool {
        ask(self.port, "GET", "/api/viewer", "", "").is_some_and(|j| j.get("viewer").and_then(|v| v.as_str()) == Some("reopenscad"))
    }
    pub fn is_shared(&self) -> bool {
        self.shared
    }
    /// Whether it serves the page this `open` asks for. One that asks for nothing takes any.
    pub fn has_assets(&self, wanted: Option<&Path>) -> bool {
        wanted.is_none() || self.assets.as_deref() == wanted
    }
    /// This program is newer: after an update the old viewer must not go on with the old engine and page.
    pub fn is_older(&self) -> bool {
        self.built < built()
    }
    /// One started with `--assets` belongs to someone who works on the page: it stays, unless this
    /// `open` was itself told to show that very page.
    pub fn gives_way(&self, told: Option<&Path>) -> bool {
        self.is_older() && (self.assets.is_none() || self.assets.as_deref() == told)
    }
    /// `built 2026-12-27T18:02:00Z`
    pub fn age(&self) -> String {
        if self.built == 0 { "from before viewers said when they were built".into() } else { format!("built {}", crate::comments::iso_time(self.built)) }
    }
    /// The one command that stops it.
    pub fn stop_command(&self) -> String {
        self.pid.map_or_else(|| format!("kill $(lsof -tiTCP:{} -sTCP:LISTEN)", self.port), |p| format!("kill {p}"))
    }
    /// Its results are computed by other engines than this program's.
    pub fn differs(&self) -> bool {
        self.engines != engines()
    }
    pub fn quit(&self) -> bool {
        ask(self.port, "POST", "/api/quit", &self.token, "{}").is_some()
    }
    /// Gives it a design; true when it took it.
    pub fn add(&self, design: &Path, how: How) -> bool {
        let body = Json::obj().with("path", Json::str(design.to_string_lossy())).with("cache", Json::Bool(how.disk_cache)).with("threads", Json::opt(how.threads, Json::int));
        ask(self.port, "POST", "/api/open", &self.token, &body.to_string()).is_some()
    }
}
