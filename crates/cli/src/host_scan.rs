//! Scans in a design: loading and posing `scan(file, rotate=, move=)`, showing it as a part,
//! and answering the raw queries, the fits and `deviation`.
//!
//! A scan file is cleaned and indexed once and kept in `.cache/scans/` next to it. The pose is
//! applied here: turn about the origin (X first, then Y, then Z), then move. Posed copies are
//! kept per (file content, pose), so a design that measures one scan many times poses it once.
//!
//! Every query also takes a part name in checks and measurement files, and the fits take a
//! plain list of points. A fit that cannot be trusted, or a scan that cannot be read, answers
//! "unknown" with the reason; a wrong call (no such part, a missing `z=`) is an error.

use crate::host::EngineHost;
use reopenscad_analysis as an;
use reopenscad_geom::Mesh;
use reopenscad_lang::{HostCall, HostReply, Node, Record, Scan, Value};
use reopenscad_scan as sc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

type PoseKey = ([u8; 16], [u64; 6]);

#[derive(Default)]
struct Store {
    /// By path, with the file's size and time of change: a long-running viewer sees an edit.
    files: HashMap<String, ((u64, Option<std::time::SystemTime>), Result<Arc<sc::Scan>, String>)>,
    /// Answers about scans, by the call as written and the scan's content.
    answers: HashMap<String, HostReply>,
    posed: HashMap<PoseKey, Arc<an::MeshIndex>>,
    meshes: HashMap<PoseKey, Arc<Mesh>>,
}

static DISK_CACHE: AtomicBool = AtomicBool::new(true);

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}

/// `--no-cache`: do not read or write `.cache/scans/`.
pub fn set_disk_cache(on: bool) {
    DISK_CACHE.store(on, Ordering::Relaxed);
}

/// Where the cleaned copy of a scan file is kept.
pub fn cache_dir_for(file: &Path) -> Option<PathBuf> {
    if !DISK_CACHE.load(Ordering::Relaxed) || std::env::var_os("REOPENSCAD_NO_CACHE").is_some() {
        return None;
    }
    let dir = file.parent().filter(|d| !d.as_os_str().is_empty()).map_or(PathBuf::from("."), |d| d.to_path_buf());
    Some(dir.join(".cache").join("scans"))
}

/// The cleaned, indexed scan file, in the file's own coordinates. Loaded once per process.
pub fn open_file(path: &str) -> Result<Arc<sc::Scan>, String> {
    let p = Path::new(path);
    let stamp = std::fs::metadata(p).map(|m| (m.len(), m.modified().ok())).unwrap_or((0, None));
    let mut s = store().lock().unwrap();
    if let Some((at, hit)) = s.files.get(path) {
        if *at == stamp {
            return hit.clone();
        }
    }
    let r = sc::open(p, cache_dir_for(p).as_deref()).map(Arc::new).map_err(|e| e.to_string());
    s.files.insert(path.to_string(), (stamp, r.clone()));
    r
}

/// The rigid motion of `scan(file, rotate=, move=)`: turn about the origin, X first, then Y,
/// then Z, and then move.
pub fn pose_of(rotate: [f64; 3], translate: [f64; 3]) -> an::Rigid {
    an::Rigid::move_rotate(translate, rotate, [0.0; 3])
}

fn pose_key(scan: &sc::Scan, rotate: [f64; 3], translate: [f64; 3]) -> PoseKey {
    let b = |x: f64| (x + 0.0).to_bits();
    (scan.hash, [b(rotate[0]), b(rotate[1]), b(rotate[2]), b(translate[0]), b(translate[1]), b(translate[2])])
}

/// A scan file in a pose, with its search tree.
pub fn posed(path: &str, rotate: [f64; 3], translate: [f64; 3]) -> Result<Arc<an::MeshIndex>, String> {
    let scan = open_file(path)?;
    let key = pose_key(&scan, rotate, translate);
    if let Some(hit) = store().lock().unwrap().posed.get(&key) {
        return Ok(hit.clone());
    }
    let index = Arc::new(if rotate == [0.0; 3] && translate == [0.0; 3] { scan.index.clone() } else { scan.index.transformed(&pose_of(rotate, translate)) });
    store().lock().unwrap().posed.insert(key, index.clone());
    Ok(index)
}

