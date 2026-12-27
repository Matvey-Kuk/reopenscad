//! `reopenscad render FILE...`: a PNG of the design. By default one sheet of top, isometric,
//! front and right views; also sections, height maps, difference maps, print pose, and
//! several inputs overlaid (a mesh file such as an `.stl` is drawn as a coloured solid when it is
//! closed and looks modelled, and as a light grey scan otherwise: see `scan_reason`).
//!
//! The answer line names the file and what it shows. `--json` adds every panel's rectangle
//! and camera, so a pixel can be turned into millimetres and back:
//! `px = center_px + px_per_mm * [dot(p - center, right), -dot(p - center, up)]`.

use super::*;
use crate::args::{flag, opt, short};
use crate::build::xform::{self, M4};
use crate::session::{CheckResult, Run, Session};
use reopenscad_geom::Mesh;
use reopenscad_render::{self as rr, Axis, Camera, CutStyle, Frame, Item, Marker, PanelKind, RenderSpec, Rgb, Scene, View, What};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub const SUMMARY: &str = "PNG: a sheet of views, sections, height and difference maps, inputs overlaid";

const FLAGS: &[Flag] = &[
    short(opt("output", "the PNG to write (default: the first file's name with .png, next to it)"), 'o'),
    PART,
    opt("state", "the arrangement to show; repeat it, or give `all`, for one panel per state"),
    opt("view", "one view: iso, top, bottom, front, back, left, right, or AZ,EL in degrees"),
    opt("cut", "section: z=28 cuts there; z=0:5:80 gives a sheet of sections"),
    opt("at", "frame a check by its name, or a point '[x,y,z]'"),
    opt("in", "frame this box: '[[x,y,z],[x,y,z]]'"),
    opt("size", "image size in pixels, WxH (default 1600x1200)"),
    flag("height", "height map: Z as colour, seen from the top"),
    opt("field", "stored strength (stress use), movement or stress map from check"),
    opt("setup", "load setup name for --field, shown in its solved state"),
    opt("exaggerate", "with --field: draw the movement N times larger (default 10; 0 leaves the shape as drawn)"),
    opt("flow", "stored airflow of this flow() from check: smoke lines, or a slice with --show"),
    opt("show", "with --flow: streamlines (default), speed, pressure or temperature"),
    flag("diff", "difference map: the first input coloured by its distance to the second"),
    opt("range", "with --diff: fix the colour scale to ±N mm, so two renders can be compared"),
    opt("over", "a part drawn by hand over what lighten() suggests, with the suggestion as a ghost; with --diff: coloured by its distance to it, and where it lacks material"),
    flag("print", "show each part in print pose on the bed"),
    DEFINE,
    JSON,
    TIMEOUT,
    flag("no-solve", "accepted for symmetry with check: render never solves"),
    NO_CACHE,
    JOBS,
    HELP,
];

const SYNOPSIS: &str = "FILE... [-o OUT.png] [--part NAME]... [--state NAME|all]... [--view NAME|AZ,EL] [--cut AXIS=VALUE|A:STEP:B] [--at CHECK|'[x,y,z]'] [--in BOX] [--size WxH] [--height|--diff [--range N]] [--over PART [--diff]] [--print] [--field strength|movement|stress --setup NAME [--exaggerate N]] [--flow NAME [--show streamlines|speed|pressure|temperature] [--cut AXIS=VALUE]]";

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("render", SYNOPSIS, argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("render", &e),
    }
}

/// The longest side of the box round some points.
fn bounds_of_points<'a>(points: impl Iterator<Item = &'a [f32; 3]>) -> f64 {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (0..3).map(|k| (hi[k] - lo[k]) as f64).fold(0.0, f64::max)
}

/// One thing to draw.
struct Shown {
    name: String,
    mesh: Arc<Mesh>,
    transform: Option<M4>,
    color: Option<Rgb>,
    opacity: f32,
    scan: bool,
    /// Which input file it came from.
    input: usize,
    /// The `--state` panel it belongs to when several states are shown; `None` is in all of them.
    group: Option<usize>,
    /// A solid read from a mesh file, not a part of a design.
    file: bool,
}

/// More triangles than this and a mesh file is taken for a scan without looking closer.
const SCAN_TRIANGLES: usize = 2_000_000;

/// Why a mesh file is drawn as a scan (light grey, sections as lines), or `None` when it is
/// drawn as an ordinary coloured solid. The rule looks at the mesh, not the file type:
/// - open: some edge is not shared by exactly two triangles;
/// - more than 2,000,000 triangles;
/// - closed, but more than 100,000 triangles of which under 10% (by area) lie flat against a
///   neighbour (normals within 0.5 degrees): a surface with no flat faces at that density is
///   measured, not modelled.
fn scan_reason(mesh: &Mesh) -> Option<String> {
    if mesh.tris.len() > SCAN_TRIANGLES {
        return Some(format!("{} triangles", mesh.tris.len()));
    }
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(mesh.tris.len() * 3);
    for (ti, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.push((((a.min(b) as u64) << 32) | a.max(b) as u64, ti as u32));
        }
    }
    edges.sort_unstable();
    let normal = |ti: u32| -> ([f64; 3], f64) {
        let t = mesh.tris[ti as usize];
        let (a, b, c) = (mesh.verts[t[0] as usize], mesh.verts[t[1] as usize], mesh.verts[t[2] as usize]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (if l > 0.0 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0; 3] }, l / 2.0)
    };
    let cos_flat = 0.5f64.to_radians().cos();
    let mut flat = vec![false; mesh.tris.len()];
    let mut open = 0usize;
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        if j - i != 2 {
            open += 1;
        } else {
            let (p, q) = (edges[i].1, edges[i + 1].1);
            let (np, nq) = (normal(p).0, normal(q).0);
            if np[0] * nq[0] + np[1] * nq[1] + np[2] * nq[2] >= cos_flat {
                flat[p as usize] = true;
                flat[q as usize] = true;
            }
        }
        i = j;
    }
    if open > 0 {
        return Some(format!("open: {} not shared by exactly two triangles", report::plural(open, "edge")));
    }
    if mesh.tris.len() > 100_000 {
        let (mut total, mut on_flat) = (0.0, 0.0);
        for ti in 0..mesh.tris.len() {
            let a = normal(ti as u32).1;
            total += a;
            if flat[ti] {
                on_flat += a;
            }
        }
        if total > 0.0 && on_flat / total < 0.10 {
            return Some(format!("{} triangles and only {:.0}% of the surface is flat", mesh.tris.len(), 100.0 * on_flat / total));
        }
    }
    None
}

fn is_mesh_file(path: &str) -> bool {
    matches!(Path::new(path).extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("stl" | "obj" | "3mf"))
}

fn usage(s: impl Into<String>) -> UsageError {
    UsageError(s.into())
}

