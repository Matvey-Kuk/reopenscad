//! `reopenscad compare A B`: how far the surface of A lies from the surface of B, with a sign,
//! worst places first, and the surface that the other one does not cover.
//!
//! A and B are each a part (`design.reopenscad#Part`), a design (all its parts that are not
//! `ref`), or a mesh file such as a scan. Positive means A is outside B, the convention of
//! `render --diff`.

use super::*;
use crate::args::opt;
use crate::host::EngineHost;
use crate::session::Session;
use reopenscad_analysis as an;
use reopenscad_scan as sc;
use std::sync::Arc;
use std::time::Instant;

pub const SUMMARY: &str = "Signed deviation between two parts, designs or scans, worst places first";

const FLAGS: &[Flag] = &[
    opt("in", "compare only inside this box: '[[x0,y0],[x1,y1]]' or '[[x0,y0,z0],[x1,y1,z1]]'"),
    opt("p", "the percentile of the deviation to report (default 95)"),
    DEFINE,
    STATE,
    JSON,
    TIMEOUT,
    TIMINGS,
    NO_CACHE,
    JOBS,
    HELP,
];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("compare", "A B [--in BOX] [--p 95] [--state NAME] [--json]   (A, B: design, design#Part, or a mesh file)", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("compare", &e),
    }
}

fn is_mesh_file(path: &str) -> bool {
    matches!(std::path::Path::new(path).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("stl" | "obj"))
}

/// One side of the comparison.
struct Side {
    label: String,
    meshes: Vec<Arc<an::MeshIndex>>,
    file: Option<Arc<sc::Scan>>,
    /// Closed solids: inside and outside are certain.
    solid: bool,
    parts: Vec<String>,
}

impl Side {
    fn refs(&self) -> Vec<&an::MeshIndex> {
        match &self.file {
            Some(s) => vec![&s.index],
            None => self.meshes.iter().map(|m| &**m).collect(),
        }
    }
}

/// `Ok(Err(code))`: the side could not be loaded and the failure was reported.
fn load(text: &str, args: &Args, started: Instant, json: bool) -> Result<Result<Side, u8>, UsageError> {
    if is_mesh_file(text) {
        if !std::path::Path::new(text).is_file() {
            return Err(UsageError(format!("there is no file `{text}`")));
        }
        return Ok(match crate::host_scan::open_file(text) {
            Ok(s) => {
                if let Some(n) = &s.cache_note {
                    eprintln!("  warn   {n}");
                }
                Ok(Side { label: report::file_name(text), meshes: Vec::new(), solid: s.report.is_closed(), file: Some(s), parts: Vec::new() })
            }
            Err(e) => {
                let f = Failure { message: format!("{}: {e}", report::file_name(text)), kind: "io".into(), file: text.to_string(), ..Failure::default() };
                Err(report_failure("compare", text, &f, started.elapsed().as_secs_f64(), json))
            }
        });
    }
    let addr = crate::session::Address::parse(text);
    if addr.rev.is_none() && !std::path::Path::new(&addr.path).is_file() {
        return Err(UsageError(format!("there is no file `{}`", addr.path)));
    }
    let session = Session::open(text, !args.has("no-cache"), jobs(args)?);
    let opts = RunOptions { overrides: defines(args)?, expr: None, skip_checks: true, ..Default::default() };
    let run = match session.run(&opts) {
        Ok(r) => r,
        Err(f) => return Ok(Err(report_failure("compare", &addr.path, &f, started.elapsed().as_secs_f64(), json))),
    };
    print_diagnostics(&run.scene, &session.notices);
    // a piece of a split part can be named like a part
    let built = run.built.measured();
    let state = match args.value("state") {
        None => 0,
        Some(s) => match built.state_index(s) {
            Some(i) => i,
            None => {
                let hint = reopenscad_lang::diag::did_you_mean(s, built.states.iter().map(|x| x.name.as_str()));
                return Err(UsageError(format!("{} has no state \"{s}\"{hint}", report::file_name(&addr.path))));
            }
        },
    };
    let wanted: Vec<usize> = match &addr.part {
        Some(p) => match built.part_index(p) {
            Some(i) => vec![i],
            None => {
                let hint = reopenscad_lang::diag::did_you_mean(p, built.parts.iter().map(|x| x.name.as_str()));
                return Err(UsageError(format!("{} has no part \"{p}\"{hint}", report::file_name(&addr.path))));
            }
        },
        None => (0..built.parts.len()).filter(|&i| built.parts[i].piece_of.is_none() && !built.parts[i].reference && !built.parts[i].scan && built.parts[i].mesh().is_some() && !built.pose(i, state).hidden).collect(),
    };
    if wanted.is_empty() {
        return Err(UsageError(format!("{} has no solid part to compare (parts marked ref are left out; name one with #Part)", report::file_name(&addr.path))));
    }
    let host = EngineHost::new(built);
    let mut meshes = Vec::new();
    for &i in &wanted {
        match host.index(built, i, state) {
            Ok(m) => meshes.push(m),
            Err(reopenscad_lang::HostReply::Error(e)) | Err(reopenscad_lang::HostReply::Unknown(e)) => return Err(UsageError(e)),
            Err(_) => return Err(UsageError(format!("part \"{}\" cannot be compared", built.parts[i].name))),
        }
    }
    let parts: Vec<String> = wanted.iter().map(|&i| built.parts[i].name.clone()).collect();
    let label = match &addr.part {
        Some(p) => format!("{}#{p}", report::file_name(&addr.path)),
        None => report::file_name(&addr.path),
    };
    let solid = wanted.iter().all(|&i| !built.parts[i].scan);
    session.cache.trim();
    Ok(Ok(Side { label, meshes, file: None, solid, parts }))
}

