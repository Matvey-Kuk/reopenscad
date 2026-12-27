//! What the agent is doing, for the viewer to act out.
//!
//! Once a design has been opened in the viewer, every command that names it appends two lines to `.cache/activity.jsonl` next to
//! it: one when it starts, one when it ends, with its result and the places it measured.
//! `reopenscad open` watches that file and tells the page. Nothing here may fail a command:
//! every error is swallowed.

use crate::json::Json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

struct Active {
    log: PathBuf,
    entry: Json,
    marks: Vec<Json>,
}

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// Lines kept when the log is trimmed, and the size that triggers it.
const KEEP: usize = 60;
const TRIM_AT: u64 = 200_000;
/// Places one command may report.
const MARKS: usize = 24;

pub fn log_path(design: &Path) -> PathBuf {
    design.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join(".cache").join("activity.jsonl")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// The design a command line names: its first argument that is a `.reopenscad` file, without
/// `#Part` or `@REV`, and a measurement file counted as its design.
fn design_of(argv: &[String]) -> Option<PathBuf> {
    let arg = argv.iter().find(|a| !a.starts_with('-') && a.contains(".reopenscad"))?;
    let end = arg.find(".reopenscad")? + ".reopenscad".len();
    let file = arg[..end].replace(".measure.reopenscad", ".reopenscad");
    std::fs::canonicalize(&file).ok()
}

fn append(log: &Path, line: &Json) {
    let Some(dir) = log.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    if std::fs::metadata(log).map(|m| m.len() > TRIM_AT).unwrap_or(false) {
        if let Ok(text) = std::fs::read_to_string(log) {
            let lines: Vec<&str> = text.lines().collect();
            let _ = std::fs::write(log, lines[lines.len().saturating_sub(KEEP)..].join("\n") + "\n");
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(f, "{line}");
    }
}

/// `reopenscad open` calls this: from now on commands on the design are logged.
pub fn listen(design: &Path) {
    let log = log_path(&std::fs::canonicalize(design).unwrap_or_else(|_| design.to_path_buf()));
    if let Some(dir) = log.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(&log);
}

/// A command starts. `open` and `guide` are the person's, not work on the design.
pub fn begin(command: &str, argv: &[String]) {
    if matches!(command, "open" | "guide") || argv.iter().any(|a| a == "--no-cache" || a == "--wait") || std::env::var_os("REOPENSCAD_NO_ACTIVITY").is_some() {
        return;
    }
    let Some(design) = design_of(argv) else { return };
    let t = now();
    let id = format!("{}-{}", std::process::id(), (t * 1000.0) as u64);
    let shown: Vec<String> = argv.iter().map(|a| if a.contains(' ') { format!("'{a}'") } else { a.clone() }).collect();
    let entry = Json::obj().with("id", Json::str(id)).with("file", Json::str(design.to_string_lossy())).with("command", Json::str(command)).with("args", Json::str(shown.join(" "))).with("started", Json::num(t));
    let (planes, parts, state) = looks_at(argv);
    let entry = entry.with("planes", Json::Arr(planes)).with("parts", Json::Arr(parts)).with("state", Json::opt(state, Json::str));
    let log = log_path(&design);
    // only a design that has been opened in the viewer has a log: nothing is written elsewhere
    if !log.is_file() {
        return;
    }
    append(&log, &entry.clone().with("status", Json::str("running")));
    // -D, --expr, --also and @REV look at another design than the one on the page
    let variant = argv.iter().any(|a| a.starts_with("-D") || ["--expr", "--also"].iter().any(|f| a == f || a.starts_with(&format!("{f}="))) || a.contains(".reopenscad@"));
    let text = |key: &str| entry.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string();
    crate::progress::begin(&design, &text("id"), command, &text("args"), variant);
    *ACTIVE.lock().unwrap() = Some(Active { log, entry, marks: Vec::new() });
}

/// A place the running command measured, with what it found there.
pub fn mark(label: &str, at: [f64; 3], kind: &str) {
    mark_in(label, kind, "", &[reopenscad_lang::Mark::new(at)]);
}

/// The same with every point the measurement reported (both ends of a gap, the contact of a
/// travel), in a named state ("" or "assembled": the assembled one).
pub fn mark_in(label: &str, kind: &str, state: &str, points: &[reopenscad_lang::Mark]) {
    let Some(first) = points.first() else { return };
    if let Some(a) = ACTIVE.lock().unwrap().as_mut() {
        if a.marks.len() < MARKS && first.at.iter().all(|x| x.is_finite()) {
            let state = if state.is_empty() { "assembled" } else { state };
            let mut parts: Vec<Json> = Vec::new();
            for p in points.iter().filter_map(|m| m.part.as_deref()) {
                if !parts.iter().any(|x| x.as_str() == Some(p)) {
                    parts.push(Json::str(p));
                }
            }
            // the far end: of the mark that has one, or the last point that is not the first one
            let stick = points.iter().find_map(|m| Some((m.at, m.to?)));
            let to = stick.map(|s| s.1).or_else(|| points.iter().rev().map(|m| m.at).find(|p| p.iter().zip(&first.at).any(|(a, b)| (a - b).abs() > 1e-9) && p.iter().all(|x| x.is_finite())));
            a.marks.push(Json::obj().with("label", Json::str(label)).with("at", Json::nums(&stick.map_or(first.at, |s| s.0))).with("to", Json::opt(to, |p| Json::nums(&p))).with("parts", Json::Arr(parts)).with("kind", Json::str(kind)).with("state", Json::str(state)));
        }
    }
}

/// What a long step of the running command is at, for the viewer's banner.
pub fn progress(text: &str) {
    if let Some(a) = ACTIVE.lock().unwrap().as_ref() {
        append(&a.log, &a.entry.clone().with("status", Json::str("running")).with("progress", Json::str(text)));
    }
}

/// What the options of a command say it looks at: `--cut y=0` or `z=0:5:80` (section planes),
/// `--part NAME` and `FILE#NAME` (parts), `--state NAME`.
fn looks_at(argv: &[String]) -> (Vec<Json>, Vec<Json>, Option<String>) {
    let (mut planes, mut parts, mut state) = (Vec::new(), Vec::new(), None);
    let value = |i: usize, flag: &str| -> Option<String> {
        let a = &argv[i];
        if a == flag {
            argv.get(i + 1).cloned()
        } else {
            a.strip_prefix(&format!("{flag}=")).map(|s| s.to_string())
        }
    };
    for i in 0..argv.len() {
        if let Some(v) = value(i, "--cut") {
            if let Some((axis, at)) = v.split_once('=') {
                let nums: Vec<f64> = at.split(':').filter_map(|x| x.trim().parse().ok()).collect();
                let list: Vec<f64> = match nums.as_slice() {
                    [a] => vec![*a],
                    [a, step, b] if *step > 0.0 && b >= a => (0..8).map(|k| a + *step * k as f64 * (((b - a) / step / 7.0).ceil().max(1.0))).filter(|x| x <= b).collect(),
                    _ => Vec::new(),
                };
                if matches!(axis, "x" | "y" | "z") {
                    planes.extend(list.into_iter().map(|at| Json::obj().with("axis", Json::str(axis)).with("at", Json::num(at))));
                }
            }
        }
        if let Some(v) = value(i, "--part") {
            parts.push(Json::str(v));
        }
        if let Some(v) = value(i, "--state") {
            state = Some(v);
        }
        if let Some((file, name)) = argv[i].split_once('#') {
            if file.ends_with(".reopenscad") && !name.is_empty() {
                parts.push(Json::str(name));
            }
        }
    }
    (planes, parts, state)
}

/// The command is over, with its exit code.
pub fn end(code: u8) {
    crate::progress::end();
    if let Some(a) = ACTIVE.lock().unwrap().take() {
        let result = match code {
            0 => "pass",
            1 => "fail",
            2 => "error",
            _ => "usage",
        };
        append(&a.log, &a.entry.with("status", Json::str("done")).with("result", Json::str(result)).with("finished", Json::num(now())).with("marks", Json::Arr(a.marks)));
    }
}

/// The newest entries about one design, oldest first: each command once, in its latest state.
pub fn recent(design: &Path, limit: usize) -> Json {
    let want = std::fs::canonicalize(design).unwrap_or_else(|_| design.to_path_buf());
    let want = want.to_string_lossy();
    let text = std::fs::read_to_string(log_path(Path::new(want.as_ref()))).unwrap_or_default();
    let mut found: Vec<Json> = Vec::new();
    for line in text.lines() {
        let Ok(j) = Json::parse(line) else { continue };
        if j.get("file").and_then(|f| f.as_str()) != Some(&want) {
            continue;
        }
        let id = j.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        match found.iter_mut().find(|e| e.get("id").and_then(|x| x.as_str()) == Some(id.as_str())) {
            Some(e) => *e = j,
            None => found.push(j),
        }
    }
    let from = found.len().saturating_sub(limit);
    Json::obj().with("now", Json::num(now())).with("entries", Json::Arr(found.split_off(from)))
}
