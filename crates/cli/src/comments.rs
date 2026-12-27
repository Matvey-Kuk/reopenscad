//! Comments pinned to the model, kept in `name.comments.json` next to the design.
//!
//! The viewer and the command line both change this file. Every change takes a lock file,
//! reads the file again, applies the one change and writes the result through a temporary
//! file and a rename, so neither side can lose what the other wrote. Fields this version does
//! not know are kept as they are.

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const VERSION: usize = 1;

/// A new comment, as the viewer sends it.
#[derive(Clone, Debug, Default)]
pub struct NewComment {
    pub part: Option<String>,
    pub point: [f64; 3],
    pub normal: Option<[f64; 3]>,
    pub state: String,
    pub text: String,
    pub author: String,
    /// The viewer's revision counter when the comment was made, if it came from the viewer.
    pub revision: Option<usize>,
}

pub struct Store {
    pub path: PathBuf,
    design: PathBuf,
}

/// `case.reopenscad` -> `case.comments.json`.
pub fn path_for(design: &Path) -> PathBuf {
    let name = design.file_name().and_then(|n| n.to_str()).unwrap_or("design");
    let stem = name.strip_suffix(".reopenscad").unwrap_or(name);
    design.with_file_name(format!("{stem}.comments.json"))
}

/// Seconds since 1970 as `2026-01-31T12:00:00Z`.
pub fn iso_time(secs: u64) -> String {
    let (days, rem) = (secs / 86400, secs % 86400);
    // days to a civil date (Howard Hinnant's algorithm)
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn now() -> String {
    iso_time(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

fn mtime_secs(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}

/// Holds the lock file; removes it when dropped.
struct Lock(PathBuf);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn check_author(author: &str) -> Result<(), String> {
    if author == "user" || author == "agent" {
        Ok(())
    } else {
        Err(format!("the author must be \"user\" or \"agent\", not \"{author}\""))
    }
}

fn check_text(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("the text is empty".into());
    }
    if t.len() > 20_000 {
        return Err("the text is longer than 20000 bytes".into());
    }
    Ok(t.to_string())
}

fn id_of(c: &Json) -> Option<usize> {
    c.get("id").and_then(|i| i.as_f64()).filter(|i| *i >= 0.0 && i.fract() == 0.0).map(|i| i as usize)
}

pub fn is_resolved(c: &Json) -> bool {
    c.get("resolved").and_then(|r| r.as_bool()).unwrap_or(false)
}

impl Store {
    pub fn for_design(design: &Path) -> Store {
        Store { path: path_for(design), design: design.to_path_buf() }
    }

    fn empty() -> Json {
        Json::obj().with("version", Json::int(VERSION)).with("next_id", Json::int(1)).with("comments", Json::Arr(Vec::new()))
    }

    /// The whole document. A missing file is an empty list; a damaged one is an error, and is
    /// never overwritten.
    pub fn document(&self) -> Result<Json, String> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Store::empty()),
            Err(e) => return Err(format!("cannot read {}: {e}", self.path.display())),
        };
        if text.trim().is_empty() {
            return Ok(Store::empty());
        }
        let mut doc = Json::parse(&text).map_err(|e| format!("{} is damaged ({e}); fix or remove it by hand, it is not overwritten", self.path.display()))?;
        if !matches!(doc.get("comments"), Some(Json::Arr(_))) {
            return Err(format!("{} has no \"comments\" list; fix or remove it by hand, it is not overwritten", self.path.display()));
        }
        // a file edited by hand may lack the counter
        let highest = doc.get("comments").and_then(|c| c.as_arr()).map_or(0, |a| a.iter().filter_map(id_of).max().unwrap_or(0));
        let next = doc.get("next_id").and_then(|n| n.as_f64()).map_or(0, |n| n as usize).max(highest + 1);
        doc.put("next_id", Json::int(next));
        Ok(doc)
    }

    /// Every comment, in the order they were made.
    pub fn list(&self) -> Result<Vec<Json>, String> {
        Ok(self.document()?.get("comments").and_then(|c| c.as_arr()).map(|a| a.to_vec()).unwrap_or_default())
    }

    fn lock(&self) -> Result<Lock, String> {
        let path = PathBuf::from(format!("{}.lock", self.path.display()));
        let started = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return Ok(Lock(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // a lock left behind by a process that died
                    let stale = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map_or(false, |age| age > Duration::from_secs(10));
                    if stale {
                        let _ = std::fs::remove_file(&path);
                    } else if started.elapsed() > Duration::from_secs(5) {
                        return Err(format!("{} is locked by another program; try again", self.path.display()));
                    } else {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Err(e) => return Err(format!("cannot lock {}: {e}", self.path.display())),
            }
        }
    }

    /// One change: lock, read again, apply, write through a temporary file, rename.
    fn change<R>(&self, f: impl FnOnce(&mut Json) -> Result<R, String>) -> Result<R, String> {
        let _lock = self.lock()?;
        let mut doc = self.document()?;
        let r = f(&mut doc)?;
        let mut text = String::new();
        pretty(&doc, 0, &mut text);
        text.push('\n');
        crate::export::write_atomic(&self.path, text.as_bytes())?;
        Ok(r)
    }

    fn with_comment<R>(&self, id: usize, f: impl FnOnce(&mut Json) -> Result<R, String>) -> Result<R, String> {
        self.change(|doc| {
            let Some(Json::Arr(list)) = doc.get_mut("comments") else { return Err("the file has no comments list".into()) };
            let known: Vec<String> = list.iter().filter_map(id_of).map(|i| i.to_string()).collect();
            match list.iter_mut().find(|c| id_of(c) == Some(id)) {
                Some(c) => f(c),
                None if known.is_empty() => Err(format!("there is no comment {id}; the design has no comments")),
                None => Err(format!("there is no comment {id}; the design has {}", known.join(", "))),
            }
        })
    }

    pub fn add(&self, new: &NewComment) -> Result<Json, String> {
        check_author(&new.author)?;
        let text = check_text(&new.text)?;
        if new.point.iter().any(|c| !c.is_finite()) {
            return Err("the point must be three finite numbers".into());
        }
        let design = Json::obj().with("revision", Json::opt(new.revision, Json::int)).with("mtime", Json::opt(mtime_secs(&self.design), |t| Json::str(iso_time(t))));
        self.change(|doc| {
            let id = doc.get("next_id").and_then(|n| n.as_f64()).map_or(1, |n| n as usize);
            let c = Json::obj()
                .with("id", Json::int(id))
                .with("part", Json::opt(new.part.as_deref(), Json::str))
                .with("point", Json::nums(&new.point))
                .with("normal", Json::opt(new.normal, |n| Json::nums(&n)))
                .with("state", Json::str(if new.state.is_empty() { "assembled" } else { &new.state }))
                .with("text", Json::str(text))
                .with("author", Json::str(&new.author))
                .with("created", Json::str(now()))
                .with("resolved", Json::Bool(false))
                .with("resolved_at", Json::Null)
                .with("design", design)
                .with("replies", Json::Arr(Vec::new()));
            doc.put("next_id", Json::int(id + 1));
            match doc.get_mut("comments") {
                Some(Json::Arr(list)) => list.push(c.clone()),
                _ => return Err("the file has no comments list".into()),
            }
            Ok(c)
        })
    }

    pub fn reply(&self, id: usize, author: &str, text: &str) -> Result<Json, String> {
        check_author(author)?;
        let text = check_text(text)?;
        self.with_comment(id, |c| {
            let reply = Json::obj().with("author", Json::str(author)).with("text", Json::str(text)).with("created", Json::str(now()));
            match c.get_mut("replies") {
                Some(Json::Arr(r)) => r.push(reply),
                _ => c.put("replies", Json::Arr(vec![reply])),
            }
            Ok(c.clone())
        })
    }

    /// Mark a comment resolved (or open again), with an optional closing reply.
    pub fn resolve(&self, id: usize, resolved: bool, author: &str, text: Option<&str>) -> Result<Json, String> {
        check_author(author)?;
        let text = text.map(check_text).transpose()?;
        self.with_comment(id, |c| {
            if let Some(text) = text {
                let reply = Json::obj().with("author", Json::str(author)).with("text", Json::str(text)).with("created", Json::str(now()));
                match c.get_mut("replies") {
                    Some(Json::Arr(r)) => r.push(reply),
                    _ => c.put("replies", Json::Arr(vec![reply])),
                }
            }
            c.put("resolved", Json::Bool(resolved));
            c.put("resolved_at", if resolved { Json::str(now()) } else { Json::Null });
            Ok(c.clone())
        })
    }

    pub fn delete(&self, id: usize) -> Result<(), String> {
        self.change(|doc| {
            let Some(Json::Arr(list)) = doc.get_mut("comments") else { return Err("the file has no comments list".into()) };
            let before = list.len();
            list.retain(|c| id_of(c) != Some(id));
            if list.len() == before {
                return Err(format!("there is no comment {id}"));
            }
            Ok(())
        })
    }
}

