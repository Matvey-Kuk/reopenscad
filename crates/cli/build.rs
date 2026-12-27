//! Puts the ids of the engines, the commit and the viewer's page into the program.

use std::fs;
use std::path::Path;

#[path = "engine_ids.rs"]
mod engine_ids;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=engine_ids.rs");
    for e in engine_ids::ENGINES {
        for p in e.sources(Path::new("..")) {
            println!("cargo:rerun-if-changed={}", p.display());
        }
        println!("cargo:rustc-env={}={}", e.env, e.id(Path::new("..")));
    }

    checkout();

    // When this was built: a newer viewer takes the place of an older one. Every source counts.
    for e in fs::read_dir("..").into_iter().flatten().flatten() {
        let src = e.path().join("src");
        if src.is_dir() {
            println!("cargo:rerun-if-changed={}", src.display());
        }
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    println!("cargo:rustc-env=REOPENSCAD_BUILT={now}");

    // The viewer's page: every file under viewer/static is embedded in the binary.
    println!("cargo:rerun-if-changed=viewer/static");
    let root = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("viewer/static");
    let mut files = Vec::new();
    list_files(&root, &root, &mut files);
    files.sort();
    let mut code = String::from("pub const ASSETS: &[(&str, &[u8])] = &[\n");
    for (name, path) in &files {
        println!("cargo:rerun-if-changed={path}");
        code.push_str(&format!("    ({name:?}, include_bytes!({path:?})),\n"));
    }
    code.push_str("];\n");
    fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("static_assets.rs"), code).unwrap();
}

/// The commit and the folder this is built from, for `reopenscad guide` to look for a newer one.
/// Without git, or outside a checkout of this very repository, both are left out.
fn checkout() {
    let Ok(root) = fs::canonicalize("../..") else { return };
    if !root.join(".git").exists() {
        return;
    }
    let log = root.join(".git/logs/HEAD");
    if log.exists() {
        println!("cargo:rerun-if-changed={}", log.display());
    }
    let o = std::process::Command::new("git").arg("-C").arg(&root).args(["rev-parse", "HEAD"]).stderr(std::process::Stdio::null()).output();
    if let (Some(o), Some(folder)) = (o.ok().filter(|o| o.status.success()), root.to_str()) {
        println!("cargo:rustc-env=REOPENSCAD_COMMIT={}", String::from_utf8_lossy(&o.stdout).trim());
        println!("cargo:rustc-env=REOPENSCAD_SOURCE={folder}");
    }
}

/// Files below `dir` as (path relative to `root` with `/`, absolute path). Dot files are left out.
fn list_files(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for p in rd.flatten().map(|e| e.path()) {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        if p.is_dir() {
            list_files(root, &p, out);
        } else if let (Ok(rel), Some(abs)) = (p.strip_prefix(root), p.to_str()) {
            let rel: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
            out.push((rel.join("/"), abs.to_string()));
        }
    }
}
