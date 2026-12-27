//! Mesh files as triangles: STL (binary and text), OBJ and 3MF.
//!
//! (The scan crate is writing readers of its own for scanner output. When they are usable
//! these should give way to them; the two must agree on what a file holds.)

use super::inflate::unzip;
use super::xml::{self, Element};
use std::collections::HashMap;

pub type Tri = [[f64; 3]; 3];

fn finite(t: &Tri) -> bool {
    t.iter().all(|p| p.iter().all(|c| c.is_finite()))
}

pub fn read_stl(bytes: &[u8]) -> Result<Vec<Tri>, String> {
    // A binary file says how many triangles it has; if the size agrees, it is binary, even
    // when its header happens to start with "solid".
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
        if 84 + n * 50 == bytes.len() {
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let rec = &bytes[84 + i * 50..];
                let f = |k: usize| f32::from_le_bytes([rec[k], rec[k + 1], rec[k + 2], rec[k + 3]]) as f64;
                let t = [[f(12), f(16), f(20)], [f(24), f(28), f(32)], [f(36), f(40), f(44)]];
                if !finite(&t) {
                    return Err(format!("triangle {} has a coordinate that is not a number", i + 1));
                }
                out.push(t);
            }
            return Ok(out);
        }
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "it is neither a binary STL (the size does not match its triangle count) nor text".to_string())?;
    if !text.trim_start().starts_with("solid") {
        return Err("it is neither a binary STL (the size does not match its triangle count) nor a text STL (no `solid` line)".into());
    }
    let mut out = Vec::new();
    let mut corners: Vec<[f64; 3]> = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("vertex") => {
                let mut p = [0.0; 3];
                for c in &mut p {
                    *c = w.next().and_then(|x| x.parse::<f64>().ok()).filter(|x| x.is_finite()).ok_or_else(|| format!("line {}: a vertex needs three numbers", ln + 1))?;
                }
                corners.push(p);
            }
            Some("endloop") => {
                if corners.len() != 3 {
                    return Err(format!("line {}: a facet has {} corners; STL facets are triangles", ln + 1, corners.len()));
                }
                out.push([corners[0], corners[1], corners[2]]);
                corners.clear();
            }
            _ => {}
        }
    }
    Ok(out)
}

pub fn read_obj(bytes: &[u8]) -> Result<Vec<Tri>, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut out = Vec::new();
    for (ln, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let mut w = line.split_whitespace();
        match w.next() {
            Some("v") => {
                let mut p = [0.0; 3];
                for c in &mut p {
                    *c = w.next().and_then(|x| x.parse::<f64>().ok()).filter(|x| x.is_finite()).ok_or_else(|| format!("line {}: a vertex needs three numbers", ln + 1))?;
                }
                verts.push(p);
            }
            Some("f") => {
                let mut face: Vec<[f64; 3]> = Vec::new();
                for item in w {
                    let idx: i64 = item.split('/').next().unwrap_or("").parse().map_err(|_| format!("line {}: `{item}` is not a vertex number", ln + 1))?;
                    // negative numbers count back from the last vertex read so far
                    let at = if idx < 0 { verts.len() as i64 + idx } else { idx - 1 };
                    let v = usize::try_from(at).ok().and_then(|i| verts.get(i)).ok_or_else(|| format!("line {}: the face names vertex {idx}, and the file has {} so far", ln + 1, verts.len()))?;
                    face.push(*v);
                }
                if face.len() < 3 {
                    return Err(format!("line {}: a face needs at least three corners", ln + 1));
                }
                // a polygon as a fan; right for the convex faces that modelling programs write
                for k in 1..face.len() - 1 {
                    out.push([face[0], face[k], face[k + 1]]);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

type M34 = [[f64; 4]; 3];
const IDENTITY: M34 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];

/// A 3MF transform: twelve numbers, the rows of a 4x3 matrix that acts on row vectors.
fn matrix(text: Option<&str>) -> Result<M34, String> {
    let Some(text) = text else { return Ok(IDENTITY) };
    let v: Vec<f64> = text.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() != 12 {
        return Err(format!("the transform `{text}` does not have twelve numbers"));
    }
    Ok([[v[0], v[3], v[6], v[9]], [v[1], v[4], v[7], v[10]], [v[2], v[5], v[8], v[11]]])
}

fn apply(m: &M34, p: [f64; 3]) -> [f64; 3] {
    [m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3], m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3], m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3]]
}

