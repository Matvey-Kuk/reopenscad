//! Printer profiles, read from the slicers installed on this machine, and the test whether
//! a part fits the bed.
//!
//! Nothing here is guessed: the area comes from the slicer's own profile files (Bambu Studio
//! and OrcaSlicer JSON, PrusaSlicer INI). Without a slicer there are no profiles.

use crate::json::Json;
use reopenscad_geom::Mesh;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// An axis-aligned rectangle on the bed: x0, y0, x1, y1 in mm.
pub type Rect = [f64; 4];

#[derive(Clone, Debug)]
pub struct Profile {
    pub name: String,
    /// `Bambu Studio`, `OrcaSlicer`, `PrusaSlicer`.
    pub slicer: String,
    pub file: PathBuf,
    /// The bed as the profile draws it.
    pub bed: Rect,
    /// The area the slicer accepts an object in: the bed, or on a machine with several
    /// nozzles the area every nozzle reaches.
    pub area: Rect,
    /// The area of each nozzle, when the machine has more than one.
    pub nozzles: Vec<Rect>,
    /// Largest height in mm.
    pub height: f64,
    /// Zones on the bed nothing may be placed in.
    pub excluded: Vec<Rect>,
    /// Zones the slicer avoids only with some options on; reported, not tested.
    pub conditional: Vec<(String, Rect)>,
}

/// Where a profile is, before it is read.
#[derive(Clone, Debug)]
pub struct Found {
    pub name: String,
    pub slicer: String,
    pub file: PathBuf,
    /// For an INI file: the section.
    section: Option<String>,
}

/// The folders slicers keep machine profiles in. `REOPENSCAD_SLICER_DIRS` (a `:` list)
/// replaces them, for tests and unusual installs.
pub fn roots() -> Vec<(String, PathBuf)> {
    if let Some(list) = std::env::var_os("REOPENSCAD_SLICER_DIRS") {
        return std::env::split_paths(&list).filter(|p| !p.as_os_str().is_empty()).map(|p| ("slicer".to_string(), p)).collect();
    }
    let mut out = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let named = [("Bambu Studio", "BambuStudio"), ("OrcaSlicer", "OrcaSlicer"), ("PrusaSlicer", "PrusaSlicer")];
    for (title, dir) in named {
        if let Some(h) = &home {
            // user profiles first: they win over the system ones of the same name
            for base in [h.join("Library/Application Support").join(dir), h.join(".config").join(dir), h.join("AppData/Roaming").join(dir)] {
                out.push((title.to_string(), base.join("user")));
                out.push((title.to_string(), base.join("system")));
                out.push((title.to_string(), base.join("vendor")));
            }
        }
        for app in [format!("/Applications/{dir}.app/Contents/Resources/profiles"), format!("/Applications/Original Prusa Drivers/{dir}.app/Contents/Resources/profiles"), format!("/usr/share/{dir}/profiles"), format!("/usr/share/{}/profiles", dir.to_lowercase())] {
            out.push((title.to_string(), PathBuf::from(app)));
        }
    }
    out
}

/// True if any slicer folder exists at all.
pub fn slicer_installed() -> bool {
    roots().iter().any(|(_, p)| p.is_dir())
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 5 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk(&p, depth + 1, out);
        } else {
            out.push(p);
        }
    }
}

