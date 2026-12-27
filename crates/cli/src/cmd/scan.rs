//! `reopenscad scan FILE`: what a scan file holds, a pose for it, and its features as code.
//!
//! The file is cleaned and indexed once; the result is kept in `.cache/scans/` next to it.

use super::*;
use crate::args::opt;
use reopenscad_scan as sc;
use std::time::Instant;

pub const SUMMARY: &str = "Import a scan: size, holes, a proposed pose, planes and round features as code";

const FLAGS: &[Flag] = &[opt("level", "level the scan on picked points instead: '[[x,y,z],[x,y,z],[x,y,z],...]' in the file's coordinates"), opt("pose", "the pose the scan already has in the design, for --level-on: 'rotate=[rx,ry,rz], move=[x,y,z]'"), opt("level-on", "level the posed scan on the flat face inside a box given in POSED coordinates: '[[x0,y0,z0],[x1,y1,z1]]'; prints the corrected rotate=, move="), JSON, TIMINGS, NO_CACHE, HELP];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("scan", "FILE.stl [--level '[p1, p2, p3, ...]'] [--pose 'rotate=[..], move=[..]' --level-on '[[x,y,z],[x,y,z]]'] [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("scan", &e),
    }
}

/// `[[x, y, z], ...]` as written on the command line.
pub fn parse_points(text: &str) -> Option<Vec<[f64; 3]>> {
    let j = Json::parse(text).ok()?;
    j.as_arr()?.iter().map(|p| p.as_vec3()).collect()
}

/// `rotate=[rx, ry, rz], move=[x, y, z]` as written in `scan(...)`; either may be left out.
pub fn parse_pose(text: &str) -> Option<([f64; 3], [f64; 3])> {
    let mut out = ([0.0; 3], [0.0; 3]);
    let mut seen = 0;
    for (key, slot) in [("rotate", 0), ("move", 1)] {
        let Some(at) = text.find(key) else { continue };
        let rest = text[at + key.len()..].trim_start().strip_prefix('=')?;
        let open = rest.find('[')?;
        let close = rest.find(']')?;
        let v = Json::parse(&rest[open..=close]).ok()?.as_vec3()?;
        if slot == 0 {
            out.0 = v;
        } else {
            out.1 = v;
        }
        seen += 1;
    }
    (seen > 0).then_some(out)
}

