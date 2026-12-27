//! `reopenscad info FILE`: what a design holds, with line numbers. Builds no geometry.

use super::*;
use crate::session::Session;
use reopenscad_lang::{DefKind, JointOpKind, Scene, StateOp};

pub const SUMMARY: &str = "Parts, joints, states, parameters, and modules with line numbers";

const FLAGS: &[Flag] = &[DEFINE, PART, STATE, JSON, TIMEOUT, HELP];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("info", "FILE [-D name=value]... [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("info", &e),
    }
}

/// The comment block a design starts with: its requirements and decisions.
fn header_comment(scene: &Scene) -> Vec<String> {
    scene.header.lines().map(|l| l.trim_end().to_string()).collect()
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let file = design_file(args)?;
    let json = args.has("json");
    let opts = run_options(args)?;
    arm_timeout(args, json, "info")?;
    let session = Session::open(&file, false, Some(1));
    let started = std::time::Instant::now();
    let scene = match session.evaluate(&opts) {
        Ok(s) => s,
        Err(f) => return Ok(report_failure("info", &session.address.path, &f, started.elapsed().as_secs_f64(), json)),
    };
    // a split's pieces are known only once the part is built
    // so are the parts that turn out to be several separate bodies. The build uses the cache,
    // so after a `check` this costs next to nothing.
    let mut body_notes: Vec<(String, reopenscad_lang::Span)> = Vec::new();
    let mut built: Option<crate::build::Built> = None;
    let pieces: Result<Vec<crate::build::BuiltPiece>, String> = {
        let building = Session::open(&file, !args.has("no-cache"), None);
        let found = building.run(&crate::session::RunOptions { overrides: opts.overrides.clone(), expr: opts.expr.clone(), skip_checks: true, ..Default::default() }).map(|r| {
            body_notes = r.built.body_notes();
            let pieces = r.built.pieces.clone();
            built = Some(r.built);
            pieces
        });
        building.cache.trim();
        found.map_err(|f| f.message)
    };
    let pieces_of = |part: &str| -> Vec<&crate::build::BuiltPiece> {
        let index = scene.parts.iter().position(|p| p.name == part);
        pieces.as_ref().map(|l| l.iter().filter(|p| Some(p.part) == index).collect()).unwrap_or_default()
    };
    let piece_text = |p: &crate::build::BuiltPiece| {
        let size = p.bounds.map_or(String::new(), |(lo, hi)| format!("{} × {} × {} mm", report::mm(hi[0] - lo[0]), report::mm(hi[1] - lo[1]), report::mm(hi[2] - lo[2])));
        let pins = match (p.pegs, p.holes) {
            (0, 0) => String::new(),
            (a, 0) => format!(", {}", report::plural(a as usize, "peg")),
            (0, b) => format!(", {}", report::plural(b as usize, "hole")),
            (a, b) => format!(", {}, {}", report::plural(a as usize, "peg"), report::plural(b as usize, "hole")),
        };
        let print = match p.print {
            Some(r) => format!(", print=[{}, {}, {}]", reopenscad_lang::fmt_num(r[0]), reopenscad_lang::fmt_num(r[1]), reopenscad_lang::fmt_num(r[2])),
            None => ", print pose chosen by split".to_string(),
        };
        format!("piece: {size}{pins}{print}")
    };
    let mut only: Vec<String> = args.values("part").iter().map(|s| s.to_string()).collect();
    only.extend(session.address.part.clone());
    only = reopenscad_lang::ir::with_members(&scene.assemblies, &only);
    // a piece's name shows the part it was cut from, which lists its pieces
    for p in &mut only {
        if scene.part(p).is_none() {
            if let Some(q) = pieces.as_ref().ok().and_then(|l| l.iter().find(|q| q.name == *p)) {
                *p = scene.parts[q.part].name.clone();
            }
        }
    }
    for p in &only {
        if scene.part(p).is_none() {
            let hint = reopenscad_lang::diag::did_you_mean(p, scene.parts.iter().map(|x| x.name.as_str()));
            return Err(UsageError(format!("the design has no part \"{p}\"{hint}")));
        }
    }
    let loc = |span| scene.files.location(span);
    let line = |span: reopenscad_lang::Span| Json::int(span.line as usize);
    if json {
        let parts: Vec<Json> = scene
            .parts
            .iter()
            .filter(|p| only.is_empty() || only.contains(&p.name))
            .map(|p| {
                Json::obj()
                    .with("name", Json::str(&p.name))
                    .with("ref", Json::Bool(p.reference))
                    .with("implicit", Json::Bool(p.implicit))
                    .with("hidden", Json::Bool(p.hidden))
                    .with("assembly", Json::Arr(scene.assembly_path(&p.name).into_iter().map(Json::str).collect()))
                    .with("print", Json::opt(p.print, |r| Json::nums(&r)))
                    .with("dimension", Json::int(if p.node.dim == reopenscad_lang::Dim::D3 { 3 } else { 2 }))
                    .with("nodes", Json::int(p.node.count()))
                    .with(
                        "pieces",
                        Json::Arr(
                            pieces_of(&p.name)
                                .iter()
                                .map(|q| {
                                    Json::obj()
                                        .with("name", Json::str(&q.name))
                                        .with("bounds", Json::opt(q.bounds, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)])))
                                        .with("volume", Json::num(q.volume))
                                        .with("triangles", Json::int(q.triangles))
                                        .with("pegs", Json::int(q.pegs as usize))
                                        .with("holes", Json::int(q.holes as usize))
                                        .with("print", Json::opt(q.print, |r| Json::nums(&r)))
                                })
                                .collect(),
                        ),
                    )
                    .with("line", line(p.span))
                    .with("material", Json::opt(p.material.as_deref(), report::material_json))
                    .with("default_material", Json::Bool(p.default_material))
                    .with("note", Json::opt(body_notes.iter().find(|(_, span)| *span == p.span), |(n, _)| Json::str(n)))
            })
            .collect();
        let joints: Vec<Json> = scene
            .joints
            .iter()
            .map(|j| {
                Json::obj().with("name", Json::str(&j.name)).with("places", Json::int(j.at.len())).with("line", line(j.span)).with(
                    "operations",
                    Json::Arr(j.ops.iter().map(|o| Json::obj().with("kind", Json::str(if o.kind == JointOpKind::Add { "add" } else { "cut" })).with("part", Json::str(&o.part)).with("line", line(o.span))).collect()),
                )
            })
            .collect();
        let states: Vec<Json> = std::iter::once(Json::obj().with("name", Json::str("assembled")).with("operations", Json::Arr(vec![])).with("line", Json::Null))
            .chain(scene.states.iter().map(|s| {
                Json::obj().with("name", Json::str(&s.name)).with("line", line(s.span)).with(
                    "operations",
                    Json::Arr(
                        s.ops
                            .iter()
                            .map(|o| match o {
                                StateOp::Move { part, by, around, angle, .. } => {
                                    Json::obj().with("kind", Json::str("move")).with("part", Json::str(part)).with("by", Json::nums(by)).with("angle", Json::num(*angle)).with("around", Json::opt(around.as_ref(), |f| Json::obj().with("origin", Json::nums(&f.origin)).with("axis", Json::nums(&f.z))))
                                }
                                StateOp::Hide { part, .. } => Json::obj().with("kind", Json::str("hide")).with("part", Json::str(part)),
                            })
                            .collect(),
                    ),
                )
            }))
            .collect();
        let j = Json::obj()
            .with("command", Json::str("info"))
            .with("file", Json::str(&session.address.path))
            .with("result", Json::str("pass"))
            .with("exit_code", Json::int(0))
            .with("header", Json::Arr(header_comment(&scene).iter().map(Json::str).collect()))
            .with("parts", Json::Arr(parts))
            .with("assemblies", report::assemblies_json(&scene, built.as_ref(), &[]))
            .with("joints", Json::Arr(joints))
            .with("states", Json::Arr(states))
            .with("loads", report::loads_json(&scene))
            .with("flows", report::flows_json(&scene))
            .with("safety", Json::num(scene.safety))
            .with("grid", Json::opt(scene.grid, Json::num))
            .with("splits", Json::Arr(scene.splits.iter().map(|s| Json::obj().with("part", Json::str(&s.part)).with("cuts", Json::int(s.at.len())).with("pins", Json::int(s.pins as usize)).with("line", line(s.span))).collect()))
            .with(
                "checks",
                Json::Arr(scene.checks.iter().map(|c| Json::obj().with("message", Json::str(&c.message)).with("condition", Json::str(&c.text)).with("state", Json::str(&c.state)).with("line", line(c.span))).collect()),
            )
            .with(
                "parameters",
                Json::Arr(scene.parameters.iter().map(|p| Json::obj().with("name", Json::str(&p.name)).with("value", report::value_json(&p.value)).with("description", Json::opt(p.description.as_deref(), Json::str)).with("overridden", Json::Bool(p.overridden)).with("line", line(p.span))).collect()),
            )
            .with(
                "definitions",
                Json::Arr(
                    scene
                        .definitions
                        .iter()
                        .map(|d| {
                            let kind = match d.kind {
                                DefKind::Module => "module",
                                DefKind::Function => "function",
                                DefKind::Component => "component",
                            };
                            Json::obj().with("kind", Json::str(kind)).with("name", Json::str(&d.name)).with("parameters", Json::Arr(d.params.iter().map(Json::str).collect())).with("file", Json::str(scene.files.path(d.span.file))).with("line", line(d.span))
                        })
                        .collect(),
                ),
            )
            .with("files", Json::Arr(scene.files.files.iter().map(|f| Json::str(&f.path)).collect()));
        println!("{j}");
        return Ok(exit::PASS);
    }

    let name = session.address.path.rsplit('/').next().unwrap_or("").to_string();
    println!(
        "{name}  {}, {}, {}, {}, {}",
        report::plural(scene.parts.len(), "part"),
        report::plural(scene.joints.len(), "joint"),
        report::plural(scene.states.len() + 1, "state"),
        report::plural(scene.checks.len(), "check"),
        report::plural(scene.parameters.len(), "parameter")
    );
    let header = header_comment(&scene);
    if !header.is_empty() {
        println!("header");
        for l in header.iter().take(12) {
            println!("{}", format!("  {l}").trim_end());
        }
        if header.len() > 12 {
            println!("  … {} more lines", header.len() - 12);
        }
    }
    // rows of [what, detail, location], aligned
    let section = |title: &str, rows: Vec<[String; 3]>, max: usize| {
        if rows.is_empty() {
            return;
        }
        println!("{title}");
        let w0 = rows.iter().map(|r| r[0].chars().count()).max().unwrap_or(0);
        let total = rows.len();
        for r in rows.iter().take(max) {
            let mut l = format!("  {:<w0$}", r[0]);
            if !r[1].is_empty() {
                l.push_str("  ");
                l.push_str(&r[1]);
            }
            if !r[2].is_empty() {
                l = format!("{}   {}", l.trim_end(), r[2]);
            }
            println!("{}", l.trim_end());
        }
        if total > max {
            println!("  ... and {} more; --json lists all", total - max);
        }
    };
    section(
        "parts",
        scene
            .parts
            .iter()
            .filter(|p| only.is_empty() || only.contains(&p.name))
            .map(|p| {
                let mut d = Vec::new();
                if let Some(r) = p.print {
                    d.push(format!("print=[{}, {}, {}]", reopenscad_lang::fmt_num(r[0]), reopenscad_lang::fmt_num(r[1]), reopenscad_lang::fmt_num(r[2])));
                }
                if p.reference {
                    d.push("ref".to_string());
                }
                if p.hidden {
                    d.push("hidden".to_string());
                }
                if p.implicit {
                    d.push("the whole file (it has no part())".to_string());
                }
                if p.node.dim == reopenscad_lang::Dim::D2 {
                    d.push("2D".to_string());
                }
                let mut rows = vec![[p.name.clone(), d.join(", "), loc(p.span)]];
                for q in pieces_of(&p.name) {
                    rows.push([format!("  {}", q.name), piece_text(q), loc(q.span)]);
                }
                if let Some(m) = &p.material {
                    rows.push(["  material".to_string(), format!("{}{}", m.summary(), if p.default_material { " ($material)" } else { "" }), String::new()]);
                    // every number in effect; a star marks what the design gave itself
                    let numbers: Vec<String> = m.numbers().iter().map(|(n, v, u)| format!("{n}{} {}{}{u}", if m.overridden.iter().any(|o| o == n) { "*" } else { "" }, reopenscad_lang::fmt_num((v * 100.0).round() / 100.0), if u.is_empty() { "" } else { " " })).collect();
                    if let Some(p) = &m.print {
                        rows.push([String::new(), print_words(p), String::new()]);
                    }
                    rows.push([String::new(), format!("{}{}", numbers.join(", "), if m.overridden.is_empty() { "  (table values)" } else { "  (* given by the design)" }), String::new()]);
                }
                if let Some((note, _)) = body_notes.iter().find(|(_, span)| *span == p.span) {
                    rows.push(["  note".to_string(), note.splitn(2, " is ").nth(1).unwrap_or(note).to_string(), String::new()]);
                }
                if let (Err(why), true) = (&pieces, scene.splits.iter().any(|s| s.part == p.name)) {
                    rows.push(["  pieces".to_string(), format!("unknown: the part did not build ({why})"), String::new()]);
                }
                rows
            })
            .flatten()
            .collect(),
        60,
    );
    section(
        "assemblies",
        scene
            .assemblies
            .iter()
            .map(|a| {
                let inner = scene.assemblies.iter().filter(|x| x.parent.as_ref() == Some(&a.name)).map(|x| format!("[{}]", x.name));
                [format!("{}{}", "  ".repeat(depth(&scene, a)), a.name), a.parts.iter().cloned().chain(inner).collect::<Vec<_>>().join(", "), loc(a.span)]
            })
            .collect(),
        60,
    );
    section(
        "joints",
        scene
            .joints
            .iter()
            .map(|j| {
                let ops: Vec<String> = j.ops.iter().map(|o| format!("{} {}", if o.kind == JointOpKind::Add { "add" } else { "cut" }, o.part)).collect();
                [j.name.clone(), format!("{}: {}", report::plural(j.at.len(), "place"), ops.join(", ")), loc(j.span)]
            })
            .collect(),
        60,
    );
    let mut states = vec![["assembled".to_string(), String::new(), String::new()]];
    states.extend(scene.states.iter().map(|s| {
        let ops: Vec<String> = s
            .show
            .iter()
            .map(|p| format!("show {p}"))
            .chain(s.ops.iter().map(|o| match o {
                StateOp::Move { part, .. } => format!("move {part}"),
                StateOp::Hide { part, .. } => format!("hide {part}"),
            }))
            .collect();
        [s.name.clone(), ops.join(", "), loc(s.span)]
    }));
    if states.len() > 1 {
        section("states", states, 60);
    }
    section("loads", scene.loads.iter().map(|l| [l.name.clone(), report::loads_words(l), loc(l.span)]).collect(), 60);
    section("flows", scene.flows.iter().map(|f| [f.name.clone(), report::flow_words(f), loc(f.span)]).collect(), 60);
    section("lightened", scene.lightens.iter().map(|l| [l.part.clone(), format!("{} % kept for {}{}", reopenscad_lang::fmt_num(100.0 * l.to), l.setups.iter().map(|s| format!("\"{s}\"")).collect::<Vec<_>>().join(", "), if l.suggest { ", a suggestion only" } else { "" }), loc(l.span)]).collect(), 60);
    section("splits", scene.splits.iter().map(|s| [s.part.clone(), format!("{}, {}", report::plural(s.at.len(), "cut"), report::plural(s.pins as usize, "pin")), loc(s.span)]).collect(), 60);
    section(
        "checks",
        scene.checks.iter().map(|c| [if c.message.is_empty() { "(no message)".to_string() } else { c.message.clone() }, format!("{}{}", c.text, if c.state == "assembled" { String::new() } else { format!("  [state {}]", c.state) }), loc(c.span)]).collect(),
        60,
    );
    section(
        "parameters",
        scene
            .parameters
            .iter()
            .map(|p| {
                let mut v = p.value.repr();
                if v.chars().count() > 60 {
                    v = format!("{}… ({})", v.chars().take(57).collect::<String>(), p.value.describe());
                }
                let about = p.description.as_deref().map(|d| format!("  {d}")).unwrap_or_default();
                [p.name.clone(), format!("= {v}{}{about}", if p.overridden { "  (-D)" } else { "" }), loc(p.span)]
            })
            .collect(),
        80,
    );
    section(
        "definitions",
        scene
            .definitions
            .iter()
            .map(|d| {
                let kind = match d.kind {
                    DefKind::Module => "module",
                    DefKind::Function => "function",
                    DefKind::Component => "component",
                };
                [format!("{kind} {}({})", d.name, d.params.join(", ")), String::new(), loc(d.span)]
            })
            .collect(),
        120,
    );
    print_diagnostics(&scene, &session.notices);
    Ok(exit::PASS)
}

/// How many assemblies an assembly sits in.
fn depth(scene: &Scene, a: &reopenscad_lang::Assembly) -> usize {
    a.parent.as_ref().and_then(|p| scene.assemblies.iter().find(|x| x.name == *p)).map_or(0, |p| 1 + depth(scene, p))
}

/// Everything about the print that the summary leaves out: `0.42 mm lines, top 0.8 mm,
/// bottom 3 layers, gyroid`.
fn print_words(p: &reopenscad_lang::PrintSettings) -> String {
    let skin = |name: &str, n: Option<u32>| match n {
        Some(n) => format!("{n} {name} layers"),
        None => format!("{name} 0.8 mm"),
    };
    format!("{} mm lines, {}, {}, {}", reopenscad_lang::fmt_num(p.line), skin("top", p.top), skin("bottom", p.bottom), p.pattern)
}
