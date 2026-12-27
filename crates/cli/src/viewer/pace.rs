//! How long things took on this design before, so that the page can say how far along they are.
//!
//! The last few times of each kind of work are kept in `.cache/pace/<design>.json` next to the
//! design. Nothing here may fail a build: every error is swallowed.

use crate::json::Json;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Times kept of each kind of work. The one in the middle is the estimate: one slow run on a busy
/// machine does not move it.
const KEEP: usize = 3;
/// Quicker than this says nothing about the design, and nobody waits for it, s.
const QUICK: f64 = 0.15;
/// A design this many times larger or smaller than then takes another time.
const ALIKE: f64 = 1.5;

pub struct Pace {
    /// `None` without a disk cache: remembered only while the viewer runs.
    file: Option<PathBuf>,
    /// Kind of work: seconds and size, the newest last.
    seen: Mutex<Vec<(String, Vec<[f64; 2]>)>>,
}

impl Pace {
    pub fn of(design: &Path, disk: bool) -> Pace {
        let dir = design.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let file = disk.then(|| dir.join(".cache").join("pace").join(design.file_name().unwrap_or_default()).with_extension("json"));
        let read = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| Json::parse(&t).ok());
        let mut seen = Vec::new();
        if let Some(Json::Obj(all)) = read {
            for (kind, l) in all {
                let l: Vec<[f64; 2]> = l.as_arr().unwrap_or(&[]).iter().filter_map(|x| x.as_arr()).filter_map(|x| Some([x.first()?.as_f64()?, x.get(1)?.as_f64()?])).filter(|[s, n]| s.is_finite() && n.is_finite() && *s > 0.0).collect();
                seen.push((kind, l));
            }
        }
        Pace { file, seen: Mutex::new(seen) }
    }

    /// `size`: anything that grows with the work, the same way each time.
    pub fn add(&self, kind: &str, seconds: f64, size: usize) {
        if seconds < QUICK {
            return;
        }
        let mut seen = self.seen.lock().unwrap();
        let at = seen.iter().position(|(k, _)| k == kind).unwrap_or_else(|| {
            seen.push((kind.to_string(), Vec::new()));
            seen.len() - 1
        });
        let l = &mut seen[at].1;
        l.push([seconds, size as f64]);
        if l.len() > KEEP {
            l.remove(0);
        }
        let Some(file) = &self.file else { return };
        let mut j = Json::obj();
        for (kind, l) in seen.iter() {
            j.set(kind, Json::Arr(l.iter().map(|x| Json::nums(x)).collect()));
        }
        let part = file.with_extension("part");
        if file.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(&part, j.to_string()).is_ok() {
            let _ = std::fs::rename(&part, file);
        }
    }

    /// Seconds to expect, from earlier times at about this size.
    pub fn expect(&self, kind: &str, size: usize) -> Option<f64> {
        let seen = self.seen.lock().unwrap();
        let (_, l) = seen.iter().find(|(k, _)| k == kind)?;
        let size = size as f64;
        let mut l: Vec<f64> = l.iter().filter(|[_, n]| *n <= size * ALIKE && size <= *n * ALIKE).map(|x| x[0]).collect();
        l.sort_by(f64::total_cmp);
        l.get(l.len() / 2).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expects_the_middle_of_the_last_times_at_about_this_size() {
        let dir = std::env::temp_dir().join(format!("pace-test-{}", std::process::id()));
        let design = dir.join("arm.reopenscad");
        let p = Pace::of(&design, true);
        assert_eq!(p.expect("save", 100), None);
        for s in [9.0, 2.0, 30.0, 3.0, 0.01] {
            p.add("save", s, 100);
        }
        assert_eq!(p.expect("save", 120), Some(3.0));
        assert_eq!(p.expect("save", 200), None, "another size");
        assert_eq!(p.expect("first", 100), None, "another kind of work");
        assert_eq!(Pace::of(&design, true).expect("save", 100), Some(3.0), "kept on the disk");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