fn v3(p: [f64; 3]) -> Json {
    Json::nums(&p)
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let [file] = args.positional.as_slice() else {
        return Err(UsageError("give one scan file, such as `part.stl`".into()));
    };
    if !std::path::Path::new(file).is_file() {
        return Err(UsageError(format!("there is no file `{file}`")));
    }
    let picked = match args.value("level") {
        None => None,
        Some(t) => match parse_points(t) {
            Some(p) if p.len() >= 3 => Some(p),
            _ => return Err(UsageError("`--level` needs three or more points: '[[x,y,z],[x,y,z],[x,y,z]]'".into())),
        },
    };
    let json = args.has("json");
    let started = Instant::now();
    if args.value("level-on").is_some() || args.value("pose").is_some() {
        return level_on(args, file, json, started);
    }
    crate::host_scan::set_disk_cache(!args.has("no-cache"));
    let name = report::file_name(file);
    let fail = |message: String| {
        let f = Failure { message, kind: "io".into(), file: file.clone(), ..Failure::default() };
        report_failure("scan", file, &f, started.elapsed().as_secs_f64(), json)
    };
    let scan = match crate::host_scan::open_file(file) {
        Ok(s) => s,
        Err(e) => return Ok(fail(format!("{name}: {e}"))),
    };
    let t_open = started.elapsed().as_secs_f64();

    let t = Instant::now();
    let (b0, b1) = scan.report.bounds;
    let centre = [(b0[0] + b1[0]) / 2.0, (b0[1] + b1[1]) / 2.0, (b0[2] + b1[2]) / 2.0];
    let (pose, pose_error) = match &picked {
        Some(p) => match sc::level_on_points(p, centre) {
            Ok(p) => (Some(p), None),
            Err(e) => return Err(UsageError(format!("`--level`: {e}"))),
        },
        None => match sc::propose_pose(&scan.index) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e)),
        },
    };
    let t_pose = t.elapsed().as_secs_f64();

    let t = Instant::now();
    let posed = pose.as_ref().map(|p| scan.index.transformed(&p.rigid));
    let features = sc::features(posed.as_ref().unwrap_or(&scan.index), &sc::FeatureOptions::default());
    let t_features = t.elapsed().as_secs_f64();
    let seconds = started.elapsed().as_secs_f64();

    if args.has("timings") {
        let o = &scan.timings;
        eprintln!("  time   open {} ({:?}: read {:.0} ms, hash {:.0} ms, clean {:.0} ms, index {:.0} ms, cache {:.0} ms), pose {}, features {}", report::seconds(t_open), scan.origin, o.read_ms, o.hash_ms, o.clean_ms, o.index_ms, o.cache_ms, report::seconds(t_pose), report::seconds(t_features));
    }
    if let Some(n) = &scan.cache_note {
        eprintln!("  warn   {n}");
    }

    if json {
        let r = &scan.report;
        let mut out = Json::obj()
            .with("command", Json::str("scan"))
            .with("file", Json::str(file.as_str()))
            .with("result", Json::str("ok"))
            .with("exit_code", Json::int(exit::PASS as usize))
            .with("seconds", Json::num(seconds))
            .with("format", Json::str(r.format.name()))
            .with("triangles", Json::int(r.triangles))
            .with("vertices", Json::int(r.vertices))
            .with("source_triangles", Json::int(r.source_triangles))
            .with("dropped_degenerate", Json::int(r.dropped_degenerate))
            .with("dropped_nonfinite", Json::int(r.dropped_nonfinite))
            .with("pieces", Json::int(r.components))
            .with("closed", Json::Bool(r.is_closed()))
            .with("open_edges", Json::int(r.open_edges))
            .with("holes", Json::int(r.boundary_loop_count))
            .with("open_length", Json::num(r.open_length))
            .with("non_manifold_edges", Json::int(r.non_manifold_edges))
            .with("bounds", Json::Arr(vec![v3(r.bounds.0), v3(r.bounds.1)]))
            .with("area", Json::num(r.area))
            .with("volume", Json::opt(r.volume, Json::num))
            .with("cache", Json::str(format!("{:?}", scan.origin).to_lowercase()))
            .with("cache_file", Json::opt(scan.cache_file.as_ref(), |p| Json::str(p.to_string_lossy().to_string())));
        match &pose {
            Some(p) => out.set(
                "pose",
                Json::obj()
                    .with("rotate", v3(p.rotate_deg))
                    .with("move", v3(p.mv))
                    .with("code", Json::str(format!("scan(\"{name}\", {})", p.code())))
                    .with("confidence", Json::str(format!("{:?}", p.confidence).to_lowercase()))
                    .with("picked", Json::Bool(picked.is_some()))
                    .with("open_side_ratio", Json::num(p.open_side_ratio))
                    .with("notes", Json::Arr(p.notes.iter().map(|n| Json::str(n.as_str())).collect()))
                    .with("question", Json::str(p.question.as_str()))
                    .with("alternatives", Json::Arr(p.alternatives.iter().map(|a| Json::obj().with("label", Json::str(a.label.as_str())).with("rotate", v3(a.rotate_deg)).with("move", v3(a.mv)).with("evidence", Json::str(a.evidence.as_str()))).collect())),
            ),
            None => out.set("pose", Json::Null),
        }
        if let Some(e) = &pose_error {
            out.set("pose_unknown", Json::str(e.as_str()));
        }
        match &features {
            Ok(f) => {
                out.set("posed", Json::Bool(pose.is_some()));
                if let Some((lo, hi)) = posed.as_ref().and_then(|p| p.bounds()) {
                    out.set("posed_bounds", Json::Arr(vec![v3(lo), v3(hi)]));
                }
                out.set("planes", Json::Arr(f.planes.iter().map(|p| Json::obj().with("normal", v3(p.normal)).with("offset", Json::num(p.offset)).with("centre", v3(p.centre)).with("size", Json::nums(&p.size)).with("area", Json::num(p.area)).with("rms", Json::num(p.rms))).collect()));
                out.set(
                    "rounds",
                    Json::Arr(
                        f.cylinders
                            .iter()
                            .map(|c| {
                                Json::obj()
                                    .with("kind", Json::str(format!("{:?}", c.kind).to_lowercase()))
                                    .with("from", v3(c.ends[0]))
                                    .with("to", v3(c.ends[1]))
                                    .with("d", Json::num(c.d))
                                    .with("d_ends", Json::nums(&c.d_ends))
                                    .with("draft", Json::num(c.draft_deg))
                                    .with("arc", Json::num(c.arc_deg))
                                    .with("rms", Json::num(c.rms))
                            })
                            .collect(),
                    ),
                );
                out.set("code", Json::str(f.code()));
            }
            Err(e) => out.set("features_unknown", Json::str(e.as_str())),
        }
        println!("{out}");
        return Ok(exit::PASS);
    }

    print!("{}", sc::report_text(&name, &scan.report, pose.as_ref(), features.as_ref().ok().map(|f| (f, pose.is_some()))));
    if let (Some(p), Some(_)) = (&posed, &pose) {
        if let Some((lo, hi)) = p.bounds() {
            let n = |x: f64| reopenscad_lang::fmt_num((x * 100.0).round() / 100.0);
            println!("  posed box [{}, {}, {}] to [{}, {}, {}], {} x {} x {} mm (in the proposed pose; what every measurement sees)", n(lo[0]), n(lo[1]), n(lo[2]), n(hi[0]), n(hi[1]), n(hi[2]), n(hi[0] - lo[0]), n(hi[1] - lo[1]), n(hi[2] - lo[2]));
        }
    }
    if let Some(e) = &pose_error {
        println!("  pose      unknown: {e}; pick three or more points on the face it stands on and pass --level '[[x,y,z],...]'");
    }
    if let Err(e) = &features {
        println!("  features  unknown: {e}");
    }
    if let Some(p) = &pose {
        println!("  use       part(\"Scan\", ref=true) show(scan(\"{name}\", {}));", p.code());
        println!("  compare   in the design that holds that line: reopenscad compare DESIGN#Part DESIGN#Scan   (compare with the file itself uses the file's own coordinates, before this pose)");
    }
    println!("  {}{}", report::seconds(seconds), match (&scan.origin, &scan.cache_file) {
        (sc::Origin::Cache, Some(_)) => " (cleaned copy read from .cache/scans)".to_string(),
        (_, Some(_)) => " (cleaned copy kept in .cache/scans)".to_string(),
        _ => String::new(),
    });
    Ok(exit::PASS)
}

