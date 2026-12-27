//! The viewer's JSON and binary answers. `viewer/API.md` describes every one of them; the two
//! must be changed together.

use super::http::{Request, Response};
use super::hub::Hub;
use super::{Blob, Model, Shared, State, Status};
use crate::build::{xform, PartGeo};
use crate::comments::NewComment;
use crate::json::Json;
use crate::report;
use crate::session::Run;
use reopenscad_analysis as an;
use reopenscad_lang::Scene;
use std::sync::Arc;

pub const MESH_MAGIC: &[u8; 4] = b"RMSH";
pub const MESH_VERSION: u32 = 1;

/// Paths of every file the scene imports.
pub fn imported_files(scene: &Scene) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut look = |n: &reopenscad_lang::Node| {
        n.walk(&mut |x| {
            if x.op == "import" {
                if let Some(p) = x.args.str("path") {
                    if !out.iter().any(|o| o == p) {
                        out.push(p.to_string());
                    }
                }
            }
        })
    };
    for p in &scene.parts {
        look(&p.node);
    }
    for j in &scene.joints {
        for o in &j.ops {
            look(&o.node);
        }
    }
    out
}

/// A mesh in the page's binary form. See "Mesh format" in API.md.
pub fn encode_mesh(verts: &[[f64; 3]], tris: &[[u32; 3]], src: &[u32], flat: bool) -> Vec<u8> {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for v in verts {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k] as f32);
            hi[k] = hi[k].max(v[k] as f32);
        }
    }
    if verts.is_empty() {
        lo = [0.0; 3];
        hi = [0.0; 3];
    }
    let mut out = Vec::with_capacity(44 + verts.len() * 12 + tris.len() * 16);
    out.extend_from_slice(MESH_MAGIC);
    out.extend_from_slice(&MESH_VERSION.to_le_bytes());
    out.extend_from_slice(&(verts.len() as u32).to_le_bytes());
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    out.extend_from_slice(&(flat as u32).to_le_bytes());
    for c in lo.iter().chain(&hi) {
        out.extend_from_slice(&c.to_le_bytes());
    }
    for v in verts {
        for c in v {
            out.extend_from_slice(&(*c as f32).to_le_bytes());
        }
    }
    for t in tris {
        for i in t {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    for k in 0..tris.len() {
        out.extend_from_slice(&src.get(k).copied().unwrap_or(0).to_le_bytes());
    }
    out
}

pub fn blobs(run: &Run) -> Vec<Blob> {
    run.built
        .parts
        .iter()
        .map(|p| {
            let (bytes, vertices, triangles) = match &p.geo {
                PartGeo::Solid(m) => (encode_mesh(&m.verts, &m.tris, &m.src, false), m.verts.len(), m.tris.len()),
                PartGeo::Flat(s) => {
                    let verts: Vec<[f64; 3]> = s.contours().iter().flatten().map(|q| [q[0], q[1], 0.0]).collect();
                    let tris = reopenscad_shapes::triangulate(s).unwrap_or_default();
                    let src = vec![p.src; tris.len()];
                    (encode_mesh(&verts, &tris, &src, true), verts.len(), tris.len())
                }
            };
            Blob { etag: format!("\"{:032x}\"", p.key), bytes, vertices, triangles }
        })
        .collect()
}

/// The meshes of split pieces; the tag is a hash of the bytes.
pub fn piece_blobs(run: &Run) -> Vec<Blob> {
    run.built
        .pieces
        .iter()
        .map(|p| {
            let bytes = encode_mesh(&p.mesh.verts, &p.mesh.tris, &p.mesh.src, false);
            let mut h = reopenscad_lang::Fnv::new();
            h.bytes(&bytes);
            Blob { etag: format!("\"{:032x}\"", h.finish()), bytes, vertices: p.mesh.verts.len(), triangles: p.mesh.tris.len() }
        })
        .collect()
}

fn matrix_json(m: &xform::M4) -> Json {
    Json::Arr(m.iter().flatten().map(|x| Json::Num(*x)).collect())
}

fn status_word(s: Status) -> &'static str {
    match s {
        Status::Starting => "starting",
        Status::Ok => "ok",
        Status::Error => "error",
    }
}

/// What `/api/status` returns and what the `state` event carries.
pub fn status_json(s: &State) -> Json {
    let model_revision = s.model.as_ref().map(|m| m.revision);
    Json::obj()
        .with("program", super::hub::program_json())
        .with("run", Json::str(&s.run))
        .with("revision", Json::int(s.revision))
        .with("model_revision", Json::opt(model_revision, Json::int))
        .with("status", Json::str(status_word(s.status)))
        .with("building", Json::Bool(s.building))
        .with("build", Json::opt(s.build, |b| Json::obj().with("why", Json::str(b.why)).with("elapsed", Json::num(b.since.elapsed().as_secs_f64())).with("expected", Json::opt(b.expected, Json::num))))
        .with("out_of_date", Json::Bool(s.status == Status::Error && s.model.is_some()))
        .with("error", Json::opt(s.error.as_ref(), report::failure_json))
        .with("comments_revision", Json::int(s.comments_revision))
}

/// What a build came to: its result in a word, and how many checks passed.
pub fn outcome(run: &Run) -> Json {
    let waiting = run.checks.iter().filter(|c| not_simulated(run, c)).count();
    let result = if !run.errors.is_empty() {
        "error"
    } else if run.ok() {
        "pass"
    } else if run.failed() > 0 {
        "fail"
    } else if waiting > 0 && waiting == run.unknown() && run.timings.skipped.is_empty() {
        // nothing is wrong and nothing is in doubt: a solve has not run yet
        "not_simulated"
    } else {
        "unknown"
    };
    let summary =
            Json::obj()
                .with("parts", Json::int(run.built.parts.len()))
                .with("simulations", Json::int(run.solves.len() + run.flows.len() + run.lightened.len()))
                .with("checks", Json::int(run.checks.len()))
                .with("passed", Json::int(run.passed()))
                .with("failed", Json::int(run.failed()))
                .with("unknown", Json::int(run.unknown()))
                .with("not_simulated", Json::int(waiting))
                .with("out_of_date", Json::int(run.checks.iter().filter(|c| not_simulated(run, c) && c.setups.iter().any(|n| outdated(run, n) && !run.not_run().any(|f| f.name == *n))).count()));
    Json::obj().with("result", Json::str(result)).with("summary", summary)
}

