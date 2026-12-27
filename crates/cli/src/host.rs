//! Answers the language's measurement functions from the finished parts.
//!
//! During evaluation no parts exist yet, so only functions that need no geometry can be
//! answered. Once the scene is built, checks, measurement files and command-line expressions
//! are evaluated against a host that holds the finished parts.

use crate::build::{xform, Built, PartGeo};
use reopenscad_analysis as an;
use reopenscad_geom::Mesh;
use reopenscad_lang::{Host, HostCall, HostReply, Mark, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Shared volume below this is rounding, not a collision (mm³).
pub const OVERLAP_TOLERANCE: f64 = 1e-6;

#[derive(Clone, Debug, PartialEq)]
pub struct OverlapFound {
    pub volume: f64,
    /// A point inside the shared region, so inside both parts.
    pub at: Option<[f64; 3]>,
}

type PoseKey = (usize, usize, [u64; 12], [u64; 12]);

pub struct EngineHost<'a> {
    pub(crate) built: Option<&'a Built>,
    /// Search trees of posed parts, built once per pose.
    indexes: Mutex<HashMap<(usize, [u64; 12]), Arc<an::MeshIndex>>>,
    /// Threads for work on many pairs of parts.
    pool: Option<&'a crate::build::Pool>,
    overlaps: Mutex<HashMap<PoseKey, Result<OverlapFound, String>>>,
    /// What overhang() and overhangs() found, by the part they were asked about.
    hangs: Mutex<Vec<(String, Arc<Vec<Hangs>>)>>,
}

/// Why a scan cannot answer a question about solids.
fn scan_is_no_solid(name: &str, what: &str) -> HostReply {
    HostReply::Unknown(format!("\"{name}\" is a scan, and a scan is not a solid: it has no {what} (gap, and travel against it, do work on a scan)"))
}

fn boxes_apart(a: &Mesh, b: &Mesh) -> bool {
    match (a.bounds(), b.bounds()) {
        (Some(x), Some(y)) => (0..3).any(|i| x.0[i] >= y.1[i] || y.0[i] >= x.1[i]),
        _ => true,
    }
}

/// Volume two solids share, by intersecting them.
pub fn overlap_of(a: &Mesh, b: &Mesh) -> Result<OverlapFound, String> {
    if boxes_apart(a, b) {
        return Ok(OverlapFound { volume: 0.0, at: None });
    }
    let found = an::overlap(a, b).map_err(|e| e.to_string().lines().next().unwrap_or("").to_string())?;
    let volume = found.volume.max(0.0);
    // a point inside both solids; the centroid of a ring or a spiral lies in neither
    Ok(OverlapFound { volume, at: if volume > 0.0 { found.at.or(found.centroid) } else { None } })
}

