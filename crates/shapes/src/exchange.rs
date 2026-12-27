//! Exchange formats as bytes: binary glTF (`.glb`) and STEP (`.step`).
//!
//! Both take parts as `(name, mesh, colour, transform)`. The transform is
//! applied to the points before writing, so the files hold plain geometry
//! in one coordinate system. Colours are sRGB with alpha, 0..1.
//!
//! # GLB
//!
//! glTF 2.0, one node and one mesh per part, flat shading (every triangle
//! has its own three vertices and its true normal), one material per part.
//! glTF is in metres with Y up; a root node converts from our millimetres
//! with Z up, so the model stands upright and has its real size in any
//! viewer.
//!
//! # STEP
//!
//! ISO 10303-21, schema AP214 (`AUTOMOTIVE_DESIGN`). Every part becomes a
//! `MANIFOLD_SOLID_BREP` (a `BREP_WITH_VOIDS` when it has closed cavities;
//! one solid per separate body). Triangles that lie in one plane and are
//! neighbours become one `ADVANCED_FACE` on a `PLANE`, with its outline and
//! holes as loops of straight edges. Every edge is one `EDGE_CURVE` used by
//! exactly two faces in opposite directions, so the result is a closed
//! shell and imports as a solid.
//!
//! Curved surfaces stay faceted: a cylinder arrives as flat strips, not as
//! a cylindrical face.
//!
//! "In one plane" means within a billionth of the part's size of the plane
//! of the largest triangle of the face: after booleans the corners of a
//! flat face are only as flat as rounding to `f64` leaves them.

use crate::bool2d::FxMap;
use crate::error::{Result, ShapeError};
use crate::transform::{Affine, V3};
use crate::v3::*;
use reopenscad_geom::Mesh;
use std::fmt::Write as _;

