#![allow(dead_code)]
//! Helpers for tests that run the real binary on designs written into a temporary directory.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub struct Dir(pub PathBuf);

impl Dir {
    pub fn new(tag: &str) -> Dir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("reopenscad-test-{}-{tag}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Dir(p)
    }
    pub fn write(&self, name: &str, text: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, text).unwrap();
        p.to_string_lossy().to_string()
    }
    pub fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().to_string()
    }
    pub fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub struct Out {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    pub fn first(&self) -> &str {
        self.stdout.lines().next().unwrap_or("")
    }
    /// The first line without its time, which varies: `PASS  2 parts, 2 of 2 checks passed`.
    pub fn answer(&self) -> String {
        let l = self.first();
        match l.rfind(", ") {
            Some(i) if l.ends_with(" s") => l[..i].to_string(),
            _ => l.to_string(),
        }
    }
    pub fn show(&self) -> String {
        format!("exit {}\n--- stdout\n{}--- stderr\n{}", self.code, self.stdout, self.stderr)
    }
}

pub fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_reopenscad")
}

/// The XDG_CACHE_HOME of every program a test starts, unless it has one of its own: the viewers
/// of the person at this machine are not part of a test.
pub fn no_viewer() -> PathBuf {
    std::env::temp_dir().join("reopenscad-test-no-viewer")
}

pub fn run(args: &[&str]) -> Out {
    run_env(args, &[])
}

pub fn run_env(args: &[&str], env: &[(&str, &str)]) -> Out {
    let mut c = Command::new(bin());
    c.args(args);
    c.env("REOPENSCAD_NO_UPDATE_CHECK", "1");
    c.env("XDG_CACHE_HOME", no_viewer());
    c.env_remove("REOPENSCAD_NO_CACHE").env_remove("REOPENSCAD_DEV_SKIP_UNIMPLEMENTED").env_remove("REOPENSCAD_DEV_VALIDATE");
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().expect("cannot run the reopenscad binary");
    Out { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).to_string(), stderr: String::from_utf8_lossy(&o.stderr).to_string() }
}

/// The number after `"key":` at its first occurrence in a JSON text.
pub fn json_num(json: &str, key: &str) -> Option<f64> {
    let pat = format!("\"{key}\":");
    let i = json.find(&pat)? + pat.len();
    let rest = &json[i..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e' || c == 'E' || c == '+')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The string after `"key":` at its first occurrence.
pub fn json_str(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let i = json.find(&pat)? + pat.len();
    let rest = &json[i..];
    Some(rest[..rest.find('"')?].to_string())
}

/// A JSON text with the parts that change from run to run removed: times and cache counts.
pub fn stable(json: &str) -> String {
    let mut s = json.to_string();
    if let Some(i) = s.find("\"timings\":") {
        let end = s[i..].find(",\"error\"").map(|e| i + e).unwrap_or(s.len());
        s.replace_range(i..end, "\"timings\":0");
    }
    while let Some(i) = s.find("\"seconds\":") {
        let end = s[i..].find(|c| c == ',' || c == '}').map(|e| i + e).unwrap_or(s.len());
        s.replace_range(i..end, "\"secs\":0");
    }
    s
}

/// Bounding box of a binary STL: (min, max, triangle count).
pub fn stl_bounds(path: &Path) -> ([f32; 3], [f32; 3], usize) {
    let b = std::fs::read(path).unwrap();
    let n = u32::from_le_bytes(b[80..84].try_into().unwrap()) as usize;
    assert_eq!(b.len(), 84 + n * 50, "binary STL length");
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for t in 0..n {
        for v in 0..3 {
            for a in 0..3 {
                let o = 84 + t * 50 + 12 + v * 12 + a * 4;
                let x = f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
                lo[a] = lo[a].min(x);
                hi[a] = hi[a].max(x);
            }
        }
    }
    (lo, hi, n)
}

/// The README's example design, line for line.
pub const EXAMPLE: &str = r#"// Requirements: plug-in lid for the sensor case, PETG, 0.4 mm nozzle.
// Decisions: 0.3 mm gap, because 0.2 mm was too tight in the first print.

wall = 2;
fit  = 0.3;
size = [80, 50, 30];

module case() difference() {
    cube(size);
    translate([wall, wall, wall]) cube([size.x - 2*wall, size.y - 2*wall, size.z]);
}

module lid() {
    translate([0, 0, size.z]) cube([size.x, size.y, wall]);
    translate([wall + fit, wall + fit, size.z - 4])
        cube([size.x - 2*(wall + fit), size.y - 2*(wall + fit), 4]);
}

part("Case") case();
part("Lid", print=[180, 0, 0]) lid();

check(travel("Lid", [0, 0, 20]) >= 20, "lid lifts off");
check(thickness("Case") >= 1.6, "walls are printable");
"#;

/// The example with checks this build can already evaluate.
pub fn example_with(checks: &str) -> String {
    let body: Vec<&str> = EXAMPLE.lines().filter(|l| !l.starts_with("check(")).collect();
    format!("{}\n{checks}\n", body.join("\n"))
}
