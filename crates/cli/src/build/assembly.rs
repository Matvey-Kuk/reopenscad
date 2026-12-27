//! From built node trees to finished parts: joints, states and print poses.
//!
//! A finished part is its own geometry, plus everything joints add, minus everything they
//! cut, in assembly coordinates. The joint operations are sorted by their geometry before
//! they are applied, so the order in which joints are written cannot change the result.
//! States only move and hide finished parts: they hold a transform per part, not new meshes.

use super::cache::source_list;
use super::error::BuildError;
use super::mesher::{transform_geo, Geo, Mesher};
use super::xform::{self, M4};
use reopenscad_geom::Mesh;
use reopenscad_lang::{Dim, JointOpKind, Node, Scene, Span, StateOp};
use reopenscad_shapes::Shape2D;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub enum PartGeo {
    Solid(Arc<Mesh>),
    Flat(Arc<Shape2D>),
}

#[derive(Clone, Debug)]
pub struct BuiltPart {
    pub name: String,
    pub reference: bool,
    /// A shown scan: an open mesh that is measured but never validated, cut or collided.
    pub scan: bool,
    pub implicit: bool,
    pub print: Option<[f64; 3]>,
    /// `[r, g, b, a]` from the outermost `color()` of the part, if any.
    pub color: Option<[f64; 4]>,
    pub geo: PartGeo,
    pub src: u32,
    pub span: Span,
    /// Cache key of the finished geometry.
    pub key: u128,
    pub triangles: usize,
    /// mm³ for a solid, 0 for a 2D part.
    pub volume: f64,
    /// Surface area in mm² for a solid, filled area for a 2D part.
    pub area: f64,
    pub bounds: Option<([f64; 3], [f64; 3])>,
    pub build_time: Duration,
    /// For a piece of a split part seen as a part of its own (see [`Built::measured`]): the
    /// index of the part it was cut from.
    pub piece_of: Option<usize>,
    /// The rotation into print pose when it is not `print` (a piece's chosen pose).
    pub print_rotation: Option<M4>,
    /// The separate solids of the part, largest first; empty for a 2D part or a scan.
    pub bodies: Arc<Vec<reopenscad_analysis::Body>>,
}

impl BuiltPart {
    pub fn mesh(&self) -> Option<&Arc<Mesh>> {
        match &self.geo {
            PartGeo::Solid(m) => Some(m),
            PartGeo::Flat(_) => None,
        }
    }

    /// The same part with another solid in its place.
    pub fn with_mesh(&self, mesh: Arc<Mesh>) -> BuiltPart {
        let mut h = Hash128::new();
        h.bytes(b"lightened");
        mesh.verts.iter().flatten().for_each(|x| h.bytes(&x.to_bits().to_le_bytes()));
        mesh.tris.iter().flatten().for_each(|i| h.bytes(&i.to_le_bytes()));
        BuiltPart {
            key: h.finish(),
            triangles: mesh.tris.len(),
            volume: mesh.volume(),
            area: mesh.area(),
            bounds: mesh.bounds(),
            bodies: Arc::new(reopenscad_analysis::bodies(&mesh).unwrap_or_default()),
            geo: PartGeo::Solid(mesh),
            ..self.clone()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub m: M4,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct BuiltState {
    pub name: String,
    /// One per part, in part order.
    pub poses: Vec<Pose>,
}

/// One piece of a part cut by `split()`. Assembly checks see the whole part; pieces are what
/// is printed and exported.
#[derive(Clone, Debug)]
pub struct BuiltPiece {
    /// Index of the part that was cut.
    pub part: usize,
    /// `Body 1`, `Body 2`, ...
    pub name: String,
    /// In assembly coordinates, where the piece sits in the whole part.
    pub mesh: Arc<Mesh>,
    /// The rotation that puts it in print pose: `print=` of the split, else the suggestion
    /// (cut face down).
    pub print_rotation: M4,
    /// The `print=` rotation written for this piece, if any.
    pub print: Option<[f64; 3]>,
    pub pegs: u32,
    pub holes: u32,
    pub triangles: usize,
    pub volume: f64,
    pub bounds: Option<([f64; 3], [f64; 3])>,
    pub span: Span,
}

/// Something that is printed and exported on its own: a part, or a piece of a split part.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintUnit {
    pub name: String,
    pub part: usize,
    /// Index into `Built::pieces`, for a piece.
    pub piece: Option<usize>,
}

pub struct Built {
    /// `$overhang`, if the design sets it.
    pub overhang: Option<f64>,
    /// `$bridge` and `$hole`, if the design sets them.
    pub spans: [Option<f64>; 2],
    /// Pieces of split parts, in part order then piece order.
    pub pieces: Vec<BuiltPiece>,
    /// What `split` had to say (a cut that gave more than two pieces), with its place.
    pub split_notes: Vec<(String, Span)>,
    pub parts: Vec<BuiltPart>,
    /// `assembled` first.
    pub states: Vec<BuiltState>,
    posed: Mutex<HashMap<(usize, [u64; 12]), Arc<Mesh>>>,
    /// The same design with every piece of a split part added after the parts as a part of
    /// its own; `None` when nothing is split.
    view: Option<Box<Built>>,
    /// The `lighten()` statements with their results, in the order they are written. A part
    /// that one of them replaced has its new shape in `parts`.
    pub lightened: Vec<Arc<crate::lightening::LightenSolve>>,
    /// The named groups of parts.
    pub assemblies: Vec<reopenscad_lang::Assembly>,
}

struct Hash128(u64, u64);
impl Hash128 {
    fn new() -> Hash128 {
        Hash128(0xcbf29ce484222325, 0x6c62272e07bb0142)
    }
    fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 = (self.0 ^ *x as u64).wrapping_mul(0x100000001b3);
            self.1 = (self.1 ^ *x as u64).wrapping_mul(0x9E3779B97F4A7C15).rotate_left(23);
        }
    }
    fn finish(&self) -> u128 {
        ((self.0 as u128) << 64) | self.1 as u128
    }
}