/// Every machine profile of every slicer, by name. A name found twice keeps the first
/// (user profiles come first).
pub fn find_all() -> Vec<Found> {
    let mut seen: BTreeMap<String, Found> = BTreeMap::new();
    for (slicer, root) in roots() {
        let mut files = Vec::new();
        walk(&root, 0, &mut files);
        for f in files {
            let ext = f.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            if ext == "json" && f.parent().and_then(|p| p.file_name()).map_or(false, |d| d == "machine") {
                let Some(name) = f.file_stem().and_then(|s| s.to_str()) else { continue };
                // shared bases and g-code templates are not printers
                if name.starts_with("fdm_") || name.contains(" template ") || name.ends_with("_common") {
                    continue;
                }
                seen.entry(name.to_lowercase()).or_insert(Found { name: name.to_string(), slicer: slicer.clone(), file: f.clone(), section: None });
            } else if ext == "ini" {
                let Ok(text) = std::fs::read_to_string(&f) else { continue };
                for line in text.lines() {
                    if let Some(name) = line.trim().strip_prefix("[printer:").and_then(|l| l.strip_suffix(']')) {
                        if name.starts_with('*') {
                            continue;
                        }
                        seen.entry(name.to_lowercase()).or_insert(Found { name: name.to_string(), slicer: slicer.clone(), file: f.clone(), section: Some(name.to_string()) });
                    }
                }
            }
        }
    }
    seen.into_values().collect()
}

/// A bed given by its size, `256x256x256` (also `×`, `*`, spaces around): X, Y and height in
/// mm. It needs no slicer.
pub fn custom(text: &str) -> Option<Result<Profile, String>> {
    let parts: Vec<&str> = text.split(|c| matches!(c, 'x' | 'X' | '×' | '*')).map(|t| t.trim()).collect();
    if parts.len() != 3 || !parts.iter().all(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.')) {
        return None;
    }
    let n: Vec<f64> = parts.iter().filter_map(|t| t.parse().ok()).collect();
    if n.len() != 3 || n.iter().any(|v| !(*v > 0.0 && v.is_finite())) {
        return Some(Err(format!("a bed size is three lengths above zero in mm, as in 256x256x256, got \"{text}\"")));
    }
    let bed = [0.0, 0.0, n[0], n[1]];
    Some(Ok(Profile { name: "the given bed".into(), slicer: "none (size given)".into(), file: PathBuf::new(), bed, area: bed, nozzles: Vec::new(), height: n[2], excluded: Vec::new(), conditional: Vec::new() }))
}

/// Every usable profile with the size an object may have on it, for `--printer list`:
/// `(name, size, slicer)`. Profiles that differ only in the nozzle and have the same size are
/// one line (`Anker M5 (0.2, 0.25, 0.4, 0.6 nozzle)`).
pub fn list() -> Vec<(String, String, String)> {
    let mut rows: Vec<(String, Vec<String>, String, String)> = Vec::new();
    for f in find_all() {
        // a file that describes a machine model is not a profile; one that cannot be read is no use
        if f.section.is_none() && std::fs::read_to_string(&f.file).map_or(true, |t| t.contains("\"machine_model\"")) {
            continue;
        }
        let Ok(p) = load(&f) else { continue };
        let size = p.size_text();
        // "Anker M5 0.4 nozzle" is the model "Anker M5" with the nozzle 0.4
        let words: Vec<&str> = f.name.split_whitespace().collect();
        let (model, nozzle) = match words.as_slice() {
            [head @ .., n, "nozzle"] if n.parse::<f64>().is_ok() && !head.is_empty() => (head.join(" "), Some(n.to_string())),
            _ => (f.name.clone(), None),
        };
        match (nozzle, rows.iter_mut().find(|r| r.0 == model && r.2 == size && r.3 == p.slicer && !r.1.is_empty())) {
            (Some(n), Some(row)) => row.1.push(n),
            (Some(n), None) => rows.push((model, vec![n], size, p.slicer)),
            (None, _) => rows.push((model, Vec::new(), size, p.slicer)),
        }
    }
    rows.into_iter()
        .map(|(model, mut nozzles, size, slicer)| {
            nozzles.sort_by(|a, b| a.parse::<f64>().unwrap_or(0.0).total_cmp(&b.parse::<f64>().unwrap_or(0.0)));
            let name = match nozzles.len() {
                0 => model,
                1 => format!("{model} {} nozzle", nozzles[0]),
                _ => format!("{model} ({} nozzle)", nozzles.join(", ")),
            };
            (name, size, slicer)
        })
        .collect()
}