impl<'a> EngineHost<'a> {
    /// The host used while a design is evaluated: no parts exist yet.
    pub fn before_build() -> EngineHost<'static> {
        EngineHost { built: None, indexes: Mutex::new(HashMap::new()), pool: None, overlaps: Mutex::new(HashMap::new()), hangs: Mutex::new(Vec::new()) }
    }

    pub fn new(built: &'a Built) -> EngineHost<'a> {
        // pieces of split parts can be named like parts
        EngineHost { built: Some(built.measured()), indexes: Mutex::new(HashMap::new()), pool: None, overlaps: Mutex::new(HashMap::new()), hangs: Mutex::new(Vec::new()) }
    }

    pub fn with_pool(mut self, pool: &'a crate::build::Pool) -> EngineHost<'a> {
        self.pool = Some(pool);
        self
    }

    /// `overlaps()`: how many pairs of parts share volume, with every place, over all states or
    /// in one of them.
    pub(crate) fn overlaps(&self, args: &reopenscad_lang::Args, state: Option<&str>) -> HostReply {
        let Some(built) = self.built else { return HostReply::Unknown("no parts are built yet".into()) };
        const USAGE: &str = "write `overlaps()`, `overlaps(parts=[\"Lid\", \"Case\"])` or `overlaps(except=[\"Gasket\", \"Lid\"])`; except= also takes a list of such pairs";
        let one = |name: &str| -> Result<Vec<usize>, HostReply> { built.with_members(&[name.to_string()]).iter().map(|n| self.part(built, n)).collect() };
        let names = |v: &Value| -> Option<Vec<String>> { v.as_str().map(|s| vec![s.to_string()]).or_else(|| v.elements()?.iter().map(|e| e.as_str().map(|s| s.to_string())).collect()) };
        let mut of: Option<Vec<usize>> = None;
        if let Some(v) = args.get("parts") {
            let Some(list) = names(v) else { return HostReply::Error(format!("overlaps: parts= takes names; {USAGE}")) };
            let mut all = Vec::new();
            for n in &list {
                match one(n) {
                    Ok(l) => all.extend(l),
                    Err(r) => return r,
                }
            }
            all.sort_unstable();
            all.dedup();
            if all.len() < 2 {
                return HostReply::Error(format!("overlaps: parts= names {}, so there is no pair to test; {USAGE}", if all.is_empty() { "no part" } else { "one part" }));
            }
            of = Some(all);
        }
        let mut except: HashSet<(usize, usize)> = HashSet::new();
        if let Some(v) = args.get("except") {
            let pairs = match names(v) {
                Some(p) if p.is_empty() => Vec::new(),
                Some(p) => vec![p],
                None => match v.elements().and_then(|l| l.iter().map(|e| names(e)).collect::<Option<Vec<_>>>()) {
                    Some(l) => l,
                    None => return HostReply::Error(format!("overlaps: except= takes pairs of names; {USAGE}")),
                },
            };
            for p in pairs {
                let [a, b] = &p[..] else { return HostReply::Error(format!("overlaps: except= takes pairs of two names, got {}; {USAGE}", p.len())) };
                match (one(a), one(b)) {
                    (Ok(x), Ok(y)) => except.extend(x.iter().flat_map(|i| y.iter().map(move |j| (*i.min(j), *i.max(j))))),
                    (Err(r), _) | (_, Err(r)) => return r,
                }
            }
        }
        let only = match state.map(|s| (s, built.state_index(s))) {
            None => None,
            Some((_, Some(i))) => Some(i),
            Some((s, None)) => return HostReply::Error(format!("there is no state \"{s}\"")),
        };
        // a piece of a split part stands where its part does
        let whole: Vec<usize> = (0..built.parts.len()).filter(|i| built.parts[*i].piece_of.is_none()).collect();
        let list = of.as_ref().unwrap_or(&whole);
        let mut jobs: Vec<(usize, usize, usize)> = Vec::new();
        for (si, s) in built.states.iter().enumerate().filter(|(i, _)| only.map_or(true, |o| o == *i)) {
            for (k, &i) in list.iter().enumerate() {
                for &j in &list[k + 1..] {
                    let (pi, pj) = (&built.parts[i], &built.parts[j]);
                    // two reference parts are not this design's to fix, unless it asks
                    let bought = of.is_none() && pi.reference && pj.reference;
                    if s.poses[i].hidden || s.poses[j].hidden || bought || pi.scan || pj.scan || except.contains(&(i, j)) {
                        continue;
                    }
                    jobs.push((i, j, si));
                }
            }
        }
        let test = |&(i, j, s): &(usize, usize, usize)| self.overlap(i, j, s);
        let found = match self.pool {
            Some(p) => p.map(&jobs, test),
            None => jobs.iter().map(test).collect(),
        };
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        let mut marks = Vec::new();
        let mut why: Option<String> = None;
        for (&(i, j, s), r) in jobs.iter().zip(found) {
            let (a, b) = (&built.parts[i], &built.parts[j]);
            let place = match built.states[s].name.as_str() {
                "assembled" => String::new(),
                n => format!(" in state \"{n}\""),
            };
            match r {
                Ok(f) if f.volume <= OVERLAP_TOLERANCE => {}
                // the lighter shape may not touch at all
                Ok(_) if [a, b].iter().any(|p| built.pending(&p.name).is_some()) => why = why.or_else(|| [a, b].iter().find_map(|p| built.pending(&p.name))),
                Ok(f) => {
                    if !pairs.contains(&(i, j)) {
                        pairs.push((i, j));
                    }
                    let at = f.at.or_else(|| built.mesh_in_state(i, s)?.bounds().map(|(lo, hi)| [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0))).unwrap_or_default();
                    let says = |other: &str| format!("overlaps \"{other}\": {} {} shared{place}", crate::report::amount(f.volume), if a.mesh().is_some() { "mm³" } else { "mm²" });
                    marks.push(Mark::on(at, &a.name).labelled(&says(&b.name)));
                    marks.push(Mark::on(at, &b.name).labelled(&says(&a.name)));
                }
                Err(e) => why = why.or(Some(format!("\"{}\" and \"{}\" could not be tested for overlap{place}: {e}", a.name, b.name))),
            }
        }
        match (pairs.len(), why) {
            (0, Some(why)) => HostReply::Unknown(why),
            (n, _) if marks.is_empty() => HostReply::Value(Value::Num(n as f64)),
            (n, _) => HostReply::ValueMarks(Value::Num(n as f64), marks),
        }
    }

    /// Shared volume of two parts in a state. Equal poses are computed once.
    pub fn overlap(&self, a: usize, b: usize, state: usize) -> Result<OverlapFound, String> {
        let built = self.built.ok_or("no parts are built yet")?;
        let (a, b) = (a.min(b), a.max(b));
        let (pa, pb) = (built.pose(a, state), built.pose(b, state));
        let key = (a, b, xform::key(&pa.m), xform::key(&pb.m));
        if let Some(hit) = self.overlaps.lock().unwrap().get(&key) {
            return hit.clone();
        }
        let r = match (&built.parts[a].geo, &built.parts[b].geo) {
            (PartGeo::Solid(_), PartGeo::Solid(_)) => {
                let (ma, mb) = (built.mesh_in_state(a, state), built.mesh_in_state(b, state));
                match (ma, mb) {
                    (Some(ma), Some(mb)) if boxes_apart(&ma, &mb) => Ok(OverlapFound { volume: 0.0, at: None }),
                    // the exact relation first: only solids that meet can share volume
                    (Some(ma), Some(mb)) => match (self.index(built, a, state), self.index(built, b, state)) {
                        (Ok(ia), Ok(ib)) => match an::gap(&ia, &ib) {
                            Ok(g) if g.relation == an::Relation::Apart => Ok(OverlapFound { volume: 0.0, at: None }),
                            _ => overlap_of(&ma, &mb),
                        },
                        _ => overlap_of(&ma, &mb),
                    },
                    _ => Err("a part could not be moved into the state".to_string()),
                }
            }
            (PartGeo::Flat(sa), PartGeo::Flat(sb)) => {
                let move2 = |s: &Arc<reopenscad_shapes::Shape2D>, m: &xform::M4| xform::transform_shape(s, m);
                match (move2(sa, &pa.m), move2(sb, &pb.m)) {
                    (Ok(x), Ok(y)) => reopenscad_shapes::intersection(&x, &y)
                        .map(|c| OverlapFound { volume: c.area(), at: c.bounds().map(|b| [(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0, 0.0]).filter(|_| c.area() > 0.0) })
                        .map_err(|e| e.message),
                    (Err(e), _) | (_, Err(e)) => Err(e),
                }
            }
            // a 2D part and a solid share no volume
            _ => Ok(OverlapFound { volume: 0.0, at: None }),
        };
        self.overlaps.lock().unwrap().insert(key, r.clone());
        r
    }

    /// The search tree of a solid part where a state puts it.
    pub(crate) fn index(&self, built: &Built, part: usize, state: usize) -> Result<Arc<an::MeshIndex>, HostReply> {
        let key = (part, xform::key(&built.pose(part, state).m));
        if let Some(hit) = self.indexes.lock().unwrap().get(&key) {
            return Ok(hit.clone());
        }
        let name = &built.parts[part].name;
        if !matches!(built.parts[part].geo, PartGeo::Solid(_)) {
            return Err(HostReply::Error(format!("part \"{name}\" is 2D; this measurement needs a solid")));
        }
        let pose = built.pose(part, state).m;
        let index = if xform::is_identity(&pose) {
            let mesh = built.parts[part].mesh().ok_or_else(|| HostReply::Unknown(format!("part \"{name}\" has no solid")))?;
            Arc::new(an::MeshIndex::new(mesh))
        } else {
            // one tree per part; a state only moves it
            let base_key = (part, xform::key(&xform::IDENTITY));
            let hit = self.indexes.lock().unwrap().get(&base_key).cloned();
            let base = match hit {
                Some(b) => b,
                None => {
                    let mesh = built.parts[part].mesh().ok_or_else(|| HostReply::Unknown(format!("part \"{name}\" has no solid")))?;
                    let b = Arc::new(an::MeshIndex::new(mesh));
                    self.indexes.lock().unwrap().insert(base_key, b.clone());
                    b
                }
            };
            let rigid = an::Rigid { m: [[pose[0][0], pose[0][1], pose[0][2]], [pose[1][0], pose[1][1], pose[1][2]], [pose[2][0], pose[2][1], pose[2][2]]], t: [pose[0][3], pose[1][3], pose[2][3]] };
            Arc::new(base.transformed(&rigid))
        };
        self.indexes.lock().unwrap().insert(key, index.clone());
        Ok(index)
    }

    pub(crate) fn part(&self, built: &Built, name: &str) -> Result<usize, HostReply> {
        built.part_index(name).ok_or_else(|| HostReply::Error(built.no_such_part(name)))
    }
}

/// A host that also remembers which parts the calls passed through it named, in the order
/// first named. One is made per check, so its list is the parts that check involves.
pub struct Recording<'a, 'b> {
    pub host: &'a EngineHost<'b>,
    /// Who answers: the host itself, or one that also reads solved setups.
    inner: &'a dyn Host,
    parts: Mutex<Vec<String>>,
    /// The places the last measurement that reported any gave.
    marks: Mutex<Vec<Mark>>,
    /// The measurements that were asked for.
    calls: Mutex<Vec<&'static str>>,
}

impl<'a, 'b> Recording<'a, 'b> {
    pub fn new(host: &'a EngineHost<'b>) -> Self {
        Recording::with(host, host)
    }
    pub fn with(host: &'a EngineHost<'b>, inner: &'a dyn Host) -> Self {
        Recording { host, inner, parts: Mutex::new(Vec::new()), marks: Mutex::new(Vec::new()), calls: Mutex::new(Vec::new()) }
    }
    pub fn into_parts(self) -> Vec<String> {
        self.parts.into_inner().unwrap()
    }
    /// The measurements that were asked for, each once.
    pub fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().unwrap().clone()
    }
    /// The places of the last measurement that reported any, and forgets them.
    pub fn take_marks(&self) -> Vec<Mark> {
        std::mem::take(&mut *self.marks.lock().unwrap())
    }
}

impl Host for Recording<'_, '_> {
    fn call(&self, call: &HostCall<'_>) -> HostReply {
        if let Some(built) = self.host.built {
            let mut names: Vec<String> = Vec::new();
            for key in ["part", "a", "b", "parts", "scan", "of"] {
                match call.args.get(key) {
                    Some(Value::Str(s)) => names.push(s.to_string()),
                    Some(v) => names.extend(v.elements().unwrap_or_default().iter().filter_map(|e| e.as_str().map(|s| s.to_string()))),
                    None => {}
                }
            }
            let mut mine = self.parts.lock().unwrap();
            for n in names {
                if built.part_index(&n).is_some() && !mine.contains(&n) {
                    mine.push(n);
                }
            }
        }
        if let Some(f) = reopenscad_lang::HOST_FUNCTIONS.iter().find(|h| h.name == call.name) {
            let mut calls = self.calls.lock().unwrap();
            if !calls.contains(&f.name) {
                calls.push(f.name);
            }
        }
        let reply = self.inner.call(call);
        if let HostReply::Estimate { marks, .. } = &reply {
            *self.marks.lock().unwrap() = marks.clone();
        }
        // the measurements of parts say where; a fit's centre is part of its value already
        if matches!(call.name, "gap" | "travel" | "thickness" | "thinnest" | "overlap" | "overlaps" | "overhang" | "edges" | "deviation" | "covers" | "excess") {
            match &reply {
                HostReply::ValueAt(_, at) => *self.marks.lock().unwrap() = vec![Mark::new(*at)],
                HostReply::ValueMarks(_, marks) if !marks.is_empty() => *self.marks.lock().unwrap() = marks.clone(),
                _ => {}
            }
        }
        reply
    }
}

impl Host for EngineHost<'_> {
    fn call(&self, call: &HostCall<'_>) -> HostReply {
        let a = call.args;
        match call.name {
            "textmetrics" => {
                let found = crate::build::mesher::text_params(a).and_then(|p| reopenscad_shapes::textmetrics(&p, crate::build::mesher::fonts()).map_err(|e| e.message));
                return match found {
                    Ok(m) => HostReply::Value(reopenscad_lang::Record::from_pairs(&[
                        ("position", Value::vec2(m.position)),
                        ("size", Value::vec2(m.size)),
                        ("ascent", Value::Num(m.ascent)),
                        ("descent", Value::Num(m.descent)),
                        ("offset", Value::vec2(m.offset)),
                        ("advance", Value::vec2(m.advance)),
                    ])),
                    Err(e) => HostReply::Error(e),
                };
            }
            "section" | "points" | "ray" | "heights" | "fit_line" | "fit_plane" | "fit_circle" | "fit_cylinder" | "fit_rrect" | "fit_poly" | "fit_patch" | "fit_corner" | "profile" | "features" | "deviation" => {
                return crate::host_scan::call(self, call);
            }
            _ => {}
        }
        let Some(built) = self.built else {
            return HostReply::Unknown(format!("`{}` needs finished parts, which do not exist while the design is evaluated", call.name));
        };
        let Some(state) = built.state_index(call.state) else {
            return HostReply::Error(format!("there is no state \"{}\"", call.state));
        };
        for key in ["part", "a", "b"] {
            if let Some(why) = a.str(key).and_then(|p| built.pending(p)) {
                return HostReply::Unknown(why);
            }
        }
        let part = |key: &str| -> Result<usize, HostReply> { self.part(built, a.str(key).unwrap_or("")) };
        match call.name {
            "bounds" | "volume" | "area" => {
                let i = match part("part") {
                    Ok(i) => i,
                    Err(r) => return r,
                };
                let p = &built.parts[i];
                match (call.name, &p.geo) {
                    ("volume", PartGeo::Solid(_)) if p.scan => scan_is_no_solid(&p.name, "volume"),
                    ("volume", PartGeo::Solid(_)) => HostReply::Value(Value::Num(p.volume)),
                    ("volume", PartGeo::Flat(_)) => HostReply::Error(format!("part \"{}\" is 2D and has no volume; use area()", p.name)),
                    ("area", _) => HostReply::Value(Value::Num(p.area)),
                    (_, PartGeo::Solid(_)) => match built.mesh_in_state(i, state).and_then(|m| m.bounds()) {
                        Some((lo, hi)) => HostReply::Value(Value::points3(&[lo, hi])),
                        None => HostReply::Unknown(format!("part \"{}\" is empty", p.name)),
                    },
                    (_, PartGeo::Flat(s)) => match xform::transform_shape(s, &built.pose(i, state).m).ok().and_then(|s| s.bounds()) {
                        Some(b) => HostReply::Value(Value::points2(&[b[0], b[1]])),
                        None => HostReply::Unknown(format!("part \"{}\" is empty", p.name)),
                    },
                }
            }
            "overlaps" => self.overlaps(a, (!matches!(call.state, "" | "assembled")).then_some(call.state)),
            "overlap" => {
                let (i, j) = match (part("a"), part("b")) {
                    (Ok(i), Ok(j)) => (i, j),
                    (Err(r), _) | (_, Err(r)) => return r,
                };
                if i == j {
                    return HostReply::Error(format!("overlap needs two different parts, got \"{}\" twice", built.parts[i].name));
                }
                if let Some(scan) = [i, j].into_iter().find(|k| built.parts[*k].scan) {
                    return scan_is_no_solid(&built.parts[scan].name, "inside to share");
                }
                match self.overlap(i, j, state) {
                    Ok(f) => match f.at {
                        Some(at) => HostReply::ValueMarks(Value::Num(f.volume), vec![Mark::on(at, &built.parts[i].name).labelled("shared region"), Mark::on(at, &built.parts[j].name).labelled("shared region")]),
                        None => HostReply::Value(Value::Num(f.volume)),
                    },
                    Err(e) => HostReply::Unknown(format!("the overlap of \"{}\" and \"{}\" could not be measured: {e}", built.parts[i].name, built.parts[j].name)),
                }
            }
            "gap" => {
                let (i, j) = match (part("a"), part("b")) {
                    (Ok(i), Ok(j)) => (i, j),
                    (Err(r), _) | (_, Err(r)) => return r,
                };
                if i == j {
                    return HostReply::Error(format!("gap needs two different parts, got \"{}\" twice", built.parts[i].name));
                }
                let (ia, ib) = match (self.index(built, i, state), self.index(built, j, state)) {
                    (Ok(x), Ok(y)) => (x, y),
                    (Err(r), _) | (_, Err(r)) => return r,
                };
                let found = if a.has("move") || a.has("rotate") {
                    // `rotate` turns the part about `about=`, or the centre of its bounding box
                    let pivot = match about(a) {
                        Ok(p) => p,
                        Err(r) => return r,
                    };
                    let pivot = pivot.unwrap_or_else(|| ia.bounds().map_or([0.0; 3], |(lo, hi)| [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0]));
                    let pose = an::Rigid::move_rotate(a.vec3("move").unwrap_or([0.0; 3]), a.vec3("rotate").unwrap_or([0.0; 3]), pivot);
                    an::gap_moved(&ia, &ib, &pose)
                } else {
                    an::gap(&ia, &ib)
                };
                match found {
                    Ok(g) => HostReply::ValueMarks(Value::Num(g.distance), vec![Mark::on(g.point_a, &built.parts[i].name).labelled("closest point").reaching(g.point_b), Mark::on(g.point_b, &built.parts[j].name).labelled("closest point")]),
                    Err(e) => HostReply::Unknown(format!("the gap between \"{}\" and \"{}\" could not be measured: {e}", built.parts[i].name, built.parts[j].name)),
                }
            }
            "travel" => {
                let i = match part("part") {
                    Ok(i) => i,
                    Err(r) => return r,
                };
                let name = &built.parts[i].name;
                if built.parts[i].scan {
                    return HostReply::Unknown(format!("\"{name}\" is a scan, and a scan is not a solid: it cannot be the part that moves (other parts can travel against it)"));
                }
                let moving = match self.index(built, i, state) {
                    Ok(x) => x,
                    Err(r) => return r,
                };
                // everything else that is solid and shown in this state can be hit
                let mut others = Vec::new();
                let mut other_parts = Vec::new();
                for j in 0..built.parts.len() {
                    // a piece is its part again: it is never an obstacle, and a piece that
                    // moves is not stopped by the part it was cut from
                    if j != i && built.parts[j].piece_of.is_none() && built.parts[i].piece_of != Some(j) && !built.pose(j, state).hidden && matches!(built.parts[j].geo, PartGeo::Solid(_)) {
                        match self.index(built, j, state) {
                            Ok(x) => {
                                others.push(x);
                                other_parts.push(j);
                            }
                            Err(r) => return r,
                        }
                    }
                }
                if others.is_empty() {
                    return HostReply::Unknown(format!("travel of \"{name}\": there is no other part it could hit"));
                }
                let refs: Vec<&an::MeshIndex> = others.iter().map(|x| &**x).collect();
                let opts = an::TravelOptions::default();
                let found = if a.has("around") || a.has("angle") {
                    if a.has("path") || a.has("turn") {
                        return HostReply::Error("travel takes either a path (with an optional turn=) or around= with angle=, not both".into());
                    }
                    let (Some(frame), Some(angle)) = (a.frame("around"), a.num("angle")) else {
                        return HostReply::Error("travel about a hinge needs both around= (a frame; its Z is the axis) and angle= in degrees".into());
                    };
                    an::travel_rotate(&moving, &refs, frame.origin, frame.z, angle, &opts)
                } else {
                    let path: Vec<[f64; 3]> = match a.get("path") {
                        Some(v) => match v.as_vec3().map(|p| vec![p]).or_else(|| v.as_points3()) {
                            Some(p) => p,
                            None => return HostReply::Error(format!("travel: the path must be a vector [x, y, z] or a list of them, got {}", v.describe())),
                        },
                        None => return HostReply::Error("travel needs a path, such as [0, 0, 20], or around= with angle=".into()),
                    };
                    match a.num("turn") {
                        Some(turn) if turn != 0.0 => {
                            if path.len() != 1 {
                                return HostReply::Error("travel with turn= takes one straight vector as its path".into());
                            }
                            // the screw axis runs along the path through `about=`, or the centre of the part's bounding box
                            let origin = match about(a) {
                                Ok(p) => p,
                                Err(r) => return r,
                            };
                            let origin = origin.unwrap_or_else(|| moving.bounds().map_or([0.0; 3], |(lo, hi)| [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0]));
                            an::travel_helix(&moving, &refs, origin, path[0], turn, &opts)
                        }
                        _ => an::travel_path(&moving, &refs, &path, &opts),
                    }
                };
                match found {
                    Ok(t) => match t.blocker {
                        Some(b) => {
                            // the far end: where the point that hits was before the part moved
                            let from = |p: [f64; 3]| {
                                let d = [0, 1, 2].map(|k| p[k] - t.pose.t[k]);
                                [0, 1, 2].map(|k| (0..3).map(|r| t.pose.m[r][k] * d[r]).sum::<f64>())
                            };
                            let mut marks = vec![Mark::on(b.point, name).labelled("contact").reaching(from(b.point))];
                            if let Some(j) = other_parts.get(b.mesh) {
                                marks.push(Mark::on(b.point, &built.parts[*j].name).labelled("blocks"));
                            }
                            // the last two marks are the two ends, as for every distance
                            if let Some(start) = marks[0].to {
                                marks.push(Mark::new(start).labelled("where that point set off"));
                            }
                            HostReply::ValueMarks(Value::Num(t.reached), marks)
                        }
                        None => HostReply::Value(Value::Num(t.reached)),
                    },
                    Err(e) => HostReply::Unknown(format!("the travel of \"{name}\" could not be measured: {e}")),
                }
            }
            "thickness" => {
                let i = match part("part") {
                    Ok(i) => i,
                    Err(r) => return r,
                };
                let name = &built.parts[i].name;
                if built.parts[i].scan {
                    return scan_is_no_solid(name, "walls to measure; fit both faces and take their distance");
                }
                // samples no farther apart than 1/200 of the part's size (and 0.5 mm): a part
                // drawn a hundred times smaller is measured as finely as the large one
                let scaled = built.parts[i].bounds.map(|(lo, hi)| ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt() / 200.0).filter(|s| *s > 0.0 && *s < 0.5);
                let opts = an::ThicknessOptions { spacing: a.num("spacing").or(scaled), ..Default::default() };
                let unknown = |e: an::Unknown| HostReply::Unknown(format!("the thickness of \"{name}\" could not be measured: {e}"));
                match &built.parts[i].geo {
                    PartGeo::Solid(_) => {
                        let index = match self.index(built, i, state) {
                            Ok(x) => x,
                            Err(r) => return r,
                        };
                        match an::thickness(&index, &opts) {
                            // point at the middle of the wall, as the README's example does
                            Ok(t) => HostReply::ValueMarks(
                                Value::Num(t.thickness),
                                vec![
                                    Mark::on([(t.at[0] + t.opposite[0]) / 2.0, (t.at[1] + t.opposite[1]) / 2.0, (t.at[2] + t.opposite[2]) / 2.0], name).labelled("thinnest wall"),
                                    Mark::on(t.at, name).labelled("wall face").reaching(t.opposite),
                                    Mark::on(t.opposite, name).labelled("opposite wall face"),
                                ],
                            ),
                            Err(e) => unknown(e),
                        }
                    }
                    PartGeo::Flat(shape) => match xform::transform_shape(shape, &built.pose(i, state).m) {
                        Ok(shape) => match an::thickness_2d(shape.contours(), &opts) {
                            Ok(t) => {
                                let (at, far) = ([t.at[0], t.at[1], 0.0], [t.opposite[0], t.opposite[1], 0.0]);
                                HostReply::ValueMarks(Value::Num(t.thickness), vec![Mark::on(at, name).labelled("wall face").reaching(far), Mark::on(far, name).labelled("opposite wall face")])
                            }
                            Err(e) => unknown(e),
                        },
                        Err(e) => HostReply::Unknown(format!("the thickness of \"{name}\" could not be measured: {e}")),
                    },
                }
            }
            "bodies" | "overhangs" => {
                let i = match part("part") {
                    Ok(i) => i,
                    Err(r) => return r,
                };
                let name = &built.parts[i].name;
                if built.parts[i].scan {
                    return scan_is_no_solid(name, if call.name == "bodies" { "bodies" } else { "print pose" });
                }
                if !matches!(built.parts[i].geo, PartGeo::Solid(_)) {
                    return HostReply::Error(format!("part \"{name}\" is 2D; {} needs a solid", call.name));
                }
                let record = reopenscad_lang::Record::from_pairs;
                if call.name == "bodies" {
                    // the separate solids of the part where the state puts it, largest first
                    let Some(mesh) = built.mesh_in_state(i, state) else {
                        return HostReply::Unknown(format!("part \"{name}\" could not be moved into the state"));
                    };
                    return match an::bodies(&mesh) {
                        Ok(found) => HostReply::ValueMarks(
                            Value::list(found.iter().map(|b| record(&[("volume", Value::Num(b.volume)), ("bounds", Value::points3(&[b.bounds.0, b.bounds.1])), ("triangles", Value::Num(b.triangles as f64)), ("cavities", Value::Num(b.cavities as f64))])).collect()),
                            found.iter().skip(1).take(3).map(|b| Mark::on([(b.bounds.0[0] + b.bounds.1[0]) / 2.0, (b.bounds.0[1] + b.bounds.1[1]) / 2.0, (b.bounds.0[2] + b.bounds.1[2]) / 2.0], name).labelled("separate body")).collect(),
                        ),
                        Err(e) => HostReply::Unknown(format!("the bodies of \"{name}\" could not be counted: {e}")),
                    };
                }
                // every unsupported patch in print pose, largest first, each where the design has it
                match self.hanging(built, i, a.num("angle")) {
                    Ok(all) => HostReply::ValueMarks(
                        Value::list(worst(&all).iter().map(|(h, r)| record(&[("area", Value::Num(r.area)), ("position", Value::vec3(r.position)), ("angle", Value::Num(r.steepest)), ("height", Value::Num(r.height)), ("size", Value::vec3(r.size)), ("part", Value::str(&h.part))])).collect()),
                        worst(&all).iter().take(3).map(|(h, r)| r.mark(&h.part)).collect(),
                    ),
                    Err(e) => HostReply::Unknown(format!("the overhangs of \"{name}\" could not be measured: {e}")),
                }
            }
            "overhang" | "edges" => {
                let i = match part("part") {
                    Ok(i) => i,
                    Err(r) => return r,
                };
                let name = &built.parts[i].name;
                if !matches!(built.parts[i].geo, PartGeo::Solid(_)) {
                    return HostReply::Error(format!("part \"{name}\" is 2D; {} needs a solid", call.name));
                }
                if call.name == "overhang" {
                    // measured in print pose; the point is reported where the design has it.
                    // The three largest patches are marked.
                    match self.hanging(built, i, a.num("angle")) {
                        Ok(all) => {
                            let (area, marks) = (Value::Num(all.iter().map(|h| h.area).sum()), worst(&all).iter().take(3).map(|(h, r)| r.mark(&h.part)).collect::<Vec<_>>());
                            if marks.is_empty() { HostReply::Value(area) } else { HostReply::ValueMarks(area, marks) }
                        }
                        Err(e) => HostReply::Unknown(format!("the overhang of \"{name}\" could not be measured: {e}")),
                    }
                } else {
                    let Some(mesh) = built.mesh_in_state(i, state) else {
                        return HostReply::Unknown(format!("part \"{name}\" could not be moved into the state"));
                    };
                    match an::edges(&mesh, a.num("angle").unwrap_or(60.0)) {
                        Ok(found) => {
                            let at = found.chains.first().map(|c| c.position);
                            let list = Value::list(
                                found
                                    .chains
                                    .iter()
                                    .map(|c| {
                                        reopenscad_lang::Record::from_pairs(&[
                                            ("position", Value::vec3(c.position)),
                                            ("length", Value::Num(c.length)),
                                            ("angle", Value::Num(c.max_angle_deg)),
                                            ("convex", Value::Bool(c.convex)),
                                            ("closed", Value::Bool(c.closed)),
                                        ])
                                    })
                                    .collect(),
                            );
                            match at {
                                Some(at) => HostReply::ValueAt(list, at),
                                None => HostReply::Value(list),
                            }
                        }
                        Err(e) => HostReply::Unknown(format!("the edges of \"{name}\" could not be measured: {e}")),
                    }
                }
            }
            "safety" | "deflection" | "displacement" | "bend" | "stress" | "reaction" | "mass" | "saved" | "thinnest" | "density" | "covers" | "excess" => HostReply::Unknown(format!("`{}` is read by `reopenscad check` and `reopenscad measure`, not here", call.name)),
            name if crate::flowing::is_flow_function(name) => HostReply::Unknown(format!("`{name}` is read by `reopenscad check` and `reopenscad measure`, not here")),
            other => HostReply::Error(format!("`{other}` is not a measurement this build knows")),
        }
    }
}

