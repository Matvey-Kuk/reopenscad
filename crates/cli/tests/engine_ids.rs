//! Every stored result is kept under the id of the engine that made it. The id has to change with
//! any source that can change the result; what is then said of the stored result is tested in
//! lighten.rs, solve.rs and flow.rs.

#[path = "../engine_ids.rs"]
mod engine_ids;
mod common;
use common::*;
use engine_ids::*;
use std::fs;
use std::path::{Path, PathBuf};

fn crates() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap().flatten() {
            copy(&e.path(), &to.join(e.file_name()));
        }
    } else {
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(from, to).unwrap();
    }
}

#[test]
fn an_id_changes_with_the_sources_that_make_the_result() {
    let d = Dir::new("engine-ids");
    let root = PathBuf::from(d.path("crates"));
    for e in ENGINES {
        for p in e.sources(&crates()) {
            copy(&p, &root.join(p.strip_prefix(crates()).unwrap()));
        }
    }
    let ids = || [GEOMETRY.id(&root), STRENGTH.id(&root), AIRFLOW.id(&root), LIGHTEN.id(&root)];
    let before = ids();
    // the program carries the ids of these sources, and says them
    assert_eq!(before, [env!("REOPENSCAD_ENGINE_HASH"), env!("REOPENSCAD_SOLVER_HASH"), env!("REOPENSCAD_FLOW_HASH"), env!("REOPENSCAD_LIGHTEN_HASH")]);
    let o = run(&["--version"]);
    assert!(before.iter().all(|id| o.stdout.contains(id)), "{}", o.show());
    // which of geometry, strength, airflow and lighten a changed file touches
    for (file, touched) in [
        ("lighten/src/lib.rs", [false, false, false, true]),
        ("structure/src/engine.rs", [false, true, false, true]),
        ("solve/src/pcg.rs", [false, true, false, true]),
        ("airflow/src/api.rs", [false, false, true, false]),
        ("geom/src/lib.rs", [true, true, true, true]),
        ("form/src/lib.rs", [true, false, false, false]),
        ("cli/src/lighten_host.rs", [false, false, false, true]),
        ("cli/src/structure_host.rs", [false, true, false, true]),
        ("cli/src/airflow_host.rs", [false, false, true, false]),
        ("cli/src/surface.rs", [false, true, true, false]),
        ("lang/src/materials.rs", [false, true, false, true]),
        ("analysis/src/index.rs", [true, true, false, false]),
        // how overhangs are counted changes no solve
        ("analysis/src/hang.rs", [true, false, false, false]),
        ("analysis/src/surface.rs", [true, false, false, false]),
    ] {
        let p = root.join(file);
        let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("{file}: {e}"));
        fs::write(&p, format!("{text}\nconst CHANGED: f64 = 1.0;\n")).unwrap();
        let now = ids();
        assert_eq!([0, 1, 2, 3].map(|i| now[i] != before[i]), touched, "{file}");
        fs::write(&p, text).unwrap();
    }
    assert_eq!(ids(), before);
    // what runs on the graphics processor makes results too
    fs::write(root.join("airflow/src/more.metal"), "kernel void more() {}").unwrap();
    assert_eq!([0, 1, 2, 3].map(|i| ids()[i] != before[i]), [false, false, true, false]);
}

/// What is left out of the strength id is not used for strength.
#[test]
fn strength_asks_only_the_search_tree_of_analysis() {
    for f in STRENGTH.files {
        let text = fs::read_to_string(crates().join(f)).unwrap();
        for used in text.split("reopenscad_analysis::").skip(1) {
            assert!(used.starts_with("MeshIndex") || used.starts_with("{MeshIndex}"), "{f}: {}", used.lines().next().unwrap());
        }
    }
    let index = fs::read_to_string(crates().join("analysis/src/index.rs")).unwrap();
    assert!(!index.contains("crate::surface") && !index.contains("crate::hang"));
}

/// A crate that an engine starts to use has to be in its id.
#[test]
fn an_id_covers_every_crate_the_engine_is_made_of() {
    for e in ENGINES {
        for c in e.crates {
            let toml = fs::read_to_string(crates().join(c).join("Cargo.toml")).unwrap();
            for line in toml.lines().skip_while(|l| !l.starts_with("[dependencies]")).skip(1).take_while(|l| !l.starts_with('[')) {
                let Some(used) = line.split("path = \"../").nth(1).and_then(|t| t.split('"').next()) else { continue };
                assert!(e.crates.contains(&used), "{} is made with {used}, which {c} uses", e.env);
            }
        }
    }
}