fn parse_size(s: &str) -> Result<(u32, u32), UsageError> {
    let bad = || usage(format!("`--size {s}`: write WIDTHxHEIGHT in pixels, such as 1600x1200 (64 to 8192 each)"));
    let (w, h) = s.split_once(['x', 'X']).ok_or_else(bad)?;
    let (w, h) = (w.trim().parse::<u32>().map_err(|_| bad())?, h.trim().parse::<u32>().map_err(|_| bad())?);
    if !(64..=8192).contains(&w) || !(64..=8192).contains(&h) {
        return Err(bad());
    }
    Ok((w, h))
}

fn parse_point(s: &str) -> Option<[f64; 3]> {
    Json::parse(s).ok()?.as_vec3().filter(|p| p.iter().all(|c| c.is_finite()))
}

fn parse_box(s: &str) -> Result<([f64; 3], [f64; 3]), UsageError> {
    let bad = || usage(format!("`--in {s}`: write two corners in mm, such as '[[0,0,0],[40,40,90]]'"));
    let j = Json::parse(s).map_err(|_| bad())?;
    let a = j.as_arr().ok_or_else(bad)?;
    if a.len() != 2 {
        return Err(bad());
    }
    let (p, q) = (a[0].as_vec3().ok_or_else(bad)?, a[1].as_vec3().ok_or_else(bad)?);
    if p.iter().chain(&q).any(|c| !c.is_finite()) {
        return Err(bad());
    }
    let lo = [0, 1, 2].map(|k| p[k].min(q[k]));
    let hi = [0, 1, 2].map(|k| p[k].max(q[k]));
    if (0..3).filter(|&k| hi[k] > lo[k]).count() < 2 {
        return Err(usage(format!("`--in {s}`: the box is empty; its corners must differ on at least two axes")));
    }
    Ok((lo, hi))
}

/// True when a view looks straight along an axis.
fn looks_along(view: View, axis: Axis) -> bool {
    let (az, el) = view.angles();
    let (_, _, back) = Camera::basis(az, el);
    back[axis.index()].abs() > 1.0 - 1e-9
}

