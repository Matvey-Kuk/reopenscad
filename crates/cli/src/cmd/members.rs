//! `reopenscad members FILE`: a part, or the shape a `lighten()` found, in words and numbers to
//! design from; and a part drawn over that shape held against it.

use super::*;
use crate::args::{flag, opt};
use crate::drawn;
use crate::session::Session;
use reopenscad_analysis::MeshIndex;
use reopenscad_form::members as fm;
use std::time::Instant;

pub const SUMMARY: &str = "A part or a lightened shape as nodes and members with sizes, to design over it";

const FLAGS: &[Flag] = &[
    opt("part", "the part to describe (default: what lighten() made or suggests)"),
    opt("cut", "also the pieces in a section: x=30, or x=0:20:100 for several"),
    flag("fine", "every node and member; without it the shortest are joined until 12 or so are left"),
    flag("code", "also write it as code to start drawing from: the side view of a flat part, and strut()s in a blend()"),
    DEFINE,
    NO_SOLVE,
    SOLVE_LIMIT,
    BIG,
    JSON,
    TIMEOUT,
    NO_CACHE,
    JOBS,
    HELP,
];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("members", "FILE [--part NAME] [--cut AXIS=VALUE|A:STEP:B] [--code] [--fine] [-D name=value]... [--json]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("members", &e),
    }
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let started = Instant::now();
    let json = args.has("json");
    let file = design_file(args)?;
    let cut = args.value("cut").map(reopenscad_render::parse_cut).transpose().map_err(|e| UsageError(format!("`--cut`: {e}")))?;
    arm_timeout(args, json, "members")?;
    let session = Session::open(&file, !args.has("no-cache"), jobs(args)?);
    let path = session.address.path.clone();
    // it describes shapes; the strength it tells beside them is `check`'s to solve
    let solve = crate::solving::SolveOptions { shapes: Some(crate::solving::Shapes::All), ..solve_options(args)? };
    let opts = RunOptions { overrides: defines(args)?, skip_checks: true, solve, ..Default::default() };
    let fail = |f: &Failure| Ok(report_failure("members", &path, f, started.elapsed().as_secs_f64(), json));
    let run = match session.run(&opts) {
        Ok(r) => r,
        Err(f) => return fail(&f),
    };
    print_diagnostics(&run.scene, &session.notices);
    let built = run.built.measured();
    let named = args.value("part").map(str::to_string).or(session.address.part.clone());
    // what is described: a lighten() by its part, by the part drawn over it, or any solid
    let study = match &named {
        Some(n) => run.lightened.iter().find(|l| l.part == *n || l.over.as_ref() == Some(n)),
        None => run.lightened.first(),
    };
    // with one part and nothing lightened there is only that to describe
    let named = named.or_else(|| (study.is_none() && built.parts.len() == 1).then(|| built.parts[0].name.clone()));
    // naming the drawn part itself describes that one
    let own = named.as_ref().filter(|n| study.map_or(true, |l| l.over.as_ref() == Some(*n)));
    let (name, mesh) = match (own, study) {
        (Some(n), _) => match built.part_index(n) {
            None => return Err(UsageError(built.no_such_part(n))),
            Some(i) => match built.parts[i].mesh() {
                Some(m) => (n.clone(), m.clone()),
                None => return Err(UsageError(format!("\"{n}\" is not a solid"))),
            },
        },
        (None, Some(l)) => match &*l.result {
            Ok(r) => (l.part.clone(), r.mesh.clone()),
            Err(u) => return fail(&Failure { message: format!("lighten(\"{}\") has no result: {}", l.over.as_ref().unwrap_or(&l.part), u.reason), kind: "solve".into(), location: l.location.clone(), ..Failure::default() }),
        },
        (None, None) => return Err(UsageError("the design has no lighten(); name a part with --part to describe that".into())),
    };
    let result = study.and_then(|l| l.result.as_ref().as_ref().ok());
    let least = match (own, result) {
        (None, Some(r)) => r.thinnest.max(2.0 * r.grid),
        _ => study.and_then(|l| drawn::near(l)).map_or_else(|| guess(&mesh), |n| 2.0 * n),
    };
    // the keep() solids are written in the design already
    let kept: Vec<&reopenscad_geom::Mesh> = if own.is_none() { study.map_or(Vec::new(), |l| l.keep.iter().map(|m| &**m).collect()) } else { Vec::new() };
    let all = fm::skeleton(&mesh, &kept, least);
    let skeleton = if args.has("fine") { all.clone() } else { fm::simplified(&all, 12) };
    let openings = match (own, study) {
        (None, Some(l)) => fm::openings(&l.before, &mesh, least, 8),
        _ => Vec::new(),
    };
    let sections: Vec<(char, f64, Vec<fm::Piece>)> = cut.map_or(Vec::new(), |(axis, values)| {
        let index = MeshIndex::new(&mesh);
        let k = axis as usize;
        let mut normal = [0.0; 3];
        normal[k] = 1.0;
        values.into_iter().map(|v| (['x', 'y', 'z'][k], v, fm::pieces(&index, normal.map(|n| n * v), normal))).collect()
    });

    let mut out = Json::obj().with("command", Json::str("members")).with("file", Json::str(&path)).with("result", Json::str("pass")).with("exit_code", Json::int(0)).with("part", Json::str(&name)).with("grid", Json::num(skeleton.grid));
    let mut text = vec![format!("MEMBERS  \"{name}\": {}, {}; seen in cells of {} mm{}", report::plural(skeleton.nodes.len(), "node"), report::plural(skeleton.members.len(), "member"), report::amount((skeleton.grid * 100.0).round() / 100.0), if all.members.len() > skeleton.members.len() { format!("; the main lines of {} members (--fine shows them)", all.members.len()) } else { String::new() })];
    text.extend(drawn::skeleton_lines(&skeleton));
    text.extend(openings.iter().map(drawn::opening_line));
    for (axis, v, pieces) in &sections {
        text.push(format!("  cut {axis}={}: {}", report::amount(*v), if pieces.is_empty() { "nothing there".into() } else { report::plural(pieces.len(), "piece") }));
        text.extend(pieces.iter().map(drawn::piece_line));
    }
    // how it is printed, and what of it would need supports
    if let Some(i) = built.part_index(&name) {
        match crate::host::overhangs(built, i, None) {
            Ok(all) => {
                for h in &all {
                    if h.area > 0.0 {
                        text.extend(report::hang_lines(h, 5).iter().map(|l| l.strip_prefix("      ").unwrap_or(l).to_string()));
                    } else {
                        text.push(format!("  \"{}\", printed {}, needs no supports: nothing leans more than {}° from vertical; {}", h.part, h.pose(), report::amount(h.angle), h.counted()));
                    }
                }
                out.set("hangs", report::hangs_json(&all));
            }
            Err(why) => text.push(format!("  what needs supports is unknown: {why}")),
        }
    }
    let code = drawn::code(&skeleton);
    let view = drawn::side_view(&mesh, least);
    if args.has("code") {
        if let Some(v) = &view {
            text.push("  it is flat: its side view to start from (sizes to 0.5 mm; tidy it, and cut the holes last):".into());
            text.extend(v.iter().map(|l| format!("    {l}")));
        }
        text.push("  to start from (sizes to 0.5 mm; plates and bosses are better drawn as such):".into());
        text.extend(code.iter().map(|l| format!("    {l}")));
    }
    let nodes = |s: &fm::Skeleton| Json::Arr(s.nodes.iter().map(|n| Json::obj().with("at", Json::nums(&n.at)).with("d", Json::num(n.d)).with("in_kept", Json::Bool(n.given))).collect());
    out.set("nodes", nodes(&skeleton));
    out.set("members", Json::Arr(skeleton.members.iter().map(|m| {
        let list = |f: &dyn Fn(&fm::Station) -> f64| Json::Arr(m.stations.iter().map(|s| Json::num(f(s))).collect());
        Json::obj()
            .with("nodes", Json::Arr(vec![Json::int(m.from), Json::int(m.to)]))
            .with("kind", Json::str(if m.flat() { "rib" } else { "bar" }))
            .with("beside", Json::int(m.beside))
            .with("length", Json::num(m.length))
            .with("points", Json::Arr(m.stations.iter().map(|s| Json::nums(&s.at)).collect()))
            .with("thickness", list(&|s| s.thick))
            .with("width", list(&|s| s.wide))
            .with("across", Json::nums(&m.across))
            .with("code", Json::str(drawn::strut(m)))
    }).collect()));
    out.set("removed", Json::Arr(openings.iter().map(|o| Json::obj().with("at", Json::nums(&o.at)).with("d", Json::num(o.d)).with("through", Json::opt(o.through, |k| Json::str(["x", "y", "z"][k])))).collect()));
    out.set("sections", Json::Arr(sections.iter().map(|(a, v, p)| {
        let pieces = p.iter().map(|p| Json::obj().with("at", Json::nums(&p.at)).with("area", Json::num(p.area)).with("thickness", Json::num(p.thick)).with("width", Json::num(p.wide)).with("across", Json::nums(&p.across))).collect();
        Json::obj().with("axis", Json::str(a.to_string())).with("value", Json::num(*v)).with("pieces", Json::Arr(pieces))
    }).collect()));
    out.set("code", Json::str(code.join("\n")));
    out.set("side_view", Json::opt(view, |v| Json::str(v.join("\n"))));

    // ---- the drawn part against it ----
    if let Some((l, over)) = study.and_then(|l| Some((l, l.over.as_ref()?))) {
        let i = built.part_index(over).filter(|i| built.parts[*i].mesh().is_some());
        if let Some((held, i)) = i.and_then(|i| Some((drawn::held(l, built.parts[i].mesh()?)?, i))) {
            let solver = session.solver(&run.scene, &run.built, &opts);
            let mass = |p: usize| solver.mass(p).ok();
            let (a, b) = (mass(i), built.part_index(&l.part).and_then(mass));
            let grams = |x: Option<f64>| x.map_or("?".to_string(), report::amount);
            text.push(format!("DRAWN  \"{over}\" against it: {} g, suggested {} g{}", grams(a), grams(b), a.zip(b).map_or(String::new(), |(a, b)| format!(" ({:+.0} %)", 100.0 * (a / b - 1.0)))));
            text.extend(drawn::held_lines(held));
            let hangs = |p: usize| crate::host::overhangs(built, p, None).ok().map(|h| h.iter().map(|h| h.area).sum::<f64>());
            let (h, g) = (hangs(i), built.part_index(&l.part).and_then(hangs));
            text.push(format!("  needs supports in print pose: {} mm²; suggested {} mm²", grams(h.map(f64::round)), grams(g.map(f64::round))));
            let mut setups = Vec::new();
            for copy in &l.asked.setups {
                let at = |n: &str| run.scene.loads.iter().position(|x| x.name == n);
                let Some((x, y)) = run.scene.loads.iter().position(|x| x.part == *over && reopenscad_lang::suggested(&x.name) == *copy).zip(at(copy)) else { continue };
                let (x, y) = match (solver.get(x), solver.get(y)) {
                    (Ok(x), Ok(y)) => (x, y),
                    (Err(f), _) | (_, Err(f)) => return fail(&f),
                };
                let say = |s: &crate::solving::Solve| match &*s.result {
                    Ok(r) => (format!("{} (largest movement {} mm)", reopenscad_lang::fmt_between(r.safety.value, [r.safety.value - r.safety.low, r.safety.high - r.safety.value]), report::amount((r.deflection.value * 1000.0).round() / 1000.0)), Json::obj().with("safety", Json::num(r.safety.value)).with("deflection", Json::num(r.deflection.value))),
                    Err(u) => (format!("unknown ({})", u.reason), Json::Null),
                };
                let ((xt, xj), (yt, yj)) = (say(&x), say(&y));
                text.push(format!("  safety under \"{}\": {xt}; suggested {yt}", x.name));
                setups.push(Json::obj().with("setup", Json::str(&x.name)).with("drawn", xj).with("suggested", yj));
            }
            out.set("drawn", report::held_json(held).with("part", Json::str(over)).with("mass", Json::opt(a, Json::num)).with("suggested_mass", Json::opt(b, Json::num)).with("overhang", Json::opt(h, Json::num)).with("suggested_overhang", Json::opt(g, Json::num)).with("setups", Json::Arr(setups)));
            let quoted = report::file_name(&path);
            text.push(format!("  picture: reopenscad render {quoted} --over \"{over}\"   (or with --diff)"));
        }
    }
    session.cache.trim();
    if json {
        println!("{out}");
    } else {
        text.iter().for_each(|l| println!("{l}"));
    }
    Ok(exit::PASS)
}

/// The thinnest member that is looked for in a part nobody lightened: a share of its mean wall.
fn guess(mesh: &reopenscad_geom::Mesh) -> f64 {
    let area = reopenscad_analysis::area(mesh).unwrap_or(0.0);
    (2.0 * mesh.volume() / area.max(1e-9)).max(0.4)
}