fn load(scan: &Scan) -> Result<Arc<an::MeshIndex>, String> {
    posed(&scan.path, scan.rotate, scan.translate).map_err(|e| format!("scan \"{}\": {e}", scan.file))
}

/// True if the node shows a scan somewhere inside.
pub fn is_scan_node(n: &Node) -> bool {
    let mut found = false;
    n.walk(&mut |x| found |= x.op == "show");
    found
}

/// The triangles of `show(scan)`, posed. Not a solid: holes stay open.
pub fn show(n: &Node) -> Result<Arc<Mesh>, String> {
    let Some(Value::Scan(scan)) = n.args.get("scan") else {
        return Err("show takes a scan, such as show(scan(\"part.stl\"))".to_string());
    };
    let index = load(scan)?;
    let file = open_file(&scan.path)?;
    let key = pose_key(&file, scan.rotate, scan.translate);
    if let Some(hit) = store().lock().unwrap().meshes.get(&key) {
        return Ok(hit.clone());
    }
    let mesh = Arc::new(index.to_mesh());
    store().lock().unwrap().meshes.insert(key, mesh.clone());
    Ok(mesh)
}

/// What a query looks at.
/// Functions the language declares that this build answers with "unknown" (never a pass),
/// and why. `guide status` and its test read this list.
pub const UNANSWERED: &[&str] = &[];

enum Target {
    Mesh(Arc<an::MeshIndex>, String),
    Points2(Vec<[f64; 2]>),
    Points3(Vec<[f64; 3]>),
}

fn target(host: &EngineHost<'_>, call: &HostCall<'_>, key: &str) -> Result<Target, HostReply> {
    let Some(v) = call.args.get(key) else {
        return Err(HostReply::Error(format!("{} needs `{key}`: a scan, a part name or a list of points", call.name)));
    };
    match v {
        Value::Unknown(why) => Err(HostReply::Unknown(why.to_string())),
        Value::Scan(s) => load(s).map(|i| Target::Mesh(i, format!("scan \"{}\"", s.file))).map_err(HostReply::Unknown),
        Value::Str(name) => {
            if !call.in_check {
                return Err(HostReply::Error(format!("{}(\"{name}\"): a part can be measured only in checks, measurement files and on the command line; here it takes a scan or a list of points", call.name)));
            }
            let Some(built) = host.built else {
                return Err(HostReply::Unknown(format!("`{}` of part \"{name}\" needs finished parts, which do not exist while the design is evaluated", call.name)));
            };
            let part = host.part(built, name)?;
            let state = if call.state.is_empty() { Some(0) } else { built.state_index(call.state) };
            let Some(state) = state else {
                return Err(HostReply::Error(format!("there is no state \"{}\"", call.state)));
            };
            host.index(built, part, state).map(|i| Target::Mesh(i, format!("part \"{name}\"")))
        }
        other => {
            if let Some(p) = other.as_points2() {
                Ok(Target::Points2(p))
            } else if let Some(p) = other.as_points3() {
                Ok(Target::Points3(p))
            } else {
                Err(HostReply::Error(format!("{}: `{key}` must be a scan, a part name or a list of points, got {}", call.name, other.describe())))
            }
        }
    }
}

/// `in=`: `[[x0, y0], [x1, y1]]` (any z) or a 3D box.
fn region(call: &HostCall<'_>) -> Result<Option<sc::Region>, HostReply> {
    match call.args.get("in") {
        None => Ok(None),
        Some(v) => {
            if let Some(p) = v.as_points2().filter(|p| p.len() == 2) {
                Ok(Some(sc::Region::xy(p[0], p[1])))
            } else if let Some(p) = v.as_points3().filter(|p| p.len() == 2) {
                Ok(Some(sc::Region::new(p[0], p[1])))
            } else {
                Err(HostReply::Error(format!("{}: in= must be a box [[x0, y0], [x1, y1]] or [[x0, y0, z0], [x1, y1, z1]], got {}", call.name, v.describe())))
            }
        }
    }
}