/// The side whose inside is certain gives the sign; points are taken on the other one. When
/// both are solids, points are taken on A.
pub fn model_is_b(a_solid: bool, b_solid: bool) -> bool {
    b_solid || !a_solid
}

/// Signed deviation of A from B (positive: A outside B), as `compare` reports it. `render
/// --diff` calls this too, so both print the same numbers for the same pair.
pub fn deviation_between(a: &[&an::MeshIndex], a_solid: bool, b: &[&an::MeshIndex], b_solid: bool, opts: &sc::DeviationOptions) -> Result<sc::Deviation, String> {
    let model_is_b = model_is_b(a_solid, b_solid);
    let (model, sampled) = if model_is_b { (b, a) } else { (a, b) };
    let merged;
    let sampled_index: &an::MeshIndex = if sampled.len() == 1 {
        sampled[0]
    } else {
        let mut all = reopenscad_geom::Mesh::new();
        for m in sampled {
            let part = m.to_mesh();
            let base = all.verts.len() as u32;
            all.verts.extend_from_slice(&part.verts);
            all.tris.extend(part.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
            all.src.extend_from_slice(&part.src);
        }
        merged = an::MeshIndex::new(&all);
        &merged
    };
    let d = sc::deviation(model, sampled_index, opts)?;
    Ok(if model_is_b { d } else { d.flipped() })
}

/// What the headline number means, in one line.
pub fn definition(p: f64, sampled: &str, model: &str) -> String {
    format!("p{}: {}% of the surface of {sampled} lies within this distance of {model} (distance without its sign, at points spread evenly over {sampled})", reopenscad_lang::fmt_num(p), reopenscad_lang::fmt_num(p))
}

fn parse_box(text: &str) -> Option<sc::Region> {
    let j = Json::parse(text).ok()?;
    let a = j.as_arr()?;
    if a.len() != 2 {
        return None;
    }
    let nums = |j: &Json| -> Option<Vec<f64>> { j.as_arr()?.iter().map(|x| x.as_f64()).collect() };
    let (p, q) = (nums(&a[0])?, nums(&a[1])?);
    match (p.len(), q.len()) {
        (2, 2) => Some(sc::Region::xy([p[0], p[1]], [q[0], q[1]])),
        (3, 3) => Some(sc::Region::new([p[0], p[1], p[2]], [q[0], q[1], q[2]])),
        _ => None,
    }
}

fn region_json(r: &sc::DevRegion, signed: bool) -> Json {
    let mut j = Json::obj().with("at", Json::nums(&r.at)).with("bounds", Json::Arr(vec![Json::nums(&r.bounds.0), Json::nums(&r.bounds.1)])).with("area", Json::num(r.area)).with("samples", Json::int(r.samples));
    if signed {
        j.set("deviation", Json::num(r.signed_max));
        j.set("mean", Json::num(r.mean));
    }
    j
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let [a_text, b_text] = args.positional.as_slice() else {
        return Err(UsageError(format!("compare takes two things, A and B, got {}; each is a design, `design#Part`, or a mesh file", args.positional.len())));
    };
    let json = args.has("json");
    let within = match args.value("in") {
        None => None,
        Some(t) => Some(parse_box(t).ok_or_else(|| UsageError("`--in` needs a box: '[[x0,y0],[x1,y1]]' or '[[x0,y0,z0],[x1,y1,z1]]'".into()))?),
    };
    let p = match args.number("p")? {
        None => 95.0,
        Some(p) if (0.0..=100.0).contains(&p) => p,
        Some(_) => return Err(UsageError("`--p` is a percentile, 0 to 100".into())),
    };
    arm_timeout(args, json, "compare")?;
    crate::host_scan::set_disk_cache(!args.has("no-cache"));
    let started = Instant::now();
    let a = match load(a_text, args, started, json)? {
        Ok(s) => s,
        Err(code) => return Ok(code),
    };
    let b = match load(b_text, args, started, json)? {
        Ok(s) => s,
        Err(code) => return Ok(code),
    };
    let t_load = started.elapsed().as_secs_f64();

    let t = Instant::now();
    let opts = sc::DeviationOptions { p, within, max_regions: 10, ..Default::default() };
    let model_is_b = model_is_b(a.solid, b.solid);
    let (model, sampled) = if model_is_b { (&b, &a) } else { (&a, &b) };
    let found = deviation_between(&a.refs(), a.solid, &b.refs(), b.solid, &opts);
    let t_compare = t.elapsed().as_secs_f64();
    let seconds = started.elapsed().as_secs_f64();
    if args.has("timings") {
        eprintln!("  time   load {}, compare {}", report::seconds(t_load), report::seconds(t_compare));
    }
    let d = match found {
        Ok(d) => d,
        Err(e) => {
            let f = Failure { message: format!("cannot compare {} with {}: {e}", a.label, b.label), kind: "geometry".into(), ..Failure::default() };
            return Ok(report_failure("compare", a_text, &f, seconds, json));
        }
    };
    // Two things in different places: almost always a scan file that was not posed.
    let boxes = |s: &Side| -> Option<([f64; 3], [f64; 3])> {
        s.refs().iter().filter_map(|m| m.bounds()).reduce(|a, b| ([a.0[0].min(b.0[0]), a.0[1].min(b.0[1]), a.0[2].min(b.0[2])], [a.1[0].max(b.1[0]), a.1[1].max(b.1[1]), a.1[2].max(b.1[2])]))
    };
    let apart = match (boxes(&a), boxes(&b)) {
        (Some(x), Some(y)) => (0..3).any(|k| x.0[k] > y.1[k] || y.0[k] > x.1[k]),
        _ => false,
    };
    let apart = apart.then_some("the two do not overlap anywhere. A mesh file is compared in its own coordinates: to compare a posed scan, show it in the design (`part(\"Scan\", ref=true) show(scan(...));`) and compare with `design#Scan`");
    let sign = format!("positive: {} is outside {}; negative: inside", a.label, b.label);
    let unsure = if !a.solid && !b.solid { Some("neither side is a closed solid, so the sign follows the nearest face of B and is not reliable near its open edges") } else { None };
    let worst = if d.max.0.abs() >= d.min.0.abs() { d.max } else { d.min };

    if json {
        let side = |s: &Side| Json::obj().with("name", Json::str(s.label.as_str())).with("solid", Json::Bool(s.solid)).with("parts", Json::Arr(s.parts.iter().map(|p| Json::str(p.as_str())).collect()));
        let out = Json::obj()
            .with("command", Json::str("compare"))
            .with("a", side(&a))
            .with("b", side(&b))
            .with("result", Json::str("ok"))
            .with("exit_code", Json::int(exit::PASS as usize))
            .with("seconds", Json::num(seconds))
            .with("sign", Json::str(sign.as_str()))
            .with("definition", Json::str(definition(d.p, &sampled.label, &model.label)))
            .with("sign_unreliable", Json::opt(unsure, Json::str))
            .with("warning", Json::opt(apart, Json::str))
            .with("p", Json::num(d.p))
            .with("deviation", Json::num(d.value))
            .with("median", Json::num(d.median))
            .with("rms", Json::num(d.rms))
            .with("min", Json::obj().with("deviation", Json::num(d.min.0)).with("at", Json::nums(&d.min.1)))
            .with("max", Json::obj().with("deviation", Json::num(d.max.0)).with("at", Json::nums(&d.max.1)))
            .with("sampled", Json::str(sampled.label.as_str()))
            .with("samples", Json::int(d.samples))
            .with("spacing", Json::num(d.spacing))
            .with("compared_area", Json::num(d.scan_area))
            .with("region_threshold", Json::num(d.region_threshold))
            .with("regions", Json::Arr(d.regions.iter().map(|r| region_json(r, true)).collect()))
            .with("regions_left_out", Json::int(d.regions_left_out))
            .with(
                "uncovered",
                Json::obj()
                    .with("surface_of", Json::str(model.label.as_str()))
                    .with("not_covered_by", Json::str(sampled.label.as_str()))
                    .with("area", Json::num(d.uncovered_area))
                    .with("of_area", Json::num(d.model_area))
                    .with("cover_distance", Json::num(d.cover_distance))
                    .with("normal_reach", Json::num(d.normal_reach))
                    .with("regions", Json::Arr(d.uncovered.iter().map(|r| region_json(r, false)).collect()))
                    .with("regions_left_out", Json::int(d.uncovered_left_out)),
            );
        println!("{out}");
        return Ok(exit::PASS);
    }

    println!(
        "{} vs {}: p{} deviation {} mm, worst {}{} mm at {}, {}",
        a.label,
        b.label,
        reopenscad_lang::fmt_num(d.p),
        report::mm(d.value),
        if worst.0 > 0.0 { "+" } else { "" },
        report::mm(worst.0),
        report::point(worst.1),
        report::seconds(seconds)
    );
    println!("  sign   {sign}");
    println!("  what   {}", definition(d.p, &sampled.label, &model.label));
    if let Some(u) = unsure {
        println!("  warn   {u}");
    }
    if let Some(u) = apart {
        println!("  warn   {u}");
    }
    let body = d.text_between(&sampled.label, &model.label, &format!("+ {} outside {}, - inside", a.label, b.label), &sampled.label, &model.label);
    for l in body.lines() {
        println!("  {l}");
    }
    Ok(exit::PASS)
}