/// One region of a part or piece that would hang in the air, placed where the design has it.
#[derive(Clone, Debug)]
pub struct Overhang {
    pub area: f64,
    pub position: [f64; 3],
    /// Of the box round it, along the axes of the design.
    pub size: [f64; 3],
    pub steepest: f64,
    /// Of its lowest point above the bed.
    pub height: f64,
}

impl Overhang {
    pub fn text(&self) -> String {
        use crate::report::amount;
        let round = |x: f64| amount((x * 10.0).round() / 10.0);
        format!("overhang {} mm², {}° from vertical, {} mm above the bed", amount((self.area * 100.0).round() / 100.0), round(self.steepest), round(self.height))
    }
    fn mark(&self, part: &str) -> Mark {
        Mark::on(self.position, part).labelled(&self.text())
    }
}

/// What of one part, or of one piece of a split part, needs supports the way it is printed.
#[derive(Clone, Debug)]
pub struct Hangs {
    pub part: String,
    /// Towards the bed, in the design.
    pub down: [f64; 3],
    /// The lean from vertical that still prints, and who said so.
    pub angle: f64,
    pub from: &'static str,
    pub area: f64,
    pub count: usize,
    /// Largest first; the smallest are left out when there are very many.
    pub regions: Vec<Overhang>,
    /// The longest bridge and the largest hole a printer is trusted with, and what was left
    /// out of the count for it. None of that is in `area`, `count` or `regions`.
    pub limits: an::Limits,
    pub excused: an::Excused,
}