fn design_json(shared: &Shared, s: &State) -> Json {
    let mut j = status_json(s);
    j.set("file", Json::str(report::file_name(&shared.design.to_string_lossy())));
    j.set("path", Json::str(shared.design.to_string_lossy()));
    j.set("comments_file", Json::str(shared.comments.path.to_string_lossy()));
    j.set("open_comments", Json::int(crate::cmd::comments::open_count(&shared.design)));
    let Some(m) = &s.model else {
        j.set("model", Json::Null);
        return j;
    };
    let run = &m.run;
    let parts: Vec<Json> = run
        .built
        .parts
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let b = &m.blobs[i];
            Json::obj()
                .with("index", Json::int(i))
                .with("name", Json::str(&p.name))
                .with("assembly", Json::Arr(run.scene.assembly_path(&p.name).into_iter().map(Json::str).collect()))
                .with("scan", Json::Bool(p.scan))
                .with("ref", Json::Bool(p.reference))
                .with("dimension", Json::int(if p.mesh().is_some() { 3 } else { 2 }))
                .with("color", Json::opt(p.color, |c| Json::nums(&c)))
                .with("bounds", Json::opt(p.bounds, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)])))
                .with("triangles", Json::int(b.triangles))
                .with("vertices", Json::int(b.vertices))
                .with("volume", Json::num(p.volume))
                .with("area", Json::num(p.area))
                .with("print", Json::opt(p.print, |r| Json::nums(&r)))
                .with("print_matrix", matrix_json(&run.built.print_matrix(i)))
                .with("material", Json::opt(run.scene.part(&p.name).filter(|q| !(q.reference && q.default_material)).and_then(|q| q.material.as_deref()), material_json))
                .with("file", Json::str(run.scene.files.path(p.span.file)))
                .with("line", Json::int(p.span.line as usize))
                .with("mesh", Json::obj().with("url", Json::str(format!("/api/parts/{i}/mesh"))).with("etag", Json::str(&b.etag)).with("bytes", Json::int(b.bytes.len())))
        })
        .collect();
    let states: Vec<Json> = run
        .built
        .states
        .iter()
        .enumerate()
        .map(|(si, st)| {
            let poses: Vec<Json> = (0..run.built.parts.len())
                .map(|i| {
                    let pose = run.built.pose(i, si);
                    Json::obj().with("part", Json::str(&run.built.parts[i].name)).with("index", Json::int(i)).with("matrix", matrix_json(&pose.m)).with("hidden", Json::Bool(pose.hidden))
                })
                .collect();
            Json::obj().with("name", Json::str(&st.name)).with("parts", Json::Arr(poses)).with("moves", Json::Arr(moves_json(run, &st.name)))
        })
        .collect();
    let mut checks = report::checks_json(run);
    if let Json::Arr(list) = &mut checks {
        for (i, c) in list.iter_mut().enumerate() {
            c.set("index", Json::int(i));
            c.set("setups", Json::Arr(run.checks[i].setups.iter().map(Json::str).collect()));
            c.set("not_simulated", Json::Bool(not_simulated(run, &run.checks[i])));
            let (kind, study) = crate::kinds::kind(run, &run.checks[i]);
            c.set("kind", Json::str(kind.name()));
            c.set("study", Json::opt(study, Json::str));
        }
    }
    let came = outcome(run);
    let model = Json::obj()
        .with("revision", Json::int(m.revision))
        .with("built", Json::str(&m.built))
        .with("seconds", Json::num(run.seconds))
        .with("result", came.get("result").cloned().unwrap_or(Json::Null))
        .with("header", Json::str(&run.scene.header))
        .with("summary", came.get("summary").cloned().unwrap_or(Json::Null))
        .with("parts", Json::Arr(parts))
        .with(
            "pieces",
            Json::Arr(
                run.built
                    .pieces
                    .iter()
                    .enumerate()
                    .map(|(k, q)| {
                        let unit = crate::build::PrintUnit { name: q.name.clone(), part: q.part, piece: Some(k) };
                        Json::obj()
                            .with("index", Json::int(k))
                            .with("name", Json::str(&q.name))
                            .with("part", Json::str(&run.built.parts[q.part].name))
                            .with("part_index", Json::int(q.part))
                            .with("bounds", Json::opt(q.bounds, |(lo, hi)| Json::Arr(vec![Json::nums(&lo), Json::nums(&hi)])))
                            .with("triangles", Json::int(q.triangles))
                            .with("vertices", Json::int(m.piece_blobs[k].vertices))
                            .with("volume", Json::num(q.volume))
                            .with("pegs", Json::int(q.pegs as usize))
                            .with("holes", Json::int(q.holes as usize))
                            .with("print", Json::opt(q.print, |r| Json::nums(&r)))
                            .with("print_matrix", matrix_json(&run.built.unit_print_matrix(&unit)))
                            .with("file", Json::str(run.scene.files.path(q.span.file)))
                            .with("line", Json::int(q.span.line as usize))
                            .with("mesh", Json::obj().with("url", Json::str(format!("/api/pieces/{k}/mesh"))).with("etag", Json::str(&m.piece_blobs[k].etag)).with("bytes", Json::int(m.piece_blobs[k].bytes.len())))
                    })
                    .collect(),
            ),
        )
        .with("states", Json::Arr(states))
        .with(
            "animations",
            Json::Arr(
                run.scene
                    .animations
                    .iter()
                    .map(|a| {
                        Json::obj().with("name", Json::str(&a.name)).with("line", Json::int(a.span.line as usize)).with(
                            "shots",
                            Json::Arr(
                                a.shots
                                    .iter()
                                    .map(|s| {
                                        Json::obj()
                                            .with("seconds", Json::num(s.seconds))
                                            .with("state", Json::str(&s.state))
                                            .with("view", Json::nums(&s.view))
                                            .with("zoom", Json::num(s.zoom))
                                            .with("at", Json::opt(s.at, |p| Json::nums(&p)))
                                            .with("hide", Json::Arr(s.hide.iter().map(Json::str).collect()))
                                            .with("sim", Json::opt(s.sim.as_deref(), Json::str))
                                            .with("show", Json::str(&s.show))
                                            .with("exaggerate", Json::num(s.exaggerate))
                                    })
                                    .collect(),
                            ),
                        )
                    })
                    .collect(),
            ),
        )
        .with(
            "parameters",
            Json::Arr(
                run.scene
                    .parameters
                    .iter()
                    .map(|p| Json::obj().with("name", Json::str(&p.name)).with("value", report::value_json(&p.value)).with("text", Json::str(p.value.repr())).with("description", Json::opt(p.description.as_deref(), Json::str)).with("file", Json::str(run.scene.files.path(p.span.file))).with("line", Json::int(p.span.line as usize)))
                    .collect(),
            ),
        )
        .with("assemblies", report::assemblies_json(&run.scene, Some(&run.built), &run.masses))
        .with("fields", expected(shared, m, fields(run)))
        .with("errors", report::errors_json(run))
        .with("checks", checks)
        .with("warnings", Json::Arr(report::warnings_of(&run.scene).iter().map(|w| Json::str(w.trim())).collect()))
        .with("files", Json::Arr(m.files.iter().map(|f| Json::obj().with("path", Json::str(f)).with("name", Json::str(report::file_name(f)))).collect()));
    j.set("model", model);
    j
}

fn sources_json(m: &Model) -> Json {
    let scene = &m.run.scene;
    let list: Vec<Json> = scene
        .sources
        .iter()
        .enumerate()
        .map(|(i, span)| Json::obj().with("id", Json::int(i + 1)).with("file", Json::str(scene.files.path(span.file))).with("line", Json::int(span.line as usize)).with("column", Json::int(span.col as usize)))
        .collect();
    Json::obj().with("revision", Json::int(m.revision)).with("sources", Json::Arr(list))
}

pub(super) fn bad(message: impl AsRef<str>) -> Response {
    Response::error(400, "bad_request", message.as_ref())
}

pub(super) fn not_found(message: impl AsRef<str>) -> Response {
    Response::error(404, "not_found", message.as_ref())
}

fn vec3_param(req: &Request, name: &str) -> Result<[f64; 3], Response> {
    let text = req.param(name).ok_or_else(|| bad(format!("give `{name}=x,y,z`")))?;
    let v: Vec<f64> = text.split(',').filter_map(|x| x.trim().parse::<f64>().ok()).filter(|x| x.is_finite()).collect();
    if v.len() != 3 || text.split(',').count() != 3 {
        return Err(bad(format!("`{name}` must be three numbers, as in `{name}=0,0,10`")));
    }
    Ok([v[0], v[1], v[2]])
}

fn state_param(m: &Model, req: &Request) -> Result<usize, Response> {
    let name = req.param("state").unwrap_or("assembled");
    m.run.built.state_index(name).ok_or_else(|| not_found(format!("the design has no state \"{name}\"")))
}

fn part_param(m: &Model, req: &Request, key: &str) -> Result<usize, Response> {
    let name = req.param(key).ok_or_else(|| bad(format!("give `{key}=PART NAME`")))?;
    m.run.built.part_index(name).ok_or_else(|| not_found(format!("the design has no part \"{name}\"")))
}