fn rgb(c: [f64; 4]) -> Rgb {
    [0, 1, 2].map(|k| (c[k].clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn hex(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn bounds_of(shown: &[Shown]) -> Option<([f64; 3], [f64; 3])> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for s in shown {
        for v in &s.mesh.verts {
            let p = s.transform.map_or(*v, |m| xform::apply(&m, *v));
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    lo[0].is_finite().then_some((lo, hi))
}

/// A solid a hair smaller, so that where it shares a face with another one that is drawn alone.
fn shrunk(m: &Mesh, by: f64) -> Mesh {
    let mut n = vec![[0.0f64; 3]; m.verts.len()];
    for t in &m.tris {
        let [a, b, c] = t.map(|i| m.verts[i as usize]);
        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
        let w = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        t.iter().for_each(|i| (0..3).for_each(|k| n[*i as usize][k] += w[k]));
    }
    let mut out = m.clone();
    for (p, n) in out.verts.iter_mut().zip(n) {
        let l = n.iter().map(|x| x * x).sum::<f64>().sqrt();
        if l > 0.0 {
            (0..3).for_each(|k| p[k] -= by * n[k] / l);
        }
    }
    out
}

/// Several posed meshes as one, for the difference map.
fn merged(items: &[&Shown]) -> Arc<Mesh> {
    if let [one] = items {
        if one.transform.is_none() {
            return one.mesh.clone();
        }
    }
    let mut out = Mesh::new();
    for s in items {
        let base = out.verts.len() as u32;
        out.verts.extend(s.mesh.verts.iter().map(|v| s.transform.map_or(*v, |m| xform::apply(&m, *v))));
        out.tris.extend(s.mesh.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        out.src.extend(s.mesh.src.iter().copied());
    }
    out.src.resize(out.tris.len(), 0);
    Arc::new(out)
}


/// The check `--at` names: exact message, then ignoring case, then the only one containing it.
fn find_check<'a>(run: &'a Run, name: &str) -> Result<&'a CheckResult, UsageError> {
    if let Some(c) = run.checks.iter().find(|c| c.message == name) {
        return Ok(c);
    }
    let low = name.to_lowercase();
    if let Some(c) = run.checks.iter().find(|c| c.message.to_lowercase() == low) {
        return Ok(c);
    }
    let hits: Vec<&CheckResult> = run.checks.iter().filter(|c| c.message.to_lowercase().contains(&low)).collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => {
            let names: Vec<String> = run.checks.iter().map(|c| format!("\"{}\"", c.message)).collect();
            let list = if names.is_empty() { "it has no checks".to_string() } else { format!("its checks: {}", report::shorten(names, 12, "checks").join(", ")) };
            Err(usage(format!("the design has no check \"{name}\"; {list}\n  a point works too: --at '[x,y,z]'")))
        }
        many => Err(usage(format!("\"{name}\" matches {} checks: {}; give the full name", many.len(), many.iter().map(|c| format!("\"{}\"", c.message)).collect::<Vec<_>>().join(", ")))),
    }
}

fn mm3(p: [f64; 3]) -> Json {
    Json::nums(&p)
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    let started = Instant::now();
    let json = args.has("json");
    if args.positional.is_empty() {
        return Err(usage("give a design or a mesh file, such as `case.reopenscad` or `vat.stl`"));
    }
    for f in &args.positional {
        let addr = crate::session::Address::parse(f);
        if addr.rev.is_none() && !Path::new(&addr.path).is_file() {
            return Err(usage(format!("there is no file `{}`", addr.path)));
        }
    }

    // ---- what to draw, checked before anything is built ----
    let view = args.value("view").map(View::parse).transpose().map_err(|e| usage(format!("`--view`: {e}")))?;
    let cut = args.value("cut").map(rr::parse_cut).transpose().map_err(|e| usage(format!("`--cut`: {e}")))?;
    let (width, height) = match args.value("size") {
        Some(s) => parse_size(s)?,
        None => (1600, 1200),
    };
    let in_box = args.value("in").map(parse_box).transpose()?;
    use crate::solving::{field, FieldKind};
    let kind = match args.value("field") {
        Some("strength") => Some(FieldKind::Usage),
        Some("movement") => Some(FieldKind::Movement),
        Some("stress") => Some(FieldKind::Stress),
        Some(_) => return Err(usage("give --field strength, movement or stress")),
        None => None,
    };
    if kind.is_some() {
        if args.positional.len() != 1 || is_mesh_file(&args.positional[0]) || !args.has("setup") || args.has("print") || args.has("state") {
            return Err(usage("--field needs one design and --setup NAME and uses the setup's state"));
        }
    } else if args.has("setup") || args.has("exaggerate") {
        return Err(usage("--setup and --exaggerate need --field"));
    }
    let exaggerate = args.value("exaggerate").unwrap_or("10").parse::<f64>().ok()
        .filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| usage("give a non-negative --exaggerate factor"))?;
    // `--flow NAME`: smoke lines, or one slice that `--cut` may place
    let flow = args.value("flow").map(str::to_string);
    let mut flow_cut = None;
    let mut cut = cut;
    let show = args.value("show").unwrap_or("streamlines");
    if flow.is_some() {
        if args.positional.len() != 1 || is_mesh_file(&args.positional[0]) || args.has("print") || args.has("state") || kind.is_some() {
            return Err(usage("--flow needs one design, and uses the state of the flow()"));
        }
        if !reopenscad_lang::Shot::FLOW_SHOWS.contains(&show) || show == "off" {
            return Err(usage("give --show streamlines, speed, pressure or temperature"));
        }
        if let Some((axis, values)) = cut.take() {
            if show == "streamlines" || values.len() != 1 {
                return Err(usage("with --flow, --cut places one slice, as in `--show speed --cut y=20`"));
            }
            flow_cut = Some((axis as usize, values[0]));
        }
    } else if args.has("show") {
        return Err(usage("--show needs --flow"));
    }
    let mut map = None;
    let modes = [("--field", kind.is_some()), ("--flow", flow.is_some()), ("--cut", cut.is_some()), ("--height", args.has("height")), ("--diff", args.has("diff"))];
    let chosen: Vec<&str> = modes.iter().filter(|m| m.1).map(|m| m.0).collect();
    if chosen.len() > 1 {
        return Err(usage(format!("{} and {} are different pictures; ask for one at a time", chosen[0], chosen[1])));
    }
    let over = args.value("over").map(str::to_string);
    if over.is_some() && (args.positional.len() != 1 || is_mesh_file(&args.positional[0]) || kind.is_some() || flow.is_some() || args.has("print") || args.has("height")) {
        return Err(usage("--over needs one design, and goes with --view, --cut, --in, --state and --diff"));
    }
    if args.has("diff") && args.positional.len() != 2 && over.is_none() {
        return Err(usage(format!("`--diff` compares the first input with the second; give two files (got {})", args.positional.len())));
    }
    // several `--state`, or `--state all`: one panel per state
    let mut state_names: Vec<String> = Vec::new();
    for s in args.values("state") {
        if !state_names.iter().any(|x| x == s) {
            state_names.push(s.to_string());
        }
    }
    let all_states = state_names.iter().any(|s| s == "all");
    let many_states = all_states || state_names.len() > 1;
    if many_states {
        if let Some(other) = [("--height", args.has("height")), ("--diff", args.has("diff"))].iter().find(|m| m.1) {
            return Err(usage(format!("{} draws one arrangement; give one `--state` with it", other.0)));
        }
        if cut.as_ref().map_or(false, |c| c.1.len() > 1) {
            return Err(usage("several states and a range of cuts would be a grid of grids; give one cut value, or one `--state`"));
        }
    }
    if args.has("print") && args.value("state").is_some() {
        return Err(usage("`--print` shows parts in print pose, where a state does not apply; drop `--state`"));
    }
    let at_point = match args.value("at") {
        Some(s) if s.trim_start().starts_with('[') => Some(parse_point(s).ok_or_else(|| usage(format!("`--at {s}`: write a point in mm as '[x,y,z]', or the name of a check")))?),
        _ => None,
    };
    let at_check = args.value("at").filter(|_| at_point.is_none());
    let opts = crate::session::RunOptions { overrides: defines(args)?, skip_checks: at_check.is_none() && kind.is_none() && flow.is_none(), ..Default::default() };
    if let Some((n, v)) = opts.overrides.iter().find(|(_, v)| reopenscad_lang::expand_override(v).len() > 1) {
        return Err(usage(format!("`-D {n}={v}` is a range; render takes one value")));
    }
    let threads = jobs(args)?;
    let out_path: PathBuf = match args.value("output") {
        Some(o) => {
            if !o.to_ascii_lowercase().ends_with(".png") {
                return Err(usage(format!("`-o {o}`: render writes PNG files; name it `.png`")));
            }
            PathBuf::from(o)
        }
        None => Path::new(&crate::session::Address::parse(&args.positional[0]).path).with_extension("png"),
    };
    arm_timeout(args, json, "render")?;

    // ---- load every input ----
    let wanted: Vec<String> = args.values("part").iter().map(|s| s.to_string()).collect();
    let mut shown: Vec<Shown> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut markers: Vec<Marker> = Vec::new();
    let mut field_markers = Vec::new();
    let mut at_title: Option<String> = None;
    let mut at_json = Json::Null;
    let mut designs = 0usize;
    let mut palette_next = 0usize;
    let mut used_parts: Vec<String> = Vec::new();
    let mut all_parts: Vec<String> = Vec::new();
    let mut group_names: Vec<String> = Vec::new();
    let first_path = crate::session::Address::parse(&args.positional[0]).path;
    for (input, file) in args.positional.iter().enumerate() {
        if is_mesh_file(file) {
            let io = |message: String| {
                let f = Failure { message, kind: "io".into(), file: file.clone(), ..Failure::default() };
                report_failure("render", file, &f, started.elapsed().as_secs_f64(), json)
            };
            let bytes = match std::fs::read(file) {
                Ok(b) => b,
                Err(e) => return Ok(io(format!("cannot read {file}: {e}"))),
            };
            let ext = Path::new(file).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let tris = match ext.as_str() {
                "stl" => crate::import::mesh::read_stl(&bytes),
                "obj" => crate::import::mesh::read_obj(&bytes),
                _ => crate::import::mesh::read_3mf(&bytes),
            };
            let mesh = match tris {
                Ok(t) => crate::import::weld(&t, 0),
                Err(e) => return Ok(io(format!("{}: {e}", report::file_name(file)))),
            };
            if mesh.tris.is_empty() {
                return Ok(io(format!("{} holds no triangles", report::file_name(file))));
            }
            labels.push(report::file_name(file));
            // styled by what the mesh is: a closed, modelled solid gets a colour like a part
            let why = scan_reason(&mesh);
            let color = why.is_none().then(|| rr::PALETTE[palette_next % rr::PALETTE.len()]);
            match &why {
                Some(w) => notes.push(format!("{} is drawn as a scan ({w})", report::file_name(file))),
                None => palette_next += 1,
            }
            shown.push(Shown { name: report::file_name(file), mesh: Arc::new(mesh), transform: None, color, opacity: 1.0, scan: why.is_some(), input, group: None, file: true });
            continue;
        }
        designs += 1;
        let session = Session::open(file, !args.has("no-cache"), threads);
        let path = session.address.path.clone();
        let run = match session.run(&opts) {
            Ok(r) => r,
            Err(f) => return Ok(report_failure("render", &path, &f, started.elapsed().as_secs_f64(), json)),
        };
        if !run.timings.skipped.is_empty() {
            let f = Failure { message: "operations that are not implemented yet were skipped; nothing written".into(), kind: "geometry".into(), unimplemented: true, ..Failure::default() };
            return Ok(report_failure("render", &path, &f, started.elapsed().as_secs_f64(), json));
        }
        let built = &run.built;
        let mut parts = wanted.clone();
        parts.extend(session.address.part.clone());
        used_parts.extend(wanted.iter().filter(|w| built.assemblies.iter().any(|a| a.name == **w)).cloned());
        let mut parts = built.with_members(&parts);
        // the ghost: the suggested shape of the part it is drawn over
        let mut ghost: Option<String> = None;
        if let Some(name) = &over {
            let Some(l) = run.lightened.iter().find(|l| l.over.as_ref() == Some(name)) else {
                let have: Vec<String> = run.lightened.iter().filter_map(|l| l.over.as_ref()).map(|n| format!("\"{n}\"")).collect();
                return Err(usage(format!("nothing is suggested for \"{name}\": --over is for a part whose lighten() has a within(){}", if have.is_empty() { String::new() } else { format!("; here {}", have.join(", ")) })));
            };
            if let Err(u) = &*l.result {
                let f = Failure { message: format!("the shape to draw \"{name}\" over is not there: {}", u.reason), kind: "solve".into(), ..Failure::default() };
                return Ok(report_failure("render", &path, &f, started.elapsed().as_secs_f64(), json));
            }
            if !parts.contains(name) {
                parts.push(name.clone());
            }
            parts.push(l.part.clone());
            if args.has("diff") {
                parts.retain(|p| p == name || *p == l.part);
                if let Some(h) = built.part_index(name).and_then(|i| crate::drawn::held(l, built.parts[i].mesh()?)) {
                    for m in crate::drawn::marks(&h.lacking, name, "lacks") {
                        field_markers.push(Marker::point(m.label.clone().unwrap_or_default().replace('³', "3"), m.at));
                    }
                }
            }
            ghost = Some(l.part.clone());
        }
        for p in session.address.part.iter().filter(|p| !built.assemblies.iter().any(|a| a.name == **p)) {
            if built.measured().part_index(p).is_none() {
                let hint = reopenscad_lang::diag::did_you_mean(p, built.measured().parts.iter().map(|x| x.name.as_str()));
                return Err(usage(format!("{} has no part \"{p}\"{hint}", report::file_name(&path))));
            }
        }
        // the states to show: (index in this design, panel)
        let mut states: Vec<(usize, Option<usize>)> = Vec::new();
        if many_states {
            if designs == 1 {
                group_names = if all_states { built.states.iter().map(|s| s.name.clone()).collect() } else { state_names.clone() };
            }
            for (k, name) in group_names.iter().enumerate() {
                match built.state_index(name) {
                    Some(i) => states.push((i, Some(k))),
                    // a later design without that state is shown assembled
                    None if designs > 1 => states.push((0, Some(k))),
                    None => {
                        let hint = reopenscad_lang::diag::did_you_mean(name, built.states.iter().map(|x| x.name.as_str()));
                        return Err(usage(format!("the design has no state \"{name}\"{hint}; `--state all` shows every one")));
                    }
                }
            }
        } else {
            let state = match args.value("state") {
                None => 0,
                Some(s) => match built.state_index(s) {
                    Some(i) => i,
                    // with several designs a state need only exist in one of them
                    None if args.positional.iter().filter(|f| !is_mesh_file(f)).count() > 1 => 0,
                    None => {
                        let hint = reopenscad_lang::diag::did_you_mean(s, built.states.iter().map(|x| x.name.as_str()));
                        return Err(usage(format!("the design has no state \"{s}\"{hint}")));
                    }
                },
            };
            states.push((state, None));
        }
        if let Some(kind) = kind {
            let setup = args.value("setup").unwrap();
            let s = run.solves.iter().find(|s| s.name == setup).ok_or_else(|| usage(format!("unknown load setup {setup}")))?;
            if !parts.is_empty() && !parts.contains(&s.part) {
                return Err(usage(format!("include the loaded part {}", s.part)));
            }
            let mut f = field(&run, setup, &s.part, kind).ok_or_else(|| usage(format!("no stored field for {setup}. Ask the agent to run check.")))?;
            states = vec![(f.state, None)];
            let pose = &built.pose(f.part, f.state).m;
            let factor = s.factor(&run);
            let usage = kind == FieldKind::Usage;
            let max = if usage && factor > 0.0 { 1.0 / factor } else { (f.range.1 as f64).max(1e-12) };
            let value = |v: f64| if !v.is_finite() { "?".into() } else if usage { format!("{}%", report::amount(v * 100.0)) } else { format!("{} {}", report::amount(v), f.unit) };
            let limit = if usage && factor > 0.0 { format!(" red above (factor {factor})") } else { String::new() };
            let legend = format!("0 - {}{limit}   estimated {} to {}   {}   x{exaggerate}", value(max), value(f.band.low), value(f.band.high), s.lasting);
            let deform = |v: [f64;3], u: [f32;3]| xform::apply(pose, [0,1,2].map(|k| v[k] + exaggerate * u[k] as f64));
            for (name, at) in s.centres.iter() {
                field_markers.push(Marker { label: name.clone(), shape: rr::MarkerShape::Support(*at), color: Some([40; 3]) });
            }
            for &(at, direction) in &s.forces {
                field_markers.push(Marker { label: String::new(), shape: rr::MarkerShape::Force { at, direction }, color: Some([40; 3]) });
            }
            for mark in &f.marks {
                let distance = |v: &[f64;3]| (0..3).map(|k| (v[k] - mark.at[k]).powi(2)).sum::<f64>();
                if let Some((i, _)) = f.mesh.verts.iter().enumerate().min_by(|a,b| distance(a.1).total_cmp(&distance(b.1))) {
                    field_markers.push(Marker::point(value(f.band.value), deform(mark.at, f.moves[i])));
                }
            }
            for (v,u) in f.mesh.verts.iter_mut().zip(f.moves) { *v = deform(*v,u); }
            // whole triangles are coloured or grey: cut them along the edge of the zone first
            let (mesh, values) = crate::zone::cut(&f.mesh, &f.values, s.result.as_ref().as_ref().map_or(0.0, |r| r.grid));
            map = Some((s.part.clone(), Arc::new(mesh), values, max, legend));
        }
        let mut air: Option<Arc<Mesh>> = None;
        if let Some(name) = &flow {
            use crate::airflow_host::Quantity;
            use crate::flowing::{flow_lines, flow_planes, flow_slice, lines_mesh, slice_mesh};
            let Some(f) = run.flows.iter().find(|f| f.name == *name) else {
                let hint = reopenscad_lang::diag::did_you_mean(name, run.flows.iter().map(|f| f.name.as_str()));
                return Err(usage(format!("the design has no flow(\"{name}\"){hint}")));
            };
            if let Err(u) = &*f.result {
                let f = Failure { message: format!("flow \"{name}\" has no stored result: {}", u.reason), kind: "solve".into(), ..Failure::default() };
                return Ok(report_failure("render", &path, &f, started.elapsed().as_secs_f64(), json));
            }
            let quantity = match show {
                "speed" => Some(Quantity::MeanSpeed),
                "pressure" => Some(Quantity::Pressure),
                "temperature" => Some(Quantity::Temperature),
                _ => None,
            };
            let nothing = || usage(format!("flow \"{name}\" has no {show} to show{}", if show == "temperature" { ": it has no heat()" } else { "" }));
            let (mesh, values, range, unit, state, note, what) = match quantity {
                None => {
                    let l = flow_lines(&run, name).ok_or_else(nothing)?;
                    let size = bounds_of_points(l.lines.iter().flat_map(|l| &l.points));
                    let (m, v) = lines_mesh(&l, (size * 0.0012).max(0.02));
                    (m, v, l.range, "m/s", l.state, l.note, "speed".to_string())
                }
                Some(q) => {
                    let (axis, at) = flow_cut.or_else(|| flow_planes(&run, name).first().copied()).ok_or_else(nothing)?;
                    if let Some(job) = &f.job {
                        if at < job.setup.lo[axis] || at > job.setup.hi[axis] {
                            return Err(usage(format!("--cut: the box of flow \"{name}\" goes from {} to {} there", report::mm(job.setup.lo[axis]), report::mm(job.setup.hi[axis]))));
                        }
                    }
                    let s = flow_slice(&run, name, axis, at, q).ok_or_else(nothing)?;
                    let (m, v) = slice_mesh(&s);
                    (m, v, s.range, s.unit, s.state, s.note, format!("{show} at {}={}", ["x", "y", "z"][axis], report::amount(s.slice.position)))
                }
            };
            if mesh.tris.is_empty() {
                return Err(nothing());
            }
            // the colours run from 0: move the smallest value there
            let base = if quantity.is_some_and(|q| q != Quantity::MeanSpeed) { range.0 } else { 0.0 };
            let max = ((range.1 - base) as f64).max(1e-9);
            let legend = format!("{what}: {} - {} {unit}   {note}", report::amount(base as f64), report::amount(range.1 as f64));
            states = vec![(state, None)];
            let mesh = Arc::new(mesh);
            air = Some(mesh.clone());
            map = Some((String::new(), mesh, values.iter().map(|v| v - base).collect(), max, legend));
        }
        let print = args.has("print");
        let mut flat = 0usize;
        let mut plate: Vec<(usize, Mesh)> = Vec::new();
        // out of print pose a piece of a split part is drawn only when it is asked for by name,
        // where it sits in the whole part
        let seen = if print { built } else { built.measured() };
        for (i, p) in seen.parts.iter().enumerate() {
            if p.piece_of.is_some() && !parts.contains(&p.name) {
                continue;
            }
            let slot = palette_next + i;
            // in print pose a split part is shown as its pieces, and a piece can be asked for by name
            let pieces: Vec<crate::build::PrintUnit> = if print { built.print_units_with(&parts).into_iter().filter(|u| u.part == i && (parts.is_empty() || parts.contains(&p.name) || parts.contains(&u.name))).collect() } else { Vec::new() };
            if !parts.is_empty() && !parts.contains(&p.name) && pieces.is_empty() {
                continue;
            }
            used_parts.push(p.name.clone());
            used_parts.extend(pieces.iter().map(|u| u.name.clone()));
            if p.mesh().is_none() {
                flat += 1;
                continue;
            }
            let color = p.color.map(rgb).unwrap_or(rr::PALETTE[slot % rr::PALETTE.len()]);
            let opacity = p.color.map_or(1.0, |c| c[3].clamp(0.05, 1.0) as f32);
            if print {
                if p.reference {
                    continue;
                }
                for (k, unit) in pieces.iter().enumerate() {
                    if let Some(m) = built.unit_print_mesh(unit) {
                        // pieces of one part get neighbouring colours so they can be told apart
                        let color = if k == 0 { color } else { rr::PALETTE[(slot + k) % rr::PALETTE.len()] };
                        plate.push((shown.len(), m.clone()));
                        shown.push(Shown { name: unit.name.clone(), mesh: Arc::new(m), transform: None, color: Some(color), opacity, scan: false, input, group: None, file: false });
                    }
                }
            } else {
                for &(state, group) in &states {
                    // an alternative is drawn when it is asked for by its name
                    if seen.pose(i, state).hidden && !parts.contains(&p.name) {
                        continue;
                    }
                    if let Some(m) = seen.mesh_in_state(i, state) {
                        let (m, opacity) = match &map {
                            Some((name, mesh, ..)) if name == &p.name => (mesh.clone(), 1.0),
                            Some(_) if flow.is_some() => (m, 0.3),
                            Some(_) => (m, 0.12),
                            None if ghost.as_ref() == Some(&p.name) && !args.has("diff") => (Arc::new(shrunk(&m, 0.06)), 0.3),
                            None => (m, opacity),
                        };
                        // in a difference map the suggestion is the second side
                        let ghostly = ghost.as_ref() == Some(&p.name);
                        let input = if ghostly && args.has("diff") { 1 } else { input };
                        // apart from the ghost at a glance, whatever the material's own colour
                        let color = if ghostly { [235, 130, 40] } else if ghost.is_some() { [70, 130, 195] } else { color };
                        shown.push(Shown { name: p.name.clone(), mesh: m, transform: None, color: Some(color), opacity, scan: false, input, group, file: false });
                    }
                }
            }
        }
        if let Some(mesh) = air {
            shown.push(Shown { name: "air".into(), mesh, transform: None, color: Some([120; 3]), opacity: 1.0, scan: false, input, group: None, file: false });
        }
        palette_next += built.parts.len();
        all_parts.extend(built.measured().parts.iter().map(|p| p.name.clone()));
        if flat > 0 {
            notes.push(format!("{} left out: render draws solids; extrude a 2D part to see it", report::plural(flat, "2D part")));
        }
        // parts in print pose on the plate, placed exactly as `export` places them
        if print && !plate.is_empty() {
            let (moves, _) = crate::export::plate_layout(&plate.iter().map(|(_, m)| m.bounds().unwrap_or(([0.0; 3], [0.0; 3]))).collect::<Vec<_>>());
            for ((idx, _), by) in plate.iter().zip(moves) {
                shown[*idx].transform = Some(xform::translation(by));
            }
        }
        for w in &wanted {
            if built.measured().part_index(w).is_some() && !used_parts.contains(w) {
                used_parts.push(w.clone());
            }
        }

        // ---- --at "check name": only the first design's checks ----
        if let (Some(name), 1) = (at_check, designs) {
            let c = find_check(&run, name)?;
            let word = report::status_word(c.status).to_uppercase();
            let detail = if c.detail.is_empty() { String::new() } else { format!(" {}", c.detail) };
            at_title = Some(format!("check \"{}\": {word}{detail}", c.message));
            let mut points: Vec<[f64; 3]> = Vec::new();
            // the places the measurement itself reported: both sides of a gap, the contact of a
            // travel and the part that blocks, each with its part's name
            let named: Vec<(&[f64; 3], &str)> = c.marks.iter().filter_map(|m| m.part.as_deref().map(|p| (&m.at, p))).collect();
            if named.len() >= 2 && named.iter().any(|(_, p)| *p != named[0].1) {
                let what = if c.detail.is_empty() { c.message.clone() } else { c.detail.clone() };
                if named.iter().all(|(q, _)| *q == named[0].0) {
                    let mut names: Vec<&str> = named.iter().map(|(_, p)| *p).collect();
                    names.dedup();
                    markers.push(Marker::point(format!("{}: {what}", names.join(" against ")), *named[0].0));
                    points.push(*named[0].0);
                } else {
                    markers.push(Marker::segment(what, *named[0].0, *named[1].0));
                    for (q, part) in &named {
                        markers.push(Marker::point(part.to_string(), **q));
                        points.push(**q);
                    }
                }
            }
            if points.is_empty() {
                // a distance inside one part: the line it was measured along
                if let Some((a, b)) = c.marks.iter().find_map(|m| Some((m.at, m.to?))) {
                    markers.push(Marker::segment(if c.detail.is_empty() { c.message.clone() } else { c.detail.clone() }, a, b));
                    // the middle first: the picture is centred on it
                    points.extend([[0, 1, 2].map(|k| (a[k] + b[k]) / 2.0), a, b]);
                }
            }
            if points.is_empty() {
                if let Some(p) = c.at {
                    let label = if c.detail.is_empty() { c.message.clone() } else { c.detail.clone() };
                    markers.push(Marker::point(label, p));
                    points.push(p);
                }
            }
            if points.is_empty() {
                notes.push(format!("check \"{}\" reports no place ({}), so the whole design is shown", c.message, if c.detail.is_empty() { "its result is not a point" } else { c.detail.as_str() }));
            }
            at_json = Json::obj()
                .with("check", Json::str(&c.message))
                .with("status", Json::str(report::status_word(c.status)))
                .with("detail", Json::str(&c.detail))
                .with("state", Json::str(&c.state))
                .with("points", Json::Arr(points.iter().map(|p| mm3(*p)).collect()))
                .with("marks", report::marks_json(&c.marks));
        }
        let mut label = report::file_name(&path);
        if let Some(r) = &session.address.rev {
            label.push_str(&format!("@{r}"));
        }
        if let Some(p) = &session.address.part {
            label.push_str(&format!("#{p}"));
        }
        if let (Some(name), Some(ghost)) = (&over, &ghost) {
            if args.has("diff") {
                labels.push(format!("{label}: {name}"));
                label = ghost.clone();
            }
        }
        labels.push(label);
        print_diagnostics(&run.scene, &session.notices);
        for (why, l) in run.lightened.iter().filter_map(|l| Some((l.pending()?, l))) {
            eprintln!("  note   {why}; the picture shows it {}", if l.old.is_some() { "as that version made it" } else { "as written" });
        }
        session.cache.trim();
    }
    for w in &wanted {
        if designs > 0 && !used_parts.contains(w) {
            let hint = reopenscad_lang::diag::did_you_mean(w, all_parts.iter().map(|x| x.as_str()));
            return Err(usage(format!("the design has no part \"{w}\"{hint}")));
        }
    }
    if at_check.is_some() && designs == 0 {
        return Err(usage("`--at` with a check name needs a design; for a mesh file give a point: --at '[x,y,z]'"));
    }
    if (!wanted.is_empty() || args.value("state").is_some() || args.has("print")) && designs == 0 {
        return Err(usage("`--part`, `--state` and `--print` need a design; a mesh file has no parts"));
    }
    if let Some(p) = at_point {
        markers.push(Marker::point(report::point(p), p));
        at_json = Json::obj().with("points", Json::Arr(vec![mm3(p)]));
    }
    let Some((lo, hi)) = bounds_of(&shown) else {
        let f = Failure { message: "there is nothing to draw: no solid part is shown".into(), kind: "geometry".into(), ..Failure::default() };
        return Ok(report_failure("render", &first_path, &f, started.elapsed().as_secs_f64(), json));
    };

    // ---- the picture ----
    let diag = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt();
    let mut frame = Frame::Fit;
    if !markers.is_empty() {
        // the marked place in the middle, with enough around it to see where it is
        let (mut a, mut b) = markers[0].bounds();
        for m in &markers[1..] {
            let (p, q) = m.bounds();
            a = [0, 1, 2].map(|k| a[k].min(p[k]));
            b = [0, 1, 2].map(|k| b[k].max(q[k]));
        }
        let extent = (0..3).map(|k| b[k] - a[k]).fold(0.0, f64::max);
        let size = (extent * 4.0).max(diag * 0.4).max(10.0).min(diag.max(10.0) * 1.2);
        frame = Frame::Center { center: [0, 1, 2].map(|k| (a[k] + b[k]) / 2.0), size };
    }
    if let Some((a, b)) = in_box {
        frame = Frame::Box { lo: a, hi: b };
    }

    let diff_range: Option<f64> = match args.value("range") {
        None => None,
        Some(_) if !args.has("diff") => return Err(usage("`--range` sets the colour scale of a difference map; it needs `--diff`")),
        Some(t) => Some(t.trim().trim_start_matches(['±', '+', '-']).trim_end_matches("mm").trim().parse::<f64>().ok().filter(|r| r.is_finite() && *r > 0.0).ok_or_else(|| usage(format!("`--range {t}`: give the half-width of the colour scale in mm, as in `--range 0.5`")))?),
    };
    // the numbers of a difference map are those `compare` prints for the same pair
    let diff_stats: Option<Result<(reopenscad_scan::Deviation, bool), String>> = args.has("diff").then(|| {
        let side = |n: usize| -> (Vec<reopenscad_analysis::MeshIndex>, bool) {
            let items: Vec<&Shown> = shown.iter().filter(|s| s.input == n).collect();
            (items.iter().map(|s| reopenscad_analysis::MeshIndex::new(&merged(&[*s]))).collect(), items.iter().all(|s| !s.scan))
        };
        let ((a, a_solid), (b, b_solid)) = (side(0), side(1));
        let opts = reopenscad_scan::DeviationOptions { within: in_box.map(|(lo, hi)| reopenscad_scan::Region::new(lo, hi)), max_regions: 10, ..Default::default() };
        super::compare::deviation_between(&a.iter().collect::<Vec<_>>(), a_solid, &b.iter().collect::<Vec<_>>(), b_solid, &opts).map(|d| (d, super::compare::model_is_b(a_solid, b_solid)))
    });
    let diff_meshes: Option<(Arc<Mesh>, Arc<Mesh>)> = args.has("diff").then(|| {
        let of = |n: usize| merged(&shown.iter().filter(|s| s.input == n).collect::<Vec<_>>());
        (of(0), of(1))
    });
    // `top view`, or `view from az 30, el 20`
    let view_name: Option<String> = view.map(|v| match v {
        View::AzEl { az, el } => format!("view from az {}, el {}", report::amount(az), report::amount(el)),
        _ => format!("{} view", args.value("view").unwrap_or("").trim().to_lowercase()),
    });
    let (what, describes) = if group_names.len() > 1 {
        let groups: Vec<rr::Group> = group_names.iter().enumerate().map(|(k, name)| rr::Group { title: name.to_uppercase(), items: (0..shown.len()).filter(|&i| shown[i].group.map_or(true, |g| g == k)).collect() }).collect();
        let one_cut = cut.as_ref().map(|(axis, values)| (*axis, values[0]));
        let each = match (one_cut, view) {
            (Some((a, v)), None) => format!("section drawing at {}={}", a.letter(), report::amount(v)),
            (Some((a, v)), Some(w)) if looks_along(w, a) => format!("section drawing at {}={}", a.letter(), report::amount(v)),
            (Some((a, v)), Some(_)) => format!("{} of the model cut at {}={}", view_name.as_deref().unwrap_or("view"), a.letter(), report::amount(v)),
            (None, Some(_)) => view_name.clone().unwrap_or_default(),
            (None, None) => "isometric view".to_string(),
        };
        (What::Groups { groups, view, cut: one_cut }, format!("{} states at one scale ({}): {each}", group_names.len(), group_names.join(", ")))
    } else if let Some((axis, values)) = cut.clone() {
        let l = axis.letter();
        let sections = format!("{} section drawings, {l}={} to {}", values.len(), report::amount(values[0]), report::amount(values[values.len() - 1]));
        let one = format!("{l}={}", report::amount(values[0]));
        let (style, text) = match (view, values.len()) {
            (Some(v), 1) if looks_along(v, axis) => (CutStyle::Drawing, format!("section drawing at {one}")),
            (Some(v), _) if looks_along(v, axis) => (CutStyle::Drawing, sections),
            (Some(_), 1) => (CutStyle::Clipped, format!("{} of the model cut at {one}", view_name.as_deref().unwrap_or("view"))),
            (Some(_), n) => (CutStyle::Clipped, format!("{n} cut models, {}, {l}={} to {}", view_name.as_deref().unwrap_or("view"), report::amount(values[0]), report::amount(values[n - 1]))),
            (None, 1) => (CutStyle::Auto, format!("cut model and section drawing at {one}")),
            (None, _) => (CutStyle::Auto, sections),
        };
        (What::Cut { axis, values, view, style }, text)
    } else if args.has("height") {
        (What::HeightMap, "height map (Z as colour, seen from the top)".to_string())
    } else if args.has("diff") {
        (What::DiffMap { a: 0, b: 1, range: diff_range, view }, format!("difference map, {} against {}", labels[0], labels[1]))
    } else if let Some(v) = view {
        (What::View(v), view_name.clone().unwrap_or_default())
    } else if flow.is_some() {
        (What::View(View::Iso), "isometric view".to_string())
    } else {
        (What::Sheet, "sheet of top, isometric, front and right views".to_string())
    };

    let mut title = labels.join(" + ");
    if !wanted.is_empty() || crate::session::Address::parse(&args.positional[0]).part.is_some() {
        let names: Vec<&str> = shown.iter().filter(|s| !s.scan).map(|s| s.name.as_str()).collect();
        if !names.is_empty() && names.len() <= 4 {
            title.push_str(&format!(": {}", names.join(", ")));
        }
    }
    if group_names.len() > 1 {
        title.push_str(&format!(", states {}", group_names.join(", ")));
    } else if let Some(s) = group_names.first().map(|s| s.as_str()).or(args.value("state")) {
        title.push_str(&format!(", state {s}"));
    }
    if args.has("print") {
        title.push_str(", print pose");
    }
    if let Some(t) = &at_title {
        title = format!("{title}  {t}");
    }

    if let Some((name, ..)) = &map {
        title = match &flow {
            Some(f) => format!("{} / {f} / {show}", labels[0]),
            None => format!("{} / {} / {}", args.value("setup").unwrap(), name, args.value("field").unwrap()),
        };
    }
    let mut scene = Scene::new(title.clone());
    match &diff_meshes {
        Some((a, b)) => {
            let scan = |n: usize| shown.iter().any(|s| s.input == n && s.scan);
            for (n, m) in [(0usize, a), (1, b)] {
                scene = scene.with(if scan(n) { Item::scan(labels[n].clone(), m) } else { Item::new(labels[n].clone(), m) });
            }
        }
        None => {
            for s in &shown {
                let mut it = if s.scan { Item::scan(s.name.clone(), &s.mesh) } else { Item::new(s.name.clone(), &s.mesh) };
                if let Some((_, mesh, values, max, legend)) = &map {
                    if Arc::ptr_eq(mesh, &s.mesh) {
                        it.field = Some(rr::FieldMap { values, max: *max, legend });
                    }
                }
                it.color = s.color;
                it.opacity = s.opacity;
                it.transform = s.transform;
                scene = scene.with(it);
            }
        }
    }
    for m in markers.iter().chain(&field_markers) {
        scene = scene.mark(m.clone());
    }
    let mut spec = RenderSpec::sized(width, height).what(what).frame(frame);
    // outlines of a thousand thin rods would hide their colours
    spec.edges = flow.is_none();
    let fail = |message: String| {
        let f = Failure { message, kind: "render".into(), ..Failure::default() };
        report_failure("render", &first_path, &f, started.elapsed().as_secs_f64(), json)
    };
    let rendered = match rr::render(&scene, &spec) {
        Ok(r) => r,
        Err(e) => return Ok(fail(format!("could not draw: {e}"))),
    };
    if let Err(e) = crate::export::write_atomic(&out_path, &rendered.image.to_png()) {
        return Ok(fail(e));
    }

    // ---- the answer ----
    let seconds = started.elapsed().as_secs_f64();
    let mut what_text = describes;
    // a part shown in several states is still one part
    let solids = shown.iter().filter(|s| !s.scan && !s.file && !(flow.is_some() && s.name == "air") && s.group.map_or(true, |g| g == 0)).count();
    let meshes = shown.iter().filter(|s| !s.scan && s.file).count();
    let scans = shown.iter().filter(|s| s.scan).count();
    let mut of: Vec<String> = Vec::new();
    if solids > 0 {
        of.push(report::plural(solids, "part"));
    }
    if meshes > 0 {
        of.push(report::plural(meshes, "mesh"));
    }
    if scans > 0 {
        of.push(report::plural(scans, "scan"));
    }
    if !args.has("diff") {
        what_text.push_str(&format!(" of {}", of.join(" and ")));
    }
    if args.has("print") {
        what_text.push_str(" in print pose");
    }
    if let Some(t) = &at_title {
        what_text.push_str(&format!(", framed on {t}"));
    } else if let Some(p) = at_point {
        what_text.push_str(&format!(", framed on {}", report::point(p)));
    }
    // two lines: the numbers as `compare` gives them, and the colour scale of this picture
    let diff_text: Option<Vec<String>> = rendered.diff.as_ref().map(|shade| {
        let mut lines = Vec::new();
        match &diff_stats {
            Some(Ok((d, model_is_b))) => {
                let (sampled, model) = if *model_is_b { (&labels[0], &labels[1]) } else { (&labels[1], &labels[0]) };
                let worst = if d.max.0.abs() >= d.min.0.abs() { d.max } else { d.min };
                lines.push(format!("deviation p95 {} mm (median {}, rms {}), from {} to +{} mm, worst {}{} mm at {}; positive where {} is outside {}", report::mm(d.value), report::amount(d.median), report::amount(d.rms), report::amount(d.min.0.min(0.0)), report::amount(d.max.0.max(0.0)), if worst.0 > 0.0 { "+" } else { "" }, report::mm(worst.0), report::point(worst.1), labels[0], labels[1]));
                lines.push(format!("what   {}; `compare` prints the same numbers", super::compare::definition(d.p, sampled, model)));
            }
            Some(Err(e)) => lines.push(format!("deviation unknown: {e}")),
            None => {}
        }
        lines.push(format!("colours span ±{} mm ({})", report::amount(shade.range), if diff_range.is_some() { "fixed by --range" } else { "chosen from this picture's data; give --range N to keep it the same between renders" }));
        lines
    });
    if json {
        let panels: Vec<Json> = rendered
            .panels
            .iter()
            .map(|p| {
                let c = &p.camera;
                let mut j = Json::obj().with("title", Json::str(&p.title)).with("state", Json::opt(p.group.as_ref(), |g| Json::str(g.to_lowercase())));
                j = match p.kind {
                    PanelKind::View => j.with("kind", Json::str("view")),
                    PanelKind::Section { axis, value } => j.with("kind", Json::str("section")).with("axis", Json::str(axis.letter().to_string())).with("value", Json::num(value)),
                    PanelKind::Clipped { axis, value } => j.with("kind", Json::str("cut view")).with("axis", Json::str(axis.letter().to_string())).with("value", Json::num(value)),
                };
                j.with("rect", Json::obj().with("x", Json::num(p.plot.x as f64)).with("y", Json::num(p.plot.y as f64)).with("w", Json::num(p.plot.w as f64)).with("h", Json::num(p.plot.h as f64))).with(
                    "camera",
                    Json::obj()
                        .with("center", mm3(c.center))
                        .with("right", mm3(c.right))
                        .with("up", mm3(c.up))
                        .with("toward_viewer", mm3(c.back))
                        .with("px_per_mm", Json::num(c.scale))
                        .with("center_px", Json::nums(&[c.cx, c.cy]))
                        .with("perspective", Json::Bool(c.eye_dist.is_some())),
                )
            })
            .collect();
        let items: Vec<Json> = shown
            .iter()
            .map(|s| Json::obj().with("name", Json::str(&s.name)).with("file", Json::str(&labels[s.input])).with("scan", Json::Bool(s.scan)).with("state", Json::opt(s.group.and_then(|g| group_names.get(g)), Json::str)).with("color", Json::opt(s.color, |c| Json::str(hex(c)))).with("triangles", Json::int(s.mesh.tris.len())))
            .collect();
        let j = Json::obj()
            .with("command", Json::str("render"))
            .with("file", Json::str(&first_path))
            .with("files", Json::Arr(args.positional.iter().map(Json::str).collect()))
            .with("result", Json::str("written"))
            .with("exit_code", Json::int(exit::PASS as usize))
            .with("seconds", Json::num(seconds))
            .with("path", Json::str(out_path.to_string_lossy()))
            .with("width", Json::int(rendered.image.width as usize))
            .with("height", Json::int(rendered.image.height as usize))
            .with("shows", Json::str(&what_text))
            .with("title", Json::str(&title))
            .with("bounds", Json::obj().with("min", mm3(rendered.bounds.0)).with("max", mm3(rendered.bounds.1)))
            .with("pixel_of", Json::str("px = center_px + px_per_mm * [dot(p - center, right), -dot(p - center, up)]"))
            .with("panels", Json::Arr(panels))
            .with("items", Json::Arr(items))
            .with("at", at_json)
            .with(
                "deviation",
                Json::opt(rendered.diff.as_ref(), |shade| {
                    let mut j = Json::obj().with("positive", Json::str(format!("{} outside {}", labels[0], labels[1]))).with("color_range", Json::num(shade.range)).with("color_range_fixed", Json::Bool(diff_range.is_some()));
                    match &diff_stats {
                        Some(Ok((d, model_is_b))) => {
                            let (sampled, model) = if *model_is_b { (&labels[0], &labels[1]) } else { (&labels[1], &labels[0]) };
                            j.set("definition", Json::str(super::compare::definition(d.p, sampled, model)));
                            j.set("sampled", Json::str(sampled));
                            j.set("samples", Json::int(d.samples));
                            j.set("min", Json::num(d.min.0));
                            j.set("max", Json::num(d.max.0));
                            j.set("rms", Json::num(d.rms));
                            j.set("p50", Json::num(d.median));
                            j.set("p95", Json::num(d.value));
                            j.set("unknown", Json::Null);
                        }
                        Some(Err(e)) => j.set("unknown", Json::str(e)),
                        None => {}
                    }
                    j
                }),
            )
            .with("notes", Json::Arr(notes.iter().map(Json::str).collect()))
            .with("error", Json::Null);
        println!("{j}");
    } else {
        println!("WROTE  {}, {}x{}, {what_text}, {}", out_path.display(), rendered.image.width, rendered.image.height, report::seconds(seconds));
        for d in diff_text.iter().flatten() {
            println!("  {d}");
        }
    }
    for n in &notes {
        eprintln!("  note   {n}");
    }
    Ok(exit::PASS)
}