/// How `--printer NAME` went.
pub enum Choice {
    One(Profile),
    /// No slicer folder on this machine.
    NoSlicer,
    /// Nothing, or more than one, matches: the candidates.
    Unclear(Vec<String>, usize),
    /// The profile is there but cannot be used; why.
    Broken(String),
}

/// Pick a profile by name: the exact name, or the only one that has every word of it.
pub fn choose(query: &str) -> Choice {
    match custom(query) {
        Some(Ok(p)) => return Choice::One(p),
        Some(Err(e)) => return Choice::Broken(e),
        None => {}
    }
    if !slicer_installed() {
        return Choice::NoSlicer;
    }
    let all = find_all();
    let q = query.trim().to_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    // a file that describes a machine model (its picture, its nozzle sizes) is not a profile
    let is_profile = |f: &&Found| f.section.is_some() || std::fs::read_to_string(&f.file).map_or(false, |t| !t.contains("\"machine_model\""));
    let exact: Vec<&Found> = all.iter().filter(|f| f.name.to_lowercase() == q).filter(is_profile).collect();
    let matching: Vec<&Found> = if exact.len() == 1 { exact } else { all.iter().filter(|f| !words.is_empty() && words.iter().all(|w| f.name.to_lowercase().contains(w))).filter(is_profile).collect() };
    // "H2D 0.8" should not be ambiguous with "H2D Pro 0.8": prefer the names that have nothing but the words and the usual fillers
    let pick = if matching.len() > 1 {
        let shortest = matching.iter().map(|f| f.name.len()).min().unwrap();
        let tight: Vec<&&Found> = matching.iter().filter(|f| f.name.len() == shortest).collect();
        let rest_have_more = matching.iter().filter(|f| f.name.len() != shortest).all(|f| f.name.to_lowercase().split_whitespace().count() > tight[0].name.split_whitespace().count());
        if tight.len() == 1 && rest_have_more && tight[0].name.split_whitespace().filter(|w| !words.iter().any(|q| w.to_lowercase().contains(q))).all(|w| ["bambu", "lab", "nozzle", "original", "prusa"].contains(&w.to_lowercase().as_str())) {
            Some(*tight[0])
        } else {
            None
        }
    } else {
        matching.first().copied()
    };
    match pick {
        Some(found) => match load(found) {
            Ok(p) => Choice::One(p),
            Err(e) => Choice::Broken(e),
        },
        None if matching.is_empty() => Choice::Unclear(all.iter().filter(is_profile).map(|f| f.name.clone()).collect(), 0),
        None => Choice::Unclear(matching.iter().map(|f| f.name.clone()).collect(), matching.len()),
    }
}

fn point(text: &str) -> Option<[f64; 2]> {
    let (x, y) = text.trim().split_once('x')?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

fn rect_of(points: &[[f64; 2]]) -> Option<Rect> {
    if points.len() < 3 {
        return None;
    }
    let mut r = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in points {
        r = [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])];
    }
    (r[2] > r[0] && r[3] > r[1]).then_some(r)
}

/// A JSON value that is a list of strings, or one string.
fn strings(v: &Json) -> Vec<String> {
    match v {
        Json::Arr(a) => a.iter().filter_map(|x| x.as_str().map(|s| s.to_string())).collect(),
        other => other.as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
    }
}

/// The settings of a Bambu Studio / OrcaSlicer profile with everything it inherits; the
/// profile's own values win.
fn json_settings(file: &Path, depth: usize) -> Result<BTreeMap<String, Json>, String> {
    if depth > 12 {
        return Err(format!("{}: profiles inherit from each other in a circle", file.display()));
    }
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {}", file.display(), e.kind()))?;
    let json = Json::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let Json::Obj(fields) = json else { return Err(format!("{}: not a profile", file.display())) };
    let mut own: BTreeMap<String, Json> = fields.into_iter().collect();
    let parent = own.get("inherits").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string());
    if let Some(parent) = parent {
        // the parent is a file of that name: next to this one, or in a system folder of the same slicer
        let mut places: Vec<PathBuf> = file.parent().map(|d| d.join(format!("{parent}.json"))).into_iter().collect();
        for (_, root) in roots() {
            let mut files = Vec::new();
            if !places[0].is_file() {
                walk(&root, 0, &mut files);
            }
            places.extend(files.into_iter().filter(|f| f.file_stem().and_then(|s| s.to_str()) == Some(parent.as_str()) && f.extension().map_or(false, |e| e == "json")));
        }
        let Some(found) = places.into_iter().find(|p| p.is_file()) else {
            return Err(format!("{}: it inherits from \"{parent}\", which was not found", file.display()));
        };
        let mut base = json_settings(&found, depth + 1)?;
        base.append(&mut own);
        own = base;
    }
    Ok(own)
}

