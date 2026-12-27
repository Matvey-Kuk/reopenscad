//! Files that belong together: a study is a file of its own that includes the design it is about,
//! adds loads or air, and leaves the design as it is.
//!
//! What runs on such a file is told to the pages of the design, and the viewer takes the file in
//! by itself once a command of the agent has worked on it. Only files in the folder of an opened
//! design that include it are taken: the same person's, and they show what is open already.

use super::hub::Hub;
use super::{stamp, Shared, Stamp};
use crate::json::Json;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Files looked at in one folder, and the largest one read.
const MOST: usize = 300;
const LARGEST: u64 = 2_000_000;

/// What each file includes, read again when it changes.
#[derive(Default)]
pub struct Files(HashMap<String, (Stamp, Vec<String>)>);

impl Files {
    fn of(&mut self, path: &str) -> Vec<String> {
        let now = stamp(path);
        match self.0.get(path) {
            Some((then, l)) if *then == now => l.clone(),
            _ => {
                let text = if now.is_some_and(|s| s.1 <= LARGEST) { std::fs::read_to_string(path).unwrap_or_default() } else { String::new() };
                let folder = Path::new(path).parent().unwrap_or(Path::new("."));
                let l: Vec<String> = names(&text).iter().filter_map(|n| folder.join(n).canonicalize().ok()).map(|p| p.to_string_lossy().to_string()).collect();
                self.0.insert(path.to_string(), (now, l.clone()));
                l
            }
        }
    }

    /// Everything a file includes, directly or through others, the nearest first.
    pub fn under(&mut self, path: &str) -> Vec<String> {
        let (mut seen, mut next, mut out) = (HashSet::from([path.to_string()]), VecDeque::from([path.to_string()]), Vec::new());
        while let Some(p) = next.pop_front() {
            for q in self.of(&p) {
                if out.len() < MOST && seen.insert(q.clone()) {
                    out.push(q.clone());
                    next.push_back(q);
                }
            }
        }
        out
    }

    /// The files next to a design that include it.
    fn over(&mut self, design: &str) -> Vec<String> {
        let Some(folder) = Path::new(design).parent() else { return Vec::new() };
        let mut near: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_design(p)).take(MOST).collect();
        near.sort();
        // a link may lead out of the folder: only what really lies in it
        near.into_iter().filter(|p| p.canonicalize().is_ok_and(|c| c == *p)).map(|p| p.to_string_lossy().to_string()).filter(|p| p != design && self.under(p).iter().any(|q| q == design)).collect()
    }
}

fn is_design(p: &Path) -> bool {
    let name = p.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
    name.ends_with(".reopenscad") && !name.ends_with(".measure.reopenscad")
}

/// The names in `include <...>` and `use <...>`, comments aside.
fn names(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("/*") {
        // `//` before it on the same line: the line is a comment already
        let line = rest[..i].rfind('\n').map_or(0, |k| k + 1);
        if rest[line..i].contains("//") {
            let end = rest[i..].find('\n').map_or(rest.len(), |k| i + k);
            plain.push_str(&rest[..end]);
            rest = &rest[end..];
            continue;
        }
        plain.push_str(&rest[..i]);
        plain.push(' ');
        rest = rest[i + 2..].find("*/").map_or("", |k| &rest[i + 2 + k + 2..]);
    }
    plain.push_str(rest);
    let mut out = Vec::new();
    for line in plain.lines() {
        let line = line.split("//").next().unwrap_or("");
        for word in ["include", "use"] {
            for (i, _) in line.match_indices(word) {
                let alone = !line[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$');
                let name = line[i + word.len()..].trim_start().strip_prefix('<').and_then(|r| r.split_once('>'));
                if let (true, Some((name, _))) = (alone, name) {
                    out.push(name.trim().to_string());
                }
            }
        }
    }
    out
}

/// What the watcher of a design remembers between two looks.
#[derive(Default)]
pub struct Watch {
    files: Files,
    /// The newest commands on a file, as long as the log it was read from stays the same.
    commands: HashMap<String, (Stamp, Vec<Json>)>,
}

impl Watch {
    fn commands(&mut self, path: &str) -> Vec<Json> {
        let now = stamp(&crate::activity::log_path(Path::new(path)).to_string_lossy());
        match self.commands.get(path) {
            Some((then, l)) if *then == now => l.clone(),
            _ => {
                let l = crate::activity::recent(Path::new(path), 3).get("entries").and_then(|e| e.as_arr()).map_or(Vec::new(), |l| l.to_vec());
                self.commands.insert(path.to_string(), (now, l.clone()));
                l
            }
        }
    }

    /// The files that go with this design, and what runs on them. Takes in the studies that a
    /// command has worked on.
    pub fn look(&mut self, hub: &Arc<Hub>, shared: &Shared) -> Json {
        let design = shared.design.to_string_lossy().to_string();
        let mut out = Vec::new();
        let used: Vec<String> = self.files.under(&design).into_iter().filter(|p| is_design(Path::new(p))).collect();
        for (path, study) in self.files.over(&design).into_iter().map(|p| (p, true)).chain(used.into_iter().map(|p| (p, false))) {
            let commands = self.commands(&path);
            if study && !commands.is_empty() {
                hub.take(Path::new(&path), &design);
            }
            let known = hub.last(&path);
            let runs = crate::progress::recent(Path::new(&path));
            let state = |id: &str| runs.as_arr().unwrap_or(&[]).iter().find(|r| r.get("id").and_then(|x| x.as_str()) == Some(id)).and_then(|r| r.get("status")).and_then(|s| s.as_str());
            // a command that was killed never says that it ended; one that solves is known to be gone
            let working = commands.iter().rfind(|c| c.get("status").and_then(|s| s.as_str()) == Some("running") && c.get("id").and_then(|x| x.as_str()).and_then(state) != Some("lost"));
            // a library that nobody works on is not worth a word
            if study && known.is_some() || working.is_some() {
                out.push(
                    Json::obj()
                        .with("path", Json::str(&path))
                        .with("name", Json::str(crate::report::file_name(&path)))
                        .with("study", Json::Bool(study))
                        .with("opened", Json::Bool(known.is_some()))
                        .with("last", known.unwrap_or(Json::Null))
                        .with("command", working.cloned().unwrap_or(Json::Null))
                        .with("runs", runs),
                );
            }
        }
        Json::Arr(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_a_file_includes_and_what_includes_it() {
        assert_eq!(names("include <a.scad>\nuse<b.scad> // include <c.scad>\n/* use <d.scad>\n*/ x = 1; include <e/f.scad>;\nreuse <g.scad>\n// a /* b\nuse <h.scad>"), ["a.scad", "b.scad", "e/f.scad", "h.scad"]);
        let dir = std::env::temp_dir().join(format!("related-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let write = |name: &str, text: &str| {
            std::fs::write(dir.join(name), text).unwrap();
            dir.join(name).to_string_lossy().to_string()
        };
        let lib = write("lib.reopenscad", "r = 1;");
        let design = write("arm.reopenscad", "include <lib.reopenscad>");
        let air = write("arm-air.reopenscad", "include <arm.reopenscad>");
        let twice = write("arm-air-2.reopenscad", "use <arm-air.reopenscad>");
        write("arm.measure.reopenscad", "include <arm.reopenscad>");
        write("other.reopenscad", "include <lib.reopenscad>");
        let mut f = Files::default();
        assert_eq!(f.over(&design), [twice.clone(), air.clone()]);
        assert_eq!(f.under(&twice), [air, design, lib]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
