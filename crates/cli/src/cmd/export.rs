//! `reopenscad export FILE -o OUT`: STL or 3MF, each part in print pose.
//!
//! Nothing is written when a check fails or is unknown (unless `--force`), and an invalid
//! mesh is never written.

use super::*;
use crate::args::{flag, opt, short};
use crate::export::{stl, threemf, write_atomic};
use crate::session::Session;
use reopenscad_geom::Mesh;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const SUMMARY: &str = "STL, 3MF, GLB or STEP, each part or piece in print pose";

const FLAGS: &[Flag] = &[short(opt("output", "the file to write: .stl, .3mf, .glb or .step"), 'o'), PART, flag("force", "write even though a check fails or is unknown"), opt("printer", "for .3mf: lay the parts out on plates that fit this printer (a profile name or a bed size such as 256x256x256), one file per plate when one is not enough"), DEFINE, NO_SOLVE, SOLVE_LIMIT, BIG, JSON, TIMEOUT, TIMINGS, NO_CACHE, JOBS, HELP];

/// Space between parts on the plate of a 3MF, in mm.

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("export", "FILE -o OUT.stl|.3mf|.glb|.step [--part NAME]... [--printer NAME] [--force] [-D name=value]...", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("export", &e),
    }
}

fn safe_name(part: &str) -> String {
    let s: String = part.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() {
        "part".to_string()
    } else {
        s
    }
}

struct Written {
    path: PathBuf,
    parts: Vec<String>,
    triangles: usize,
    size: [f64; 3],
    bytes: usize,
    /// The format, in words.
    what: &'static str,
    /// What else to say about the file (how its plate was laid out).
    note: String,
}

fn extent(meshes: &[&Mesh]) -> [f64; 3] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for m in meshes {
        if let Some((a, b)) = m.bounds() {
            for i in 0..3 {
                lo[i] = lo[i].min(a[i]);
                hi[i] = hi[i].max(b[i]);
            }
        }
    }
    if lo[0].is_finite() {
        [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]]
    } else {
        [0.0; 3]
    }
}