fn quality(q: &sc::Quality) -> Vec<(&'static str, Value)> {
    vec![("rms", Value::Num(q.rms)), ("coverage", Value::Num(q.coverage)), ("inliers", Value::Num(q.inliers as f64)), ("points", Value::Num(q.used as f64)), ("sigma", Value::Num(q.sigma)), ("max", Value::Num(q.max_deviation))]
}

fn record(mut fields: Vec<(&'static str, Value)>, q: &sc::Quality) -> Value {
    // `center` is the documented name; `centre` stays as an alias
    if let Some(c) = fields.iter().find(|f| f.0 == "centre").map(|f| f.1.clone()) {
        fields.push(("center", c));
    }
    fields.extend(quality(q));
    Record::from_pairs(&fields)
}

fn failed(call: &HostCall<'_>, what: &str, e: &sc::FitError) -> HostReply {
    HostReply::Unknown(format!("{} of {what}: {e}", call.name))
}

fn in_region2(p: &[[f64; 2]], r: &Option<sc::Region>) -> Vec<[f64; 2]> {
    match r {
        None => p.to_vec(),
        Some(r) => p.iter().copied().filter(|q| q[0] >= r.lo[0] && q[0] <= r.hi[0] && q[1] >= r.lo[1] && q[1] <= r.hi[1]).collect(),
    }
}

fn in_region3(p: &[[f64; 3]], r: &Option<sc::Region>) -> Vec<[f64; 3]> {
    match r {
        None => p.to_vec(),
        Some(r) => p.iter().copied().filter(|q| r.contains(*q)).collect(),
    }
}

fn need_z(call: &HostCall<'_>, what: &str) -> Result<f64, HostReply> {
    call.args.num("z").ok_or_else(|| HostReply::Error(format!("{} of {what} needs z=, the height of the section to fit", call.name)))
}

pub fn call(host: &EngineHost<'_>, call: &HostCall<'_>) -> HostReply {
    // A scan does not change during a run, so the same question about it is answered once:
    // a fit used by the design, by a check and by a row of the measurement file is one fit.
    let key = match call.args.get("of") {
        Some(Value::Scan(s)) if call.name != "deviation" => open_file(&s.path).ok().map(|f| format!("{}|{:?}|{:?}", call.name, f.hash, call.args)),
        _ => None,
    };
    if let Some(hit) = key.as_ref().and_then(|k| store().lock().unwrap().answers.get(k).cloned()) {
        return hit;
    }
    let reply = match answer(host, call) {
        Ok(r) | Err(r) => r,
    };
    if let Some(k) = key {
        let mut s = store().lock().unwrap();
        if s.answers.len() >= 4096 {
            s.answers.clear();
        }
        s.answers.insert(k, reply.clone());
    }
    reply
}

fn answer(host: &EngineHost<'_>, call: &HostCall<'_>) -> Result<HostReply, HostReply> {
    let a = call.args;
    let fo = sc::FitOptions::default();
    if call.name == "deviation" {
        return deviation(host, call);
    }
    let t = target(host, call, "of")?;
    // A part is exact on its flat faces and within $fe on its round ones.
    let fo = if matches!(call.args.get("of"), Some(Value::Str(_))) { sc::FitOptions { sigma_floor: if call.fe > 0.0 { call.fe } else { 0.02 }, ..fo } } else { fo };
    let within = region(call)?;
    let mesh_only = |t: &Target| -> Result<(Arc<an::MeshIndex>, String), HostReply> {
        match t {
            Target::Mesh(i, n) => Ok((i.clone(), n.clone())),
            _ => Err(HostReply::Error(format!("{} takes a scan or a part name, not a list of points", call.name))),
        }
    };
    Ok(match call.name {
        "section" => {
            let (index, what) = mesh_only(&t)?;
            let (cut, frame) = match (a.num("z"), a.frame("at")) {
                (Some(_), Some(_)) => return Err(HostReply::Error("section takes z= or at=, not both".into())),
                (Some(z), None) => (sc::section_z(&index, z, within.as_ref()), None),
                (None, Some(f)) => (sc::section(&index, f.origin, f.z, within.as_ref()), Some(f)),
                (None, None) => return Err(HostReply::Error(format!("section of {what} needs z= (a height) or at= (a frame; the cut is its XY plane)"))),
            };
            let to2 = |p: [f64; 3]| match &frame {
                None => [p[0], p[1]],
                Some(f) => {
                    let e = [p[0] - f.origin[0], p[1] - f.origin[1], p[2] - f.origin[2]];
                    [e[0] * f.x[0] + e[1] * f.x[1] + e[2] * f.x[2], e[0] * f.y[0] + e[1] * f.y[1] + e[2] * f.y[2]]
                }
            };
            let outlines: Vec<Value> = cut
                .outlines
                .iter()
                .map(|o| Record::from_pairs(&[("points", Value::points2(&o.points.iter().map(|p| to2(*p)).collect::<Vec<_>>())), ("closed", Value::Bool(o.closed)), ("length", Value::Num(o.length))]))
                .collect();
            HostReply::Value(Value::list(outlines))
        }
        "points" => {
            let (index, _) = mesh_only(&t)?;
            let n = a.num("n").map_or(10_000, |n| n as usize);
            HostReply::Value(Value::points3(&sc::points(&index, within.as_ref(), n).positions_f64()))
        }
        "ray" => {
            let (index, _) = mesh_only(&t)?;
            let (Some(from), Some(dir)) = (a.vec3("from"), a.vec3("dir")) else {
                return Err(HostReply::Error("ray needs from= and dir=, each [x, y, z]".into()));
            };
            if dir == [0.0; 3] {
                return Err(HostReply::Error("ray: dir= must not be [0, 0, 0]".into()));
            }
            let hits: Vec<Value> = sc::ray(&index, from, dir, within.as_ref())
                .iter()
                .map(|h| {
                    Record::from_pairs(&[
                        ("x", Value::Num(h.point[0])),
                        ("y", Value::Num(h.point[1])),
                        ("z", Value::Num(h.point[2])),
                        ("point", Value::vec3(h.point)),
                        ("normal", Value::vec3(h.normal)),
                        ("distance", Value::Num(h.t)),
                        ("entering", Value::Bool(h.entering)),
                    ])
                })
                .collect();
            HostReply::Value(Value::list(hits))
        }
        "fit_corner" => {
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::corner_at(i, need_z(call, n)?, within.as_ref(), sc::Side::Outer, &fo), n.clone()),
                Target::Points2(p) => (sc::fit_corner(&in_region2(p, &within), &fo), "the points".to_string()),
                Target::Points3(_) => return Err(HostReply::Error("fit_corner takes a list of [x, y] points".into())),
            };
            match found {
                Ok(f) => HostReply::Value(record(
                    vec![
                        ("r", Value::Num(f.r)),
                        ("centre", Value::vec2(f.centre)),
                        ("apex", Value::vec2(f.apex)),
                        ("dirs", Value::points2(&f.dirs)),
                        ("angle", Value::Num(f.angle_deg)),
                        ("sides", Value::vec2(f.side_length)),
                    ],
                    &f.q,
                )),
                Err(e) => failed(call, &what, &e),
            }
        }
        "profile" => {
            let (index, what) = mesh_only(&t)?;
            let (from, to) = (a.get("from"), a.get("to"));
            let flat = |v: Option<&Value>| v.and_then(|v| v.as_nums()).filter(|n| n.len() == 2).map(|n| [n[0], n[1]]);
            let solid = |v: Option<&Value>| v.and_then(|v| v.as_nums()).filter(|n| n.len() == 3).map(|n| [n[0], n[1], n[2]]);
            let step = a.num("step").unwrap_or(1.0);
            let none = Value::unknown(&format!("{what} has no surface here"));
            let count = |len: f64| -> Result<usize, HostReply> {
                let n = (len / step).round().max(1.0);
                if n > 100_000.0 {
                    return Err(HostReply::Error(format!("profile: {} points is too many; raise step= (now {} mm)", n, reopenscad_lang::fmt_num(step))));
                }
                Ok(n as usize)
            };
            match (flat(from), flat(to), solid(from), solid(to)) {
                (Some(p), Some(q), _, _) => {
                    // from above: the top surface under each point of the line
                    let Some((_, hi)) = index.bounds() else { return Ok(HostReply::Unknown(format!("profile: {what} is empty"))) };
                    let n = count(((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt())?;
                    let pts: Vec<Value> = (0..=n)
                        .map(|i| {
                            let t = i as f64 / n as f64;
                            let (x, y) = (p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t);
                            sc::ray(&index, [x, y, hi[2] + 1.0], [0.0, 0.0, -1.0], None).first().map_or(none.clone(), |h| Value::vec3([x, y, h.point[2]]))
                        })
                        .collect();
                    HostReply::Value(Value::list(pts))
                }
                (_, _, Some(p), Some(q)) => {
                    // along a line in space: the nearest surface to each point of the line
                    let n = count((0..3).map(|k| (q[k] - p[k]).powi(2)).sum::<f64>().sqrt())?;
                    let pts: Vec<Value> = (0..=n)
                        .map(|i| {
                            let t = i as f64 / n as f64;
                            index.nearest([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t, p[2] + (q[2] - p[2]) * t]).map_or(none.clone(), |h| Value::vec3(h.point))
                        })
                        .collect();
                    HostReply::Value(Value::list(pts))
                }
                _ => return Err(HostReply::Error("profile: from= and to= are both [x, y] (the top surface is followed) or both [x, y, z]".into())),
            }
        }
        "features" => {
            let (index, what) = mesh_only(&t)?;
            let kind = a.str("kind");
            if let Some(k) = kind {
                if !["hole", "post", "plane", "round"].contains(&k) {
                    return Err(HostReply::Error(format!("features: kind= is \"hole\", \"post\", \"plane\" or \"round\", got \"{k}\"")));
                }
            }
            let found = match sc::features(&index, &sc::FeatureOptions { within, max_planes: 200, max_cylinders: 400, ..Default::default() }) {
                Ok(f) => f,
                Err(e) => return Ok(HostReply::Unknown(format!("features of {what}: {e}"))),
            };
            let keep = |k: &str, centre: [f64; 3]| kind.map_or(true, |w| w == k) && within.as_ref().map_or(true, |r| r.contains(centre));
            let mut list: Vec<Value> = Vec::new();
            for c in &found.cylinders {
                let k = match c.kind {
                    sc::RoundKind::Hole => "hole",
                    sc::RoundKind::Post => "post",
                    _ => "round",
                };
                let centre = [0, 1, 2].map(|i| (c.ends[0][i] + c.ends[1][i]) / 2.0);
                if keep(k, centre) {
                    list.push(Record::from_pairs(&[
                        ("kind", Value::str(k)),
                        ("center", Value::vec3(centre)),
                        ("centre", Value::vec3(centre)),
                        ("d", Value::Num(c.d)),
                        ("r", Value::Num(c.d / 2.0)),
                        ("size", Value::vec2([c.d, c.depth])),
                        ("depth", Value::Num(c.depth)),
                        ("axis", Value::vec3(c.axis)),
                        ("draft", Value::Num(c.draft_deg)),
                        ("arc", Value::Num(c.arc_deg)),
                        ("inside", Value::Bool(c.hole)),
                        ("area", Value::Num(c.area)),
                        ("rms", Value::Num(c.rms)),
                    ]));
                }
            }
            for p in &found.planes {
                if keep("plane", p.centre) {
                    list.push(Record::from_pairs(&[
                        ("kind", Value::str("plane")),
                        ("center", Value::vec3(p.centre)),
                        ("centre", Value::vec3(p.centre)),
                        ("size", Value::vec2(p.size)),
                        ("normal", Value::vec3(p.normal)),
                        ("offset", Value::Num(p.offset)),
                        ("rotate", Value::vec3(p.rotate_deg)),
                        ("area", Value::Num(p.area)),
                        ("rms", Value::Num(p.rms)),
                    ]));
                }
            }
            HostReply::Value(Value::list(list))
        }
        "heights" => {
            let (index, what) = mesh_only(&t)?;
            match sc::heights(&index, a.num("step"), within.as_ref()) {
                Ok(h) => {
                    let none = Value::unknown(&format!("{what} has no surface here"));
                    let rows: Vec<Value> = (0..h.ny).map(|j| Value::list((0..h.nx).map(|i| h.get(i, j).map_or(none.clone(), Value::Num)).collect())).collect();
                    HostReply::Value(Value::list(rows))
                }
                Err(e) => HostReply::Unknown(format!("heights of {what}: {e}")),
            }
        }
        "fit_circle" => {
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::circle_at(i, need_z(call, n)?, within.as_ref(), &fo), n.clone()),
                Target::Points2(p) => (sc::fit_circle(&in_region2(p, &within), &fo), "the points".to_string()),
                Target::Points3(_) => return Err(HostReply::Error("fit_circle takes a list of [x, y] points".into())),
            };
            match found {
                Ok(f) => HostReply::Value(record(vec![("centre", Value::vec2(f.centre)), ("d", Value::Num(f.d)), ("r", Value::Num(f.r)), ("arc", Value::vec2([f.arc_start_deg, f.arc_sweep_deg]))], &f.q)),
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_rrect" => {
            let side = match a.str("side").unwrap_or("outer") {
                "outer" => sc::Side::Outer,
                "inner" => sc::Side::Inner,
                "all" => sc::Side::All,
                other => return Err(HostReply::Error(format!("fit_rrect: side= must be \"outer\", \"inner\" or \"all\", got \"{other}\""))),
            };
            // `sides=` and `corners=`: only these must be measured
            let mask = |key: &str, names: [&str; 4]| -> Option<[bool; 4]> {
                let chosen: Vec<String> = a.get(key)?.elements()?.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect();
                Some(names.map(|n| chosen.iter().any(|c| c == n)))
            };
            let fo = sc::FitOptions { sides: mask("sides", ["+x", "+y", "-x", "-y"]), corners: mask("corners", ["+x+y", "-x+y", "-x-y", "+x-y"]), ..fo };
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::rrect_at(i, need_z(call, n)?, within.as_ref(), side, &fo), n.clone()),
                Target::Points2(p) => (sc::fit_rrect(&in_region2(p, &within), &fo), "the points".to_string()),
                Target::Points3(_) => return Err(HostReply::Error("fit_rrect takes a list of [x, y] points".into())),
            };
            match found {
                Ok(f) => {
                    // size[0] is the extent nearest to X: the turn is kept within 45 degrees.
                    // sides: +x, +y, -x, -y; corners: +x+y, -x+y, -x-y, +x-y
                    let f = f.axis_aligned();
                    HostReply::Value(record(
                        vec![
                            ("size", Value::vec2(f.size)),
                            ("r", Value::Num(f.r)),
                            ("centre", Value::vec2(f.centre)),
                            ("rotation", Value::Num(f.rotation_deg)),
                            ("sides", Value::nums(f.side_coverage.to_vec())),
                            ("corners", Value::nums(f.corner_coverage.to_vec())),
                            ("noise", Value::Num(f.noise)),
                        ],
                        &f.q,
                    ))
                }
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_line" => {
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::line_at(i, need_z(call, n)?, within.as_ref(), &fo), n.clone()),
                Target::Points2(p) => (sc::fit_line(&in_region2(p, &within).iter().map(|q| [q[0], q[1], 0.0]).collect::<Vec<_>>(), &fo), "the points".to_string()),
                Target::Points3(p) => (sc::fit_line(&in_region3(p, &within), &fo), "the points".to_string()),
            };
            match found {
                Ok(f) => HostReply::ValueAt(
                    record(
                        vec![
                            ("point", Value::vec3(f.point)),
                            ("dir", Value::vec3(f.dir)),
                            ("from", Value::vec3(f.ends[0])),
                            ("to", Value::vec3(f.ends[1])),
                            ("length", Value::Num(f.length)),
                            ("angle", Value::Num(f.dir[1].atan2(f.dir[0]).to_degrees())),
                        ],
                        &f.q,
                    ),
                    f.point,
                ),
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_poly" => {
            let degree = a.num("degree").map_or(2, |d| d as usize);
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::poly_at(i, need_z(call, n)?, within.as_ref(), degree, &fo), n.clone()),
                Target::Points2(p) => (sc::fit_poly(&in_region2(p, &within), degree, &fo), "the points".to_string()),
                Target::Points3(_) => return Err(HostReply::Error("fit_poly takes a list of [x, y] points".into())),
            };
            match found {
                Ok(f) => HostReply::Value(record(vec![("coeffs", Value::nums(f.coeffs.clone())), ("x", Value::vec2(f.x_range))], &f.q)),
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_plane" => {
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::plane_in(i, within.as_ref(), &fo), n.clone()),
                Target::Points3(p) => (sc::fit_plane(&in_region3(p, &within), None, &fo), "the points".to_string()),
                Target::Points2(_) => return Err(HostReply::Error("fit_plane takes a list of [x, y, z] points".into())),
            };
            match found {
                Ok(f) => HostReply::ValueAt(record(vec![("normal", Value::vec3(f.normal)), ("offset", Value::Num(f.offset)), ("centre", Value::vec3(f.centre)), ("size", Value::vec2(f.size))], &f.q), f.centre),
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_cylinder" => {
            let cone = a.bool("cone");
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::cylinder_in(i, within.as_ref(), cone, &fo), n.clone()),
                Target::Points3(p) => (sc::fit_cylinder(&in_region3(p, &within), None, None, cone, &fo), "the points".to_string()),
                Target::Points2(_) => return Err(HostReply::Error("fit_cylinder takes a list of [x, y, z] points".into())),
            };
            match found {
                Ok(f) => HostReply::ValueAt(
                    record(
                        vec![
                            ("point", Value::vec3(f.point)),
                            ("axis", Value::vec3(f.axis)),
                            ("d", Value::Num(f.d)),
                            ("r", Value::Num(f.d / 2.0)),
                            ("from", Value::vec3(f.ends[0])),
                            ("to", Value::vec3(f.ends[1])),
                            ("d1", Value::Num(f.d_ends[0])),
                            ("d2", Value::Num(f.d_ends[1])),
                            ("length", Value::Num(f.length)),
                            ("draft", Value::Num(f.draft_deg)),
                        ],
                        &f.q,
                    ),
                    f.point,
                ),
                Err(e @ sc::FitError::Scattered { .. }) if !cone => HostReply::Unknown(format!("fit_cylinder of {what}: {e}; if the wall is drafted, try cone=true, or narrow in= to the round surface alone")),
                Err(e) => failed(call, &what, &e),
            }
        }
        "fit_patch" => {
            let (nx, ny) = match a.get("n") {
                None => (16, 16),
                Some(v) => match (v.as_num(), v.as_vec2()) {
                    (Some(n), _) if n >= 2.0 && n.fract() == 0.0 => (n as usize, n as usize),
                    (_, Some(n)) if n[0] >= 2.0 && n[1] >= 2.0 && n[0].fract() == 0.0 && n[1].fract() == 0.0 => (n[0] as usize, n[1] as usize),
                    _ => return Err(HostReply::Error(format!("fit_patch: n= must be a whole number of 2 or more, or [nx, ny], got {}", v.describe()))),
                },
            };
            let (found, what) = match &t {
                Target::Mesh(i, n) => (sc::patch_in(i, within.as_ref(), nx, ny, &fo), n.clone()),
                Target::Points3(p) => {
                    let p = in_region3(p, &within);
                    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                    for q in &p {
                        for k in 0..2 {
                            lo[k] = lo[k].min(q[k]);
                            hi[k] = hi[k].max(q[k]);
                        }
                    }
                    if let Some(r) = &within {
                        (lo, hi) = ([r.lo[0], r.lo[1]], [r.hi[0], r.hi[1]]);
                    }
                    (sc::fit_patch(&p, lo, hi, nx, ny, &fo), "the points".to_string())
                }
                Target::Points2(_) => return Err(HostReply::Error("fit_patch takes a list of [x, y, z] points".into())),
            };
            match found {
                Ok(f) => HostReply::Value(record(vec![("grid", Value::list(f.grid.iter().map(|row| Value::points3(row)).collect())), ("n", Value::vec2([f.nx as f64, f.ny as f64]))], &f.q)),
                Err(e) => failed(call, &what, &e),
            }
        }
        other => HostReply::Error(format!("`{other}` is not a scan measurement this build knows")),
    })
}