/// The settings of one `[printer:NAME]` section of a PrusaSlicer bundle, with what it inherits.
fn ini_settings(text: &str, section: &str, depth: usize) -> Result<BTreeMap<String, String>, String> {
    if depth > 12 {
        return Err(format!("printer \"{section}\" inherits in a circle"));
    }
    let header = format!("[printer:{section}]");
    let mut own = BTreeMap::new();
    let mut inside = false;
    let mut found = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
            found |= inside;
        } else if inside && !line.starts_with('#') && !line.starts_with(';') {
            if let Some((k, v)) = line.split_once('=') {
                own.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    if !found {
        return Err(format!("the profile has no printer \"{section}\""));
    }
    let mut all = BTreeMap::new();
    if let Some(parents) = own.get("inherits").cloned() {
        for parent in parents.split(';').map(|p| p.trim()).filter(|p| !p.is_empty()) {
            all.append(&mut ini_settings(text, parent, depth + 1)?);
        }
    }
    all.append(&mut own);
    Ok(all)
}

pub fn load(found: &Found) -> Result<Profile, String> {
    let missing = |what: &str| format!("the profile \"{}\" ({}) has no {what}", found.name, found.file.display());
    if let Some(section) = &found.section {
        let text = std::fs::read_to_string(&found.file).map_err(|e| format!("{}: {}", found.file.display(), e.kind()))?;
        let s = ini_settings(&text, section, 0)?;
        let pts: Vec<[f64; 2]> = s.get("bed_shape").map(|b| b.split(',').filter_map(point).collect()).unwrap_or_default();
        let bed = rect_of(&pts).ok_or_else(|| missing("bed_shape"))?;
        let height = s.get("max_print_height").and_then(|h| h.parse::<f64>().ok()).filter(|h| *h > 0.0).ok_or_else(|| missing("max_print_height"))?;
        return Ok(Profile { name: found.name.clone(), slicer: found.slicer.clone(), file: found.file.clone(), bed, area: bed, nozzles: Vec::new(), height, excluded: Vec::new(), conditional: Vec::new() });
    }
    let s = json_settings(&found.file, 0)?;
    let points = |key: &str| -> Vec<[f64; 2]> { s.get(key).map(|v| strings(v).iter().filter_map(|p| point(p)).collect()).unwrap_or_default() };
    let bed = rect_of(&points("printable_area")).ok_or_else(|| missing("printable_area"))?;
    let number = |v: &Json| v.as_f64().or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()));
    let mut height = s.get("printable_height").and_then(number).filter(|h| *h > 0.0).ok_or_else(|| missing("printable_height"))?;
    // one polygon per nozzle: "0x0,325x0,325x320,0x320"
    let nozzles: Vec<Rect> = s.get("extruder_printable_area").map(|v| strings(v).iter().filter_map(|poly| rect_of(&poly.split(',').filter_map(point).collect::<Vec<_>>())).collect()).unwrap_or_default();
    if let Some(v) = s.get("extruder_printable_height") {
        for h in strings(v).iter().filter_map(|t| t.trim().parse::<f64>().ok()).filter(|h| *h > 0.0) {
            height = height.min(h);
        }
    }
    let mut area = bed;
    for n in &nozzles {
        area = [area[0].max(n[0]), area[1].max(n[1]), area[2].min(n[2]), area[3].min(n[3])];
    }
    if !(area[2] > area[0] && area[3] > area[1]) {
        return Err(format!("the profile \"{}\" has nozzle areas that do not overlap", found.name));
    }
    // exclude zones come as one list of corners, four per rectangle
    let zones = |key: &str| -> Vec<Rect> { points(key).chunks(4).filter_map(rect_of).collect() };
    let mut conditional = Vec::new();
    for (key, what) in [("wrapping_exclude_area", "wrapping detection"), ("head_wrap_detect_zone", "nozzle wrap detection")] {
        for z in zones(key) {
            conditional.push((what.to_string(), z));
        }
    }
    Ok(Profile { name: found.name.clone(), slicer: found.slicer.clone(), file: found.file.clone(), bed, area, nozzles, height, excluded: zones("bed_exclude_area"), conditional })
}

