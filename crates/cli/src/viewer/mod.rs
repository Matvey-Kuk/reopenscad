//! The viewer's server: `reopenscad open`.
//!
//! It listens on 127.0.0.1 only, answers only requests whose `Host` and `Origin` name itself,
//! serves only the page's own assets and the files the opened designs use, watches those files
//! and rebuilds through the same session and cache as `check`. The page hears about changes
//! over Server-Sent Events. `viewer/API.md` is the contract with the page.

/// A line on stderr. Whoever started the viewer may have closed it: `eprintln!` would end the thread then.
macro_rules! say {
    ($($x:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($x)*);
    }};
}
pub(crate) use say;

pub mod api;
mod flow;
pub mod http;
pub mod hub;
mod pace;
mod refuse;
mod related;

use crate::comments::Store;
use crate::session::{Failure, Run, RunOptions, Session};
use http::{read_request, ReadError, Request, Response};
use hub::{How, Hub};
use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

include!(concat!(env!("OUT_DIR"), "/static_assets.rs"));

/// The first port tried when `--port` is not given.
pub const DEFAULT_PORT: u16 = 7373;
const MAX_CONNECTIONS: usize = 256;
const POLL: Duration = Duration::from_millis(200);

pub struct Options {
    /// The design file, absolute and without links.
    pub design: PathBuf,
    /// `None`: the one viewer, on the default port or the next free one. `Some(0)`: any free
    /// port, and nobody else finds it.
    pub port: Option<u16>,
    /// Serve the page from this folder instead of the copies in the binary.
    pub assets: Option<PathBuf>,
    pub how: How,
    /// The port of the viewer this one waited behind: the addresses people have must go on.
    pub after: Option<u16>,
    /// When the newest viewer it waited behind was built: an older program does not take its place.
    pub behind: u64,
}

/// Where a design is shown.
pub enum Place {
    /// In a viewer that ran already, with what to say when that is another build than this one.
    In(hub::Running, Option<String>),
    /// Here: this process is the viewer now.
    Here(TcpListener, Arc<Hub>),
}

/// One part's mesh, encoded for the page.
pub struct Blob {
    pub etag: String,
    pub bytes: Vec<u8>,
    pub vertices: usize,
    pub triangles: usize,
}

/// The last design that built.
pub struct Model {
    /// The revision counter's value when this model was built.
    pub revision: usize,
    pub run: Run,
    pub blobs: Vec<Blob>,
    /// The meshes of the pieces of split parts, in the order of `Built::pieces`.
    pub piece_blobs: Vec<Blob>,
    /// Every file the design uses: sources, imports, and the measurement file if there is one.
    pub files: Vec<String>,
    pub built: String,
    /// Search trees of posed parts, made when a measurement first needs one.
    pub indexes: Mutex<HashMap<(usize, usize), Arc<reopenscad_analysis::MeshIndex>>>,
    /// Answers of `/api/deviation`, by the question asked.
    pub deviations: Mutex<HashMap<String, Arc<Vec<u8>>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Nothing has been built yet.
    Starting,
    Ok,
    /// The last save did not build; the model shown is older.
    Error,
}

pub struct State {
    /// Another one each time the design is taken up: revisions count from the start again then.
    pub run: String,
    /// Counts build attempts. The page compares it with `model.revision`.
    pub revision: usize,
    pub status: Status,
    pub building: bool,
    /// The build that runs now.
    pub build: Option<Build>,
    pub error: Option<Failure>,
    pub model: Option<Arc<Model>>,
    pub comments_revision: usize,
    /// Goes up when an agent's command on this design starts or ends.
    pub activity_revision: usize,
    /// What `progress::recent` last said, as the page gets it.
    pub progress: String,
    /// The studies of this design and what runs on them, as the page gets it.
    pub related: String,
    /// Goes up with every change the page should hear about.
    pub seq: u64,
}