struct JointUse<'s> {
    kind: JointOpKind,
    node: &'s Node,
    joint: &'s str,
    m: M4,
    fingerprint: u128,
}

fn part_color(n: &Node) -> Option<[f64; 4]> {
    let mut n = n;
    loop {
        if n.op == "color" {
            let c = n.args.nums("c")?;
            return (c.len() == 4).then(|| [c[0], c[1], c[2], c[3]]);
        }
        let passes = matches!(n.op, "group" | "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "attach" | "place");
        if !passes || n.children.len() != 1 {
            return None;
        }
        n = &n.children[0];
    }
}

fn contains_src(n: &Node, ids: &[u32]) -> bool {
    let mut found = false;
    n.walk(&mut |x| found |= ids.contains(&x.src));
    found
}

/// Build every part of a scene, apply the joints, and work out the states.
pub fn build_scene(scene: &Scene, mesher: &Mesher) -> Result<Built, BuildError> {
    // Say everything that is missing at once, before any time is spent building.
    if !mesher.skip_unimplemented {
        let mut missing: Vec<(&'static str, usize, u32)> = Vec::new();
        let mut look = |n: &Node| {
            n.walk(&mut |x| {
                if super::mesher::UNIMPLEMENTED.contains(&x.op) {
                    match missing.iter_mut().find(|m| m.0 == x.op) {
                        Some(m) => m.1 += 1,
                        None => missing.push((x.op, 1, x.src)),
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
        if let Some(first) = missing.first() {
            let names: Vec<String> = missing.iter().map(|m| m.0.to_string()).collect();
            let mut e = BuildError::unimplemented(first.2, &names.join(", "));
            if missing.len() > 1 || first.1 > 1 {
                e.related = missing.iter().map(|m| (format!("{}: {}, first at", m.0, if m.1 == 1 { "1 use".to_string() } else { format!("{} uses", m.1) }), vec![m.2])).collect();
            }
            return Err(e);
        }
    }
    mesher.load_imports(scene.parts.iter().map(|p| &p.node).chain(scene.joints.iter().flat_map(|j| j.ops.iter().map(|o| &o.node))))?;
    let indexes: Vec<usize> = (0..scene.parts.len()).collect();
    let results = mesher.pool.map(&indexes, |&i| build_part(scene, mesher, i).map_err(|e| e.in_part(&scene.parts[i].name)));
    let mut parts = Vec::with_capacity(results.len());
    for r in results {
        parts.push(r?);
    }
    assemble(scene, mesher, parts, Vec::new())
}

/// Works out the states and the pieces of finished parts.
pub fn assemble(scene: &Scene, mesher: &Mesher, parts: Vec<BuiltPart>, lightened: Vec<Arc<crate::lightening::LightenSolve>>) -> Result<Built, BuildError> {
    // alternatives are absent unless a state shows them
    let start: Vec<Pose> = scene.parts.iter().map(|p| Pose { m: xform::IDENTITY, hidden: p.hidden }).collect();
    let assembled = BuiltState { name: "assembled".to_string(), poses: start.clone() };
    let mut states = vec![assembled];
    for s in &scene.states {
        let mut poses = start.clone();
        for (p, pose) in scene.parts.iter().zip(&mut poses) {
            pose.hidden &= !s.show.contains(&p.name);
        }
        for op in &s.ops {
            match op {
                StateOp::Hide { part, .. } => {
                    if let Some(i) = parts.iter().position(|p| p.name == *part) {
                        poses[i].hidden = true;
                    }
                }
                StateOp::Move { part, by, around, angle, .. } => {
                    if let Some(i) = parts.iter().position(|p| p.name == *part) {
                        // turn about the hinge first, then shift
                        let mut step = xform::IDENTITY;
                        if let Some(f) = around {
                            step = xform::rot_about_line(f.origin, f.z, *angle);
                        }
                        step = xform::mul(&xform::translation(*by), &step);
                        poses[i].m = xform::mul(&step, &poses[i].m);
                    }
                }
            }
        }
        states.push(BuiltState { name: s.name.clone(), poses });
    }
    let (pieces, split_notes) = split_parts(scene, mesher, &parts)?;
    let mut built = Built { pieces, split_notes, parts, states, posed: Mutex::new(HashMap::new()), view: None, lightened, assemblies: scene.assemblies.clone(), overhang: scene.overhang, spans: [scene.bridge, scene.hole] };
    if !built.pieces.is_empty() {
        let mut parts = built.parts.clone();
        let mut states = built.states.clone();
        for q in &built.pieces {
            let whole = &built.parts[q.part];
            parts.push(BuiltPart {
                name: q.name.clone(),
                reference: false,
                scan: false,
                implicit: false,
                print: q.print,
                color: whole.color,
                geo: PartGeo::Solid(q.mesh.clone()),
                src: whole.src,
                span: q.span,
                key: whole.key,
                triangles: q.triangles,
                volume: q.volume,
                area: q.mesh.area(),
                bounds: q.bounds,
                build_time: Duration::ZERO,
                piece_of: Some(q.part),
                print_rotation: Some(q.print_rotation),
                bodies: Arc::new(reopenscad_analysis::bodies(&q.mesh).unwrap_or_default()),
            });
            // a piece goes where its part goes
            for st in &mut states {
                let pose = st.poses[q.part];
                st.poses.push(pose);
            }
        }
        built.view = Some(Box::new(Built { pieces: built.pieces.clone(), split_notes: Vec::new(), parts, states, posed: Mutex::new(HashMap::new()), view: None, lightened: built.lightened.clone(), assemblies: scene.assemblies.clone(), overhang: scene.overhang, spans: [scene.bridge, scene.hole] }));
    }
    Ok(built)
}

/// Cut every part a `split()` names into its pieces.
fn split_parts(scene: &Scene, mesher: &Mesher, parts: &[BuiltPart]) -> Result<(Vec<BuiltPiece>, Vec<(String, Span)>), BuildError> {
    let mut pieces = Vec::new();
    let mut notes = Vec::new();
    for s in &scene.splits {
        let Some(index) = parts.iter().position(|p| p.name == s.part) else {
            return Err(BuildError::new(0, format!("split: there is no part \"{}\"", s.part)).at_span(s.span));
        };
        let part = &parts[index];
        let fail = |m: String| BuildError::new(0, m).at_span(s.span).in_part(&s.part);
        let Some(mesh) = part.mesh() else {
            return Err(fail(format!("split: \"{}\" is a 2D part; only a solid can be cut into pieces", s.part)));
        };
        if part.reference {
            return Err(fail(format!("split: \"{}\" is a `ref` part; it is not printed, so there is nothing to cut", s.part)));
        }
        if mesh.is_empty() {
            continue;
        }
        let started = Instant::now();
        let node = &scene.parts[index].node;
        // the same solid cut the same way gives the same pieces: keep them like other geometry
        let mut h = reopenscad_lang::Fnv::new();
        h.bytes(b"split 3");
        h.bytes(&part.key.to_le_bytes());
        for f in &s.at {
            for v in [f.origin, f.x, f.y, f.z] {
                for c in v {
                    h.bytes(&c.to_bits().to_le_bytes());
                }
            }
        }
        h.bytes(&s.pins.to_le_bytes());
        h.bytes(&s.fit.to_bits().to_le_bytes());
        for given in [s.pin_d, s.pin_len] {
            h.bytes(&given.map_or(u64::MAX, f64::to_bits).to_le_bytes());
        }
        h.bytes(&node.fe.to_bits().to_le_bytes());
        h.bytes(&(node.fn_ as u64).to_le_bytes());
        let key = h.finish();
        let mut srcs: Vec<u32> = mesh.src.clone();
        srcs.push(part.src);
        srcs.sort_unstable();
        srcs.dedup();
        let piece_key = |k: usize| key.wrapping_add(1 + k as u128);
        let mut found: Vec<(String, Arc<Mesh>, M4, u32, u32)> = Vec::new();
        let found_notes: Vec<String>;
        let cached = mesher.cache.load_note(key).and_then(|bytes| {
            let text = std::str::from_utf8(&bytes).ok()?;
            let mut out = Vec::new();
            let mut notes = Vec::new();
            for line in text.lines() {
                if let Some(n) = line.strip_prefix("note\t") {
                    notes.push(n.to_string());
                    continue;
                }
                let f: Vec<&str> = line.split('\t').collect();
                if f.len() != 16 || f[0] != "piece" {
                    return None;
                }
                let mut m = xform::IDENTITY;
                for i in 0..12 {
                    m[i / 4][i % 4] = f64::from_bits(u64::from_str_radix(f[4 + i], 16).ok()?);
                }
                let mesh = mesher.cache.load_mesh(piece_key(out.len()), &srcs)?;
                out.push((f[1].to_string(), mesh, m, f[2].parse().ok()?, f[3].parse().ok()?));
            }
            (!out.is_empty()).then_some((out, notes))
        });
        match cached {
            Some((pieces, notes)) => {
                found = pieces;
                found_notes = notes;
            }
            None => {
                let tess = reopenscad_shapes::Tess::new(node.fe, if node.fn_ > 0 { Some(node.fn_) } else { None }).map_err(|e| fail(e.message))?;
                let cuts: Vec<reopenscad_shapes::Frame> = s.at.iter().map(|f| reopenscad_shapes::Frame { origin: f.origin, axes: [f.x, f.y, f.z] }).collect();
                let mut params = reopenscad_shapes::SplitParams::new(s.pins, s.fit);
                if let Some(d) = s.pin_d {
                    params = params.pin_d(d);
                }
                if let Some(l) = s.pin_len {
                    params = params.pin_len(l);
                }
                let made = reopenscad_shapes::split(mesh, &cuts, &params, &tess, part.src).map_err(|e| fail(format!("split of \"{}\": {}", s.part, e.message)))?;
                found_notes = made.notes;
                let mut record = String::new();
                for n in &found_notes {
                    record.push_str(&format!("note\t{}\n", n.replace(['\t', '\n'], " ")));
                }
                for (k, piece) in made.pieces.into_iter().enumerate() {
                    if let Err(e) = piece.mesh.validate() {
                        let (text, at) = super::mesher::mesh_error_text(&e);
                        let mut err = fail(format!("split of \"{}\": piece \"{} {}\" is not a valid solid: {}", s.part, s.part, piece.name, text.lines().next().unwrap_or("")));
                        err.at = at;
                        return Err(err);
                    }
                    let a = best_print_rotation(&piece.mesh, piece.print_rotation.0);
                    let (pegs, holes): (u32, u32) = (piece.cuts.iter().map(|c| c.pegs).sum(), piece.cuts.iter().map(|c| c.holes).sum());
                    record.push_str(&format!("piece\t{}\t{pegs}\t{holes}", piece.name.replace(['\t', '\n'], " ")));
                    for row in &a[..3] {
                        for c in row {
                            record.push_str(&format!("\t{:x}", c.to_bits()));
                        }
                    }
                    record.push('\n');
                    let mesh = Arc::new(piece.mesh);
                    mesher.cache.store_mesh(piece_key(k), &mesh, &srcs);
                    found.push((piece.name, mesh, a, pegs, holes));
                }
                mesher.cache.store_note(key, record.into_bytes());
                mesher.record("split", started.elapsed(), mesh.tris.len());
            }
        }
        if !s.print.is_empty() && s.print.len() != found.len() {
            return Err(fail(format!("split of \"{}\": `print` lists {} but the cut gives {}; give one [x, y, z] per piece, in the order {}", s.part, crate::report::plural(s.print.len(), "rotation"), crate::report::plural(found.len(), "piece"), found.iter().map(|p| format!("{} {}", s.part, p.0)).collect::<Vec<_>>().join(", "))));
        }
        for n in found_notes {
            notes.push((format!("split of \"{}\": {n}", s.part), s.span));
        }
        for (k, (piece_name, piece_mesh, suggested, pegs, holes)) in found.into_iter().enumerate() {
            let name = format!("{} {}", s.part, piece_name);
            let written = s.print.get(k).copied();
            pieces.push(BuiltPiece {
                part: index,
                print_rotation: written.map_or(suggested, xform::rot_euler),
                print: written,
                pegs,
                holes,
                triangles: piece_mesh.tris.len(),
                volume: piece_mesh.volume(),
                bounds: piece_mesh.bounds(),
                mesh: piece_mesh,
                name,
                span: s.span,
            });
        }
    }
    Ok((pieces, notes))
}

/// The print pose of a piece nobody wrote one for: of the cut face down (what the split
/// suggests) and each of the six sides down, the one with the least unsupported area. Poses
/// within 50 mm² of the least count as equal (a peg lying on its side is not worth standing
/// a long piece on end for); among them the lowest wins, then the cut face down.
fn best_print_rotation(mesh: &Mesh, suggested: [[f64; 4]; 3]) -> M4 {
    let suggested: M4 = [suggested[0], suggested[1], suggested[2], [0.0, 0.0, 0.0, 1.0]];
    let mut poses = vec![suggested];
    poses.extend([[0.0, 0.0, 0.0], [180.0, 0.0, 0.0], [90.0, 0.0, 0.0], [-90.0, 0.0, 0.0], [0.0, 90.0, 0.0], [0.0, -90.0, 0.0]].map(xform::rot_euler));
    // (unsupported area, height) of each pose that can be measured
    let scored: Vec<(usize, f64, f64)> = poses
        .iter()
        .enumerate()
        .filter_map(|(k, rot)| {
            let mut posed = xform::transform_mesh(mesh, rot).ok()?;
            let (lo, hi) = posed.bounds()?;
            for v in &mut posed.verts {
                v[2] -= lo[2];
            }
            Some((k, reopenscad_analysis::overhang(&posed, 45.0).ok()?.area, hi[2] - lo[2]))
        })
        .collect();
    let Some(least) = scored.iter().map(|x| x.1).min_by(f64::total_cmp) else { return suggested };
    let near = least + 50.0;
    let lowest = scored.iter().filter(|x| x.1 <= near).map(|x| x.2).fold(f64::INFINITY, f64::min);
    let best = scored.iter().filter(|x| x.1 <= near && x.2 <= lowest + 1e-6).min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    best.map_or(suggested, |x| poses[x.0])
}

/// The shell of a mesh that holds triangle `start`: every triangle reached across shared edges.
fn shell(mesh: &Mesh, start: u32) -> Mesh {
    let mut by_edge: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(mesh.tris.len() * 2);
    for (i, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(i as u32);
        }
    }
    let mut seen = vec![false; mesh.tris.len()];
    let mut out = Mesh { verts: mesh.verts.clone(), tris: Vec::new(), src: Vec::new() };
    let mut todo = vec![start];
    while let Some(i) = todo.pop() {
        if (i as usize) >= seen.len() || std::mem::replace(&mut seen[i as usize], true) {
            continue;
        }
        let t = mesh.tris[i as usize];
        out.tris.push(t);
        out.src.push(mesh.src[i as usize]);
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            todo.extend(by_edge[&(a.min(b), a.max(b))].iter().filter(|j| !seen[**j as usize]));
        }
    }
    out
}

fn build_part(scene: &Scene, mesher: &Mesher, index: usize) -> Result<BuiltPart, BuildError> {
    let part = &scene.parts[index];
    let started = Instant::now();

    // everything joints do to this part, in a fixed order
    let mut uses: Vec<JointUse> = Vec::new();
    for j in &scene.joints {
        for op in &j.ops {
            if op.part != part.name {
                continue;
            }
            let fingerprint = op.node.fingerprint(false);
            for f in &j.at {
                uses.push(JointUse { kind: op.kind, node: &op.node, joint: &j.name, m: f.matrix(), fingerprint });
            }
        }
    }
    uses.sort_by(|a, b| (a.kind == JointOpKind::Cut, a.fingerprint, xform::key(&a.m)).cmp(&(b.kind == JointOpKind::Cut, b.fingerprint, xform::key(&b.m))));

    let own_fp = part.node.fingerprint(false);
    let mut h = Hash128::new();
    h.bytes(b"finished part");
    h.bytes(&own_fp.to_le_bytes());
    let mut srcs = source_list(&part.node);
    for u in &uses {
        h.bytes(&[if u.kind == JointOpKind::Cut { 2 } else { 1 }]);
        h.bytes(&u.fingerprint.to_le_bytes());
        for k in xform::key(&u.m) {
            h.bytes(&k.to_le_bytes());
        }
        srcs.extend(source_list(u.node));
    }
    let key = mesher.salted(if uses.is_empty() { own_fp } else { h.finish() });

    let joint_of = |e: BuildError| -> BuildError {
        let mut e = e;
        if e.joint.is_none() {
            let ids: Vec<u32> = e.related.iter().flat_map(|r| r.1.iter().copied()).chain([e.src]).filter(|i| *i != 0).collect();
            e.joint = uses.iter().find(|u| contains_src(u.node, &ids)).map(|u| u.joint.to_string());
        }
        e
    };

    let finish = || -> Result<Geo, BuildError> {
        let own = mesher.build(&part.node)?;
        if uses.is_empty() {
            return Ok(own);
        }
        let nodes: Vec<&Node> = uses.iter().map(|u| u.node).collect();
        let built: Vec<Result<Geo, BuildError>> = mesher.pool.map(&nodes, |n| mesher.build(n));
        let mut adds = vec![own];
        let mut cuts = Vec::new();
        for (u, g) in uses.iter().zip(built) {
            let g = g.map_err(|mut e| {
                e.joint = Some(u.joint.to_string());
                e
            })?;
            let placed = transform_geo(&g, &u.m).map_err(|m| {
                let mut e = BuildError::new(u.node.src, format!("joint \"{}\": {m}", u.joint));
                e.joint = Some(u.joint.to_string());
                e
            })?;
            match u.kind {
                JointOpKind::Add => adds.push(placed),
                JointOpKind::Cut => cuts.push(placed),
            }
        }
        let t = Instant::now();
        let out = match part.node.dim {
            Dim::D3 => {
                let mut meshes = Vec::with_capacity(adds.len());
                for (i, a) in adds.iter().enumerate() {
                    match a {
                        Geo::D3(s) if s.halves.is_empty() => meshes.push(s.mesh.clone()),
                        Geo::D3(s) => {
                            let what = if i == 0 { "a part" } else { "add()" };
                            return Err(BuildError::new(s.halves[0].src, format!("half() is everything below a plane, so it can only be cut away; it cannot be {what}")));
                        }
                        Geo::D2(_) => return Err(BuildError::new(part.src, "a joint mixes 2D and 3D shapes")),
                    }
                }
                let base = mesher.union_meshes(meshes).map_err(|e| super::mesher::bool_error(&e, part.src))?;
                Geo::D3(super::mesher::Solid { mesh: mesher.subtract(part.src, base, &cuts)?, halves: Arc::new(Vec::new()) })
            }
            Dim::D2 => {
                let shapes = |list: &[Geo]| -> Result<Vec<Arc<Shape2D>>, BuildError> {
                    list.iter()
                        .map(|g| match g {
                            Geo::D2(s) => Ok(s.clone()),
                            Geo::D3(_) => Err(BuildError::new(part.src, "a joint mixes 2D and 3D shapes")),
                        })
                        .collect()
                };
                let e2 = |e: reopenscad_shapes::ShapeError| BuildError::new(part.src, format!("joints of part \"{}\": {}", part.name, e.message));
                let (a, c) = (shapes(&adds)?, shapes(&cuts)?);
                let base = reopenscad_shapes::union_all(&a.iter().map(|s| &**s).collect::<Vec<_>>()).map_err(e2)?;
                let cut = reopenscad_shapes::union_all(&c.iter().map(|s| &**s).collect::<Vec<_>>()).map_err(e2)?;
                Geo::flat(reopenscad_shapes::difference(&base, &cut).map_err(e2)?)
            }
        };
        mesher.record("joints", t.elapsed(), out.mesh().map_or(0, |m| m.tris.len()));
        Ok(out)
    };
    let geo = if uses.is_empty() { finish() } else { mesher.cache.get_or_build(key, &srcs, finish) }.map_err(joint_of)?;

    let geo = match geo {
        Geo::D2(s) => PartGeo::Flat(s),
        Geo::D3(s) => {
            if let Some(h) = s.halves.first() {
                return Err(BuildError::new(h.src, "half() is everything below a plane, so it can only be cut away with difference() or intersected with a solid"));
            }
            PartGeo::Solid(s.mesh)
        }
    };
    let (triangles, volume, area, bounds) = match &geo {
        PartGeo::Solid(m) => {
            let t = Instant::now();
            let scan = crate::host_scan::is_scan_node(&part.node);
            if scan {
                (m.tris.len(), 0.0, m.area(), m.bounds())
            } else if let Err(e) = m.validate() {
                let (first, at) = super::mesher::mesh_error_text(&e);
                let first = first.lines().next().unwrap_or("").to_string();
                let mut err = BuildError::new(part.src, format!("part \"{}\" is not a valid solid: {first}", part.name));
                err.at = at;
                if let reopenscad_geom::MeshError::OpenEdges { edges, .. } = &e {
                    err.at = edges.first().map(|e| e.from);
                    err.related = vec![("near".to_string(), edges.iter().map(|e| e.src).collect())];
                }
                return Err(err.at_span(part.span));
            }
            else {
                mesher.record("validate", t.elapsed(), m.tris.len());
                (m.tris.len(), m.volume(), m.area(), m.bounds())
            }
        }
        PartGeo::Flat(s) => (0, 0.0, s.area(), s.bounds().map(|b| ([b[0][0], b[0][1], 0.0], [b[1][0], b[1][1], 0.0]))),
    };
    // a speck beside the real solid is a mistake of the build, not a second body to print
    let mut bodies = Vec::new();
    if let (PartGeo::Solid(m), false) = (&geo, crate::host_scan::is_scan_node(&part.node)) {
        let t = Instant::now();
        bodies = reopenscad_analysis::bodies(m).unwrap_or_default();
        mesher.record("bodies", t.elapsed(), m.tris.len());
        if let Some(speck) = bodies.iter().skip(1).find(|b| b.volume < 1e-9 * volume) {
            let at = [0, 1, 2].map(|k| (speck.bounds.0[k] + speck.bounds.1[k]) / 2.0);
            let mut err = BuildError::new(part.src, format!("part \"{}\" has a loose speck of {} mm³ beside its solid, at {}: a sliver left where faces of two shapes nearly coincide. Nothing is written from such a part. The design may be right and the build at fault: look at the shapes that meet there", part.name, crate::report::amount(speck.volume), crate::report::point(at)));
            err.at = Some(at);
            return Err(err.at_span(part.span));
        }
    }
    if bounds.is_none() && !mesher.skip_unimplemented {
        return Err(BuildError::new(part.src, format!("part \"{}\" has no geometry: everything was cut away, or nothing was put in it", part.name)).at_span(part.span));
    }
    Ok(BuiltPart {
        name: part.name.clone(),
        reference: part.reference,
        scan: crate::host_scan::is_scan_node(&part.node),
        implicit: part.implicit,
        print: part.print,
        color: part_color(&part.node),
        geo,
        src: part.src,
        span: part.span,
        key,
        triangles,
        volume,
        area,
        bounds,
        build_time: started.elapsed(),
        piece_of: None,
        print_rotation: None,
        bodies: Arc::new(bodies),
    })
}

impl Built {
    /// The design as measurements and `--part` see it: its parts, then every piece of a split
    /// part as a part of its own (`Body 1`), so that a piece can be named wherever a part can.
    /// The first `self.parts.len()` entries are the parts themselves, with the same indexes.
    pub fn measured(&self) -> &Built {
        self.view.as_deref().unwrap_or(self)
    }

    /// Why a part, or the part a piece was cut from, is still as written although a
    /// `lighten()` should have changed it. Nothing measured on it is about the design.
    pub fn pending(&self, name: &str) -> Option<String> {
        self.lightened.iter().find(|l| l.part == name || self.pieces.iter().any(|p| p.name == name && self.parts[p.part].name == l.part)).and_then(|l| l.pending())
    }

    /// The names a person gave, with every assembly replaced by its parts.
    pub fn with_members(&self, names: &[String]) -> Vec<String> {
        reopenscad_lang::ir::with_members(&self.assemblies, names)
    }
    /// What to say when a measurement of one part is given another name.
    pub fn no_such_part(&self, name: &str) -> String {
        match reopenscad_lang::ir::members(&self.assemblies, name) {
            Some(all) => format!("\"{name}\" is an assembly, and this measures one part; name one of {}", all.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(", ")),
            None => format!("there is no part \"{name}\"{}", reopenscad_lang::diag::did_you_mean(name, self.parts.iter().map(|p| p.name.as_str()))),
        }
    }
    pub fn part_index(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.name == name)
    }
    pub fn state_index(&self, name: &str) -> Option<usize> {
        let name = if name.is_empty() { "assembled" } else { name };
        self.states.iter().position(|s| s.name == name)
    }
    pub fn pose(&self, part: usize, state: usize) -> Pose {
        self.states[state].poses[part]
    }

    /// A part's mesh moved by a matrix. The result is kept, so each pose is computed once.
    pub fn moved(&self, part: usize, m: &M4) -> Option<Arc<Mesh>> {
        let mesh = self.parts[part].mesh()?;
        if xform::is_identity(m) {
            return Some(mesh.clone());
        }
        let key = (part, xform::key(m));
        if let Some(hit) = self.posed.lock().unwrap().get(&key) {
            return Some(hit.clone());
        }
        let moved = Arc::new(xform::transform_mesh(mesh, m).ok()?);
        self.posed.lock().unwrap().insert(key, moved.clone());
        Some(moved)
    }

    /// A part's mesh where a state puts it. `None` for a 2D part.
    pub fn mesh_in_state(&self, part: usize, state: usize) -> Option<Arc<Mesh>> {
        self.moved(part, &self.pose(part, state).m)
    }

    /// The matrix that puts a part in print pose: its `print=` rotation, then down onto the bed.
    pub fn print_matrix(&self, part: usize) -> M4 {
        let p = &self.parts[part];
        let rot = p.print_rotation.unwrap_or_else(|| p.print.map_or(xform::IDENTITY, xform::rot_euler));
        let Some(mesh) = p.mesh() else { return rot };
        let mut low = f64::INFINITY;
        for v in &mesh.verts {
            low = low.min(xform::apply(&rot, *v)[2]);
        }
        if !low.is_finite() {
            return rot;
        }
        xform::mul(&xform::translation([0.0, 0.0, -low]), &rot)
    }

    /// Everything that is printed on its own: each solid part that is not a `ref` or a scan,
    /// or its pieces if it was split.
    /// The parts that are more than one separate solid, with the volume of each body,
    /// largest first. Such a part builds and passes, but prints as loose pieces.
    pub fn separate_bodies(&self) -> Vec<(usize, Vec<f64>)> {
        self.parts.iter().enumerate().filter(|(_, p)| !p.scan && p.bodies.len() > 1).map(|(i, p)| (i, p.bodies.iter().map(|b| b.volume).collect())).collect()
    }

    /// One line per part that is several separate bodies, saying how near they come.
    pub fn body_notes(&self) -> Vec<(String, Span)> {
        self.separate_bodies()
            .into_iter()
            .map(|(i, volumes)| {
                let mut shown: Vec<String> = volumes.iter().take(4).map(|v| crate::report::amount(*v)).collect();
                if volumes.len() > 4 {
                    shown.push(format!("… {} more", volumes.len() - 4));
                }
                let mut text = format!("part \"{}\" is {} separate bodies ({} mm³)", self.parts[i].name, volumes.len(), shown.join(", "));
                // how near the first few come to each other: bodies that touch were meant to be one
                let part = &self.parts[i];
                if let Some(mesh) = part.mesh() {
                    let shells: Vec<reopenscad_analysis::MeshIndex> = part.bodies.iter().take(4).map(|b| reopenscad_analysis::MeshIndex::new(&shell(mesh, b.tri))).collect();
                    let mut near = Vec::new();
                    for k in 1..shells.len() {
                        let best = (0..shells.len()).filter(|j| *j != k).filter_map(|j| reopenscad_analysis::gap(&shells[k], &shells[j]).ok().map(|g| (j, g))).min_by(|a, b| a.1.distance.total_cmp(&b.1.distance));
                        if let Some((j, g)) = best {
                            let touch = if g.distance < 1e-6 { " (they touch but share no face: overlap them to make one solid)" } else { "" };
                            near.push(format!("body {} is {} mm from body {} at {}{touch}", k + 1, crate::report::amount(g.distance), j + 1, crate::report::point(g.point_a)));
                        }
                    }
                    if !near.is_empty() {
                        text.push_str(&format!("; {}", near.join("; ")));
                    }
                }
                (text, part.span)
            })
            .collect()
    }

    /// What is printed: every part or its pieces, without the alternatives (`hidden=true`).
    pub fn print_units(&self) -> Vec<PrintUnit> {
        self.print_units_with(&[])
    }

    /// The same, and the alternatives whose name, or the name of a piece, is in `named`.
    pub fn print_units_with(&self, named: &[String]) -> Vec<PrintUnit> {
        let mut units = self.all_units();
        units.retain(|u| !self.states[0].poses[u.part].hidden || named.contains(&u.name) || named.contains(&self.parts[u.part].name));
        units
    }

    fn all_units(&self) -> Vec<PrintUnit> {
        let mut out = Vec::new();
        for (i, p) in self.parts.iter().enumerate() {
            if p.reference || p.scan || p.mesh().is_none() {
                continue;
            }
            let pieces: Vec<usize> = (0..self.pieces.len()).filter(|k| self.pieces[*k].part == i).collect();
            if pieces.is_empty() {
                out.push(PrintUnit { name: p.name.clone(), part: i, piece: None });
            }
            for k in pieces {
                out.push(PrintUnit { name: self.pieces[k].name.clone(), part: i, piece: Some(k) });
            }
        }
        out
    }

    /// The pieces of a part, if it was split.
    pub fn pieces_of(&self, part: usize) -> Vec<&BuiltPiece> {
        self.pieces.iter().filter(|p| p.part == part).collect()
    }

    /// The matrix that puts a part or a piece in print pose, resting on z = 0.
    pub fn unit_print_matrix(&self, unit: &PrintUnit) -> M4 {
        let Some(k) = unit.piece else { return self.print_matrix(unit.part) };
        let piece = &self.pieces[k];
        let rot = piece.print_rotation;
        let low = piece.mesh.verts.iter().map(|v| xform::apply(&rot, *v)[2]).fold(f64::INFINITY, f64::min);
        if !low.is_finite() {
            return rot;
        }
        xform::mul(&xform::translation([0.0, 0.0, -low]), &rot)
    }

    /// A part or a piece in print pose, resting on z = 0.
    pub fn unit_print_mesh(&self, unit: &PrintUnit) -> Option<Mesh> {
        let Some(k) = unit.piece else { return self.print_mesh(unit.part) };
        let mut out = xform::transform_mesh(&self.pieces[k].mesh, &self.unit_print_matrix(unit)).ok()?;
        let low = out.verts.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
        if low.is_finite() && low != 0.0 {
            for v in &mut out.verts {
                v[2] -= low;
            }
        }
        Some(out)
    }

    /// A part's mesh in print pose, resting on z = 0.
    pub fn print_mesh(&self, part: usize) -> Option<Mesh> {
        let mesh = self.parts[part].mesh()?;
        let m = self.print_matrix(part);
        let mut out = xform::transform_mesh(mesh, &m).ok()?;
        // sit exactly on the bed
        let low = out.verts.iter().map(|v| v[2]).fold(f64::INFINITY, f64::min);
        if low.is_finite() && low != 0.0 {
            for v in &mut out.verts {
                v[2] -= low;
            }
        }
        Some(out)
    }
}