/// The search tree of a solid part where a state puts it; `None` for a 2D part.
fn index(m: &Model, part: usize, state: usize) -> Option<Arc<an::MeshIndex>> {
    if let Some(hit) = m.indexes.lock().unwrap().get(&(part, state)) {
        return Some(hit.clone());
    }
    let mesh = m.run.built.mesh_in_state(part, state)?;
    let made = Arc::new(an::MeshIndex::new(&mesh));
    m.indexes.lock().unwrap().insert((part, state), made.clone());
    Some(made)
}

/// What a state does to its parts, in the order written: the page animates along these
/// instead of blending matrices, so a hinge swings on its real arc.
fn moves_json(run: &Run, state: &str) -> Vec<Json> {
    use reopenscad_lang::StateOp;
    let Some(st) = run.scene.states.iter().find(|s| s.name == state) else { return Vec::new() };
    st.ops
        .iter()
        .map(|op| match op {
            StateOp::Hide { part, span } => Json::obj().with("part", Json::str(part)).with("index", Json::opt(run.built.part_index(part), Json::int)).with("kind", Json::str("hide")).with("line", Json::int(span.line as usize)),
            StateOp::Move { part, by, around, angle, span } => Json::obj()
                .with("part", Json::str(part))
                .with("index", Json::opt(run.built.part_index(part), Json::int))
                .with("kind", Json::str("move"))
                .with("translate", Json::nums(by))
                .with("axis", Json::opt(around.as_ref(), |f| Json::obj().with("origin", Json::nums(&f.origin)).with("direction", Json::nums(&f.z))))
                .with("angle", Json::num(if around.is_some() { *angle } else { 0.0 }))
                .with("line", Json::int(span.line as usize)),
        })
        .collect()
}