/// A build under way, and what earlier ones like it took.
#[derive(Clone, Copy, Debug)]
pub struct Build {
    /// `first`: the design was just taken up; `save`: a file changed; `results`: a simulation ended.
    pub why: &'static str,
    pub since: Instant,
    /// Seconds, or `None` when there is no earlier time to go by.
    pub expected: Option<f64>,
}

pub struct Shared {
    pub design: PathBuf,
    pub comments: Store,
    /// How long its work took before.
    pub pace: pace::Pace,
    pub state: Mutex<State>,
    pub changed: Condvar,
    /// When a page last asked for something.
    pub used: Mutex<Instant>,
}

impl Shared {
    pub fn touch(&self) {
        *self.used.lock().unwrap() = Instant::now();
    }
    fn bump(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.state.lock().unwrap();
        f(&mut s);
        s.seq += 1;
        drop(s);
        self.changed.notify_all();
    }
}

type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &str) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn stamps(paths: &[String]) -> Vec<Stamp> {
    paths.iter().map(|p| stamp(p)).collect()
}

/// Build once and store the result. Returns the files to watch from now on.
fn rebuild(hub: &Hub, shared: &Shared, session: &Session, previous: &[String], why: &'static str) -> Vec<String> {
    let since = Instant::now();
    let size: u64 = if previous.is_empty() { stamp(&shared.design.to_string_lossy()).map_or(0, |s| s.1) } else { stamps(previous).iter().flatten().map(|s| s.1).sum() };
    let expected = shared.pace.expect(why, size as usize);
    shared.bump(|s| {
        s.building = true;
        s.build = Some(Build { why, since, expected });
    });
    let design = shared.design.to_string_lossy().to_string();
    let measure = reopenscad_lang::measure_path_for(&design);
    let result = session.run(&RunOptions::default());
    session.cache.trim();
    let name = crate::report::file_name(&design);
    let mut watch: Vec<String> = vec![design.clone()];
    let mut add = |p: &str| {
        if !watch.iter().any(|w| w == p) {
            watch.push(p.to_string());
        }
    };
    match result {
        Ok(run) => {
            for f in &run.scene.files.files {
                add(&f.path);
            }
            for p in api::imported_files(&run.scene) {
                add(&p);
            }
            if Path::new(&measure).is_file() {
                add(&measure);
            }
            let files = watch.clone();
            let blobs = api::blobs(&run);
            let piece_blobs = api::piece_blobs(&run);
            let line = format!("{}  {}, {}", crate::report::verdict(&run), crate::report::summary(&run), crate::report::seconds(run.seconds));
            hub.note(shared, api::outcome(&run));
            shared.pace.add(why, since.elapsed().as_secs_f64(), size as usize);
            shared.bump(|s| {
                s.revision += 1;
                s.status = Status::Ok;
                s.building = false;
                s.build = None;
                s.error = None;
                crate::viewer::say!("  built  {name}  revision {}: {line}", s.revision);
                s.model = Some(Arc::new(Model { revision: s.revision, run, blobs, piece_blobs, files, built: crate::comments::iso_time(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())), indexes: Mutex::new(HashMap::new()), deviations: Mutex::new(HashMap::new()) }));
            });
        }
        Err(f) => {
            // keep watching everything that was read, and everything the last good model used:
            // the fix may come from any of them
            for p in f.files.iter().chain(previous) {
                add(p);
            }
            hub.note(shared, crate::json::Json::obj().with("result", crate::json::Json::str("error")));
            shared.bump(|s| {
                s.revision += 1;
                s.status = Status::Error;
                s.building = false;
                s.build = None;
                let shown = s.model.as_ref().map_or("nothing is shown yet".to_string(), |m| format!("still showing revision {}", m.revision));
                crate::viewer::say!("  error  {name}  revision {}: did not build: {}   {} ({shown})", s.revision, f.message, f.location);
                s.error = Some(f);
            });
        }
    }
    if !watch.iter().any(|w| *w == measure) {
        // watch for the measurement file appearing
        watch.push(measure);
    }
    watch
}