impl Hangs {
    /// `with its -Y side on the bed`
    pub fn pose(&self) -> String {
        let ways = ["+X", "-X", "+Y", "-Y", "+Z", "-Z"];
        match (0..6).find(|k| self.down[k / 2] * if k % 2 == 0 { 1.0 } else { -1.0 } > 0.9999) {
            Some(k) => format!("with its {} side on the bed", ways[k]),
            None => format!("with the bed towards {}", crate::drawn::way(self.down)),
        }
    }
}

impl Hangs {
    /// `counted: bridges over 10 mm ($bridge), round holes over 5 mm across ($hole); not counted: 3 bridges up to 8 mm`
    pub fn counted(&self) -> String {
        use crate::report::{amount, plural};
        let (l, x) = (&self.limits, &self.excused);
        let up = |v: f64| amount((v * 10.0).ceil() / 10.0);
        let what = |v: f64, over: &str, name: &str| if v > 0.0 { format!("{over} over {} mm ({name})", amount(v)) } else { format!("every {} ({name} = 0)", over.trim_end_matches('s')) };
        let mut text = format!("counted: {}, {}", what(l.bridge, "bridges", "$bridge"), what(l.hole, "round holes", "$hole"));
        let mut not = Vec::new();
        if x.bridges > 0 {
            not.push(format!("{} up to {} mm", plural(x.bridges, "bridge"), up(x.longest_bridge)));
        }
        if x.holes > 0 {
            not.push(format!("the {} of {} up to {} mm", if x.holes == 1 { "roof" } else { "roofs" }, plural(x.holes, "hole"), up(x.widest_hole)));
        }
        if x.specks > 0 {
            not.push(format!("{} smaller than a printed line ({} mm)", plural(x.specks, "speck"), amount(l.line)));
        }
        if !not.is_empty() {
            text.push_str(&format!("; not counted: {}", not.join(", ")));
        }
        text
    }
}

