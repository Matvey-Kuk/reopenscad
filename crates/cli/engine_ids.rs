// The ids of the engines, each a hash of the sources that make its results. `build.rs` puts them
// into the program; every stored result is kept under the id of the engine that made it, so a
// result of other sources is never read as one of these. Tests include this file too.

use std::fs;
use std::path::{Path, PathBuf};

const START: u64 = 0xcbf29ce484222325;

pub struct Engine {
    /// The variable that carries the id into the program.
    pub env: &'static str,
    /// Crates whose `src` is in it, with every crate of the workspace they depend on.
    pub crates: &'static [&'static str],
    /// The adapter in this crate and what it computes with, from the `crates` folder.
    pub files: &'static [&'static str],
    /// Sources of those crates that the engine never reaches: left out.
    pub without: &'static [&'static str],
    /// A line marked `//~` in those files cannot change a result that ran to its end: left out.
    pub marks: bool,
}

/// Parts, and what is measured on them.
pub const GEOMETRY: Engine = Engine { env: "REOPENSCAD_ENGINE_HASH", crates: &["geom", "shapes", "analysis", "form"], files: &["cli/src/build"], without: &[], marks: false };
/// Of `analysis` it uses only the search tree (`MeshIndex`): how overhangs are counted, areas and
/// bodies are measurements of their own.
pub const STRENGTH: Engine = Engine { env: "REOPENSCAD_SOLVER_HASH", crates: &["solve", "structure", "geom", "analysis"], files: &["cli/src/structure_host.rs", "cli/src/surface.rs", "lang/src/materials.rs"], without: &["analysis/src/hang.rs", "analysis/src/lib.rs", "analysis/src/surface.rs"], marks: false };
/// How its numbers are judged is not stored, so it is not in here.
pub const AIRFLOW: Engine = Engine { env: "REOPENSCAD_FLOW_HASH", crates: &["airflow", "geom"], files: &["cli/src/airflow_host.rs", "cli/src/surface.rs"], without: &[], marks: false };
/// Lightening solves with the structural engine.
pub const LIGHTEN: Engine = Engine { env: "REOPENSCAD_LIGHTEN_HASH", crates: &["lighten", "solve", "structure", "geom"], files: &["cli/src/lighten_host.rs", "cli/src/structure_host.rs", "lang/src/materials.rs"], without: &[], marks: true };

pub const ENGINES: [&Engine; 4] = [&GEOMETRY, &STRENGTH, &AIRFLOW, &LIGHTEN];

/// `surface.rs` was left out of the airflow id at first. Results stored then were made with this
/// very text of it, and stay good for as long as it is the same.
const SURFACE_THEN: u64 = 0x8c19489d24645a7b;

/// Sources that give the same results as older ones: their own hash, and the id they go on with,
/// so that what was stored stays good. Any further change of the sources ends it by itself.
/// Here only comments differ.
const SAME: [(&str, &str, &str); 3] = [
    ("REOPENSCAD_SOLVER_HASH", "aa759daff76d455c", "38bda9525d621a8c"),
    ("REOPENSCAD_FLOW_HASH", "eeedc7d2ec9b8897", "e9e50dc511b35dfe"),
    ("REOPENSCAD_LIGHTEN_HASH", "2647365ed0c54b9f", "d4dc05012b18e2de"),
];

impl Engine {
    /// Files and folders in it, below the `crates` folder.
    pub fn sources(&self, root: &Path) -> Vec<PathBuf> {
        self.crates.iter().map(|c| root.join(c).join("src")).chain(self.files.iter().map(|f| root.join(f))).collect()
    }

    pub fn id(&self, root: &Path) -> String {
        let mut h = START;
        for p in self.sources(root) {
            if p.is_dir() {
                hash_dir(&p, &self.without.iter().map(|f| root.join(f)).collect::<Vec<_>>(), &mut h);
                continue;
            }
            let text = fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            if self.env == AIRFLOW.env && p.ends_with("surface.rs") && hash(&text, START) == SURFACE_THEN {
                continue;
            }
            for line in text.split_inclusive(|b| *b == b'\n').filter(|l| !(self.marks && l.windows(3).any(|w| w == b"//~"))) {
                h = hash(line, h);
            }
        }
        let own = format!("{h:016x}");
        SAME.iter().find(|s| s.0 == self.env && s.1 == own).map_or(own, |s| s.2.to_string())
    }
}

fn hash(bytes: &[u8], start: u64) -> u64 {
    bytes.iter().fold(start, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

fn hash_dir(dir: &Path, without: &[PathBuf], h: &mut u64) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            // tools for measuring an engine are not the engine
            if p.file_name().is_some_and(|n| n != "bin") {
                hash_dir(&p, without, h);
            }
        } else if p.extension().is_some_and(|e| e == "rs" || e == "metal") && !without.contains(&p) {
            *h = hash(&fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())), *h);
        }
    }
}