/// Poll the files; rebuild when one changes; tell the page when the comments change. Ends when
/// nobody has looked at the design for a while.
fn watch(hub: Arc<Hub>, shared: Arc<Shared>, session: Session) {
    // A check may populate the store after the editor's save was already rebuilt.
    let store_stamp = || [&session.solves.dir, &session.solves.flows.dir, &session.solves.lightened.dir].map(|d| d.as_ref().and_then(|p| stamp(&p.to_string_lossy())));
    let mut stored = store_stamp();
    let mut files = rebuild(&hub, &shared, &session, &[], "first");
    let mut seen = stamps(&files);
    let comments_path = shared.comments.path.to_string_lossy().to_string();
    let mut comments_seen = stamp(&comments_path);
    let activity_path = crate::activity::log_path(&std::fs::canonicalize(&shared.design).unwrap_or_else(|_| shared.design.clone())).to_string_lossy().to_string();
    crate::activity::listen(&shared.design);
    let mut activity_seen = stamp(&activity_path);
    let mut related = related::Watch::default();
    let mut round = 0usize;
    loop {
        if round % 5 == 0 {
            let r = related.look(&hub, &shared).to_string();
            if r != shared.state.lock().unwrap().related {
                shared.bump(|s| s.related = r);
            }
        }
        round += 1;
        std::thread::sleep(POLL);
        if hub.rests(&shared) {
            return;
        }
        let now = stamps(&files);
        let current = store_stamp();
        let refresh = current != stored && shared.state.lock().unwrap().model.as_ref().is_some_and(|m| !m.run.solves.is_empty() || !m.run.flows.is_empty() || !m.run.lightened.is_empty());
        stored = current;
        let changed = now != seen;
        if changed || refresh {
            // an editor may still be writing: wait until the files hold still for one poll
            let mut settled = now;
            loop {
                std::thread::sleep(Duration::from_millis(60));
                let again = stamps(&files);
                if again == settled {
                    break;
                }
                settled = again;
            }
            // stamps from before the build, so that a save made during the build is not missed
            let old: HashMap<String, Stamp> = files.iter().cloned().zip(settled).collect();
            files = rebuild(&hub, &shared, &session, &files, if changed { "save" } else { "results" });
            seen = files.iter().map(|f| old.get(f).cloned().unwrap_or_else(|| stamp(f))).collect();
        }
        let c = stamp(&comments_path);
        if c != comments_seen {
            comments_seen = c;
            shared.bump(|s| s.comments_revision += 1);
        }
        // read, not only stamped: a process that dies writes nothing
        let p = crate::progress::recent(&shared.design).to_string();
        if p != shared.state.lock().unwrap().progress {
            shared.bump(|s| s.progress = p);
        }
        let a = stamp(&activity_path);
        if a != activity_seen {
            activity_seen = a;
            shared.bump(|s| s.activity_revision += 1);
        }
    }
}