/// The limits a design prints with: `$overhang`, `$bridge` and `$hole`, or the usual ones.
pub fn print_limits(angle: Option<f64>, spans: [Option<f64>; 2]) -> an::Limits {
    let usual = an::Limits::new(angle.unwrap_or(45.0));
    an::Limits { bridge: spans[0].unwrap_or(usual.bridge), hole: spans[1].unwrap_or(usual.hole), ..usual }
}

fn worst(all: &[Hangs]) -> Vec<(&Hangs, &Overhang)> {
    let mut list: Vec<(&Hangs, &Overhang)> = all.iter().flat_map(|h| h.regions.iter().map(move |r| (h, r))).collect();
    list.sort_by(|a, b| b.1.area.total_cmp(&a.1.area));
    list
}

impl EngineHost<'_> {
    fn hanging(&self, built: &Built, part: usize, angle: Option<f64>) -> Result<Arc<Vec<Hangs>>, String> {
        let found = Arc::new(overhangs(built, part, angle)?);
        self.hangs.lock().unwrap().push((built.parts[part].name.clone(), found.clone()));
        Ok(found)
    }

    /// Forgets what was found so far, and gives it: what one measurement alone asked for.
    pub fn take_hanging(&self) -> Vec<Hangs> {
        let all = std::mem::take(&mut *self.hangs.lock().unwrap());
        let mut out: Vec<Hangs> = Vec::new();
        for h in all.iter().flat_map(|(_, h)| h.iter()).filter(|h| h.area > 0.0) {
            if !out.iter().any(|o| o.part == h.part && o.angle == h.angle) {
                out.push(h.clone());
            }
        }
        out
    }

    /// What a check that names these parts found to hang, and the parts of which nothing hangs
    /// because something was not counted; `at` is the worst place it told.
    pub fn found_hanging(&self, parts: &[String], at: Option<[f64; 3]>) -> Vec<Hangs> {
        let all = self.hangs.lock().unwrap();
        let mut out: Vec<Hangs> = Vec::new();
        for p in parts {
            // asked with several angles: the one whose worst region the check marks
            let told = |x: &Hangs| x.area > 0.0 || x.excused.count() > 0;
            let same = |h: &&(String, Arc<Vec<Hangs>>)| h.0 == *p && h.1.iter().any(told);
            let Some((_, found)) = all.iter().filter(same).find(|h| at.is_some() && worst(&h.1).first().map(|w| w.1.position) == at).or_else(|| all.iter().find(same)) else { continue };
            out.extend(found.iter().filter(|h| told(h)).cloned());
        }
        out
    }
}