impl Profile {
    /// `300 × 320 × 320 mm`
    pub fn size_text(&self) -> String {
        format!("{} × {} × {} mm", crate::report::mm(self.area[2] - self.area[0]), crate::report::mm(self.area[3] - self.area[1]), crate::report::mm(self.height))
    }

    /// The rectangles an object may lie in: the accepted area with each excluded zone cut
    /// off one way or another.
    fn free_rects(&self) -> Vec<Rect> {
        let mut rects = vec![self.area];
        for z in &self.excluded {
            let mut next = Vec::new();
            for r in &rects {
                if z[2] <= r[0] || z[0] >= r[2] || z[3] <= r[1] || z[1] >= r[3] {
                    next.push(*r);
                    continue;
                }
                for c in [[r[0], r[1], z[0], r[3]], [z[2], r[1], r[2], r[3]], [r[0], r[1], r[2], z[1]], [r[0], z[3], r[2], r[3]]] {
                    if c[2] - c[0] > 1e-9 && c[3] - c[1] > 1e-9 {
                        next.push(c);
                    }
                }
            }
            rects = next;
        }
        rects
    }
}

/// How one part lies on a printer.
#[derive(Clone, Debug)]
pub struct Fit {
    pub name: String,
    /// Size in print pose, turned about Z to the best angle: x, y, z.
    pub size: [f64; 3],
    /// Degrees about Z it was turned to fit best.
    pub turn: f64,
    /// Room left in x, y and z; negative where it does not fit.
    pub room: [f64; 3],
    /// True if it only misses because of an excluded zone or because one nozzle cannot reach.
    pub fits_one_nozzle: bool,
}

impl Fit {
    pub fn fits(&self) -> bool {
        self.room.iter().all(|r| *r >= 0.0)
    }
    /// The smallest room, and its axis.
    pub fn tightest(&self) -> (f64, usize) {
        let mut best = (self.room[0], 0);
        for k in 1..3 {
            if self.room[k] < best.0 {
                best = (self.room[k], k);
            }
        }
        best
    }
}

/// Convex hull of the footprint (Andrew's chain); the extents at any angle are those of the hull.
fn footprint(mesh: &Mesh) -> Vec<[f64; 2]> {
    let mut pts: Vec<[f64; 2]> = mesh.verts.iter().map(|v| [v[0], v[1]]).collect();
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f64; 2]> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &[f64; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for p in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], *p) <= 0.0 {
                hull.pop();
            }
            hull.push(*p);
        }
        hull.pop();
    }
    hull
}