/// The distinct unit normals of the faces that meet at each vertex.
fn face_normals_at_vertices(verts: &[[f64; 3]], tris: &[[u32; 3]]) -> Vec<Vec<[f64; 3]>> {
    let mut out: Vec<Vec<[f64; 3]>> = vec![Vec::new(); verts.len()];
    for t in tris {
        let (a, b, c) = (verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !(len > 1e-300) {
            continue;
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        for i in t {
            let list = &mut out[*i as usize];
            if !list.iter().any(|m| m[0] * n[0] + m[1] * n[1] + m[2] * n[2] > 0.999) {
                list.push(n);
            }
        }
    }
    out
}

/// How far the scan is from a place on a part's surface: positive where the scan lies outside
/// the model, negative where the model stands proud of the scan. `None` where the scan does
/// not cover the place: nothing within `cover`, nor straight above or below a face that meets
/// here (facing the same way) within `reach`. That is the rule of `uncovered` in `deviation()`.
fn part_value(models: &[&an::MeshIndex], scan: &an::MeshIndex, v: [f64; 3], normals: &[[f64; 3]], cover: f64, reach: f64) -> Option<f64> {
    let n = scan.nearest(v)?;
    if n.distance > cover {
        let faces_it = normals.iter().any(|m| [1.0, -1.0].iter().any(|s| scan.ray(v, [m[0] * s, m[1] * s, m[2] * s], reach).iter().any(|h| h.normal[0] * m[0] + h.normal[1] * m[1] + h.normal[2] * m[2] > 0.3)));
        if !faces_it {
            return None;
        }
    }
    // `v` is on the model, so the nearest scan point is at most `distance` outside it. It is
    // that far out where the scan stands off the model; where the model has material the scan
    // lacks, the point is inside the model or on another of its faces (the foot of a rib).
    let outside = reopenscad_scan::signed_distance_any(models, n.point).unwrap_or(0.0) > 0.5 * n.distance;
    Some(if outside { n.distance } else { -n.distance })
}

const DEVIATION_MAGIC: &[u8; 4] = b"RDEV";

/// Signed distance of every vertex of a scan from the model parts (or of a part from the
/// scan), with the statistics and worst places of `deviation()`.
fn deviation(m: &Model, req: &Request) -> Result<Vec<u8>, Response> {
    let built = &m.run.built;
    let state = state_param(m, req)?;
    let scans: Vec<usize> = (0..built.parts.len()).filter(|i| built.parts[*i].scan).collect();
    let scan = match req.param("scan") {
        Some(name) => {
            let i = built.part_index(name).ok_or_else(|| not_found(format!("the design has no part \"{name}\"")))?;
            if !built.parts[i].scan {
                return Err(bad(format!("\"{name}\" is not a scan; `scan=` names a part made with show(scan(...))")));
            }
            i
        }
        None if scans.len() == 1 => scans[0],
        None if scans.is_empty() => return Err(bad("the design shows no scan; deviation compares parts with a part made by show(scan(...))")),
        None => return Err(bad(format!("the design shows {} scans; give `scan=NAME`", scans.len()))),
    };
    let mut parts: Vec<usize> = Vec::new();
    for (_, name) in req.query.iter().filter(|(k, _)| k == "part") {
        let i = built.part_index(name).ok_or_else(|| not_found(format!("the design has no part \"{name}\"")))?;
        if built.parts[i].scan {
            return Err(bad(format!("\"{name}\" is a scan; `part=` names the modelled parts to compare with it")));
        }
        parts.push(i);
    }
    if parts.is_empty() {
        parts = (0..built.parts.len()).filter(|i| !built.parts[*i].scan && !built.parts[*i].reference && !built.pose(*i, state).hidden && built.parts[*i].mesh().is_some()).collect();
    }
    let on_part = match req.param("on").unwrap_or("scan") {
        "scan" => false,
        "part" => true,
        other => return Err(bad(format!("`on` is `scan` or `part`, not `{other}`"))),
    };
    if on_part && parts.len() != 1 {
        return Err(bad("`on=part` colours one part: give exactly one `part=NAME`"));
    }
    let p = match req.param("p") {
        None => 95.0,
        Some(t) => t.parse::<f64>().ok().filter(|p| (0.0..=100.0).contains(p)).ok_or_else(|| bad("`p` is a percentile from 0 to 100"))?,
    };
    let key = format!("{scan}|{parts:?}|{state}|{on_part}|{p}");
    if let Some(hit) = m.deviations.lock().unwrap().get(&key) {
        return Ok(hit.to_vec());
    }
    let scan_index = index(m, scan, state).ok_or_else(|| bad("the scan has no surface"))?;
    let mut models = Vec::new();
    for i in &parts {
        models.push(index(m, *i, state).ok_or_else(|| bad(format!("part \"{}\" is 2D; deviation needs solids", built.parts[*i].name)))?);
    }
    if models.is_empty() {
        return Err(bad("there is no solid part to compare the scan with"));
    }
    let refs: Vec<&an::MeshIndex> = models.iter().map(|x| &**x).collect();
    let coloured = if on_part { parts[0] } else { scan };
    let mesh = built.mesh_in_state(coloured, state).ok_or_else(|| bad("the mesh to colour is empty"))?;
    let stats = reopenscad_scan::deviation(&refs, &scan_index, &reopenscad_scan::DeviationOptions { p, ..Default::default() });
    // a place on the part has a value where the scan covers it, by the rule of `uncovered`
    let (cover, reach) = stats.as_ref().map_or((1.0, 10.0), |d| (d.cover_distance, d.normal_reach));
    let normals = if on_part { face_normals_at_vertices(&mesh.verts, &mesh.tris) } else { Vec::new() };
    // one value per vertex, in the order of the part's mesh as /api/parts/{index}/mesh sends it
    let mut values = vec![f32::NAN; mesh.verts.len()];
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = mesh.verts.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (k, (out, verts)) in values.chunks_mut(chunk).zip(mesh.verts.chunks(chunk)).enumerate() {
            let (refs, scan_index, normals) = (&refs, &scan_index, &normals);
            s.spawn(move || {
                for (i, (o, v)) in out.iter_mut().zip(verts).enumerate() {
                    let d = if on_part {
                        part_value(refs, scan_index, *v, &normals[k * chunk + i], cover, reach)
                    } else {
                        reopenscad_scan::signed_distance_any(refs, *v)
                    };
                    if let Some(d) = d {
                        *o = d as f32;
                    }
                }
            });
        }
    });
    let region = |r: &reopenscad_scan::DevRegion| {
        Json::obj()
            .with("at", Json::nums(&r.at))
            .with("bounds", Json::Arr(vec![Json::nums(&r.bounds.0), Json::nums(&r.bounds.1)]))
            .with("signed_max", Json::num(r.signed_max))
            .with("mean", Json::num(r.mean))
            .with("area", Json::num(r.area))
            .with("samples", Json::int(r.samples))
    };
    let mut j = Json::obj()
        .with("revision", Json::int(m.revision))
        .with("scan", Json::str(&built.parts[scan].name))
        .with("parts", Json::Arr(parts.iter().map(|i| Json::str(&built.parts[*i].name)).collect()))
        .with("state", Json::str(&built.states[state].name))
        .with("on", Json::str(if on_part { "part" } else { "scan" }))
        .with("index", Json::int(coloured))
        .with("count", Json::int(values.len()))
        .with("p", Json::num(p));
    match stats {
        Ok(d) => {
            j.set("status", Json::str("ok"));
            j.set("reason", Json::Null);
            j.set("value", Json::num(d.value));
            j.set("median", Json::num(d.median));
            j.set("rms", Json::num(d.rms));
            j.set("min", Json::obj().with("value", Json::num(d.min.0)).with("at", Json::nums(&d.min.1)));
            j.set("max", Json::obj().with("value", Json::num(d.max.0)).with("at", Json::nums(&d.max.1)));
            j.set("samples", Json::int(d.samples));
            j.set("spacing", Json::num(d.spacing));
            j.set("scan_area", Json::num(d.scan_area));
            j.set("region_threshold", Json::num(d.region_threshold));
            j.set("regions", Json::Arr(d.regions.iter().map(region).collect()));
            j.set("regions_left_out", Json::int(d.regions_left_out));
            j.set("uncovered", Json::Arr(d.uncovered.iter().map(region).collect()));
            j.set("uncovered_left_out", Json::int(d.uncovered_left_out));
            j.set("uncovered_area", Json::num(d.uncovered_area));
            j.set("model_area", Json::num(d.model_area));
            j.set("cover_distance", Json::num(d.cover_distance));
        }
        Err(e) => {
            j.set("status", Json::str("unknown"));
            j.set("reason", Json::str(e));
        }
    }
    let text = j.to_string().into_bytes();
    let mut out = Vec::with_capacity(16 + values.len() * 4 + text.len());
    out.extend_from_slice(DEVIATION_MAGIC);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(values.len() as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    for v in &values {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&text);
    let mut cache = m.deviations.lock().unwrap();
    if cache.len() >= 8 {
        cache.clear();
    }
    cache.insert(key, Arc::new(out.clone()));
    Ok(out)
}

/// A cut through each printed part or piece as it lies on the bed: `origin` and `normal` are
/// in that part's own print coordinates, with the bed at z = 0.
fn section_print(m: &Model, origin: [f64; 3], normal: [f64; 3], only: &[&str]) -> Json {
    let built = &m.run.built;
    let mut parts = Vec::new();
    for unit in built.print_units() {
        let part = &built.parts[unit.part];
        if part.reference || part.scan || (!only.is_empty() && !only.contains(&part.name.as_str()) && !only.contains(&unit.name.as_str())) {
            continue;
        }
        let Some(mesh) = built.unit_print_mesh(&unit) else { continue };
        let s = an::MeshIndex::new(&mesh).section(origin, normal);
        if s.loops.is_empty() {
            continue;
        }
        let loops: Vec<Json> = s.loops.iter().map(|l| Json::Arr(l.iter().map(|q| Json::nums(q)).collect())).collect();
        parts.push(
            Json::obj()
                .with("part", Json::str(&part.name))
                .with("index", Json::int(unit.part))
                .with("name", Json::str(&unit.name))
                .with("piece", Json::opt(unit.piece, Json::int))
                .with("print_matrix", matrix_json(&built.unit_print_matrix(&unit)))
                .with("area", Json::num(s.area))
                .with("open_chains", Json::int(s.open_chains))
                .with("loops", Json::Arr(loops)),
        );
    }
    Json::obj().with("revision", Json::int(m.revision)).with("pose", Json::str("print")).with("state", Json::Null).with("origin", Json::nums(&origin)).with("normal", Json::nums(&normal)).with("parts", Json::Arr(parts))
}

fn gap(m: &Model, req: &Request) -> Result<Json, Response> {
    let (a, b, state) = (part_param(m, req, "a")?, part_param(m, req, "b")?, state_param(m, req)?);
    if a == b {
        return Err(bad("`a` and `b` must be two different parts"));
    }
    let built = &m.run.built;
    let (Some(ia), Some(ib)) = (index(m, a, state), index(m, b, state)) else { return Err(bad("gap needs two solid parts; one of these is 2D")) };
    let base = Json::obj().with("revision", Json::int(m.revision)).with("a", Json::str(&built.parts[a].name)).with("b", Json::str(&built.parts[b].name)).with("state", Json::str(&built.states[state].name));
    Ok(match an::gap(&ia, &ib) {
        Ok(g) => base
            .with("status", Json::str("ok"))
            .with("distance", Json::num(g.distance))
            .with(
                "relation",
                Json::str(match g.relation {
                    an::Relation::Apart => "apart",
                    an::Relation::Contact => "contact",
                    an::Relation::AInsideB => "a_inside_b",
                    an::Relation::BInsideA => "b_inside_a",
                }),
            )
            .with("point_a", Json::nums(&g.point_a))
            .with("point_b", Json::nums(&g.point_b))
            .with("reason", Json::Null),
        Err(e) => base.with("status", Json::str("unknown")).with("distance", Json::Null).with("relation", Json::Null).with("point_a", Json::Null).with("point_b", Json::Null).with("reason", Json::str(e.to_string())),
    })
}

fn section(m: &Model, req: &Request) -> Result<Json, Response> {
    let (origin, normal, state) = (vec3_param(req, "origin")?, vec3_param(req, "normal")?, state_param(m, req)?);
    let len = (normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2]).sqrt();
    if len < 1e-12 {
        return Err(bad("`normal` has no direction"));
    }
    let normal = [normal[0] / len, normal[1] / len, normal[2] / len];
    let built = &m.run.built;
    let only: Vec<&str> = req.query.iter().filter(|(k, _)| k == "part").map(|(_, v)| v.as_str()).collect();
    let print = match req.param("pose") {
        None | Some("assembly") => false,
        Some("print") => true,
        Some(other) => return Err(bad(format!("`pose` is `assembly` or `print`, not `{other}`"))),
    };
    // on the bed a name may also be a piece of a split part
    let pieces: Vec<String> = if print { built.print_units().into_iter().map(|u| u.name).collect() } else { Vec::new() };
    for name in &only {
        if built.part_index(name).is_none() && !pieces.iter().any(|p| p == name) {
            return Err(not_found(format!("the design has no part {}\"{name}\"", if print { "or piece " } else { "" })));
        }
    }
    if print {
        return Ok(section_print(m, origin, normal, &only));
    }
    let mut parts = Vec::new();
    for (i, p) in built.parts.iter().enumerate() {
        if built.pose(i, state).hidden || (!only.is_empty() && !only.contains(&p.name.as_str())) {
            continue;
        }
        let Some(ix) = index(m, i, state) else { continue };
        let s = ix.section(origin, normal);
        if s.loops.is_empty() {
            continue;
        }
        let loops: Vec<Json> = s.loops.iter().map(|l| Json::Arr(l.iter().map(|q| Json::nums(q)).collect())).collect();
        parts.push(Json::obj().with("part", Json::str(&p.name)).with("index", Json::int(i)).with("area", Json::num(s.area)).with("open_chains", Json::int(s.open_chains)).with("loops", Json::Arr(loops)));
    }
    Ok(Json::obj().with("revision", Json::int(m.revision)).with("state", Json::str(&built.states[state].name)).with("origin", Json::nums(&origin)).with("normal", Json::nums(&normal)).with("parts", Json::Arr(parts)))
}