/// JSON with one field per line, so the file reads well and diffs well.
pub fn pretty(v: &Json, indent: usize, out: &mut String) {
    let pad = |n: usize, out: &mut String| out.push_str(&"  ".repeat(n));
    match v {
        Json::Obj(fields) if !fields.is_empty() => {
            out.push_str("{\n");
            for (i, (k, v)) in fields.iter().enumerate() {
                pad(indent + 1, out);
                Json::str(k.as_str()).write(out);
                out.push_str(": ");
                pretty(v, indent + 1, out);
                out.push_str(if i + 1 < fields.len() { ",\n" } else { "\n" });
            }
            pad(indent, out);
            out.push('}');
        }
        // lists of objects one per line; lists of numbers on one line
        Json::Arr(items) if items.iter().any(|i| matches!(i, Json::Obj(_) | Json::Arr(_))) => {
            out.push_str("[\n");
            for (i, v) in items.iter().enumerate() {
                pad(indent + 1, out);
                pretty(v, indent + 1, out);
                out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
            }
            pad(indent, out);
            out.push(']');
        }
        Json::Arr(items) if !items.is_empty() => {
            out.push('[');
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                v.write(out);
            }
            out.push(']');
        }
        other => other.write(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_paths() {
        assert_eq!(iso_time(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_time(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_time(1_798_156_799), "2026-12-24T23:59:59Z");
        assert_eq!(path_for(Path::new("a/case.reopenscad")), PathBuf::from("a/case.comments.json"));
        assert_eq!(path_for(Path::new("odd.scad")), PathBuf::from("odd.scad.comments.json"));
    }
}