fn extents(hull: &[[f64; 2]], deg: f64) -> [f64; 2] {
    let (s, c) = deg.to_radians().sin_cos();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in hull {
        let q = [p[0] * c - p[1] * s, p[0] * s + p[1] * c];
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    [hi[0] - lo[0], hi[1] - lo[1]]
}

/// Lay a part in print pose on the printer, turning it about Z to the angle that leaves the
/// most room.
pub fn fit(name: &str, mesh: &Mesh, profile: &Profile) -> Fit {
    let hull = footprint(mesh);
    let height = mesh.bounds().map_or(0.0, |(lo, hi)| hi[2] - lo[2]);
    // candidate angles: every half degree, and every hull edge laid along X or Y
    let mut angles: Vec<f64> = (0..360).map(|k| k as f64 * 0.5).collect();
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let edge = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
        angles.push((-edge).rem_euclid(180.0));
        angles.push((90.0 - edge).rem_euclid(180.0));
    }
    let best_in = |rects: &[Rect]| -> (f64, [f64; 2], [f64; 2]) {
        let mut best = (0.0, [0.0; 2], [f64::NEG_INFINITY; 2]);
        for &a in &angles {
            let e = extents(&hull, a);
            for r in rects {
                let room = [r[2] - r[0] - e[0], r[3] - r[1] - e[1]];
                // prefer the angle with the largest smallest room; a plain 0 wins ties
                if room[0].min(room[1]) > best.2[0].min(best.2[1]) + 1e-9 {
                    best = (a, e, room);
                }
            }
        }
        best
    };
    let (turn, size, room) = best_in(&profile.free_rects());
    // a tolerance for the last digits of a rotation
    let snap = |r: f64| if r.abs() < 1e-7 { 0.0 } else { r };
    let room = [snap(room[0]), snap(room[1]), snap(profile.height - height)];
    let mut fits_one_nozzle = false;
    if room[0] < 0.0 || room[1] < 0.0 {
        let mut wider = profile.nozzles.clone();
        wider.push(profile.bed);
        let (_, _, r) = best_in(&wider);
        fits_one_nozzle = r[0] >= -1e-7 && r[1] >= -1e-7 && room[2] >= 0.0;
    }
    Fit { name: name.to_string(), size: [size[0], size[1], height], turn, room, fits_one_nozzle }
}

/// What running the slicer said about one part.
#[derive(Clone, Debug, PartialEq)]
pub enum Sliced {
    /// It placed the part and sliced it.
    Ok,
    /// It refused: its words.
    Refused(String),
    /// It could not be asked, or its answer does not settle it: why.
    Unknown(String),
}

/// The slicer's program, for a profile of Bambu Studio or OrcaSlicer.
fn slicer_binary(profile: &Profile) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("REOPENSCAD_SLICER_BIN") {
        return Some(PathBuf::from(p));
    }
    let apps: &[&str] = match profile.slicer.as_str() {
        "Bambu Studio" => &["/Applications/BambuStudio.app/Contents/MacOS/BambuStudio", "/usr/bin/bambu-studio"],
        "OrcaSlicer" => &["/Applications/OrcaSlicer.app/Contents/MacOS/OrcaSlicer", "/usr/bin/orca-slicer"],
        _ => &[],
    };
    apps.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// A process or filament preset of the same vendor folder that lists this machine as compatible.
fn compatible(profile: &Profile, kind: &str, prefer: &[&str]) -> Option<PathBuf> {
    let dir = profile.file.parent()?.parent()?.join(kind);
    let mut files = Vec::new();
    walk(&dir, 0, &mut files);
    let needle = format!("\"{}\"", profile.name);
    let mut hits: Vec<PathBuf> = files.into_iter().filter(|f| f.extension().map_or(false, |e| e == "json")).filter(|f| std::fs::read_to_string(f).map_or(false, |t| t.contains("compatible_printers") && t.contains(&needle))).collect();
    hits.sort();
    for word in prefer {
        if let Some(h) = hits.iter().find(|h| h.file_name().and_then(|n| n.to_str()).map_or(false, |n| n.contains(word))) {
            return Some(h.clone());
        }
    }
    hits.into_iter().next()
}