/// The names given, with an assembly replaced by those of its parts that are made: a named
/// `ref` part is an error, one that merely sits in the group is not.
fn exported(built: &crate::build::Built, names: &[String]) -> Vec<String> {
    let made = |p: &String| built.part_index(p).is_some_and(|i| !built.parts[i].reference && !built.parts[i].scan && !built.states[0].poses[i].hidden);
    names.iter().flat_map(|n| if built.part_index(n).is_some() { vec![n.clone()] } else { let all = built.with_members(std::slice::from_ref(n)); if all.len() == 1 && all[0] == *n { all } else { all.into_iter().filter(made).collect() } }).collect()
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let file = design_file(args)?;
    let json = args.has("json");
    let Some(out) = args.value("output") else {
        return Err(UsageError("say where to write with `-o OUT.stl`, `.3mf`, `.glb` or `.step`".into()));
    };
    let out_path = Path::new(out);
    let ext = out_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "stl" | "3mf" | "glb" | "step" | "stp" => {}
        _ => return Err(UsageError(format!("`{out}`: export writes .stl, .3mf, .glb and .step files"))),
    }
    let profile = match args.value("printer") {
        Some(_) if ext != "3mf" => return Err(UsageError("--printer lays out the plates of a .3mf; the other formats have no plate".into())),
        Some(name) => Some(super::check::choose_printer(name)?),
        None => None,
    };
    let mut opts = run_options(args)?;
    if let Some((n, v)) = opts.overrides.iter().find(|(_, v)| reopenscad_lang::expand_override(v).len() > 1) {
        return Err(UsageError(format!("`-D {n}={v}` is a range; export takes one value")));
    }
    let threads = jobs(args)?;
    arm_timeout(args, json, "export")?;
    let session = Session::open(&file, !args.has("no-cache"), threads);
    let path = session.address.path.clone();
    // a file holds shapes: strength is `check`'s to solve, here only its stored answers count
    opts.solve.shapes = Some(crate::solving::Shapes::Made(args.values("part").iter().map(|s| s.to_string()).chain(session.address.part.clone()).collect()));
    let started = Instant::now();
    let run = match session.run(&opts) {
        Ok(r) => r,
        Err(f) => return Ok(report_failure("export", &path, &f, started.elapsed().as_secs_f64(), json)),
    };

    // which parts: reference parts are never exported
    let mut wanted: Vec<String> = args.values("part").iter().map(|s| s.to_string()).collect();
    wanted.extend(session.address.part.clone());
    let wanted = exported(&run.built, &wanted);
    // what is written: every part that is printed, or its pieces if it was split
    let units = run.built.print_units_with(&wanted);
    for w in &wanted {
        if units.iter().any(|u| &u.name == w) {
            continue;
        }
        match run.built.part_index(w) {
            None => {
                let hint = reopenscad_lang::diag::did_you_mean(w, run.built.parts.iter().map(|x| x.name.as_str()).chain(units.iter().map(|u| u.name.as_str())));
                return Err(UsageError(format!("the design has no part \"{w}\"{hint}")));
            }
            Some(i) if run.built.parts[i].reference => return Err(UsageError(format!("\"{w}\" is a `ref` part; reference parts are checked against, never exported"))),
            Some(i) if run.built.parts[i].scan => return Err(UsageError(format!("\"{w}\" is a scan; scans are measured against, never exported"))),
            Some(i) if run.built.parts[i].mesh().is_none() => return Err(UsageError(format!("\"{w}\" is a 2D part; extrude it to export a solid"))),
            _ => {}
        }
    }
    // a part's name selects all its pieces; a piece's name selects that piece
    let chosen: Vec<crate::build::PrintUnit> = units.into_iter().filter(|u| wanted.is_empty() || wanted.contains(&u.name) || wanted.contains(&run.built.parts[u.part].name)).collect();

    let forced = args.has("force");
    let fail_json = |result: &str, code: u8, reason: &str| {
        Json::obj()
            .with("command", Json::str("export"))
            .with("file", Json::str(&path))
            .with("result", Json::str(result))
            .with("exit_code", Json::int(code as usize))
            .with("seconds", Json::num(started.elapsed().as_secs_f64()))
            .with("written", Json::Arr(vec![]))
            .with("reason", Json::str(reason))
            .with("checks", report::checks_json(&run))
            .with("errors", report::errors_json(&run))
    };
    if !run.timings.skipped.is_empty() {
        println!("ERROR  did not build: operations that are not implemented yet were skipped; nothing written");
        return Ok(exit::BUILD);
    }
    if !run.ok() && !forced {
        let reason = format!("{}; nothing written (--force overrides)", report::summary(&run));
        if json {
            println!("{}", fail_json("refused", exit::CHECK, &reason));
        } else {
            println!("REFUSED  {reason}");
            for l in report::problem_lines(&run) {
                println!("{l}");
            }
        }
        print_diagnostics(&run.scene, &session.notices);
        return Ok(exit::CHECK);
    }
    if chosen.is_empty() {
        let f = crate::session::Failure { message: "there is nothing to export: the design has no solid part that is not a `ref`".into(), kind: "geometry".into(), ..Default::default() };
        return Ok(report_failure("export", &path, &f, started.elapsed().as_secs_f64(), json));
    }

    for (why, l) in run.lightened.iter().filter(|l| chosen.iter().any(|u| run.built.parts[u.part].name == l.part)).filter_map(|l| Some((l.pending()?, l))) {
        eprintln!("  warning  {why}; the file holds it {}", if l.old.is_some() { "as that version made it" } else { "as written, not lightened" });
    }

    // every part in print pose, validated before anything is written
    let mut posed: Vec<(&crate::build::PrintUnit, Mesh)> = Vec::new();
    for unit in &chosen {
        let p = &run.built.parts[unit.part];
        let mesh = run.built.unit_print_mesh(unit);
        let problem = match &mesh {
            None => Some("it could not be put in print pose".to_string()),
            Some(m) => m.validate().err().map(|e| e.to_string().lines().next().unwrap_or("").to_string()),
        };
        if let Some(why) = problem {
            let f = crate::session::Failure { message: format!("part \"{}\" is not a valid solid in print pose: {why}; nothing written", unit.name), kind: "geometry".into(), location: run.scene.files.location(p.span), ..Default::default() };
            return Ok(report_failure("export", &path, &f, started.elapsed().as_secs_f64(), json));
        }
        posed.push((unit, mesh.unwrap()));
    }

    let title = Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or("design").to_string();
    let mut written: Vec<Written> = Vec::new();
    let io_error = |e: String| {
        let f = crate::session::Failure { message: e, kind: "io".into(), ..Default::default() };
        report_failure("export", &path, &f, started.elapsed().as_secs_f64(), json)
    };
    if ext == "stl" {
        // an STL holds one solid: several parts become one file each
        for (unit, mesh) in &posed {
            let name = &unit.name;
            let target = if posed.len() == 1 {
                out_path.to_path_buf()
            } else {
                let stem = out_path.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
                out_path.with_file_name(format!("{stem}-{}.stl", safe_name(name)))
            };
            let bytes = stl::binary(&[mesh], name);
            if let Err(e) = write_atomic(&target, &bytes) {
                return Ok(io_error(e));
            }
            written.push(Written { path: target, parts: vec![name.clone()], triangles: mesh.tris.len(), size: extent(&[mesh]), bytes: bytes.len(), what: "binary STL", note: String::new() });
        }
    } else if ext != "3mf" {
        // GLB and STEP: one file, one named object per part, side by side on the plate
        let (moves, plate) = crate::export::plate_layout(&posed.iter().map(|(_, m)| m.bounds().unwrap_or(([0.0; 3], [0.0; 3]))).collect::<Vec<_>>());
        let parts: Vec<reopenscad_shapes::ExportPart> = posed
            .iter()
            .zip(&moves)
            .map(|((unit, mesh), by)| {
                let c = run.built.parts[unit.part].color.unwrap_or([0.72, 0.74, 0.78, 1.0]);
                (unit.name.as_str(), mesh, [c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32], reopenscad_shapes::Affine::translation(*by))
            })
            .collect();
        let (bytes, what) = if ext == "glb" {
            (reopenscad_shapes::write_glb(&parts), "GLB (binary glTF 2.0, triangles with part colours)")
        } else {
            match reopenscad_shapes::write_step(&parts) {
                Ok(b) => (b, "STEP AP214 (one solid per part; flat faces are true planes, curves stay faceted)"),
                Err(e) => return Ok(io_error(format!("STEP could not be written: {}; nothing written", e.message))),
            }
        };
        if let Err(e) = write_atomic(out_path, &bytes) {
            return Ok(io_error(e));
        }
        let meshes: Vec<&Mesh> = posed.iter().map(|(_, m)| m).collect();
        let mut size = extent(&meshes);
        if posed.len() > 1 {
            size[0] = plate[0];
            size[1] = plate[1];
        }
        written.push(Written { path: out_path.to_path_buf(), parts: posed.iter().map(|(u, _)| u.name.clone()).collect(), triangles: meshes.iter().map(|m| m.tris.len()).sum(), size, bytes: bytes.len(), what, note: String::new() });
    } else {
        match &profile {
            // plates that fit the printer: each part turned about Z the way it fits best
            Some(profile) => {
                let mut misfits = Vec::new();
                for (unit, mesh) in posed.iter_mut() {
                    let fit = crate::printer::fit(&unit.name, mesh, profile);
                    if !fit.fits() {
                        misfits.push(unit.name.clone());
                    }
                    // as it lies when that fits the bed (so parts share a plate squarely);
                    // turned only when it has to be
                    let lies = mesh.bounds().map_or(false, |(lo, hi)| hi[0] - lo[0] <= profile.area[2] - profile.area[0] && hi[1] - lo[1] <= profile.area[3] - profile.area[1]);
                    if fit.turn.abs() > 1e-9 && !(lies && profile.excluded.is_empty()) {
                        if let Ok(turned) = crate::build::xform::transform_mesh(mesh, &crate::build::xform::rot_euler([0.0, 0.0, fit.turn])) {
                            if turned.validate().is_ok() {
                                *mesh = turned;
                            }
                        }
                    }
                }
                let bed = [profile.area[2] - profile.area[0], profile.area[3] - profile.area[1]];
                let bounds: Vec<([f64; 3], [f64; 3])> = posed.iter().map(|(_, m)| m.bounds().unwrap_or(([0.0; 3], [0.0; 3]))).collect();
                let places = crate::export::plates(&bounds.iter().map(|(lo, hi)| [hi[0] - lo[0], hi[1] - lo[1]]).collect::<Vec<_>>(), bed);
                let count = places.iter().map(|p| p.0 + 1).max().unwrap_or(1);
                for plate in 0..count {
                    let on: Vec<usize> = (0..posed.len()).filter(|i| places[*i].0 == plate).collect();
                    let objects: Vec<threemf::Object> = on
                        .iter()
                        .map(|&i| {
                            let (unit, mesh) = &posed[i];
                            let at = places[i].1;
                            threemf::Object { name: &unit.name, mesh, color: run.built.parts[unit.part].color, offset: [profile.area[0] + at[0] - bounds[i].0[0], profile.area[1] + at[1] - bounds[i].0[1], 0.0] }
                        })
                        .collect();
                    let target = if count == 1 {
                        out_path.to_path_buf()
                    } else {
                        let stem = out_path.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
                        out_path.with_file_name(format!("{stem}-plate{}.3mf", plate + 1))
                    };
                    let bytes = match threemf::file(&objects, &title) {
                        Ok(b) => b,
                        Err(e) => return Ok(io_error(e)),
                    };
                    if let Err(e) = write_atomic(&target, &bytes) {
                        return Ok(io_error(e));
                    }
                    let meshes: Vec<&Mesh> = on.iter().map(|i| &posed[*i].1).collect();
                    let mut size = extent(&meshes);
                    size[0] = on.iter().map(|i| places[*i].1[0] + bounds[*i].1[0] - bounds[*i].0[0]).fold(0.0, f64::max);
                    size[1] = on.iter().map(|i| places[*i].1[1] + bounds[*i].1[1] - bounds[*i].0[1]).fold(0.0, f64::max);
                    let missing: Vec<&String> = on.iter().map(|i| &posed[*i].0.name).filter(|n| misfits.contains(n)).collect();
                    let note = if missing.is_empty() {
                        format!(", laid out for {} ({})", profile.name, profile.size_text())
                    } else {
                        format!(", DOES NOT FIT {} ({}): {}", profile.name, profile.size_text(), missing.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "))
                    };
                    written.push(Written { path: target, parts: on.iter().map(|i| posed[*i].0.name.clone()).collect(), triangles: meshes.iter().map(|m| m.tris.len()).sum(), size, bytes: bytes.len(), what: "3MF", note });
                }
            }
            None => {
                // one object per part, side by side on one plate of whatever size that takes
                let (moves, plate) = crate::export::plate_layout(&posed.iter().map(|(_, m)| m.bounds().unwrap_or(([0.0; 3], [0.0; 3]))).collect::<Vec<_>>());
                let mut objects = Vec::new();
                for ((unit, mesh), offset) in posed.iter().zip(moves) {
                    let p = &run.built.parts[unit.part];
                    objects.push(threemf::Object { name: &unit.name, mesh, color: p.color, offset });
                }
                let bytes = match threemf::file(&objects, &title) {
                    Ok(b) => b,
                    Err(e) => return Ok(io_error(e)),
                };
                if let Err(e) = write_atomic(out_path, &bytes) {
                    return Ok(io_error(e));
                }
                let meshes: Vec<&Mesh> = posed.iter().map(|(_, m)| m).collect();
                let mut size = extent(&meshes);
                let mut note = String::new();
                if posed.len() > 1 {
                    size[0] = plate[0];
                    size[1] = plate[1];
                    note = ", one plate that is not fitted to any bed (--printer NAME lays out plates that fit)".to_string();
                }
                written.push(Written { path: out_path.to_path_buf(), parts: posed.iter().map(|(u, _)| u.name.clone()).collect(), triangles: meshes.iter().map(|m| m.tris.len()).sum(), size, bytes: bytes.len(), what: "3MF", note });
            }
        }
    }

    let seconds = started.elapsed().as_secs_f64();
    let forced_note = if run.ok() { String::new() } else { format!(" (forced: {})", report::summary(&run)) };
    let describe = |w: &Written| format!("{}, {}, {}, {} × {} × {} mm", w.what, w.parts.join(" + "), report::plural(w.triangles, "triangle"), report::mm(w.size[0]), report::mm(w.size[1]), report::mm(w.size[2])) + &w.note;
    if json {
        let j = Json::obj()
            .with("command", Json::str("export"))
            .with("file", Json::str(&path))
            .with("result", Json::str("written"))
            .with("exit_code", Json::int(0))
            .with("seconds", Json::num(seconds))
            .with("forced", Json::Bool(!run.ok()))
            .with(
                "written",
                Json::Arr(
                    written
                        .iter()
                        .map(|w| {
                            Json::obj()
                                .with("path", Json::str(w.path.to_string_lossy()))
                                .with("format", Json::str(w.what))
                                .with("parts", Json::Arr(w.parts.iter().map(Json::str).collect()))
                                .with("triangles", Json::int(w.triangles))
                                .with("size", Json::nums(&w.size))
                                .with("bytes", Json::int(w.bytes))
                                .with("note", if w.note.is_empty() { Json::Null } else { Json::str(w.note.trim_start_matches(", ")) })
                        })
                        .collect(),
                ),
            )
            .with("checks", report::checks_json(&run))
            .with("errors", report::errors_json(&run));
        println!("{j}");
    } else if written.len() == 1 {
        println!("WROTE  {}: {}, {}{forced_note}", written[0].path.display(), describe(&written[0]), report::seconds(seconds));
    } else {
        println!("WROTE  {}, {}{forced_note}", report::plural(written.len(), "file"), report::seconds(seconds));
        for w in &written {
            println!("  {}: {}", w.path.display(), describe(w));
        }
    }
    if !run.ok() {
        for l in report::problem_lines(&run) {
            eprintln!("{l}");
        }
    }
    print_diagnostics(&run.scene, &session.notices);
    for (note, span) in &run.built.split_notes {
        eprintln!("  note   {note}   {}", run.scene.files.location(*span));
    }
    if args.has("timings") {
        eprint!("{}", report::timings_text(&run));
    }
    session.cache.trim();
    Ok(exit::PASS)
}