/// Finds the viewer that shows this design, or becomes it.
///
/// Without `--port` there is one viewer for all designs. `--port N` asks for the one on that
/// port and starts it there when there is none.
pub fn place(opts: &Options) -> Result<Place, String> {
    let bind = |p: u16| TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, p));
    let here = |l: TcpListener, shared: bool| -> Result<Place, String> {
        if opts.behind > hub::built() {
            return Err("the viewer that stopped was a newer build; this older one does not take its place. Run `reopenscad open` again to go on".into());
        }
        let port = l.local_addr().map_err(|e| e.to_string())?.port();
        let hub = Arc::new(Hub::new(port, opts.assets.clone(), shared, opts.port != Some(0)));
        hub.add(&opts.design, opts.how);
        Ok(Place::Here(l, hub))
    };
    if opts.port == Some(0) {
        return here(bind(0).map_err(|e| format!("cannot listen on 127.0.0.1: {e}"))?, false);
    }
    let ports: Vec<u16> = match opts.port {
        Some(p) => vec![p],
        None => opts.after.into_iter().chain((DEFAULT_PORT..DEFAULT_PORT + 20).filter(|p| Some(*p) != opts.after)).collect(),
    };
    // another page than the one that runs: that needs a viewer of its own
    let mut apart = opts.port.is_some_and(|p| p != DEFAULT_PORT);
    for attempt in 0..5 {
        for p in &ports {
            let Some(r) = hub::Running::on(*p).filter(|r| opts.port.is_some() || r.is_shared()) else { continue };
            // a page that `open` was told to show; one taken over with the viewer was asked for by someone else
            let told = opts.assets.as_deref().filter(|_| opts.after.is_none());
            let gives_way = r.gives_way(told);
            if !gives_way && opts.after.is_none() && !r.has_assets(opts.assets.as_deref()) {
                if opts.port.is_some() {
                    return Err(format!("the viewer on 127.0.0.1:{p} runs with another page than `--assets` names; stop it or use another port"));
                }
                apart = true;
                continue;
            }
            if gives_way && r.quit() {
                crate::viewer::say!("  note   an older viewer was running there ({}); this one takes its place, with its designs", r.age());
                // its pages come back by themselves: the addresses and the list stay
                if let Some(l) = (0..40).find_map(|_| bind(*p).ok().or_else(|| { std::thread::sleep(Duration::from_millis(50)); None })) {
                    return here(l, !apart);
                }
                continue;
            }
            if r.add(&opts.design, opts.how) {
                let results = if r.differs() { ". Results solved by one show in the other as out of date" } else { "" };
                let note = if gives_way {
                    Some(format!("the viewer there is an older build ({}) and did not stop when asked. To see this build, stop it with `{}` and run this `open` again{results}", r.age(), r.stop_command()))
                } else if r.is_older() {
                    Some(format!("the viewer there is an older build ({}) that stays, because it was started with --assets. To see this build, stop it with `{}` and run this `open` again{results}", r.age(), r.stop_command()))
                } else if r.built > hub::built() {
                    Some(format!("the viewer there is a newer build ({}), and goes on{results}", r.age()))
                } else {
                    r.differs().then(|| "that viewer is another version of reopenscad: results solved by this one show there as out of date, and the other way round".to_string())
                };
                return Ok(Place::In(r, note));
            }
        }
        if let Ok(l) = bind(ports[0]) {
            return here(l, !apart);
        }
        if apart && opts.port.is_none() {
            break;
        }
        // two `open`s at once: the other one is about to answer there
        if attempt < 4 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if let Some(p) = opts.port {
        return here(bind(p).map_err(|e| format!("cannot listen on 127.0.0.1:{p}: {e}"))?, !apart);
    }
    let l = ports[1..].iter().find_map(|p| bind(*p).ok()).map_or_else(|| bind(0).map_err(|e| format!("cannot listen on 127.0.0.1: {e}")), Ok)?;
    here(l, !apart)
}

/// Returns when the viewer has stopped. Its place may be taken by any `open` that still runs.
pub fn follow(running: &hub::Running) {
    let mut silent = 0;
    while silent < 2 {
        std::thread::sleep(Duration::from_secs(2));
        silent = if running.answers() { 0 } else { silent + 1 };
    }
}

/// Serve until the process is stopped.
pub fn serve(listener: TcpListener, hub: Arc<Hub>) -> ! {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if hub.connections.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
            let mut s = stream;
            let _ = Response::error(503, "busy", "too many open connections").write(&mut s, false, false);
            continue;
        }
        hub.connections.fetch_add(1, Ordering::Relaxed);
        let hub = hub.clone();
        let spawned = std::thread::Builder::new().name("http".into()).spawn(move || {
            connection(&hub, stream);
            hub.connections.fetch_sub(1, Ordering::Relaxed);
        });
        if spawned.is_err() {
            // the closure was dropped with the stream; the count must not leak
            crate::viewer::say!("  warn   could not start a thread for a connection");
        }
    }
    std::process::exit(crate::exit::BUILD as i32)
}