fn compose(outer: &M34, inner: &M34) -> M34 {
    let mut r = [[0.0; 4]; 3];
    for i in 0..3 {
        for j in 0..4 {
            r[i][j] = outer[i][0] * inner[0][j] + outer[i][1] * inner[1][j] + outer[i][2] * inner[2][j] + if j == 3 { outer[i][3] } else { 0.0 };
        }
    }
    r
}

fn det(m: &M34) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

struct Object {
    tris: Vec<Tri>,
    components: Vec<(String, M34)>,
}

fn place(objects: &HashMap<String, Object>, id: &str, m: &M34, depth: usize, out: &mut Vec<Tri>) -> Result<(), String> {
    if depth > 32 {
        return Err("its objects contain each other".into());
    }
    let o = objects.get(id).ok_or_else(|| format!("it uses object {id}, which it does not define"))?;
    let flip = det(m) < 0.0;
    for t in &o.tris {
        let t = [apply(m, t[0]), apply(m, t[1]), apply(m, t[2])];
        out.push(if flip { [t[0], t[2], t[1]] } else { t });
    }
    for (child, cm) in &o.components {
        place(objects, child, &compose(m, cm), depth + 1, out)?;
    }
    Ok(())
}

pub fn read_3mf(bytes: &[u8]) -> Result<Vec<Tri>, String> {
    let files = unzip(bytes)?;
    let (name, data) = files.iter().find(|(n, _)| n.to_ascii_lowercase().ends_with(".model")).ok_or("the archive holds no `.model` file")?;
    let text = std::str::from_utf8(data).map_err(|_| format!("`{name}` is not UTF-8 text"))?;
    let root: Element = xml::parse(text).map_err(|e| format!("`{name}`: {e}"))?;
    if root.name != "model" {
        return Err(format!("`{name}` starts with <{}>, not <model>", root.name));
    }
    let unit = match root.attr("unit").unwrap_or("millimeter") {
        "micron" => 0.001,
        "millimeter" => 1.0,
        "centimeter" => 10.0,
        "inch" => 25.4,
        "foot" => 304.8,
        "meter" => 1000.0,
        other => return Err(format!("`{name}` uses the unit `{other}`, which 3MF does not have")),
    };
    let mut objects: HashMap<String, Object> = HashMap::new();
    let resources = root.child("resources").ok_or_else(|| format!("`{name}` has no <resources>"))?;
    for o in resources.children.iter().filter(|c| c.name == "object") {
        let id = o.attr("id").ok_or("an object has no id")?.to_string();
        let mut obj = Object { tris: Vec::new(), components: Vec::new() };
        if let Some(mesh) = o.child("mesh") {
            let mut verts: Vec<[f64; 3]> = Vec::new();
            for v in mesh.child("vertices").map(|v| v.children.as_slice()).unwrap_or(&[]) {
                let c = |k: &str| v.attr(k).and_then(|x| x.trim().parse::<f64>().ok()).filter(|x| x.is_finite()).ok_or_else(|| format!("object {id}: vertex {} has no number for {k}", verts.len() + 1));
                verts.push([c("x")?, c("y")?, c("z")?]);
            }
            for t in mesh.child("triangles").map(|v| v.children.as_slice()).unwrap_or(&[]) {
                let c = |k: &str| t.attr(k).and_then(|x| x.trim().parse::<usize>().ok()).and_then(|i| verts.get(i).copied()).ok_or_else(|| format!("object {id}: triangle {} names a vertex the object does not have ({k})", obj.tris.len() + 1));
                obj.tris.push([c("v1")?, c("v2")?, c("v3")?]);
            }
        }
        if let Some(cs) = o.child("components") {
            for c in cs.children.iter().filter(|c| c.name == "component") {
                obj.components.push((c.attr("objectid").ok_or("a component has no objectid")?.to_string(), matrix(c.attr("transform"))?));
            }
        }
        objects.insert(id, obj);
    }
    let mut out = Vec::new();
    let build = root.child("build").ok_or_else(|| format!("`{name}` has no <build>"))?;
    for item in build.children.iter().filter(|c| c.name == "item") {
        let id = item.attr("objectid").ok_or("a build item has no objectid")?;
        place(&objects, id, &matrix(item.attr("transform"))?, 0, &mut out)?;
    }
    if unit != 1.0 {
        for t in &mut out {
            for p in t.iter_mut() {
                for c in p.iter_mut() {
                    *c *= unit;
                }
            }
        }
    }
    Ok(out)
}