/// Ask the slicer itself: load one part (an STL in print pose), let it arrange and slice.
///
/// The flags are those of `BambuStudio --help` (02.09) and OrcaSlicer, which shares them:
/// `--load-settings "machine;process" --load-filaments f --arrange 1 --orient 0 --slice 0
/// --outputdir DIR file.stl`; the verdict is `return_code` in DIR/result.json.
pub fn slice(profile: &Profile, name: &str, mesh: &Mesh, work: &Path) -> Sliced {
    if profile.file.as_os_str().is_empty() {
        return Sliced::Unknown("a bed given by its size has no slicer profile to slice with; name a printer from `--printer list`".into());
    }
    let Some(bin) = slicer_binary(profile) else {
        return Sliced::Unknown(format!("{} has no command-line program on this machine that this build knows how to run", profile.slicer));
    };
    let (Some(process), Some(filament)) = (compatible(profile, "process", &["Standard"]), compatible(profile, "filament", &["PLA Basic", "PLA"])) else {
        return Sliced::Unknown(format!("no process or filament preset of {} names \"{}\" as compatible", profile.slicer, profile.name));
    };
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    let dir = work.join(&safe);
    let _ = std::fs::remove_dir_all(&dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Sliced::Unknown(format!("cannot make {}: {}", dir.display(), e.kind()));
    }
    let stl = dir.join(format!("{safe}.stl"));
    if let Err(e) = std::fs::write(&stl, crate::export::stl::binary(&[mesh], name)) {
        return Sliced::Unknown(format!("cannot write {}: {}", stl.display(), e.kind()));
    }
    let mut child = match std::process::Command::new(&bin)
        .arg("--load-settings")
        .arg(format!("{};{}", profile.file.display(), process.display()))
        .arg("--load-filaments")
        .arg(&filament)
        .args(["--arrange", "1", "--orient", "0", "--allow-rotations", "--slice", "0", "--outputdir"])
        .arg(&dir)
        .arg(&stl)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return Sliced::Unknown(format!("{} did not start: {}", bin.display(), e.kind())),
    };
    // a slicer that opens a window instead of answering must not hang the check
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed().as_secs() > 600 => {
                let _ = child.kill();
                let _ = child.wait();
                return Sliced::Unknown(format!("{} did not finish in 10 minutes", profile.slicer));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => return Sliced::Unknown(format!("{}: {}", bin.display(), e.kind())),
        }
    }
    let result = dir.join("result.json");
    let Some(json) = std::fs::read_to_string(&result).ok().and_then(|t| Json::parse(&t).ok()) else {
        return Sliced::Unknown(format!("{} ran but left no result (it may not run without a window here)", profile.slicer));
    };
    let words = json.get("error_string").and_then(|e| e.as_str()).unwrap_or("").trim().to_string();
    match json.get("return_code").and_then(|c| c.as_f64()).map(|c| c as i64) {
        Some(0) => Sliced::Ok,
        // -50: nothing is fully inside the print volume
        Some(-50) => Sliced::Refused(words),
        Some(code) => Sliced::Unknown(format!("{} answered {code}: {words}", profile.slicer)),
        None => Sliced::Unknown(format!("{} left a result without a return code", profile.slicer)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prusa_sections_inherit() {
        let text = "[printer:*common*]\nbed_shape = 0x0,250x0,250x210,0x210\nmax_print_height = 200\n\n[printer:Original Prusa MK4 0.4 nozzle]\ninherits = *common*\nmax_print_height = 220\n";
        let s = ini_settings(text, "Original Prusa MK4 0.4 nozzle", 0).unwrap();
        assert_eq!((s["bed_shape"].as_str(), s["max_print_height"].as_str()), ("0x0,250x0,250x210,0x210", "220"));
        assert!(ini_settings(text, "Nope", 0).is_err());
    }

    #[test]
    fn excluded_corner_leaves_two_ways_to_lie() {
        let p = Profile { name: "t".into(), slicer: "t".into(), file: PathBuf::new(), bed: [0.0, 0.0, 256.0, 256.0], area: [0.0, 0.0, 256.0, 256.0], nozzles: vec![], height: 250.0, excluded: vec![[0.0, 0.0, 18.0, 28.0]], conditional: vec![] };
        let rects = p.free_rects();
        assert!(rects.contains(&[18.0, 0.0, 256.0, 256.0]) && rects.contains(&[0.0, 28.0, 256.0, 256.0]) && rects.len() == 2, "{rects:?}");
    }
}