fn connection(hub: &Arc<Hub>, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_nodelay(true);
    let mut carry = Vec::new();
    loop {
        let req = match read_request(&mut stream, &mut carry) {
            Ok(r) => r,
            Err(ReadError::Closed) => return,
            Err(ReadError::Bad(status, why)) => {
                let _ = Response::error(status, "bad_request", why).write(&mut stream, false, false);
                return;
            }
        };
        if let Some(refused) = guard(&req, hub.port) {
            let _ = refused.write(&mut stream, false, req.method == "HEAD");
            return;
        }
        if req.path == "/api/events" && req.method == "GET" {
            match hub.design(&req) {
                Ok(shared) => events(&shared, &mut stream),
                Err(refused) => { let _ = refused.write(&mut stream, false, false); }
            }
            return;
        }
        if let Some((answer, stop)) = hub.route(&req) {
            let sent = answer.write(&mut stream, req.keep_alive && !stop, req.method == "HEAD");
            if stop {
                crate::viewer::say!("  note   a newer reopenscad goes on with this viewer");
                std::process::exit(0);
            }
            if sent.is_err() || !req.keep_alive {
                return;
            }
            continue;
        }
        // a panic in a handler must not take the server down, nor leave the request unanswered
        let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| api::route(hub, &req))).unwrap_or_else(|_| Response::error(500, "internal", "the server hit an internal error answering this request"));
        if response.write(&mut stream, req.keep_alive, req.method == "HEAD").is_err() || !req.keep_alive {
            return;
        }
    }
}