/// `(name, mesh, [r, g, b, a], transform)`
pub type ExportPart<'a> = (&'a str, &'a Mesh, [f32; 4], Affine);

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn f32_text(v: f32) -> String {
    if v.is_finite() {
        format!("{v}")
    } else {
        "0".into()
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Binary glTF 2.0. Parts without triangles are left out.
pub fn write_glb(parts: &[ExportPart]) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut meshes, mut materials, mut nodes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (name, mesh, rgba, m) in parts {
        if mesh.tris.is_empty() {
            continue;
        }
        let flip = m.det() < 0.0;
        let start = bin.len();
        let mut normals: Vec<u8> = Vec::with_capacity(mesh.tris.len() * 36);
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        let mut count = 0usize;
        for t in &mesh.tris {
            let mut p = [m.apply(mesh.verts[t[0] as usize]), m.apply(mesh.verts[t[1] as usize]), m.apply(mesh.verts[t[2] as usize])];
            if flip {
                p.swap(1, 2);
            }
            let n = unit(cross(sub(p[1], p[0]), sub(p[2], p[0]))).unwrap_or([0.0, 0.0, 1.0]);
            for q in p {
                for k in 0..3 {
                    let v = q[k] as f32;
                    let v = if v.is_finite() { v } else { 0.0 };
                    lo[k] = lo[k].min(v);
                    hi[k] = hi[k].max(v);
                    bin.extend(v.to_le_bytes());
                    normals.extend((n[k] as f32).to_le_bytes());
                }
            }
            count += 3;
        }
        let bytes = bin.len() - start;
        bin.extend(&normals);
        let view = views.len();
        views.push(format!("{{\"buffer\":0,\"byteOffset\":{start},\"byteLength\":{bytes},\"target\":34962}}"));
        views.push(format!("{{\"buffer\":0,\"byteOffset\":{},\"byteLength\":{bytes},\"target\":34962}}", start + bytes));
        let acc = accessors.len();
        accessors.push(format!(
            "{{\"bufferView\":{view},\"componentType\":5126,\"count\":{count},\"type\":\"VEC3\",\"min\":[{},{},{}],\"max\":[{},{},{}]}}",
            f32_text(lo[0]),
            f32_text(lo[1]),
            f32_text(lo[2]),
            f32_text(hi[0]),
            f32_text(hi[1]),
            f32_text(hi[2])
        ));
        accessors.push(format!("{{\"bufferView\":{},\"componentType\":5126,\"count\":{count},\"type\":\"VEC3\"}}", view + 1));
        let index = meshes.len();
        let alpha = rgba[3].clamp(0.0, 1.0);
        materials.push(format!(
            "{{\"name\":{},{}\"pbrMetallicRoughness\":{{\"baseColorFactor\":[{},{},{},{}],\"metallicFactor\":0,\"roughnessFactor\":0.6}}}}",
            json_string(name),
            if alpha < 1.0 { "\"alphaMode\":\"BLEND\"," } else { "" },
            f32_text(srgb_to_linear(rgba[0])),
            f32_text(srgb_to_linear(rgba[1])),
            f32_text(srgb_to_linear(rgba[2])),
            f32_text(alpha)
        ));
        meshes.push(format!(
            "{{\"name\":{},\"primitives\":[{{\"attributes\":{{\"POSITION\":{acc},\"NORMAL\":{}}},\"material\":{index},\"mode\":4}}]}}",
            json_string(name),
            acc + 1
        ));
        nodes.push(format!("{{\"name\":{},\"mesh\":{index}}}", json_string(name)));
    }
    let children: Vec<String> = (0..nodes.len()).map(|i| i.to_string()).collect();
    let root = nodes.len();
    // millimetres with Z up -> metres with Y up
    nodes.push(format!(
        "{{\"name\":\"model\",\"matrix\":[0.001,0,0,0,0,0,-0.001,0,0,0.001,0,0,0,0,0,1]{}}}",
        if children.is_empty() { String::new() } else { format!(",\"children\":[{}]", children.join(",")) }
    ));
    let mut json = String::from("{\"asset\":{\"version\":\"2.0\",\"generator\":\"ReOpenSCAD\"},\"scene\":0,");
    let _ = write!(json, "\"scenes\":[{{\"nodes\":[{root}]}}],\"nodes\":[{}]", nodes.join(","));
    if !meshes.is_empty() {
        let _ = write!(
            json,
            ",\"meshes\":[{}],\"materials\":[{}],\"accessors\":[{}],\"bufferViews\":[{}],\"buffers\":[{{\"byteLength\":{}}}]",
            meshes.join(","),
            materials.join(","),
            accessors.join(","),
            views.join(","),
            bin.len()
        );
    }
    json.push('}');
    let mut json = json.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut out: Vec<u8> = Vec::with_capacity(total);
    out.extend(0x4654_6C67u32.to_le_bytes());
    out.extend(2u32.to_le_bytes());
    out.extend((total as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(0x4E4F_534Au32.to_le_bytes());
    out.extend(&json);
    if !bin.is_empty() {
        // 12 floats per vertex: always a multiple of 4
        out.extend((bin.len() as u32).to_le_bytes());
        out.extend(0x004E_4942u32.to_le_bytes());
        out.extend(&bin);
    }
    out
}

// ---------------------------------------------------------------- STEP

fn real(v: f64) -> String {
    if !v.is_finite() {
        return "0.".into();
    }
    let mut text = format!("{v}");
    if text == "-0" {
        text = "0".into();
    }
    if !text.contains('.') {
        text.push('.');
    }
    text
}

fn triple(p: V3) -> String {
    format!("({},{},{})", real(p[0]), real(p[1]), real(p[2]))
}

/// Part 21 string: quotes and backslashes doubled, anything outside
/// printable ASCII as `\X2\....\X0\`.
fn step_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending = String::new();
    let flush = |out: &mut String, pending: &mut String| {
        if !pending.is_empty() {
            out.push_str("\\X2\\");
            out.push_str(pending);
            out.push_str("\\X0\\");
            pending.clear();
        }
    };
    for c in text.chars() {
        if matches!(c, ' '..='~') {
            flush(&mut out, &mut pending);
            match c {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                c => out.push(c),
            }
        } else if (c as u32) >= 0x20 && c != '\u{7f}' {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                let _ = write!(pending, "{u:04X}");
            }
        }
    }
    flush(&mut out, &mut pending);
    out
}

fn ids(list: &[u32]) -> String {
    let mut text = String::with_capacity(list.len() * 7 + 2);
    text.push('(');
    for (i, id) in list.iter().enumerate() {
        if i > 0 {
            text.push(',');
        }
        let _ = write!(text, "#{id}");
    }
    text.push(')');
    text
}

struct Part21 {
    text: String,
    next: u32,
}

impl Part21 {
    fn add(&mut self, body: std::fmt::Arguments<'_>) -> u32 {
        let id = self.next;
        self.next += 1;
        let _ = writeln!(self.text, "#{id}={body};");
        id
    }
}

macro_rules! ent {
    ($w:expr, $($a:tt)*) => { $w.add(format_args!($($a)*)) };
}

/// One flat face: its plane and its loops as vertex indices.
struct FlatFace {
    normal: V3,
    outer: Vec<u32>,
    holes: Vec<Vec<u32>>,
    /// triangles of the face, for the volume of its shell
    tris: Vec<u32>,
}

/// The flat faces of a closed mesh (see the module documentation).
fn flat_faces(verts: &[V3], tris: &[[u32; 3]], name: &str) -> Result<Vec<FlatFace>> {
    let nt = tris.len();
    let open = || ShapeError::geometry(format!("STEP: the part \"{name}\" is not a closed solid"));
    let mut twin: FxMap<(u32, u32), u32> = FxMap::with_capacity_and_hasher(nt * 3, Default::default());
    for (ti, t) in tris.iter().enumerate() {
        for k in 0..3 {
            if twin.insert((t[k], t[(k + 1) % 3]), (ti * 3 + k) as u32).is_some() {
                return Err(open());
            }
        }
    }
    let twin_of = |ti: usize, k: usize| -> Option<(usize, usize)> {
        let t = tris[ti];
        twin.get(&(t[(k + 1) % 3], t[k])).map(|h| (*h as usize / 3, *h as usize % 3))
    };
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in verts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let size = len(sub(hi, lo)).max(f64::MIN_POSITIVE);
    let tol = 1e-9 * size;
    let raw_normal = |ti: usize| -> V3 {
        let t = tris[ti];
        cross(sub(verts[t[1] as usize], verts[t[0] as usize]), sub(verts[t[2] as usize], verts[t[0] as usize]))
    };
    // largest triangles first: they define the planes best
    let mut order: Vec<usize> = (0..nt).collect();
    let area: Vec<f64> = (0..nt).map(|t| len(raw_normal(t))).collect();
    order.sort_by(|a, b| area[*b].partial_cmp(&area[*a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    const NONE: u32 = u32::MAX;
    let mut region = vec![NONE; nt];
    let mut regions: Vec<(V3, Vec<u32>)> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    for &seed in &order {
        if region[seed] != NONE {
            continue;
        }
        let Some(n) = unit(raw_normal(seed)) else {
            return Err(ShapeError::geometry(format!("STEP: the part \"{name}\" has a sliver triangle that lies in no flat face around it")));
        };
        let d = dot(n, verts[tris[seed][0] as usize]);
        let id = regions.len() as u32;
        let mut members = vec![seed as u32];
        region[seed] = id;
        stack.push(seed);
        while let Some(ti) = stack.pop() {
            for k in 0..3 {
                let (o, _) = twin_of(ti, k).ok_or_else(open)?;
                if region[o] != NONE {
                    continue;
                }
                let flat = tris[o].iter().all(|v| (dot(n, verts[*v as usize]) - d).abs() <= tol);
                // (a sliver has no direction of its own to compare: lying in the plane is enough)
                if flat && (dot(raw_normal(o), n) > 0.0 || area[o] <= tol * size) {
                    region[o] = id;
                    members.push(o as u32);
                    stack.push(o);
                }
            }
        }
        regions.push((n, members));
    }
    let boundary = |ti: usize, k: usize| -> bool { twin_of(ti, k).is_none_or(|(o, _)| region[o] != region[ti]) };
    let mut faces: Vec<FlatFace> = Vec::with_capacity(regions.len());
    let mut done = vec![false; nt * 3];
    for (n, members) in regions {
        // loops, walking round each vertex inside the face
        let mut loops: Vec<Vec<u32>> = Vec::new();
        for &ti in &members {
            for k in 0..3 {
                let ti = ti as usize;
                if done[ti * 3 + k] || !boundary(ti, k) {
                    continue;
                }
                let mut ring: Vec<u32> = Vec::new();
                let (mut ct, mut ck) = (ti, k);
                let mut guard = 0usize;
                loop {
                    done[ct * 3 + ck] = true;
                    ring.push(tris[ct][ck]);
                    let (mut t2, mut k2) = (ct, (ck + 1) % 3);
                    while !boundary(t2, k2) {
                        let (o, ok) = twin_of(t2, k2).ok_or_else(open)?;
                        t2 = o;
                        k2 = (ok + 1) % 3;
                        guard += 1;
                        if guard > 4 * nt + 8 {
                            return Err(open());
                        }
                    }
                    ct = t2;
                    ck = k2;
                    if ct == ti && ck == k {
                        break;
                    }
                    guard += 1;
                    if guard > 4 * nt + 8 {
                        return Err(open());
                    }
                }
                // a loop that passes a vertex twice is two loops
                let mut stack: Vec<u32> = Vec::new();
                let mut at: FxMap<u32, usize> = FxMap::default();
                for v in ring {
                    if let Some(&pos) = at.get(&v) {
                        let cut: Vec<u32> = stack.drain(pos..).collect();
                        for c in &cut[1..] {
                            at.remove(c);
                        }
                        loops.push(cut);
                    }
                    at.insert(v, stack.len());
                    stack.push(v);
                }
                loops.push(stack);
            }
        }
        // outlines turn counter-clockwise seen against the normal, holes clockwise
        let (bu, bv) = plane_basis(n);
        let flat = |v: u32| -> [f64; 2] { [dot(verts[v as usize], bu), dot(verts[v as usize], bv)] };
        let signed = |l: &Vec<u32>| -> f64 {
            let o = flat(l[0]);
            (0..l.len())
                .map(|i| {
                    let (p, q) = (flat(l[i]), flat(l[(i + 1) % l.len()]));
                    (p[0] - o[0]) * (q[1] - o[1]) - (q[0] - o[0]) * (p[1] - o[1])
                })
                .sum()
        };
        let mut outers: Vec<Vec<u32>> = Vec::new();
        let mut holes: Vec<Vec<u32>> = Vec::new();
        for l in loops {
            if l.len() < 3 {
                return Err(open());
            }
            if signed(&l) > 0.0 {
                outers.push(l);
            } else {
                holes.push(l);
            }
        }
        if outers.is_empty() {
            return Err(open());
        }
        let mut made: Vec<FlatFace> = outers.into_iter().map(|outer| FlatFace { normal: n, outer, holes: Vec::new(), tris: Vec::new() }).collect();
        made[0].tris = members;
        for h in holes {
            // the outline that contains it
            let p = flat(h[0]);
            let mut owner = 0;
            if made.len() > 1 {
                for (fi, f) in made.iter().enumerate() {
                    let mut inside = false;
                    for i in 0..f.outer.len() {
                        let (a, b) = (flat(f.outer[i]), flat(f.outer[(i + 1) % f.outer.len()]));
                        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                            inside = !inside;
                        }
                    }
                    if inside {
                        owner = fi;
                        break;
                    }
                }
            }
            made[owner].holes.push(h);
        }
        faces.extend(made);
    }
    // A vertex in the middle of a straight edge (left by a boolean) is not a
    // corner: where only two edges meet in it and they are in line, drop it.
    let mut ends: FxMap<u32, (u32, [u32; 2])> = FxMap::default();
    for f in &faces {
        for l in std::iter::once(&f.outer).chain(&f.holes) {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                if a < b {
                    for (x, y) in [(a, b), (b, a)] {
                        let e = ends.entry(x).or_insert((0, [0; 2]));
                        if e.0 < 2 {
                            e.1[e.0 as usize] = y;
                        }
                        e.0 += 1;
                    }
                }
            }
        }
    }
    let straight = |v: u32| -> bool {
        let Some(&(count, [a, b])) = ends.get(&v) else { return false };
        if count != 2 {
            return false;
        }
        let (p, q, m) = (verts[a as usize], verts[b as usize], verts[v as usize]);
        let Some(d) = unit(sub(q, p)) else { return false };
        let along = dot(sub(m, p), d);
        along > 0.0 && along < len(sub(q, p)) && len(sub(sub(m, p), mul(d, along))) <= tol
    };
    // A sliver face can consist of such vertices only; it keeps them all, and
    // so must its neighbours (until nothing changes).
    let mut keep: FxMap<u32, ()> = FxMap::default();
    loop {
        let mut changed = false;
        for f in &faces {
            for l in std::iter::once(&f.outer).chain(&f.holes) {
                let gone = |v: &u32| straight(*v) && !keep.contains_key(v);
                if l.iter().filter(|v| !gone(v)).count() < 3 {
                    for v in l.iter().filter(|v| straight(**v)) {
                        changed |= keep.insert(*v, ()).is_none();
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    for f in faces.iter_mut() {
        for l in std::iter::once(&mut f.outer).chain(f.holes.iter_mut()) {
            l.retain(|v| !straight(*v) || keep.contains_key(v));
        }
    }
    Ok(faces)
}

/// Two unit vectors spanning the plane with normal `n`, right-handed with it.
fn plane_basis(n: V3) -> (V3, V3) {
    let helper = if n[0].abs() <= n[1].abs() && n[0].abs() <= n[2].abs() {
        [1.0, 0.0, 0.0]
    } else if n[1].abs() <= n[2].abs() {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let u = unit(cross(helper, n)).unwrap_or([1.0, 0.0, 0.0]);
    (u, cross(n, u))
}

/// STEP AP214 with true flat faces. Fails when a part is not a closed
/// solid. Parts without triangles are left out.
pub fn write_step(parts: &[ExportPart]) -> Result<Vec<u8>> {
    let title = parts.first().map_or("model", |p| p.0);
    let mut w = Part21 { text: String::new(), next: 1 };
    w.text.push_str("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('ReOpenSCAD solid with flat faces'),'2;1');\n");
    let _ = writeln!(w.text, "FILE_NAME('{}','1970-01-01T00:00:00',(''),(''),'ReOpenSCAD','ReOpenSCAD','');", step_string(title));
    w.text.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }'));\nENDSEC;\nDATA;\n");

    let length_unit = ent!(w, "(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.))");
    let angle_unit = ent!(w, "(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.))");
    let solid_angle_unit = ent!(w, "(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT())");
    let uncertainty = ent!(w, "UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#{length_unit},'distance_accuracy_value','confusion accuracy')");
    let context = ent!(
        w,
        "(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncertainty}))GLOBAL_UNIT_ASSIGNED_CONTEXT((#{length_unit},#{angle_unit},#{solid_angle_unit}))REPRESENTATION_CONTEXT('Context','3D'))"
    );
    let origin = ent!(w, "CARTESIAN_POINT('',(0.,0.,0.))");
    let world_z = ent!(w, "DIRECTION('',(0.,0.,1.))");
    let world_x = ent!(w, "DIRECTION('',(1.,0.,0.))");
    let world = ent!(w, "AXIS2_PLACEMENT_3D('',#{origin},#{world_z},#{world_x})");

    let mut items = vec![world];
    let mut styled: Vec<u32> = Vec::new();
    for (name, mesh, rgba, m) in parts {
        if mesh.tris.is_empty() {
            continue;
        }
        let flip = m.det() < 0.0;
        let verts: Vec<V3> = mesh.verts.iter().map(|p| m.apply(*p)).collect();
        if verts.iter().flatten().any(|v| !v.is_finite()) {
            return Err(ShapeError::geometry(format!("STEP: the part \"{name}\" has a point that is not a finite number")));
        }
        let tris: Vec<[u32; 3]> = mesh.tris.iter().map(|t| if flip { [t[0], t[2], t[1]] } else { *t }).collect();
        let faces = flat_faces(&verts, &tris, name)?;
        let label = step_string(name);

        // points and vertices that are used
        let mut point = vec![0u32; verts.len()];
        let mut vertex = vec![0u32; verts.len()];
        for f in &faces {
            for l in std::iter::once(&f.outer).chain(&f.holes) {
                for &v in l {
                    if point[v as usize] == 0 {
                        point[v as usize] = ent!(w, "CARTESIAN_POINT('',{})", triple(verts[v as usize]));
                        vertex[v as usize] = ent!(w, "VERTEX_POINT('',#{})", point[v as usize]);
                    }
                }
            }
        }
        let mut directions: FxMap<[u64; 3], u32> = FxMap::default();
        let mut direction = |w: &mut Part21, v: V3| -> u32 {
            let v = [v[0] + 0.0, v[1] + 0.0, v[2] + 0.0];
            *directions.entry([v[0].to_bits(), v[1].to_bits(), v[2].to_bits()]).or_insert_with(|| ent!(w, "DIRECTION('',{})", triple(v)))
        };
        // one edge curve per pair of vertices, whichever face meets it first
        let mut edges: FxMap<(u32, u32), u32> = FxMap::default();
        let mut uses: FxMap<(u32, u32), [u32; 2]> = FxMap::default();
        let mut face_ids: Vec<u32> = Vec::with_capacity(faces.len());
        let mut face_edges: Vec<Vec<(u32, u32)>> = Vec::with_capacity(faces.len());
        for f in &faces {
            let (bu, _) = plane_basis(f.normal);
            let axis = direction(&mut w, f.normal);
            let reference = direction(&mut w, bu);
            let placement = ent!(w, "AXIS2_PLACEMENT_3D('',#{},#{axis},#{reference})", point[f.outer[0] as usize]);
            let surface = ent!(w, "PLANE('',#{placement})");
            let mut bounds: Vec<u32> = Vec::with_capacity(1 + f.holes.len());
            let mut mine: Vec<(u32, u32)> = Vec::new();
            for (li, l) in std::iter::once(&f.outer).chain(&f.holes).enumerate() {
                let mut oriented: Vec<u32> = Vec::with_capacity(l.len());
                for i in 0..l.len() {
                    let (a, b) = (l[i], l[(i + 1) % l.len()]);
                    let key = (a.min(b), a.max(b));
                    let forward = a < b;
                    let curve = match edges.get(&key) {
                        Some(c) => *c,
                        None => {
                            let (p, q) = (verts[key.0 as usize], verts[key.1 as usize]);
                            let along = unit(sub(q, p)).ok_or_else(|| ShapeError::geometry(format!("STEP: the part \"{name}\" has an edge without length")))?;
                            let dir = direction(&mut w, along);
                            let vector = ent!(w, "VECTOR('',#{dir},1.)");
                            let line = ent!(w, "LINE('',#{},#{vector})", point[key.0 as usize]);
                            let c = ent!(w, "EDGE_CURVE('',#{},#{},#{line},.T.)", vertex[key.0 as usize], vertex[key.1 as usize]);
                            edges.insert(key, c);
                            c
                        }
                    };
                    uses.entry(key).or_insert([0, 0])[usize::from(forward)] += 1;
                    mine.push(key);
                    oriented.push(ent!(w, "ORIENTED_EDGE('',*,*,#{curve},{})", if forward { ".T." } else { ".F." }));
                }
                let edge_loop = ent!(w, "EDGE_LOOP('',{})", ids(&oriented));
                bounds.push(if li == 0 { ent!(w, "FACE_OUTER_BOUND('',#{edge_loop},.T.)") } else { ent!(w, "FACE_BOUND('',#{edge_loop},.T.)") });
            }
            face_ids.push(ent!(w, "ADVANCED_FACE('',{},#{surface},.T.)", ids(&bounds)));
            face_edges.push(mine);
        }
        if uses.values().any(|u| *u != [1, 1]) {
            return Err(ShapeError::geometry(format!("STEP: the part \"{name}\" is not a closed solid (an edge is not shared by exactly two faces)")));
        }
        // shells: faces connected through edges
        let mut parent: Vec<u32> = (0..faces.len() as u32).collect();
        fn find(parent: &mut [u32], mut x: u32) -> u32 {
            while parent[x as usize] != x {
                parent[x as usize] = parent[parent[x as usize] as usize];
                x = parent[x as usize];
            }
            x
        }
        let mut first_face: FxMap<(u32, u32), u32> = FxMap::default();
        for (fi, list) in face_edges.iter().enumerate() {
            for key in list {
                match first_face.get(key) {
                    Some(&o) => {
                        let (a, b) = (find(&mut parent, o), find(&mut parent, fi as u32));
                        if a != b {
                            parent[a.max(b) as usize] = a.min(b);
                        }
                    }
                    None => {
                        first_face.insert(*key, fi as u32);
                    }
                }
            }
        }
        // per shell: faces, signed volume, bounds
        struct Shell {
            faces: Vec<u32>,
            volume: f64,
            lo: V3,
            hi: V3,
        }
        let mut shell_of: FxMap<u32, usize> = FxMap::default();
        let mut shells: Vec<Shell> = Vec::new();
        // triangles are listed on the first face of their region
        let mut pending_volume: Vec<(usize, f64)> = Vec::new();
        for fi in 0..faces.len() {
            let root = find(&mut parent, fi as u32);
            let si = *shell_of.entry(root).or_insert_with(|| {
                shells.push(Shell { faces: Vec::new(), volume: 0.0, lo: [f64::INFINITY; 3], hi: [f64::NEG_INFINITY; 3] });
                shells.len() - 1
            });
            shells[si].faces.push(face_ids[fi]);
            let mut v = 0.0;
            for &t in &faces[fi].tris {
                let t = tris[t as usize];
                v += dot(verts[t[0] as usize], cross(verts[t[1] as usize], verts[t[2] as usize])) / 6.0;
            }
            pending_volume.push((si, v));
            for &vi in &faces[fi].outer {
                for k in 0..3 {
                    shells[si].lo[k] = shells[si].lo[k].min(verts[vi as usize][k]);
                    shells[si].hi[k] = shells[si].hi[k].max(verts[vi as usize][k]);
                }
            }
        }
        for (si, v) in pending_volume {
            shells[si].volume += v;
        }
        let shell_ids: Vec<u32> = shells.iter().map(|s| ent!(w, "CLOSED_SHELL('',{})", ids(&s.faces))).collect();
        // a shell turned inside out is a cavity of the smallest solid around it
        let mut voids: Vec<Vec<u32>> = vec![Vec::new(); shells.len()];
        for (ci, c) in shells.iter().enumerate() {
            if c.volume >= 0.0 {
                continue;
            }
            let mut owner: Option<usize> = None;
            for (si, s) in shells.iter().enumerate() {
                let around = s.volume > 0.0 && (0..3).all(|k| s.lo[k] <= c.lo[k] && s.hi[k] >= c.hi[k]);
                if around && owner.is_none_or(|o| s.volume < shells[o].volume) {
                    owner = Some(si);
                }
            }
            match owner {
                Some(o) => voids[o].push(shell_ids[ci]),
                None => return Err(ShapeError::geometry(format!("STEP: the part \"{name}\" is inside out"))),
            }
        }
        for (si, s) in shells.iter().enumerate() {
            if s.volume < 0.0 {
                continue;
            }
            let solid = if voids[si].is_empty() {
                ent!(w, "MANIFOLD_SOLID_BREP('{label}',#{})", shell_ids[si])
            } else {
                let oriented: Vec<u32> = voids[si].iter().map(|v| ent!(w, "ORIENTED_CLOSED_SHELL('',*,#{v},.T.)")).collect();
                ent!(w, "BREP_WITH_VOIDS('{label}',#{},{})", shell_ids[si], ids(&oriented))
            };
            items.push(solid);
            let c = rgba.map(|v| f64::from(v.clamp(0.0, 1.0)));
            let rgb = ent!(w, "COLOUR_RGB('',{},{},{})", real(c[0]), real(c[1]), real(c[2]));
            let fill_colour = ent!(w, "FILL_AREA_STYLE_COLOUR('',#{rgb})");
            let fill = ent!(w, "FILL_AREA_STYLE('',(#{fill_colour}))");
            let surface_fill = ent!(w, "SURFACE_STYLE_FILL_AREA(#{fill})");
            let side = ent!(w, "SURFACE_SIDE_STYLE('',(#{surface_fill}))");
            let usage = ent!(w, "SURFACE_STYLE_USAGE(.BOTH.,#{side})");
            let assignment = ent!(w, "PRESENTATION_STYLE_ASSIGNMENT((#{usage}))");
            styled.push(ent!(w, "STYLED_ITEM('color',(#{assignment}),#{solid})"));
        }
    }
    let shape = if items.len() == 1 {
        ent!(w, "SHAPE_REPRESENTATION('',(#{world}),#{context})")
    } else {
        let shape = ent!(w, "ADVANCED_BREP_SHAPE_REPRESENTATION('',{},#{context})", ids(&items));
        ent!(w, "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION('',{},#{context})", ids(&styled));
        shape
    };
    let name = step_string(title);
    let application = ent!(w, "APPLICATION_CONTEXT('automotive design')");
    ent!(w, "APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{application})");
    let product_context = ent!(w, "PRODUCT_CONTEXT('',#{application},'mechanical')");
    let product = ent!(w, "PRODUCT('{name}','{name}','',(#{product_context}))");
    let formation = ent!(w, "PRODUCT_DEFINITION_FORMATION('','',#{product})");
    let definition_context = ent!(w, "PRODUCT_DEFINITION_CONTEXT('part definition',#{application},'design')");
    let definition = ent!(w, "PRODUCT_DEFINITION('design','',#{formation},#{definition_context})");
    let definition_shape = ent!(w, "PRODUCT_DEFINITION_SHAPE('','',#{definition})");
    ent!(w, "SHAPE_DEFINITION_REPRESENTATION(#{definition_shape},#{shape})");
    ent!(w, "PRODUCT_RELATED_PRODUCT_CATEGORY('part','',(#{product}))");
    w.text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(w.text.into_bytes())
}