/// What of a part hangs in print pose. A split part is printed as its pieces, so there is one
/// answer for each of them, in its own pose.
pub fn overhangs(built: &Built, part: usize, angle: Option<f64>) -> Result<Vec<Hangs>, String> {
    let (limit, from) = match (angle, built.overhang) {
        (Some(a), _) => (a, "angle="),
        (None, Some(a)) => (a, "$overhang"),
        (None, None) => (45.0, "the default; $overhang sets another"),
    };
    let pieces: Vec<usize> = (0..built.parts.len()).filter(|k| built.parts[*k].piece_of == Some(part)).collect();
    let units = if pieces.is_empty() || built.parts[part].piece_of.is_some() { vec![part] } else { pieces };
    let mut out = Vec::new();
    for u in units {
        let name = &built.parts[u].name;
        let mesh = built.print_mesh(u).ok_or_else(|| format!("\"{name}\" could not be put in print pose"))?;
        let pose = built.print_matrix(u);
        let back = xform::inverse(&pose).ok_or_else(|| format!("the print pose of \"{name}\" cannot be undone"))?;
        let o = an::overhang_with(&mesh, &print_limits(Some(limit), built.spans)).map_err(|e| e.to_string())?;
        let regions = o.regions.iter().map(|r| {
            let corners: Vec<[f64; 3]> = (0..8).map(|c| xform::apply(&back, [0, 1, 2].map(|k| if c >> k & 1 == 0 { r.bounds.0[k] } else { r.bounds.1[k] }))).collect();
            let size = [0, 1, 2].map(|k| corners.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max) - corners.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min));
            Overhang { area: r.area, position: xform::apply(&back, r.centroid), size, steepest: r.steepest_deg, height: r.height }
        });
        out.push(Hangs { part: name.clone(), down: [0, 1, 2].map(|k| 0.0 - pose[2][k]), angle: limit, from, area: o.area, count: o.region_count, regions: regions.collect(), limits: o.limits, excused: o.excused });
    }
    Ok(out)
}

/// `about=`: a point, or a frame whose origin is the point.
fn about(a: &reopenscad_lang::Args) -> Result<Option<[f64; 3]>, HostReply> {
    match a.get("about") {
        None => Ok(None),
        Some(v) => match v.as_vec3().or_else(|| v.as_frame().map(|f| f.origin)) {
            Some(p) => Ok(Some(p)),
            None => Err(HostReply::Error(format!("about= must be a point [x, y, z] or a frame, got {}", v.describe()))),
        },
    }
}