/// The rows of the design's measurement file, evaluated against the model.
fn measurements(shared: &Shared, m: &Model) -> Json {
    let design = shared.design.to_string_lossy().to_string();
    let file = reopenscad_lang::measure_path_for(&design);
    let mut j = Json::obj().with("revision", Json::int(m.revision)).with("file", Json::str(&file));
    if !std::path::Path::new(&file).is_file() {
        return j.with("exists", Json::Bool(false)).with("displayed", Json::Arr(vec![])).with("columns", Json::Arr(vec![])).with("rows", Json::Arr(vec![])).with("error", Json::Null);
    }
    j.set("exists", Json::Bool(true));
    let host = crate::host::EngineHost::new(&m.run.built);
    match m.run.scene.measure(&file, &reopenscad_lang::FsLoader, &host) {
        Ok(found) => {
            let mut columns: Vec<String> = Vec::new();
            for r in &found.rows {
                for (name, _) in &r.cells {
                    if !columns.contains(name) {
                        columns.push(name.clone());
                    }
                }
            }
            let rows: Vec<Json> = found
                .rows
                .iter()
                .map(|r| {
                    let mut cells = Json::obj();
                    for (name, v) in &r.cells {
                        cells.set(name, report::value_json(v));
                    }
                    let difference = report::row_difference(&r.cells);
                    Json::obj().with("label", Json::str(&r.label)).with("cells", cells).with("difference", Json::opt(difference, Json::num)).with("line", Json::int(r.span.line as usize))
                })
                .collect();
            j.with("displayed", report::displays_json(&found.displays)).with("columns", Json::Arr(columns.iter().map(Json::str).collect())).with("rows", Json::Arr(rows)).with("error", Json::Null)
        }
        Err(f) => {
            let fail = crate::session::lang_failure(&f.diagnostic, &f.files);
            j.with("displayed", Json::Arr(vec![])).with("columns", Json::Arr(vec![])).with("rows", Json::Arr(vec![])).with("error", report::failure_json(&fail))
        }
    }
}

fn comments_json(shared: &Shared, revision: usize) -> Response {
    match shared.comments.list() {
        Ok(list) => {
            let open = list.iter().filter(|c| !crate::comments::is_resolved(c)).count();
            Response::json(200, &Json::obj().with("comments_revision", Json::int(revision)).with("file", Json::str(shared.comments.path.to_string_lossy())).with("open", Json::int(open)).with("comments", Json::Arr(list)))
        }
        Err(e) => Response::error(500, "comments_file", &e),
    }
}

fn body_json(req: &Request) -> Result<Json, Response> {
    let text = std::str::from_utf8(&req.body).map_err(|_| bad("the body is not UTF-8"))?;
    let j = Json::parse(text).map_err(|e| bad(format!("the body is not JSON: {e}")))?;
    if !matches!(j, Json::Obj(_)) {
        return Err(bad("the body must be a JSON object"));
    }
    Ok(j)
}

/// A store error as a response: a mistake of the caller is 400 or 404, the rest is 500.
fn store_error(e: String) -> Response {
    if e.starts_with("there is no comment") {
        not_found(e)
    } else if e.starts_with("the text") || e.starts_with("the author") || e.starts_with("the point") {
        bad(e)
    } else if e.contains("is locked") {
        Response::error(409, "locked", &e)
    } else {
        Response::error(500, "comments_file", &e)
    }
}

fn author_of(body: &Json) -> String {
    body.get("author").and_then(|a| a.as_str()).unwrap_or("user").to_string()
}

fn comment_change(shared: &Shared, req: &Request, rest: &str, model: Option<&Arc<Model>>) -> Response {
    let mut segs = rest.split('/').filter(|s| !s.is_empty());
    let (id, action) = (segs.next(), segs.next());
    if segs.next().is_some() {
        return not_found("there is no such address");
    }
    let id = match id {
        None => None,
        Some(t) => match t.parse::<usize>() {
            Ok(i) => Some(i),
            Err(_) => return not_found(format!("`{t}` is not a comment number")),
        },
    };
    let done = |r: Result<Json, String>, status: u16| match r {
        Ok(c) => Response::json(status, &Json::obj().with("comment", c)),
        Err(e) => store_error(e),
    };
    match (req.method.as_str(), id, action) {
        ("POST", None, None) => {
            let body = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let Some(point) = body.get("point").and_then(|p| p.as_vec3()) else { return bad("`point` must be three numbers: where on the model, in assembly coordinates (mm)") };
            let normal = match body.get("normal") {
                None | Some(Json::Null) => None,
                Some(n) => match n.as_vec3() {
                    Some(n) => Some(n),
                    None => return bad("`normal` must be three numbers or null"),
                },
            };
            let part = body.get("part").and_then(|p| p.as_str()).map(|s| s.to_string());
            let state = body.get("state").and_then(|p| p.as_str()).unwrap_or("assembled").to_string();
            if let Some(m) = model {
                if let Some(p) = &part {
                    if m.run.built.part_index(p).is_none() {
                        return bad(format!("the design has no part \"{p}\""));
                    }
                }
                if m.run.built.state_index(&state).is_none() {
                    return bad(format!("the design has no state \"{state}\""));
                }
            }
            let new = NewComment { part, point, normal, state, text: body.get("text").and_then(|t| t.as_str()).unwrap_or("").to_string(), author: author_of(&body), revision: model.map(|m| m.revision) };
            done(shared.comments.add(&new), 201)
        }
        ("POST", Some(id), Some("replies")) => {
            let body = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            done(shared.comments.reply(id, &author_of(&body), body.get("text").and_then(|t| t.as_str()).unwrap_or("")), 201)
        }
        ("POST", Some(id), Some("resolve")) => {
            let body = match body_json(req) {
                Ok(b) => b,
                Err(r) => return r,
            };
            let resolved = body.get("resolved").and_then(|r| r.as_bool()).unwrap_or(true);
            done(shared.comments.resolve(id, resolved, &author_of(&body), body.get("text").and_then(|t| t.as_str())), 200)
        }
        ("DELETE", Some(id), None) => match shared.comments.delete(id) {
            Ok(()) => Response::json(200, &Json::obj().with("deleted", Json::int(id))),
            Err(e) => store_error(e),
        },
        _ => Response::error(405, "method_not_allowed", "comments take GET and POST on the list, POST on /replies and /resolve, DELETE on one comment"),
    }
}