/// `deviation(parts, scan, p=, in=)`: the p-th percentile of the distance between the scan and
/// the named parts, measured at the worst place.
fn deviation(host: &EngineHost<'_>, call: &HostCall<'_>) -> Result<HostReply, HostReply> {
    let a = call.args;
    let Some(built) = host.built else {
        return Ok(HostReply::Unknown("`deviation` needs finished parts, which do not exist while the design is evaluated".into()));
    };
    let names: Vec<String> = match a.get("parts") {
        Some(Value::Str(s)) => vec![s.to_string()],
        Some(v) => match v.elements().map(|e| e.iter().map(|x| x.as_str().map(|s| s.to_string())).collect::<Option<Vec<_>>>()) {
            Some(Some(n)) if !n.is_empty() => n,
            _ => return Err(HostReply::Error(format!("deviation: the first argument must be a part name or a list of part names, got {}", v.describe()))),
        },
        None => return Err(HostReply::Error("deviation needs the part names to compare".into())),
    };
    let state = if call.state.is_empty() { Some(0) } else { built.state_index(call.state) };
    let Some(state) = state else {
        return Err(HostReply::Error(format!("there is no state \"{}\"", call.state)));
    };
    let mut models = Vec::new();
    for n in &names {
        models.push(host.index(built, host.part(built, n)?, state)?);
    }
    let scan = match target(host, call, "scan")? {
        Target::Mesh(i, _) => i,
        _ => return Err(HostReply::Error("deviation: the second argument must be a scan (or a part name)".into())),
    };
    let within = region(call)?;
    let refs: Vec<&an::MeshIndex> = models.iter().map(|m| &**m).collect();
    let opts = sc::DeviationOptions { p: a.num("p").unwrap_or(95.0), within, ..Default::default() };
    // `beyond=`: also the share of the scan that lies further from the model than each threshold
    let beyond: Option<(Vec<f64>, bool)> = match a.get("beyond") {
        None => None,
        Some(Value::Num(t)) => Some((vec![*t], false)),
        Some(v) => match v.elements().map(|e| e.iter().map(|x| x.as_num()).collect::<Option<Vec<f64>>>()) {
            Some(Some(t)) if !t.is_empty() => Some((t, true)),
            _ => return Err(HostReply::Error(format!("deviation: beyond= is a distance in mm or a list of them, got {}", v.describe()))),
        },
    };
    if let Some((thresholds, as_list)) = beyond {
        let d = match sc::deviation(&refs, &scan, &opts) {
            Ok(d) => d,
            Err(e) => return Ok(HostReply::Unknown(format!("deviation: {e}"))),
        };
        // the same points as the percentile itself
        let measured = d.samples;
        let shares: Vec<f64> = thresholds.iter().map(|t| d.share_beyond(*t)).collect();
        let share = if as_list { Value::nums(shares) } else { Value::Num(shares[0]) };
        let record = Record::from_pairs(&[("value", Value::Num(d.value)), ("share", share), ("samples", Value::Num(measured as f64))]);
        return Ok(match d.regions.first() {
            Some(worst) => HostReply::ValueAt(record, worst.at),
            None => HostReply::Value(record),
        });
    }
    Ok(match sc::deviation(&refs, &scan, &opts) {
        Ok(d) => match d.regions.first() {
            // the value is a percentile; the place is the worst one, from the scan to the model
            Some(worst) => {
                let near = refs.iter().filter_map(|m| m.nearest(worst.at)).min_by(|a, b| a.distance.total_cmp(&b.distance));
                let mark = reopenscad_lang::Mark::new(worst.at).labelled(&format!("worst place, {} mm", crate::report::amount(worst.signed_max.abs())));
                HostReply::ValueMarks(Value::Num(d.value), match near {
                    Some(n) => vec![mark.reaching(n.point), reopenscad_lang::Mark::new(n.point).labelled("nearest on the model")],
                    None => vec![mark],
                })
            }
            None => HostReply::Value(Value::Num(d.value)),
        },
        Err(e) => HostReply::Unknown(format!("deviation: {e}")),
    })
}
