//! Node tree to geometry: 2D nodes become a `Shape2D`, 3D nodes a `Mesh`.
//!
//! A group is the union of its children. Every boolean result comes validated from the
//! geometry kernel; a failure names both operands. Operations the engine does not have yet
//! stop the build with "not implemented yet".

use super::cache::{source_list, Cache};
use super::error::BuildError;
use super::par::Pool;
use super::xform::{self, M4};
use reopenscad_geom::{boolean, BoolError, BoolErrorKind, Mesh, MeshError, Op};
use reopenscad_lang::{Dim, Node, Value};
use reopenscad_shapes as sh;
use reopenscad_shapes::{Shape2D, Tess};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A cutting plane from `half()`: everything on the far side of `normal` is solid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub origin: [f64; 3],
    /// Unit vector pointing out of the half-space.
    pub normal: [f64; 3],
    pub src: u32,
}

/// A 3D result: a closed mesh, united with any half-spaces that have not met a solid yet.
#[derive(Clone, Debug)]
pub struct Solid {
    pub mesh: Arc<Mesh>,
    pub halves: Arc<Vec<Plane>>,
}

#[derive(Clone, Debug)]
pub enum Geo {
    D2(Arc<Shape2D>),
    D3(Solid),
}

impl Geo {
    pub fn solid(mesh: Mesh) -> Geo {
        Geo::D3(Solid { mesh: Arc::new(mesh), halves: Arc::new(Vec::new()) })
    }
    pub fn flat(shape: Shape2D) -> Geo {
        Geo::D2(Arc::new(shape))
    }
    pub fn empty(dim: Dim) -> Geo {
        match dim {
            Dim::D2 => Geo::flat(Shape2D::default()),
            Dim::D3 => Geo::solid(Mesh::new()),
        }
    }
    pub fn mesh(&self) -> Option<&Arc<Mesh>> {
        match self {
            Geo::D3(s) => Some(&s.mesh),
            Geo::D2(_) => None,
        }
    }
    pub fn is_empty(&self) -> bool {
        match self {
            Geo::D2(s) => s.is_empty(),
            Geo::D3(s) => s.mesh.is_empty() && s.halves.is_empty(),
        }
    }
}

/// Time and counts for one kind of operation. `time` leaves the children out.
#[derive(Clone, Copy, Debug, Default)]
pub struct OpStats {
    pub count: usize,
    pub time: Duration,
    /// The slowest single run.
    pub slowest: Duration,
    /// Triangles (3D) or points (2D) produced.
    pub size: usize,
}

pub struct Mesher<'a> {
    pub cache: &'a Cache,
    pub pool: &'a Pool,
    pub cancel: &'a AtomicBool,
    stats: Mutex<BTreeMap<&'static str, OpStats>>,
    /// Developer aid: build what exists and collect what does not, instead of stopping.
    pub skip_unimplemented: bool,
    /// Developer aid: validate the result of every node, to find the one that breaks a solid.
    pub validate_all: bool,
    skipped: Mutex<BTreeMap<&'static str, (usize, u32)>>,
    /// The bytes of every imported file, by path, read once per build.
    pub imports: Mutex<BTreeMap<String, Arc<Vec<u8>>>>,
    /// Mixed into every cache key: a hash of the imported files, 0 when there are none.
    /// (A node's fingerprint holds the path of an import, not what the file contains.)
    pub import_salt: std::sync::atomic::AtomicU64,
}

/// Operations without a mesher yet.
pub const UNIMPLEMENTED: &[&str] = &[];

/// The fonts of this machine. Listing the system's font folders is slow, so it happens once.
/// A lang outline in the form shapes takes: the points, and which of them came from which corner.
fn resolved(o: &reopenscad_lang::Outline) -> sh::ResolvedOutline {
    sh::ResolvedOutline {
        points: o.points.clone(),
        closed: o.closed,
        anchors: o.items.iter().enumerate().map(|(i, it)| sh::Anchor { item: i, start: it.start as usize, end: (it.start + it.count) as usize, at: it.at }).collect(),
    }
}

/// The sections of a `loft` node: `[z, outline]` or `[frame, outline]`, outlines or plain point lists.
fn loft_sections(n: &Node) -> Result<Vec<sh::LoftSection>, BuildError> {
    let bad = |i: usize| BuildError::new(n.src, format!("loft: section {i} must be `[z, outline]` or `[frame, outline]`"));
    let list = n.args.get("sections").and_then(|s| s.elements()).unwrap_or_default();
    let mut out = Vec::with_capacity(list.len());
    for (i, s) in list.iter().enumerate() {
        let (place, outline) = match (s.get(0), s.get(1)) {
            (Some(a), Some(b)) => (a, b),
            _ => return Err(bad(i)),
        };
        let ring = match &outline {
            Value::Outline(o) => sh::LoftRing::Outline(resolved(o)),
            v => sh::LoftRing::Points(v.as_points2().ok_or_else(|| bad(i))?),
        };
        out.push(match (place.as_num(), place.as_frame()) {
            (Some(z), _) => sh::LoftSection::at_z(z, ring),
            (None, Some(f)) => sh::LoftSection::at_frame(sh::Frame { origin: f.origin, axes: [f.x, f.y, f.z] }, ring),
            _ => return Err(bad(i)),
        });
    }
    Ok(out)
}

/// Fails the build, naming the place, if the surface passes through itself.
fn no_self_intersection(mesh: &Mesh, n: &Node, what: &str) -> Result<(), BuildError> {
    let Some(&(t, u)) = sh::self_intersections_up_to(mesh, 1).first() else {
        return Ok(());
    };
    let centre = |t: u32| {
        let tri = mesh.tris[t as usize];
        let mut c = [0.0; 3];
        for v in tri {
            let p = mesh.verts[v as usize];
            for k in 0..3 {
                c[k] += p[k] / 3.0;
            }
        }
        c
    };
    let (a, b) = (centre(t), centre(u));
    let mut err = BuildError::new(n.src, format!("{what}: the faces at {} and {} cross", crate::report::point(a), crate::report::point(b)));
    err.at = Some(a);
    Err(err)
}

pub fn fonts() -> &'static sh::Fonts {
    static FONTS: std::sync::OnceLock<sh::Fonts> = std::sync::OnceLock::new();
    FONTS.get_or_init(sh::Fonts::new)
}