/// Answer one request. The guard has already checked where it came from.
pub fn route(hub: &Arc<Hub>, req: &Request) -> Response {
    let read = matches!(req.method.as_str(), "GET" | "HEAD");
    let path = req.path.as_str();
    if !path.starts_with("/api/") {
        if !read {
            return Response::error(405, "method_not_allowed", "the page's files are read with GET");
        }
        let found = super::asset(hub, path);
        let refused = if matches!(path, "/" | "/index.html") { hub.refusal(req) } else { None };
        let answer = match found {
            Some((bytes, ct)) => {
                let r = Response::new(200, ct, bytes);
                if ct.starts_with("text/html") {
                    // the page loads only from here, and cannot be put in a frame
                    r.with("Content-Security-Policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; worker-src 'self' blob:; connect-src 'self' https://api.github.com; frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
                } else {
                    r
                }
            }
            None => not_found("there is no such file"),
        };
        return match refused {
            Some(why) => why.page(req, req.param("file").unwrap_or(""), Some(answer)),
            None => answer,
        };
    }
    let shared = &*match hub.design(req) {
        Ok(s) => s,
        Err(refused) => return refused,
    };
    // one look at the state; nothing below holds the lock while it works
    let (model, design, status, comments_revision) = {
        let s = shared.state.lock().unwrap();
        (s.model.clone(), if matches!(path, "/api/design" | "/api/model") { Some(design_json(shared, &s)) } else { None }, status_json(&s), s.comments_revision)
    };
    if let Some(rest) = path.strip_prefix("/api/comments") {
        if rest.is_empty() && read {
            return comments_json(shared, comments_revision);
        }
        if rest.is_empty() || rest.starts_with('/') {
            return comment_change(shared, req, rest, model.as_ref());
        }
    }
    if !read {
        return Response::error(405, "method_not_allowed", "this address is read with GET");
    }
    match path {
        "/api/status" => return Response::json(200, &status),
        "/api/progress" => return Response::json(200, &Json::obj().with("runs", crate::progress::recent(&shared.design))),
        "/api/model" => return design.unwrap().get("model").filter(|j| **j != Json::Null).map_or_else(
            || Response::error(503, "no_model", "nothing built yet"), |j| Response::json(200, j)),
        "/api/design" => return Response::json(200, &design.unwrap()),
        _ => {}
    }
    // everything else needs a model
    let Some(m) = model else {
        return Response::error(503, "no_model", "nothing has been built yet; wait for a `state` event with a model_revision");
    };
    let answer = |r: Result<Json, Response>| r.map_or_else(|e| e, |j| Response::json(200, &j));
    if matches!(path, "/api/field" | "/api/lighten" | "/api/flow") {
        let begun = std::time::Instant::now();
        let r = match path {
            "/api/field" => field(&m.run, m.revision, req),
            "/api/lighten" => lighten(&m.run, m.revision, req),
            _ => super::flow::flow(&m.run, m.revision, req),
        };
        if let (Ok(_), Some(setup)) = (&r, req.param("setup")) {
            shared.pace.add(&result_key(setup, req.param("kind").unwrap_or_default()), begun.elapsed().as_secs_f64(), triangles(&m));
        }
        return r.unwrap_or_else(|e| e);
    }
    match path {
        "/api/sources" => Response::json(200, &sources_json(&m)),
        "/api/gap" => answer(gap(&m, req)),
        "/api/section" => answer(section(&m, req)),
        "/api/deviation" => match deviation(&m, req) {
            Ok(bytes) => Response::new(200, "application/octet-stream", bytes).with("Cache-Control", "no-cache").with("X-Model-Revision", m.revision.to_string()),
            Err(r) => r,
        },
        "/api/measurements" => Response::json(200, &measurements(shared, &m)),
        "/api/file" => {
            // only what the design uses, named exactly as /api/design lists it
            let Some(want) = req.param("path") else { return bad("give `path=` as listed in /api/design under model.files") };
            match m.files.iter().find(|f| f.as_str() == want) {
                Some(f) => match std::fs::read(f) {
                    Ok(bytes) => {
                        let text = std::str::from_utf8(&bytes).is_ok();
                        Response::new(200, if text { "text/plain; charset=utf-8" } else { "application/octet-stream" }, bytes).with("Content-Disposition", "inline")
                    }
                    Err(_) => not_found("the file cannot be read any more"),
                },
                None => not_found("the open design does not use this file"),
            }
        }
        _ => {
            let part = path.strip_prefix("/api/parts/").and_then(|r| r.strip_suffix("/mesh")).map(|i| (i, &m.blobs, "part"));
            let piece = path.strip_prefix("/api/pieces/").and_then(|r| r.strip_suffix("/mesh")).map(|i| (i, &m.piece_blobs, "piece"));
            if let Some((i, blobs, what)) = part.or(piece) {
                let Some(blob) = i.parse::<usize>().ok().and_then(|i| blobs.get(i)) else { return not_found(format!("the design has no {what} number {i}")) };
                // the tag is the cache key of the part's geometry: the same solid, the same tag
                let fresh = req.header("if-none-match").map_or(false, |tags| tags.split(',').any(|t| t.trim().trim_start_matches("W/") == blob.etag));
                let r = if fresh { Response::new(304, "application/octet-stream", Vec::new()) } else { Response::new(200, "application/octet-stream", blob.bytes.clone()) };
                return r.with("ETag", blob.etag.clone()).with("Cache-Control", "no-cache").with("X-Model-Revision", m.revision.to_string());
            }
            not_found("there is no such address; /API.md lists them")
        }
    }
}

/// What a part is made of: the print settings and the numbers in effect.
fn material_json(m: &reopenscad_lang::Material) -> Json {
    let layered = m.print.as_ref().filter(|_| m.missing.is_empty());
    Json::obj()
        .with("name", Json::str(&m.name))
        .with("dry", Json::Bool(m.dry))
        // from the table, but for the numbers the design gave itself
        .with("builtin", Json::Bool(m.builtin))
        .with("given", Json::Arr(m.overridden.iter().map(Json::str).collect()))
        .with("missing", Json::Arr(m.missing.iter().map(|k| Json::str(*k)).collect()))
        .with("layered", Json::Bool(m.print.is_some()))
        .with("walls", Json::opt(layered, |p| Json::int(p.walls as usize)))
        .with("infill", Json::opt(layered, |p| Json::num(p.infill)))
        .with("layer", Json::opt(m.print.as_ref(), |p| Json::num(p.layer)))
        .with("e", Json::num(m.e))
        .with("e_z", Json::num(m.e_z))
        .with("s", Json::num(m.s))
        .with("s_z", Json::num(m.s_z))
        .with("density", Json::num(m.density))
}

/// True for a check that waits for a solve: a setup it reads was never solved for the design
/// as it is. One that reads two setups waits until both are there.
fn not_simulated(run: &Run, c: &crate::session::CheckResult) -> bool {
    let shape = |e: Option<&str>| e.is_some_and(|e| waits_for_shape(run, e));
    c.status == reopenscad_lang::CheckStatus::Unknown
        && (run.solves.iter().any(|s| c.setups.contains(&s.name) && (s.not_simulated() || shape(s.result.as_ref().as_ref().err().map(|e| &*e.reason))))
            || run.flows.iter().any(|s| c.setups.contains(&s.name) && (s.not_simulated() || shape(s.result.as_ref().as_ref().err().map(|e| &*e.reason))))
            || run.lightened.iter().any(|s| s.not_simulated() && c.setups.contains(&s.name)))
}

/// There was a result of this simulation once, for the design as it was or from another version
/// of the solver. The same for one that waits for a lighter shape whose own result is that old.
fn outdated(run: &Run, name: &str) -> bool {
    use crate::solving::Missing;
    let old = |why: Option<&str>| matches!(why, Some("changed" | "version"));
    let shape = || run.lightened.iter().any(|l| l.not_simulated() && old(l.missing()));
    let waits = |e: Option<&str>| e.is_some_and(|e| waits_for_shape(run, e)) && shape();
    run.solves.iter().any(|s| s.name == name && (matches!(s.missing, Some(Missing::Changed(_) | Missing::Version(_))) || waits(s.result.as_ref().as_ref().err().map(|e| &*e.reason))))
        || run.flows.iter().any(|s| s.name == name && (old(s.missing()) || waits(s.result.as_ref().as_ref().err().map(|e| &*e.reason))))
        || run.lightened.iter().any(|l| l.name == name && old(l.missing()))
}

/// The simulations of the design: one entry per `loads()` setup, one per `flow()`, one per `lighten()`.
fn fields(run: &Run) -> Json {
    let mut all = match structure_fields(run) { Json::Arr(l) => l, _ => Vec::new() };
    all.extend(run.flows.iter().map(|f| flow_field(run, f)));
    if let Json::Arr(l) = report::lightened_json(run) {
        all.extend(l.into_iter().zip(&run.lightened).map(|(j, l)| lighten_field(j, l)));
    }
    Json::Arr(all)
}

fn result_key(setup: &str, kind: &str) -> String {
    format!("{setup}: {kind}")
}

fn triangles(m: &Model) -> usize {
    m.blobs.iter().map(|b| b.triangles).sum()
}

/// `expected`: seconds until each kind of a result is here, where it was fetched before.
fn expected(shared: &Shared, m: &Model, mut all: Json) -> Json {
    if let Json::Arr(l) = &mut all {
        let size = triangles(m);
        for e in l {
            let setup = e.get("setup").and_then(Json::as_str).unwrap_or_default().to_string();
            let mut times = Json::obj();
            for k in e.get("kinds").and_then(Json::as_arr).unwrap_or(&[]).iter().filter_map(Json::as_str) {
                if let Some(t) = shared.pace.expect(&result_key(&setup, k), size) {
                    times.set(k, Json::num(t));
                }
            }
            e.set("expected", times);
        }
    }
    all
}

/// Not solved only because a part is still to be lightened: nothing went wrong.
fn waits_for_shape(run: &Run, reason: &str) -> bool {
    run.lightened.iter().any(|l| l.not_simulated() && l.pending().is_some_and(|p| reason.contains(&p)))
}

/// What `check --json` says about a lightening, and what the page needs to show it.
fn lighten_field(mut j: Json, l: &crate::lightening::LightenSolve) -> Json {
    let ok = l.result.as_ref().as_ref().ok();
    j.set("state", Json::str(&l.state));
    j.set("kinds", Json::Arr(if ok.is_some() { vec![Json::str("before"), Json::str("after")] } else { Vec::new() }));
    // the same words as the other simulations: `why` it was not run, `missing` in a sentence
    j.set("why", Json::opt(l.missing(), Json::str));
    j.set("missing", Json::opt(l.result.as_ref().as_ref().err(), |e| Json::str(&e.reason)));
    j.set("checked", Json::Bool(!l.safety.is_empty() && l.safety.iter().all(|s| s.after.is_some())));
    j.set("snapshots", Json::Arr(ok.map_or(Vec::new(), |r| r.snapshots.iter().map(|(round, _)| Json::int(*round)).collect())));
    j
}

/// The shape of a lightened part: `kind` = `before`, `after`, or `step` with `at` = the round.
fn lighten(run: &Run, revision: usize, req: &Request) -> Result<Response, Response> {
    let setup = req.param("setup").ok_or_else(|| bad("give setup"))?;
    let l = run.lightened.iter().find(|l| l.name == setup).ok_or_else(|| not_found("unknown setup"))?;
    let ok = || l.result.as_ref().as_ref().map_err(|_| not_found("Not lightened yet. Ask the agent to run check."));
    let mesh = match req.param("kind") {
        Some("before") => &l.before,
        Some("after") => &ok()?.mesh,
        Some("step") => {
            let at: usize = req.param("at").and_then(|x| x.parse().ok()).ok_or_else(|| bad("give at=ROUND"))?;
            &ok()?.snapshots.iter().find(|(round, _)| *round == at).ok_or_else(|| not_found("no shape was kept of that round"))?.1
        }
        _ => return Err(bad("give kind=before, after or step")),
    };
    Ok(Response::new(200, "application/octet-stream", encode_mesh(&mesh.verts, &mesh.tris, &mesh.src, false)).with("Cache-Control", "no-cache").with("X-Model-Revision", revision.to_string()))
}

fn flow_field(run: &Run, f: &crate::flowing::FlowSolve) -> Json {
    use crate::airflow_host::{whole_run, Got};
    let ok = f.result.as_ref().as_ref().ok();
    let got = |g: &Got| g.as_ref().map_or(Json::Null, |v| Json::obj().with("value", Json::num(v.value)).with("low", Json::num(v.value - v.band)).with("high", Json::num(v.value + v.band)));
    let texts = |l: &[String]| Json::Arr(l.iter().map(Json::str).collect());
    let kinds = ok.map_or(Vec::new(), |s| {
        let mut k = vec![Json::str("streamlines"), Json::str("speed"), Json::str("pressure")];
        if !s.field.temperature.is_empty() { k.push(Json::str("temperature")); }
        k
    });
    let written = run.scene.flows.iter().find(|x| x.name == f.name);
    let opening = |name: &str| written.and_then(|w| w.openings.iter().find(|o| o.name == name));
    let openings = ok.map_or(Vec::new(), |s| s.openings.iter().map(|o| {
        let j = Json::obj().with("name", Json::str(&o.name)).with("rate", got(&o.rate)).with("pressure", got(&o.pressure));
        opening(&o.name).map_or(j.clone(), |w| j.with("kind", Json::str(w.verb())).with("at", Json::nums(&w.at.origin)).with("axis", Json::nums(&w.at.z)))
    }).collect());
    let parts = ok.map_or(Vec::new(), |s| s.parts.iter().map(|p| Json::obj().with("name", Json::str(&p.name)).with("temperature", p.temperature.as_ref().map_or(Json::Null, got))).collect());
    let shape = f.result.as_ref().as_ref().err().is_some_and(|e| waits_for_shape(run, &e.reason));
    let status = if ok.is_some() { "solved" } else if shape || f.not_simulated() { "not_simulated" } else { "unknown" };
    Json::obj().with("solver", Json::str("airflow")).with("setup", Json::str(&f.name)).with("part", Json::Null)
        .with("state", Json::str(&f.state)).with("kinds", Json::Arr(kinds)).with("status", Json::str(status))
        .with("missing", Json::opt(f.result.as_ref().as_ref().err(), |e| Json::str(&e.reason)))
        .with("why", Json::opt(if shape { Some("shape") } else { f.missing() }, Json::str))
        .with("wind", Json::opt(written.and_then(|w| w.wind), |w| Json::nums(&w)))
        .with("box", Json::opt(f.job.as_deref(), |j| Json::Arr(vec![Json::nums(&j.setup.lo), Json::nums(&j.setup.hi)])))
        .with("openings", Json::Arr(openings))
        .with("temperatures", Json::Arr(parts))
        .with("fastest", Json::opt(ok, |s| Json::num(s.field.velocity.iter().map(|v| v[0].hypot(v[1]).hypot(v[2]) as f64).filter(|v| v.is_finite()).fold(0.0, f64::max))))
        .with("grid", Json::opt(ok, |s| Json::num(s.grid)))
        .with("cells", Json::opt(ok, |s| Json::int(s.cells)))
        .with("settled", Json::opt(ok, |s| Json::Bool(s.settled)))
        .with("turbulent", Json::opt(ok, |s| Json::Bool(s.turbulent)))
        .with("typical_fan", Json::Bool(f.typical))
        .with("manual", Json::Bool(f.manual))
        .with("distrust", Json::opt(ok.zip(f.job.as_deref()).and_then(|(s, j)| whole_run(j, s)), Json::str))
        .with("ran_on", Json::opt(ok.and_then(|s| s.ran_on), |p| Json::str(p.label())))
        .with("fell_back", Json::opt(ok.and_then(|s| s.fell_back.as_deref()), Json::str))
        .with("notes", texts(&f.notes)).with("warnings", texts(&f.warnings))
}

fn structure_fields(run: &Run) -> Json {
    use crate::solving::Missing;
    let band = |b: &crate::structure_host::Banded| Json::obj().with("value", Json::num(b.value)).with("low", Json::num(b.low)).with("high", Json::num(b.high));
    Json::Arr(run.solves.iter().map(|s| {
        let ok = s.result.as_ref().as_ref().ok();
        let mut kinds = Vec::new();
        if ok.is_some() {
            kinds.extend([Json::str("strength"), Json::str("movement")]);
            if s.has_stress() { kinds.push(Json::str("stress")); }
        }
        let shape = s.result.as_ref().as_ref().err().is_some_and(|e| waits_for_shape(run, &e.reason));
        let status = if ok.is_some() { "solved" } else if shape || s.not_simulated() { "not_simulated" } else { "unknown" };
        let (why, last) = match &s.missing {
            None => (shape.then_some("shape"), None),
            Some(Missing::Never) => (Some("never"), None),
            Some(Missing::Changed(x)) => (Some("changed"), *x),
            Some(Missing::Version(x)) => (Some("version"), *x),
        };
        let texts = |l: &[String]| Json::Arr(l.iter().map(Json::str).collect());
        Json::obj().with("solver", Json::str("structure")).with("setup", Json::str(&s.name)).with("part", Json::str(&s.part))
            .with("state", Json::str(&s.state)).with("kinds", Json::Arr(kinds))
            .with("status", Json::str(status))
            .with("missing", Json::opt(s.result.as_ref().as_ref().err(), |e| Json::str(&e.reason)))
            .with("why", Json::opt(why, Json::str))
            .with("last_safety", Json::opt(last, Json::num))
            .with("lasting", Json::str(s.lasting))
            .with("factor", Json::num(s.factor(run)))
            .with("calibrated", Json::Bool(s.is_calibrated()))
            .with("safety", Json::opt(ok, |r| band(&r.safety)))
            .with("deflection", Json::opt(ok, |r| band(&r.deflection)))
            .with("mode", Json::opt(ok, |r| Json::str(&r.mode)))
            .with("sharp", Json::Bool(s.sharp))
            .with("grid", Json::opt(ok, |r| Json::num(r.grid)))
            .with("cells", Json::opt(ok, |r| Json::int(r.cells)))
            .with("notes", ok.map_or(Json::Arr(vec![]), |r| texts(&r.notes)))
            .with("warnings", ok.map_or(Json::Arr(vec![]), |r| texts(&[&r.warnings[..], &s.doubts()].concat())))
    }).collect())
}

fn field(run: &Run, revision: usize, req: &Request) -> Result<Response, Response> {
    use crate::solving::{self, FieldKind};
    let setup = req.param("setup").ok_or_else(|| bad("give setup"))?;
    let part = req.param("part").ok_or_else(|| bad("give part"))?;
    let kind = match req.param("kind") {
        Some("strength") => FieldKind::Usage,
        Some("movement") => FieldKind::Movement,
        Some("stress") => FieldKind::Stress,
        _ => return Err(bad("give kind=strength, movement or stress")),
    };
    let s = run.solves.iter().find(|s| s.name == setup && s.part == part).ok_or_else(|| not_found("unknown setup or part"))?;
    let f = solving::field(run, setup, part, kind).ok_or_else(|| not_found("No stored field. Ask the agent to run check."))?;
    let meta = Json::obj().with("revision", Json::int(revision)).with("state", Json::str(&s.state))
        .with("lasting", Json::str(s.lasting)).with("factor", Json::num(s.factor(run)))
        .with("unit", Json::str(f.unit)).with("note", Json::str(&f.note))
        .with("range", Json::nums(&[f.range.0 as f64, f.range.1 as f64]))
        .with("band", Json::obj().with("value", Json::num(f.band.value)).with("low", Json::num(f.band.low)).with("high", Json::num(f.band.high)))
        .with("marks", report::marks_json(&f.marks))
        .with("supports", Json::Arr(s.centres.iter().map(|(name, at)| Json::obj().with("name", Json::str(name)).with("at", Json::nums(at))).collect()))
        .with("forces", Json::Arr(s.forces.iter().map(|(at, v)| Json::obj().with("at", Json::nums(at)).with("force", Json::nums(v))).collect()))
        .with("loads", Json::Arr(s.applied.iter().map(|a| Json::obj().with("kind", Json::str(a.kind)).with("at", Json::nums(&a.at)).with("vector", Json::nums(&a.vector)).with("pressure", Json::opt(a.pressure, Json::num))).collect()));
    // how to draw the values, beside what they are: the smooth edge of the zones that are not
    // judged, and values carried up to it
    let zone = crate::zone::zone(&f.mesh, &f.values, s.result.as_ref().as_ref().map_or(0.0, |r| r.grid));
    let meta = meta.with("zones", Json::Bool(zone.is_some()));
    let mut bytes = encode_mesh(&f.mesh.verts, &f.mesh.tris, &f.mesh.src, false);
    for v in f.values.iter().chain(f.moves.iter().flatten()) {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    let everywhere = vec![1e3f32; f.values.len()];
    let (edge, filled) = zone.as_ref().map_or((&everywhere, &f.values), |z| (&z.edge, &z.filled));
    for v in edge.iter().chain(filled) {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes.extend_from_slice(meta.to_string().as_bytes());
    Ok(Response::new(200, "application/octet-stream", bytes).with("Cache-Control", "no-store").with("X-Model-Revision", revision.to_string()))
}

#[cfg(test)]
mod field_tests {
    use super::*;
    use crate::session::{RunOptions, Session};
    use crate::solving::SolveOptions;

    #[test]
    fn field_requires_a_stored_result_for_this_load() {
        let dir = std::env::temp_dir().join(format!("field-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("arm.reopenscad");
        let design = r#"
            $grid = 1;
            part("A", print=[0,0,0], material=material("PETG", infill=40, walls=4)) cube([30,8,8]);
            loads("L", lasting="sustained") {
                fix("A", in=[[0,0,0],[0,8,8]]);
                force("A",[0,0,-3], in=[[24,0,8],[30,8,8]]);
            }"#;
        std::fs::write(&file, design).unwrap();
        let session = Session::open(file.to_str().unwrap(), false, Some(2));
        let req = Request {
            query: [("part","A"), ("setup","L"), ("kind","strength")].map(|(k,v)| (k.into(),v.into())).to_vec(),
            ..Default::default()
        };
        let request = || {
            let run = session.run(&RunOptions::default()).unwrap();
            field(&run, 1, &req).unwrap_or_else(|r| r)
        };
        assert_eq!(request().status, 404);
        let solved = session.run(&RunOptions { solve: SolveOptions::on(), ..Default::default() }).unwrap();
        assert!(solved.solves[0].result.is_ok(), "{}", fields(&solved));
        let response = request();
        assert_eq!(response.status, 200);
        let b = response.body;
        assert_eq!(&b[..4], b"RMSH");
        let count = |i| u32::from_le_bytes(b[i..i+4].try_into().unwrap()) as usize;
        assert!(count(8) > 8);
        // The fixed end is excluded. Preserve the NaNs on the wire instead
        // of turning them into an over-limit number.
        let n = count(8);
        let start = 44 + 12 * n + 16 * count(12);
        let sample = |i| f32::from_le_bytes(b[i..i+4].try_into().unwrap());
        let mut excluded = 0;
        for i in 0..n {
            let usage = sample(start + 4*i);
            assert!(usage.is_nan() || (0.0..=0.5).contains(&usage));
            if sample(44 + 12*i) == 0.0 {
                assert!(usage.is_nan());
                excluded += 1;
            }
        }
        assert!(excluded > 0 && excluded < n);
        let meta = Json::parse(std::str::from_utf8(&b[44 + 36 * count(8) + 16 * count(12)..]).unwrap()).unwrap();
        assert_eq!(meta.get("zones").unwrap().as_bool(), Some(true));
        assert_eq!(meta.get("loads").unwrap().as_arr().unwrap().len(), 1);
        // the drawing values reach the edge of the zone; the edge agrees with the values away from it
        let (edge, filled) = (start + 16 * n, start + 20 * n);
        for i in 0..n {
            assert!(sample(filled + 4 * i).is_finite());
            if sample(edge + 4 * i).abs() > 3.0 {
                assert_eq!(sample(edge + 4 * i) > 0.0, sample(start + 4 * i).is_finite());
            }
        }
        assert_eq!(meta.get("factor").unwrap().as_f64(), Some(2.0));
        assert_eq!(meta.get("forces").unwrap().as_arr().unwrap().len(), 1);
        std::fs::write(&file, design.replace("-3", "-5")).unwrap();
        assert_eq!(request().status, 404);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