/// The checks that keep other sites out: the request must be addressed to this server by its
/// loopback name and port (so a hostile DNS name that resolves to 127.0.0.1 gets nothing), and
/// if a page sent it, that page must be ours.
pub fn guard(req: &Request, port: u16) -> Option<Response> {
    let refuse = |why: &str| Some(Response::error(403, "forbidden", why));
    let hosts: Vec<&str> = req.headers.iter().filter(|(k, _)| k == "host").map(|(_, v)| v.as_str()).collect();
    let own_hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if hosts.len() != 1 || !own_hosts.iter().any(|h| h.eq_ignore_ascii_case(hosts[0])) {
        return refuse("this server answers only requests addressed to 127.0.0.1 or localhost on its own port (Host header)");
    }
    let own_origins = [format!("http://127.0.0.1:{port}"), format!("http://localhost:{port}")];
    for (k, v) in &req.headers {
        if k == "origin" && !own_origins.iter().any(|o| o.eq_ignore_ascii_case(v)) {
            return refuse("this server answers only its own page (Origin header)");
        }
        if k == "sec-fetch-site" && !matches!(v.as_str(), "same-origin" | "none") {
            return refuse("this server answers only its own page (Sec-Fetch-Site header)");
        }
    }
    match req.method.as_str() {
        "GET" | "HEAD" => None,
        "POST" | "DELETE" => {
            // a form on another site cannot send JSON without asking first, and the answer is no
            let json = req.header("content-type").map_or(false, |c| c.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json"));
            if req.method == "POST" && !json {
                return Some(Response::error(415, "unsupported_media_type", "send the body as Content-Type: application/json"));
            }
            None
        }
        _ => Some(Response::error(405, "method_not_allowed", "this server takes GET, HEAD, POST and DELETE").with("Allow", "GET, HEAD, POST, DELETE")),
    }
}

/// Server-Sent Events: the current state at once, then every change, and a ping every 15 s.
fn events(shared: &Arc<Shared>, stream: &mut TcpStream) {
    let head = Response::new(200, "text/event-stream; charset=utf-8", Vec::new()).with("Cache-Control", "no-store").with("X-Accel-Buffering", "no").head(false, false);
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let mut sent: Option<(String, usize)> = None;
    // commands from before the page opened are listed by the first event, never replayed
    let mut activity_sent: Option<usize> = None;
    let mut progress_sent: Option<String> = None;
    let mut related_sent: Option<String> = None;
    let mut seq = 0u64;
    loop {
        shared.touch();
        let (status, comments, activity, progress, related, now) = {
            let mut s = shared.state.lock().unwrap();
            let mut waited = false;
            while s.seq == seq && !waited {
                let (guard, timeout) = shared.changed.wait_timeout(s, Duration::from_secs(15)).unwrap();
                s = guard;
                waited = timeout.timed_out();
            }
            (api::status_json(&s).to_string(), s.comments_revision, s.activity_revision, s.progress.clone(), s.related.clone(), s.seq)
        };
        let mut out = String::new();
        if now == seq {
            out.push_str(": ping\n\n");
        }
        seq = now;
        let state_changed = sent.as_ref().map_or(true, |x| x.0 != status);
        let comments_changed = sent.as_ref().map_or(true, |x| x.1 != comments);
        if state_changed {
            out.push_str(&format!("id: {seq}\nevent: state\ndata: {status}\n\n"));
        }
        if comments_changed {
            let open = crate::cmd::comments::open_count(&shared.design);
            out.push_str(&format!("id: {seq}\nevent: comments\ndata: {{\"comments_revision\":{comments},\"open\":{open}}}\n\n"));
        }
        if activity_sent != Some(activity) {
            out.push_str(&format!("id: {seq}\nevent: activity\ndata: {}\n\n", crate::activity::recent(&shared.design, 20)));
            activity_sent = Some(activity);
        }
        if progress_sent.as_ref() != Some(&progress) {
            out.push_str(&format!("id: {seq}\nevent: progress\ndata: {{\"runs\":{progress}}}\n\n"));
            progress_sent = Some(progress);
        }
        if related_sent.as_ref() != Some(&related) {
            out.push_str(&format!("id: {seq}\nevent: related\ndata: {{\"files\":{related}}}\n\n"));
            related_sent = Some(related);
        }
        sent = Some((status, comments));
        if !out.is_empty() && (stream.write_all(out.as_bytes()).is_err() || stream.flush().is_err()) {
            return;
        }
    }
}

/// A static file of the page, from the binary or from `--assets DIR`.
pub fn asset(hub: &Hub, path: &str) -> Option<(Vec<u8>, &'static str)> {
    // the contract the page is written against, for whoever reads the page's source
    if path == "/API.md" {
        return Some((include_bytes!("../../viewer/API.md").to_vec(), "text/markdown; charset=utf-8"));
    }
    let rel = if path == "/" { "index.html" } else { path.strip_prefix('/')? };
    // plain names only: no parent folders, no hidden files, nothing a file system reads specially
    let plain = |seg: &str| !seg.is_empty() && !seg.starts_with('.') && !seg.contains(['\\', ':', '\0']) && seg.bytes().all(|b| b >= 0x20);
    if !rel.split('/').all(plain) {
        return None;
    }
    let ct = http::content_type(rel);
    match &hub.assets {
        Some(dir) => {
            let root = dir.canonicalize().ok()?;
            // a link inside the folder must not lead out of it
            let full = root.join(rel).canonicalize().ok()?;
            if !full.starts_with(&root) || !full.is_file() {
                return None;
            }
            std::fs::read(full).ok().map(|b| (b, ct))
        }
        None => ASSETS.iter().find(|(name, _)| *name == rel).map(|(_, bytes)| (bytes.to_vec(), ct)),
    }
}

/// Open the default browser on a URL. Failing is not an error: the URL was printed.
pub fn open_browser(url: &str) -> bool {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok()
}