/// The arguments of `text()` and `textmetrics()` as the shapes crate takes them.
pub fn text_params(a: &reopenscad_lang::Args) -> Result<sh::TextParams, String> {
    let e = |e: sh::ShapeError| e.message;
    Ok(sh::TextParams {
        text: a.str("text").unwrap_or("").to_string(),
        size: a.num("size").unwrap_or(10.0),
        font: a.str("font").map(|s| s.to_string()),
        halign: sh::HAlign::parse(a.str("halign").unwrap_or("left")).map_err(e)?,
        valign: sh::VAlign::parse(a.str("valign").unwrap_or("baseline")).map_err(e)?,
        spacing: a.num("spacing").unwrap_or(1.0),
        direction: sh::Direction::parse(a.str("direction").unwrap_or("ltr")).map_err(e)?,
    })
}

fn is_transform(op: &str) -> bool {
    matches!(op, "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "attach" | "place" | "color")
}

fn bounds_overlap(a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])) -> bool {
    // Solids a hair apart are meant to touch: the kernel welds them, so they must reach it.
    reopenscad_geom::bounds_near(a, b)
}

pub fn mesh_error_text(e: &MeshError) -> (String, Option<[f64; 3]>) {
    match e {
        MeshError::OpenEdges { edges, total } => {
            let at = edges.first().map(|e| e.from);
            (format!("it is not closed ({total} open or doubled edge{})", if *total == 1 { "" } else { "s" }), at)
        }
        MeshError::Degenerate { first, total } => (format!("{total} of its triangles have zero area"), first.first().map(|f| f.2[0])),
        MeshError::InsideOut { volume } => (format!("it is inside-out (volume {})", fmt(*volume)), None),
        MeshError::NonFinite { at, .. } => ("it has a coordinate that is not a finite number".to_string(), Some(*at).filter(|p| p.iter().all(|c| c.is_finite()))),
        other => (other.to_string(), None),
    }
}

fn fmt(n: f64) -> String {
    reopenscad_lang::fmt_num(n)
}

/// A failed boolean as a build error that names both operands.
pub fn bool_error(e: &BoolError, src: u32) -> BuildError {
    let (what, at) = match &e.kind {
        BoolErrorKind::InvalidOperand { operand, error } => {
            let (t, at) = mesh_error_text(error);
            (format!("the {} operand is not a valid solid: {t}", if *operand == 0 { "first" } else { "second" }), at)
        }
        BoolErrorKind::Inconsistent(m) => (format!("the two surfaces could not be combined: {m}"), None),
        BoolErrorKind::InvalidResult(error) => {
            let (t, at) = mesh_error_text(error);
            (format!("the result is not a valid solid: {t}"), at)
        }
        BoolErrorKind::ImplausibleVolume { a, b, result } => (format!("the result has an implausible volume of {} mm³ (operands: {} and {} mm³)", fmt(*result), fmt(*a), fmt(*b)), None),
    };
    let mut err = BuildError::new(src, format!("{} failed: {what}", e.op.name()));
    err.at = at;
    err.related = vec![("first operand".to_string(), e.a_sources.clone()), ("second operand".to_string(), e.b_sources.clone())];
    err
}