/// `scan FILE --pose '...' --level-on BOX`: the pose corrected so the face in the box is level.
fn level_on(args: &Args, file: &str, json: bool, started: Instant) -> Result<u8, UsageError> {
    let Some(text) = args.value("level-on") else {
        return Err(UsageError("`--pose` goes with `--level-on '[[x0,y0,z0],[x1,y1,z1]]'`, a box in posed coordinates around the face to level".into()));
    };
    let region = match parse_points(text) {
        Some(p) if p.len() == 2 => sc::Region::new(p[0], p[1]),
        _ => return Err(UsageError("`--level-on` needs a box, two opposite corners in posed coordinates: '[[x0,y0,z0],[x1,y1,z1]]'".into())),
    };
    let (rotate, mv) = match args.value("pose") {
        None => ([0.0; 3], [0.0; 3]),
        Some(t) => parse_pose(t).ok_or_else(|| UsageError("`--pose` is written as in the design: 'rotate=[rx,ry,rz], move=[x,y,z]'".into()))?,
    };
    crate::host_scan::set_disk_cache(!args.has("no-cache"));
    let name = report::file_name(file);
    let scan = match crate::host_scan::open_file(file) {
        Ok(s) => s,
        Err(e) => {
            let f = Failure { message: format!("{name}: {e}"), kind: "io".into(), file: file.to_string(), ..Failure::default() };
            return Ok(report_failure("scan", file, &f, started.elapsed().as_secs_f64(), json));
        }
    };
    let l = sc::level_on_box(&scan.index, &crate::host_scan::pose_of(rotate, mv), &region, &sc::FitOptions::default()).map_err(|e| UsageError(format!("`--level-on`: {e}")))?;
    let n = |x: f64| reopenscad_lang::fmt_num((x * 1e4).round() / 1e4);
    let v = |p: [f64; 3]| format!("[{}, {}, {}]", n(p[0]), n(p[1]), n(p[2]));
    let size = [l.bounds.1[0] - l.bounds.0[0], l.bounds.1[1] - l.bounds.0[1], l.bounds.1[2] - l.bounds.0[2]];
    if json {
        println!(
            "{}",
            Json::obj()
                .with("command", Json::str("scan"))
                .with("file", Json::str(file))
                .with("result", Json::str("ok"))
                .with("exit_code", Json::int(exit::PASS as usize))
                .with("seconds", Json::num(started.elapsed().as_secs_f64()))
                .with("rotate", v3(l.rotate_deg))
                .with("move", v3(l.mv))
                .with("tilt", Json::num(l.tilt_deg))
                .with("face", Json::obj().with("center", v3(l.plane.centre)).with("normal", v3(l.plane.normal)).with("rms", Json::num(l.plane.q.rms)).with("coverage", Json::num(l.plane.q.coverage)))
                .with("posed_bounds", Json::Arr(vec![v3(l.bounds.0), v3(l.bounds.1)]))
        );
        return Ok(exit::PASS);
    }
    println!("{name}: levelled on the face in the box");
    println!("  face      centre {}, normal {}, rms {} mm, {} degrees from level (posed coordinates, before the correction)", v(l.plane.centre), v(l.plane.normal), n(l.plane.q.rms), n(l.tilt_deg));
    println!("  pose      rotate={}, move={}   (replaces the pose given; the face's centre stays where it is)", v(l.rotate_deg), v(l.mv));
    println!("  posed box {} to {}, {} x {} x {} mm", v(l.bounds.0), v(l.bounds.1), n(size[0]), n(size[1]), n(size[2]));
    println!("  use       part(\"Scan\", ref=true) show(scan(\"{name}\", rotate={}, move={}));", v(l.rotate_deg), v(l.mv));
    Ok(exit::PASS)
}