/// Append `b` to `a`. Both must be closed and must not intersect.
fn append(a: &mut Mesh, b: &Mesh) {
    let off = a.verts.len() as u32;
    a.verts.extend_from_slice(&b.verts);
    a.tris.extend(b.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    a.src.extend_from_slice(&b.src);
}

impl<'a> Mesher<'a> {
    pub fn new(cache: &'a Cache, pool: &'a Pool, cancel: &'a AtomicBool) -> Mesher<'a> {
        Mesher { cache, pool, cancel, stats: Mutex::new(BTreeMap::new()), skip_unimplemented: false, validate_all: false, skipped: Mutex::new(BTreeMap::new()), imports: Mutex::new(BTreeMap::new()), import_salt: std::sync::atomic::AtomicU64::new(0) }
    }

    pub fn stats(&self) -> Vec<(&'static str, OpStats)> {
        self.stats.lock().unwrap().iter().map(|(k, v)| (*k, *v)).collect()
    }

    /// Operations that were skipped (only with `skip_unimplemented`): name, uses, first source.
    pub fn skipped(&self) -> Vec<(&'static str, usize, u32)> {
        self.skipped.lock().unwrap().iter().map(|(k, v)| (*k, v.0, v.1)).collect()
    }

    pub fn record(&self, op: &'static str, time: Duration, size: usize) {
        let mut s = self.stats.lock().unwrap();
        let e = s.entry(op).or_default();
        e.count += 1;
        e.time += time;
        e.slowest = e.slowest.max(time);
        e.size += size;
    }

    /// A cache key that also depends on what the imported files hold.
    pub fn salted(&self, key: u128) -> u128 {
        let salt = self.import_salt.load(Ordering::Relaxed) as u128;
        key ^ (salt << 64) ^ salt.rotate_left(17)
    }

    /// Read every file the given trees import, once, and fold their contents into the cache keys.
    pub fn load_imports<'n>(&self, roots: impl Iterator<Item = &'n Node>) -> Result<(), BuildError> {
        let mut files = self.imports.lock().unwrap();
        let mut failed: Option<BuildError> = None;
        for root in roots {
            root.walk(&mut |n| {
                if n.op != "import" || failed.is_some() {
                    return;
                }
                let path = n.args.str("path").or(n.args.str("file")).unwrap_or("").to_string();
                if files.contains_key(&path) {
                    return;
                }
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        files.insert(path, Arc::new(bytes));
                    }
                    Err(e) => failed = Some(BuildError::new(n.src, format!("import: cannot read \"{}\" ({path}): {}", n.args.str("file").unwrap_or(""), e.kind()))),
                }
            });
        }
        if let Some(e) = failed {
            return Err(e);
        }
        if !files.is_empty() {
            let mut h: u64 = 0xcbf29ce484222325;
            let mut eat = |bytes: &[u8]| {
                for chunk in bytes.chunks(8) {
                    let mut w = [0u8; 8];
                    w[..chunk.len()].copy_from_slice(chunk);
                    h = (h ^ u64::from_le_bytes(w)).wrapping_mul(0x100000001b3).rotate_left(29);
                }
                h = (h ^ bytes.len() as u64).wrapping_mul(0x9E3779B97F4A7C15);
            };
            for (path, bytes) in files.iter() {
                eat(path.as_bytes());
                eat(bytes);
            }
            self.import_salt.store(h | 1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Build one node tree.
    pub fn build(&self, n: &Node) -> Result<Geo, BuildError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(BuildError::new(n.src, "stopped"));
        }
        let worth_caching = match n.op {
            // a scan is kept by its own cache, keyed by what the file holds
            _ if crate::host_scan::is_scan_node(n) => false,
            "polyhedron" | "text" | "import" => true,
            op if is_transform(op) || op == "group" => n.children.len() > 1 || n.matrices().len() > 1,
            _ => !n.children.is_empty(),
        };
        if !worth_caching {
            return self.build_uncached(n);
        }
        let key = self.salted(n.fingerprint(false));
        self.cache.get_or_build(key, &source_list(n), || self.build_uncached(n))
    }

    pub fn build_all(&self, nodes: &[Node]) -> Result<Vec<Geo>, BuildError> {
        let heavy = nodes.len() > 1 && nodes.iter().map(|n| n.count()).sum::<usize>() >= 12;
        let results = if heavy { self.pool.map(nodes, |n| self.build(n)) } else { nodes.iter().map(|n| self.build(n)).collect() };
        let mut out = Vec::with_capacity(results.len());
        for r in results {
            match r {
                Ok(g) => out.push(g),
                Err(e) => {
                    self.cancel_siblings();
                    return Err(e);
                }
            }
        }
        Ok(out)
    }

    fn cancel_siblings(&self) {
        // An error stops the whole build; nothing else needs to finish.
    }

    fn build_uncached(&self, n: &Node) -> Result<Geo, BuildError> {
        if n.op == "show" {
            // a scan: shown and measured, never a solid
            return crate::host_scan::show(n).map(|m| Geo::D3(Solid { mesh: m, halves: Arc::new(Vec::new()) })).map_err(|e| BuildError::new(n.src, e));
        }
        if UNIMPLEMENTED.contains(&n.op) {
            if self.skip_unimplemented {
                let mut s = self.skipped.lock().unwrap();
                let e = s.entry(n.op).or_insert((0, n.src));
                e.0 += 1;
                return Ok(Geo::empty(n.dim));
            }
            return Err(BuildError::unimplemented(n.src, n.op));
        }
        let t0 = Instant::now();
        let (geo, t) = if n.op == "shell" {
            let open = sh::ShellOpen::parse(n.args.str("open").unwrap_or("top")).map_err(|e| BuildError::new(n.src, format!("shell: {}", e.message)))?;
            let wall = n.args.num("wall").unwrap_or(0.0);
            match n.children.as_slice() {
                [only] => (self.shell(n, only, wall, open)?, t0),
                _ => return Err(BuildError::new(n.src, "shell() hollows one linear_extrude or loft; hollowing anything else isn't reliable")),
            }
        } else {
            let kids = self.build_all(&n.children)?;
            let t = Instant::now();
            (self.apply(n, kids)?, t)
        };
        let size = match &geo {
            Geo::D2(s) => s.point_count(),
            Geo::D3(s) => s.mesh.tris.len(),
        };
        self.record(n.op, t.elapsed(), size);
        if self.validate_all {
            if let Geo::D3(s) = &geo {
                if let Err(e) = s.mesh.validate() {
                    let (text, at) = mesh_error_text(&e);
                    let mut err = BuildError::new(n.src, format!("{} made a solid that is not valid: {text}", n.op));
                    err.at = at;
                    return Err(err);
                }
            }
        }
        Ok(geo)
    }

    fn tess(&self, n: &Node) -> Result<Tess, BuildError> {
        Tess::new(n.fe, if n.fn_ > 0 { Some(n.fn_) } else { None }).map_err(|e| BuildError::new(n.src, e.message))
    }

    fn apply(&self, n: &Node, kids: Vec<Geo>) -> Result<Geo, BuildError> {
        let shape_err = |e: sh::ShapeError| BuildError::new(n.src, format!("{}: {}", n.op, e.message));
        let a = &n.args;
        let num = |k: &str| a.num(k).unwrap_or(0.0);
        Ok(match n.op {
            "group" | "union" | "color" => self.union(n, kids)?,
            "difference" => self.difference(n, kids)?,
            "intersection" => self.intersection(n, kids)?,
            "hull" => match n.dim {
                Dim::D2 => {
                    let shapes = self.shapes(n, &kids)?;
                    let refs: Vec<&Shape2D> = shapes.iter().map(|s| &**s).collect();
                    Geo::flat(sh::hull2d(&refs).map_err(shape_err)?)
                }
                Dim::D3 => {
                    let meshes = self.meshes(n, &kids)?;
                    let refs: Vec<&Mesh> = meshes.iter().map(|m| &**m).filter(|m| !m.is_empty()).collect();
                    if refs.is_empty() {
                        Geo::empty(Dim::D3)
                    } else {
                        Geo::solid(sh::hull3d(&refs, n.src).map_err(shape_err)?)
                    }
                }
            },
            "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "attach" | "place" => {
                let ms = n.matrices();
                if ms.is_empty() {
                    return Err(BuildError::new(n.src, format!("{}: the arguments give no transform", n.op)));
                }
                let child = self.union(n, kids)?;
                let mut placed = Vec::with_capacity(ms.len());
                for m in &ms {
                    placed.push(transform_geo(&child, m).map_err(|e| BuildError::new(n.src, format!("{}: {e}", n.op)))?);
                }
                if placed.len() == 1 {
                    placed.pop().unwrap()
                } else {
                    self.union(n, placed)?
                }
            }
            // ---- 2D ----
            "square" => {
                let corners = |k: &str| -> [f64; 4] {
                    match a.get(k) {
                        Some(Value::Num(v)) => [*v; 4],
                        Some(Value::Nums(v)) if v.len() == 4 => [v[0], v[1], v[2], v[3]],
                        _ => [0.0; 4],
                    }
                };
                let p = sh::SquareParams { size: a.vec2("size").unwrap_or([1.0, 1.0]), r: corners("r"), chamfer: corners("chamfer"), center: a.bool("center") };
                Geo::flat(sh::square(&p, &self.tess(n)?).map_err(shape_err)?)
            }
            "circle" => Geo::flat(sh::circle(num("r"), &self.tess(n)?).map_err(shape_err)?),
            "ellipse" => Geo::flat(sh::ellipse(a.vec2("r").unwrap_or([1.0, 1.0]), &self.tess(n)?).map_err(shape_err)?),
            "sector" => Geo::flat(sh::sector(&sh::SectorParams { r: num("r"), start: num("start"), angle: num("angle") }, &self.tess(n)?).map_err(shape_err)?),
            "ngon" => {
                let size = match (a.num("d"), a.num("flats")) {
                    (Some(d), _) => sh::NgonSize::Diameter(d),
                    (None, Some(f)) => sh::NgonSize::Flats(f),
                    _ => return Err(BuildError::new(n.src, "ngon: needs `d=` or `flats=`")),
                };
                let count = num("n") as u32;
                let shape = sh::ngon(count, size).map_err(shape_err)?;
                match a.num("r") {
                    Some(r) if r > 0.0 => {
                        let pts = &shape.contours()[0];
                        let rounded = sh::treat_corners(pts, &vec![sh::Corner::Round(r); pts.len()], &self.tess(n)?).map_err(shape_err)?;
                        Geo::flat(Shape2D::new(vec![rounded]).map_err(shape_err)?)
                    }
                    _ => Geo::flat(shape),
                }
            }
            "slot" => Geo::flat(sh::slot(a.vec2("from").unwrap_or([0.0; 2]), a.vec2("to").unwrap_or([0.0; 2]), num("d"), &self.tess(n)?).map_err(shape_err)?),
            "polygon" | "band" => {
                let key = if n.op == "polygon" { "points" } else { "outline" };
                let pts = a.get(key).and_then(|v| v.as_points2()).unwrap_or_default();
                let paths: Option<Vec<Vec<usize>>> = a.get("paths").map(index_lists).filter(|p| !p.is_empty());
                let shape = sh::polygon(&pts, paths.as_deref()).map_err(shape_err)?;
                if n.op == "polygon" {
                    Geo::flat(shape)
                } else {
                    Geo::flat(sh::band(&shape, num("a"), num("b"), &self.tess(n)?).map_err(shape_err)?)
                }
            }
            "import" => {
                let path = a.str("path").or(a.str("file")).unwrap_or("");
                let name = a.str("file").unwrap_or(path);
                let held = self.imports.lock().unwrap().get(path).cloned();
                let bytes = match held {
                    Some(b) => b,
                    None => Arc::new(std::fs::read(path).map_err(|e| BuildError::new(n.src, format!("import: cannot read \"{name}\" ({path}): {}", e.kind())))?),
                };
                let fail = |e: crate::import::ImportError| {
                    let mut err = BuildError::new(n.src, e.message);
                    err.at = e.at;
                    err
                };
                match n.dim {
                    Dim::D3 => {
                        let mesh = crate::import::solid(&bytes, name, n.src).map_err(fail)?;
                        no_self_intersection(&mesh, n, &format!("import: the surface of \"{name}\" passes through itself, so it is not a solid; repair the file first"))?;
                        Geo::solid(mesh)
                    }
                    Dim::D2 => Geo::flat(crate::import::flat(&bytes, name, n.fe).map_err(fail)?),
                }
            }
            "text" => {
                let p = text_params(a).map_err(|m| BuildError::new(n.src, m))?;
                Geo::flat(sh::text(&p, fonts(), &self.tess(n)?).map_err(|e| BuildError::new(n.src, e.message))?)
            }
            "projection" => {
                let meshes = self.meshes(n, &kids)?;
                let solid = self.union_meshes(meshes).map_err(|e| bool_error(&e, n.src))?;
                if solid.is_empty() {
                    return Ok(Geo::empty(Dim::D2));
                }
                Geo::flat(sh::projection(&solid, a.bool("cut")).map_err(shape_err)?)
            }
            "minkowski" => match n.dim {
                Dim::D2 => {
                    let shapes = self.shapes(n, &kids)?;
                    let mut acc = (*shapes[0]).clone();
                    for s in &shapes[1..] {
                        acc = sh::minkowski2d(&acc, s).map_err(shape_err)?;
                    }
                    Geo::flat(acc)
                }
                Dim::D3 => {
                    let meshes = self.meshes(n, &kids)?;
                    let mut acc = (*meshes[0]).clone();
                    for m in &meshes[1..] {
                        acc = sh::minkowski3d(&acc, m, n.src).map_err(shape_err)?;
                    }
                    Geo::solid(acc)
                }
            },
            "thread" => {
                // `fit` is absent when not written: the thread's own default applies
                let mut p = sh::ThreadParams::new(num("d"), num("pitch"), num("h")).internal(a.bool("internal")).left(a.bool("left"));
                if let Some(fit) = a.num("fit") {
                    p = p.fit(fit);
                }
                if let Some(starts) = a.num("starts") {
                    p = p.starts(starts as u32);
                }
                if let Some([bottom, top]) = a.vec2("lead_in") {
                    p = p.lead_in(bottom, top);
                }
                Geo::solid(sh::thread(&p, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "offset" => {
                let shape = self.union_shapes(n, &kids)?;
                let (d, join) = match (a.num("r"), a.num("delta")) {
                    (Some(r), _) => (r, sh::Join::Round),
                    (None, Some(d)) => (d, if a.bool("chamfer") { sh::Join::Chamfer } else { sh::Join::Miter }),
                    _ => return Err(BuildError::new(n.src, "offset: needs `r=` or `delta=`")),
                };
                Geo::flat(sh::offset(&shape, d, join, &self.tess(n)?).map_err(shape_err)?)
            }
            // ---- 3D ----
            "cube" => {
                let p = sh::CubeParams { size: a.vec3("size").unwrap_or([1.0; 3]), round: num("r"), chamfer: num("chamfer"), center: a.bool("center") };
                Geo::solid(sh::cube(&p, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "sphere" => Geo::solid(sh::sphere(num("r"), &self.tess(n)?, n.src).map_err(shape_err)?),
            "torus" => Geo::solid(sh::torus(&sh::TorusParams { major_r: num("d") / 2.0, minor_r: num("tube") / 2.0 }, &self.tess(n)?, n.src).map_err(shape_err)?),
            "cylinder" => {
                let span = match (a.vec3("from"), a.vec3("to")) {
                    (Some(from), Some(to)) => sh::Span::Between { from, to },
                    _ => sh::Span::Z { h: num("h"), center: a.bool("center") },
                };
                let p = sh::CylinderParams { r1: num("r1"), r2: num("r2"), round: [num("round"); 2], chamfer: [num("chamfer"); 2], span };
                Geo::solid(sh::cylinder(&p, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "tube" => {
                let p = sh::TubeParams { r: num("d") / 2.0, wall: num("wall"), span: sh::Span::Z { h: num("h"), center: a.bool("center") } };
                Geo::solid(sh::tube(&p, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "capsule" => Geo::solid(sh::capsule(a.vec3("from").unwrap_or([0.0; 3]), a.vec3("to").unwrap_or([0.0; 3]), num("d") / 2.0, &self.tess(n)?, n.src).map_err(shape_err)?),
            "wedge" => Geo::solid(sh::wedge(&sh::WedgeParams { size: a.vec3("size").unwrap_or([1.0; 3]), center: a.bool("center") }, n.src).map_err(shape_err)?),
            "polyhedron" => {
                let pts = a.get("points").and_then(|v| v.as_points3()).unwrap_or_default();
                let faces: Vec<Vec<u32>> = a.get("faces").map(index_lists).unwrap_or_default().into_iter().map(|f| f.into_iter().map(|i| i as u32).collect()).collect();
                // the faces are the design's own: closed is not enough, they must not cross.
                // Booleans keep their results free of crossings, so each shape that could
                // bring one in is tested once, here, where it is made.
                let mesh = sh::polyhedron(&pts, &faces, n.src).map_err(shape_err)?;
                no_self_intersection(&mesh, n, "polyhedron: the surface passes through itself, so it is not a solid")?;
                Geo::solid(mesh)
            }
            "half" => {
                let f = a.frame("frame").unwrap_or(reopenscad_lang::Frame::IDENTITY);
                Geo::D3(Solid { mesh: Arc::new(Mesh::new()), halves: Arc::new(vec![Plane { origin: f.origin, normal: f.z, src: n.src }]) })
            }
            "linear_extrude" => {
                let shape = self.union_shapes(n, &kids)?;
                if shape.is_empty() {
                    return Ok(Geo::empty(Dim::D3));
                }
                let pair = |k: &str| a.vec2(k).unwrap_or([0.0; 2]);
                let p = sh::LinearExtrudeParams {
                    h: num("h"),
                    chamfer: pair("chamfer"),
                    fillet: pair("fillet"),
                    twist: num("twist"),
                    scale: a.vec2("scale").unwrap_or([1.0; 2]),
                    slices: a.num("slices").map(|s| s as u32),
                    center: a.bool("center"),
                };
                let mesh = sh::linear_extrude(&shape, &p, &self.tess(n)?, n.src).map_err(shape_err)?;
                if p.twist != 0.0 {
                    no_self_intersection(&mesh, n, "linear_extrude: the twisted solid passes through itself")?;
                }
                Geo::solid(mesh)
            }
            "loft" => {
                let mesh = sh::loft(&loft_sections(n)?, a.bool("smooth"), &self.tess(n)?, n.src).map_err(shape_err)?;
                no_self_intersection(&mesh, n, "loft: the solid passes through itself between two sections")?;
                Geo::solid(mesh)
            }
            "sweep" => {
                let shape = self.union_shapes(n, &kids)?;
                if shape.is_empty() {
                    return Ok(Geo::empty(Dim::D3));
                }
                // `sweep(helix(...))`: lang passes the helix's numbers, so the path keeps its
                // normals and the profile's X points away from the axis
                let helix = a.nums("helix").filter(|h| h.len() == 3).map(|h| [h[0], h[1], h[2]]);
                let path = match a.get("path") {
                    _ if helix.is_some() => {
                        let [d, pitch, turns] = helix.unwrap();
                        sh::helix(d, pitch, turns, &self.tess(n)?).map_err(shape_err)?
                    }
                    Some(Value::Outline(o)) => sh::Path3::from_outline(&resolved(o)),
                    Some(v) => match (v.as_points3(), v.as_points2()) {
                        (Some(p), _) => sh::Path3::new(p, false),
                        (None, Some(p)) => sh::Path3::from_points2(&p, false),
                        _ => return Err(BuildError::new(n.src, "sweep: the path must be a list of points or an outline")),
                    },
                    None => return Err(BuildError::new(n.src, "sweep: needs a path")),
                };
                Geo::solid(sh::sweep(&path, &shape, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "pipe" => {
                let points = match a.get("points") {
                    Some(Value::Outline(o)) => o.points.iter().map(|p| [p[0], p[1], 0.0]).collect(),
                    Some(v) => match (v.as_points3(), v.as_points2()) {
                        (Some(p), _) => p,
                        (None, Some(p)) => p.iter().map(|p| [p[0], p[1], 0.0]).collect(),
                        _ => return Err(BuildError::new(n.src, "pipe: `points` must be a list of points")),
                    },
                    None => return Err(BuildError::new(n.src, "pipe: needs `points`")),
                };
                let mut p = sh::PipeParams::new(points, num("d"));
                if let Some(w) = a.num("wall") {
                    p = p.wall(w);
                }
                if let Some(b) = a.num("bend") {
                    p = p.bend(b);
                }
                let mesh = sh::pipe(&p, &self.tess(n)?, n.src).map_err(shape_err)?;
                no_self_intersection(&mesh, n, "pipe: the pipe passes through itself")?;
                Geo::solid(mesh)
            }
            "strut" => {
                let points = match a.get("points") {
                    Some(Value::Outline(o)) => o.points.iter().map(|p| [p[0], p[1], 0.0]).collect(),
                    v => v.and_then(|v| v.as_points3().or_else(|| Some(v.as_points2()?.iter().map(|p| [p[0], p[1], 0.0]).collect()))).ok_or_else(|| BuildError::new(n.src, "strut: `points` must be a list of points"))?,
                };
                let count = points.len();
                let sizes = |key: &str| a.get(key).and_then(|v| v.as_num().map(|x| vec![x; count]).or_else(|| v.as_nums().map(|l| l.to_vec())));
                let s = reopenscad_form::Strut {
                    points,
                    d: sizes("d").ok_or_else(|| BuildError::new(n.src, "strut: needs `d`"))?,
                    wide: sizes("wide"),
                    across: a.vec3("across"),
                    edge: a.num("edge"),
                };
                let fine = self.tess(n)?;
                let mesh = reopenscad_form::strut(&s, fine.fe, fine.fn_, n.src).map_err(|e| BuildError::new(n.src, format!("strut: {e}")))?;
                no_self_intersection(&mesh, n, "strut: a bend is tighter than its thickness allows")?;
                Geo::solid(mesh)
            }
            "blend" => {
                let meshes = self.meshes(n, &kids)?;
                let refs: Vec<&Mesh> = meshes.iter().map(|m| &**m).collect();
                let fine = self.tess(n)?;
                let fe = fine.fe;
                // solids of one width, flush on both sides: exact, in the view along their walls.
                // Together they then are one solid for the others to be joined to.
                let flush = reopenscad_form::blend_prisms(&refs, num("r"), fe, fine.fn_, n.src);
                let mut meshes = meshes;
                if let Some((flush, with)) = flush {
                    if with.len() == meshes.len() {
                        return Ok(Geo::solid(flush));
                    }
                    meshes = (0..meshes.len()).filter(|i| !with.contains(i)).map(|i| meshes[i].clone()).collect();
                    meshes.push(Arc::new(flush));
                }
                let refs: Vec<&Mesh> = meshes.iter().map(|m| &**m).collect();
                // the rounding is found on a grid: where that makes it touch itself, a slightly
                // different grid does not
                let rounded = |share: f64| -> Result<Arc<Mesh>, BuildError> {
                    let round = self.pool.with_threads(|threads| reopenscad_form::fillet(&refs, num("r"), share * fe, threads, n.src)).map_err(|e| BuildError::new(n.src, format!("blend: {e}")))?;
                    let mut all = meshes.clone();
                    if !round.is_empty() {
                        all.push(Arc::new(round));
                    }
                    self.union_meshes(all).map_err(|e| bool_error(&e, n.src))
                };
                let mesh = rounded(1.0).or_else(|e| rounded(0.8).or_else(|_| rounded(1.3)).map_err(|_| e))?;
                Geo::solid(reopenscad_form::without_voids(&mesh, num("r"), n.src).unwrap_or_else(|| (*mesh).clone()))
            }
            "patch" => {
                let rows = a.get("grid").and_then(|g| g.elements()).unwrap_or_default();
                let grid: Option<Vec<Vec<[f64; 3]>>> = rows.iter().map(|r| r.as_points3()).collect();
                let grid = grid.ok_or_else(|| BuildError::new(n.src, "patch: `grid` must be rows of [x, y, z] points"))?;
                Geo::solid(sh::patch(&grid, num("thickness"), &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            "wrap" => match self.union(n, kids)? {
                Geo::D3(s) if s.halves.is_empty() => {
                    if s.mesh.is_empty() {
                        return Ok(Geo::empty(Dim::D3));
                    }
                    Geo::solid(sh::wrap(&s.mesh, num("d"), &self.tess(n)?).map_err(shape_err)?)
                }
                Geo::D3(s) => return Err(BuildError::new(s.halves[0].src, "half() can only be cut away with difference() or intersected with a solid, not used in wrap")),
                Geo::D2(_) => return Err(BuildError::new(n.src, "wrap: bends a solid around a cylinder; extrude the 2D shape first")),
            },
            "rotate_extrude" => {
                let shape = self.union_shapes(n, &kids)?;
                if shape.is_empty() {
                    return Ok(Geo::empty(Dim::D3));
                }
                let p = sh::RotateExtrudeParams { angle: a.num("angle").unwrap_or(360.0), start: 0.0 };
                Geo::solid(sh::rotate_extrude(&shape, &p, &self.tess(n)?, n.src).map_err(shape_err)?)
            }
            other => return Err(BuildError::unimplemented(n.src, other)),
        })
    }

    /// `shell(wall, open=)` over one extrusion or loft, which may sit under transforms.
    fn shell(&self, shell: &Node, k: &Node, wall: f64, open: sh::ShellOpen) -> Result<Geo, BuildError> {
        let err = |e: sh::ShapeError| BuildError::new(shell.src, format!("shell: {}", e.message));
        match k.op {
            "linear_extrude" => {
                let kids = self.build_all(&k.children)?;
                let shape = self.union_shapes(k, &kids)?;
                if shape.is_empty() {
                    return Ok(Geo::empty(Dim::D3));
                }
                let a = &k.args;
                let pair = |name: &str| a.vec2(name).unwrap_or([0.0; 2]);
                let p = sh::LinearExtrudeParams {
                    h: a.num("h").unwrap_or(0.0),
                    chamfer: pair("chamfer"),
                    fillet: pair("fillet"),
                    twist: a.num("twist").unwrap_or(0.0),
                    scale: a.vec2("scale").unwrap_or([1.0; 2]),
                    slices: a.num("slices").map(|s| s as u32),
                    center: a.bool("center"),
                };
                Ok(Geo::solid(sh::shell_extrude(&shape, &p, wall, open, &self.tess(k)?, shell.src).map_err(err)?))
            }
            "loft" => Ok(Geo::solid(sh::shell_loft(&loft_sections(k)?, k.args.bool("smooth"), wall, open, &self.tess(k)?, shell.src).map_err(err)?)),
            "group" | "color" | "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "attach" | "place" if k.children.len() == 1 => {
                let inner = self.shell(shell, &k.children[0], wall, open)?;
                self.apply(k, vec![inner])
            }
            other => Err(BuildError::new(shell.src, format!("shell() hollows one linear_extrude or loft; `{other}` is neither, and hollowing it isn't reliable"))),
        }
    }

    // ---------- helpers on lists of results ----------

    fn shapes(&self, n: &Node, kids: &[Geo]) -> Result<Vec<Arc<Shape2D>>, BuildError> {
        kids.iter()
            .map(|k| match k {
                Geo::D2(s) => Ok(s.clone()),
                Geo::D3(_) => Err(BuildError::new(n.src, format!("{}: 2D and 3D shapes can't be mixed in one operation", n.op))),
            })
            .collect()
    }

    /// Children as plain solids. A `half()` that has not met a solid is an error here.
    fn meshes(&self, n: &Node, kids: &[Geo]) -> Result<Vec<Arc<Mesh>>, BuildError> {
        kids.iter()
            .map(|k| match k {
                Geo::D3(s) if s.halves.is_empty() => Ok(s.mesh.clone()),
                Geo::D3(s) => Err(BuildError::new(s.halves[0].src, format!("half() is everything below a plane, so it can only be cut away with difference() or intersected with a solid, not used in {}", n.op))),
                Geo::D2(_) => Err(BuildError::new(n.src, format!("{}: 2D and 3D shapes can't be mixed in one operation", n.op))),
            })
            .collect()
    }

    fn union_shapes(&self, n: &Node, kids: &[Geo]) -> Result<Arc<Shape2D>, BuildError> {
        let shapes = self.shapes(n, kids)?;
        if shapes.len() == 1 {
            return Ok(shapes[0].clone());
        }
        let refs: Vec<&Shape2D> = shapes.iter().map(|s| &**s).filter(|s| !s.is_empty()).collect();
        Ok(Arc::new(sh::union_all(&refs).map_err(|e| BuildError::new(n.src, format!("union of 2D shapes: {}", e.message)))?))
    }

    fn union(&self, n: &Node, mut kids: Vec<Geo>) -> Result<Geo, BuildError> {
        if kids.len() == 1 {
            return Ok(kids.pop().unwrap());
        }
        if kids.is_empty() {
            return Ok(Geo::empty(n.dim));
        }
        if matches!(kids[0], Geo::D2(_)) {
            return Ok(Geo::D2(self.union_shapes(n, &kids)?));
        }
        let mut meshes = Vec::with_capacity(kids.len());
        let mut halves = Vec::new();
        for k in &kids {
            match k {
                Geo::D3(s) => {
                    meshes.push(s.mesh.clone());
                    halves.extend(s.halves.iter().copied());
                }
                Geo::D2(_) => return Err(BuildError::new(n.src, format!("{}: 2D and 3D shapes can't be mixed in one operation", n.op))),
            }
        }
        let mesh = self.union_meshes(meshes).map_err(|e| bool_error(&e, n.src))?;
        Ok(Geo::D3(Solid { mesh, halves: Arc::new(halves) }))
    }

    /// Union of solids. Solids whose bounding boxes are apart cannot meet, so they are put
    /// side by side in one mesh; only groups of touching boxes go through booleans, in
    /// pairwise rounds so operands stay of similar size.
    pub fn union_meshes(&self, meshes: Vec<Arc<Mesh>>) -> Result<Arc<Mesh>, BoolError> {
        let mut items: Vec<(Arc<Mesh>, ([f64; 3], [f64; 3]))> = meshes.into_iter().filter_map(|m| m.bounds().map(|b| (m, b))).collect();
        match items.len() {
            0 => return Ok(Arc::new(Mesh::new())),
            1 => return Ok(items.pop().unwrap().0),
            _ => {}
        }
        // group by overlapping boxes: sweep along X
        let n = items.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&i, &j| items[i].1 .0[0].total_cmp(&items[j].1 .0[0]).then(i.cmp(&j)));
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for (oi, &i) in order.iter().enumerate() {
            for &j in &order[oi + 1..] {
                // Padded like `bounds_near`, so a hair's gap along x does not end the sweep early.
                let reach = items[i].1 .1[0];
                if items[j].1 .0[0] > reach + 1e-6 * (1.0 + reach.abs()) {
                    break;
                }
                if bounds_overlap(&items[i].1, &items[j].1) {
                    let (x, y) = (find(&mut parent, i), find(&mut parent, j));
                    if x != y {
                        parent[x.max(y)] = x.min(y);
                    }
                }
            }
        }
        let mut groups: BTreeMap<usize, Vec<Arc<Mesh>>> = BTreeMap::new();
        for i in 0..n {
            let root = find(&mut parent, i);
            groups.entry(root).or_default().push(items[i].0.clone());
        }
        let groups: Vec<Vec<Arc<Mesh>>> = groups.into_values().collect();
        let merged: Vec<Result<Arc<Mesh>, BoolError>> = self.pool.map(&groups, |g| self.union_rounds(g.clone()));
        let mut parts = Vec::with_capacity(merged.len());
        for m in merged {
            parts.push(m?);
        }
        if parts.len() == 1 {
            return Ok(parts.pop().unwrap());
        }
        let mut out = Mesh::new();
        out.verts.reserve(parts.iter().map(|m| m.verts.len()).sum());
        out.tris.reserve(parts.iter().map(|m| m.tris.len()).sum());
        for m in &parts {
            append(&mut out, m);
        }
        Ok(Arc::new(out))
    }

    fn union_rounds(&self, mut level: Vec<Arc<Mesh>>) -> Result<Arc<Mesh>, BoolError> {
        while level.len() > 1 {
            let pairs: Vec<&[Arc<Mesh>]> = level.chunks(2).collect();
            let next: Vec<Result<Arc<Mesh>, BoolError>> = self.pool.map(&pairs, |p| {
                if p.len() == 2 {
                    let t = Instant::now();
                    let r = boolean(&p[0], &p[1], Op::Union).map(Arc::new);
                    if r.is_err() {
                        dump_failed(&p[0], &p[1], Op::Union);
                    }
                    self.record("  boolean union", t.elapsed(), r.as_ref().map_or(0, |m| m.tris.len()));
                    r
                } else {
                    Ok(p[0].clone())
                }
            });
            let mut n = Vec::with_capacity(next.len());
            for r in next {
                n.push(r?);
            }
            level = n;
        }
        Ok(level.pop().unwrap_or_else(|| Arc::new(Mesh::new())))
    }

    fn timed_boolean(&self, a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, BoolError> {
        let t = Instant::now();
        let r = boolean(a, b, op);
        if r.is_err() {
            dump_failed(a, b, op);
        }
        let label = match op {
            Op::Union => "  boolean union",
            Op::Difference => "  boolean difference",
            Op::Intersection => "  boolean intersection",
        };
        self.record(label, t.elapsed(), r.as_ref().map_or(0, |m| m.tris.len()));
        r
    }

    fn difference(&self, n: &Node, kids: Vec<Geo>) -> Result<Geo, BuildError> {
        if kids.is_empty() {
            return Ok(Geo::empty(n.dim));
        }
        if matches!(kids[0], Geo::D2(_)) {
            let shapes = self.shapes(n, &kids)?;
            if shapes.len() == 1 {
                return Ok(Geo::D2(shapes[0].clone()));
            }
            let rest: Vec<&Shape2D> = shapes[1..].iter().map(|s| &**s).filter(|s| !s.is_empty()).collect();
            let cut = sh::union_all(&rest).map_err(|e| BuildError::new(n.src, format!("difference: {}", e.message)))?;
            return Ok(Geo::flat(sh::difference(&shapes[0], &cut).map_err(|e| BuildError::new(n.src, format!("difference: {}", e.message)))?));
        }
        let base = self.meshes(n, &kids[..1])?.pop().unwrap();
        let mut cutters: Vec<Geo> = kids;
        cutters.remove(0);
        let mesh = self.subtract(n.src, base, &cutters)?;
        Ok(Geo::D3(Solid { mesh, halves: Arc::new(Vec::new()) }))
    }

    /// `base` minus every cutter. Cutters are united first, so the base goes through one boolean.
    pub fn subtract(&self, src: u32, base: Arc<Mesh>, cutters: &[Geo]) -> Result<Arc<Mesh>, BuildError> {
        let Some(bb) = base.bounds() else { return Ok(base) };
        let mut tools: Vec<Arc<Mesh>> = Vec::new();
        for c in cutters {
            let Geo::D3(s) = c else {
                return Err(BuildError::new(src, "difference: 2D and 3D shapes can't be mixed in one operation"));
            };
            if let Some(cb) = s.mesh.bounds() {
                if bounds_overlap(&bb, &cb) {
                    tools.push(s.mesh.clone());
                }
            }
            for h in s.halves.iter() {
                tools.push(Arc::new(cutting_box(h, &bb).map_err(|e| BuildError::new(h.src, format!("half: {e}")))?));
            }
        }
        if tools.is_empty() {
            return Ok(base);
        }
        let tool = self.union_meshes(tools).map_err(|e| bool_error(&e, src))?;
        let out = self.timed_boolean(&base, &tool, Op::Difference).map_err(|e| bool_error(&e, src))?;
        Ok(Arc::new(out))
    }

    fn intersection(&self, n: &Node, kids: Vec<Geo>) -> Result<Geo, BuildError> {
        if kids.is_empty() {
            return Ok(Geo::empty(n.dim));
        }
        if matches!(kids[0], Geo::D2(_)) {
            let shapes = self.shapes(n, &kids)?;
            let mut acc = (*shapes[0]).clone();
            for s in &shapes[1..] {
                acc = sh::intersection(&acc, s).map_err(|e| BuildError::new(n.src, format!("intersection: {}", e.message)))?;
            }
            return Ok(Geo::flat(acc));
        }
        let mut solids = Vec::with_capacity(kids.len());
        for k in &kids {
            match k {
                Geo::D3(s) => solids.push(s.clone()),
                Geo::D2(_) => return Err(BuildError::new(n.src, "intersection: 2D and 3D shapes can't be mixed in one operation")),
            }
        }
        // Start from a real solid; its bounds size the boxes that stand in for half-spaces.
        let Some(first) = solids.iter().position(|s| s.halves.is_empty()) else {
            return Err(BuildError::new(n.src, "intersection: every operand is a half(); at least one must be a solid"));
        };
        let mut acc = solids.remove(first).mesh;
        for s in solids {
            let Some(bb) = acc.bounds() else { break };
            let mut pieces = vec![s.mesh.clone()];
            for h in s.halves.iter() {
                pieces.push(Arc::new(cutting_box(h, &bb).map_err(|e| BuildError::new(h.src, format!("half: {e}")))?));
            }
            let tool = self.union_meshes(pieces).map_err(|e| bool_error(&e, n.src))?;
            acc = Arc::new(self.timed_boolean(&acc, &tool, Op::Intersection).map_err(|e| bool_error(&e, n.src))?);
        }
        Ok(Geo::D3(Solid { mesh: acc, halves: Arc::new(Vec::new()) }))
    }
}

/// Developer aid: with `REOPENSCAD_DEV_DUMP=DIR`, the operands of a failed boolean are written
/// there in the kernel's replay format.
fn dump_failed(a: &Mesh, b: &Mesh, op: Op) {
    let Some(dir) = std::env::var_os("REOPENSCAD_DEV_DUMP") else { return };
    let dir = std::path::Path::new(&dir);
    let _ = std::fs::create_dir_all(dir);
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let _ = std::fs::write(dir.join(format!("fail{n}-{}-A.mesh", op.name())), reopenscad_geom::testkit::dump(a));
    let _ = std::fs::write(dir.join(format!("fail{n}-{}-B.mesh", op.name())), reopenscad_geom::testkit::dump(b));
    eprintln!("  dumped the operands of the failed {} to {}/fail{n}-*", op.name(), dir.display());
}

fn index_lists(v: &Value) -> Vec<Vec<usize>> {
    match v {
        Value::Mat(m) => m.iter_rows().map(|r| r.iter().map(|x| *x as usize).collect()).collect(),
        Value::List(l) => l.iter().filter_map(|f| f.as_nums().map(|n| n.iter().map(|x| *x as usize).collect())).collect(),
        _ => Vec::new(),
    }
}

fn cutting_box(h: &Plane, bounds: &([f64; 3], [f64; 3])) -> Result<Mesh, String> {
    let frame = sh::Frame::looking(h.origin, h.normal).map_err(|e| e.message)?;
    let half = sh::half(frame, h.src).map_err(|e| e.message)?;
    half.cutting_box([bounds.0, bounds.1]).map_err(|e| e.message)
}

pub fn transform_geo(g: &Geo, m: &M4) -> Result<Geo, String> {
    if xform::is_identity(m) {
        return Ok(g.clone());
    }
    Ok(match g {
        Geo::D2(s) => Geo::flat(xform::transform_shape(s, m)?),
        Geo::D3(s) => {
            let mesh = if s.mesh.is_empty() { s.mesh.clone() } else { Arc::new(xform::transform_mesh(&s.mesh, m)?) };
            let mut halves = Vec::with_capacity(s.halves.len());
            if !s.halves.is_empty() {
                let inv = xform::inverse(m).ok_or("the transform flattens the solid (its determinant is 0)")?;
                for h in s.halves.iter() {
                    // a normal transforms with the inverse transpose
                    let nn = [
                        inv[0][0] * h.normal[0] + inv[1][0] * h.normal[1] + inv[2][0] * h.normal[2],
                        inv[0][1] * h.normal[0] + inv[1][1] * h.normal[1] + inv[2][1] * h.normal[2],
                        inv[0][2] * h.normal[0] + inv[1][2] * h.normal[1] + inv[2][2] * h.normal[2],
                    ];
                    let len = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt();
                    halves.push(Plane { origin: xform::apply(m, h.origin), normal: [nn[0] / len, nn[1] / len, nn[2] / len], src: h.src });
                }
            }
            Geo::D3(Solid { mesh, halves: Arc::new(halves) })
        }
    })
}
