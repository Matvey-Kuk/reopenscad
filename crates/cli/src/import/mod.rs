//! `import(file)`: STL, 3MF and OBJ become solids; SVG and DXF become 2D shapes.
//!
//! A mesh file must describe a closed solid. Nothing is repaired: a file with holes fails the
//! build and the message says where the open edges are.

pub mod dxf;
pub mod inflate;
pub mod mesh;
pub mod svg;
pub mod xml;

use reopenscad_geom::{Mesh, MeshError};
use reopenscad_shapes::Shape2D;
use std::collections::HashMap;

/// What went wrong, and where in the model if that is known.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportError {
    pub message: String,
    pub at: Option<[f64; 3]>,
}

impl From<String> for ImportError {
    fn from(message: String) -> Self {
        ImportError { message, at: None }
    }
}

fn pt(p: [f64; 3]) -> String {
    format!("[{}, {}, {}]", reopenscad_lang::fmt_num(p[0]), reopenscad_lang::fmt_num(p[1]), reopenscad_lang::fmt_num(p[2]))
}

fn ext_of(name: &str) -> String {
    name.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}

/// Triangles as an indexed mesh. Corners with exactly equal coordinates become one vertex; no
/// distance tolerance is used, so nothing that is apart in the file is joined.
pub fn weld(tris: &[mesh::Tri], src: u32) -> Mesh {
    let mut index: HashMap<[u64; 3], u32> = HashMap::with_capacity(tris.len() / 2 + 1);
    let mut out = Mesh::new();
    for t in tris {
        let mut ids = [0u32; 3];
        for (k, p) in t.iter().enumerate() {
            // -0.0 and 0.0 are the same place
            let key = [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits(), (p[2] + 0.0).to_bits()];
            ids[k] = *index.entry(key).or_insert_with(|| {
                out.verts.push([p[0] + 0.0, p[1] + 0.0, p[2] + 0.0]);
                out.verts.len() as u32 - 1
            });
        }
        // a triangle with two corners on one point has no area and no edge to close
        if ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2] {
            out.tris.push(ids);
            out.src.push(src);
        }
    }
    out
}

/// A mesh file as a closed solid. `name` is the file name as the design wrote it.
pub fn solid(bytes: &[u8], name: &str, src: u32) -> Result<Mesh, ImportError> {
    let ext = ext_of(name);
    let tris = match ext.as_str() {
        "stl" => mesh::read_stl(bytes),
        "obj" => mesh::read_obj(bytes),
        "3mf" => mesh::read_3mf(bytes),
        _ => Err("import reads STL, 3MF and OBJ as solids".to_string()),
    }
    .map_err(|e| format!("import: cannot read \"{name}\": {e}"))?;
    if tris.is_empty() {
        return Err(format!("import: \"{name}\" holds no triangles").into());
    }
    let mut m = weld(&tris, src);
    // triangles with their corners on one line cover nothing: taken out, the surface unchanged
    if let Ok(Some(clean)) = reopenscad_geom::remove_flat_triangles(&m) {
        m = clean;
    }
    match m.validate() {
        Ok(()) => Ok(m),
        // every face the wrong way round: the same solid, turned right side out
        Err(MeshError::InsideOut { .. }) => {
            for t in &mut m.tris {
                t.swap(1, 2);
            }
            m.validate().map_err(|e| ImportError::from(format!("import: \"{name}\" is not a valid solid: {}", e.to_string().lines().next().unwrap_or(""))))?;
            Ok(m)
        }
        Err(MeshError::OpenEdges { edges, total }) => {
            let shown: Vec<String> = edges.iter().take(3).map(|e| format!("{} to {}", pt(e.from), pt(e.to))).collect();
            let more = if total > shown.len() { format!(", and {} more", total - shown.len()) } else { String::new() };
            Err(ImportError {
                message: format!(
                    "import: \"{name}\" is not a closed solid: {total} open edge{} (an edge must join exactly two triangles, one in each direction): from {}{more}. Close the mesh in the program that made it; import repairs nothing",
                    if total == 1 { "" } else { "s" },
                    shown.join("; from ")
                ),
                at: edges.first().map(|e| e.from),
            })
        }
        Err(MeshError::Degenerate { first, total }) => Err(ImportError {
            message: format!("import: \"{name}\" has {total} triangle{} without area that could not be taken out", if total == 1 { "" } else { "s" }),
            at: first.first().map(|f| f.2[0]),
        }),
        Err(e) => Err(format!("import: \"{name}\" is not a valid solid: {}", e.to_string().lines().next().unwrap_or("")).into()),
    }
}

/// A drawing as a 2D shape. Curves are flattened so that no point is farther than `fe` mm
/// from the true curve.
pub fn flat(bytes: &[u8], name: &str, fe: f64) -> Result<Shape2D, ImportError> {
    let text = String::from_utf8_lossy(bytes);
    let fe = if fe > 0.0 && fe.is_finite() { fe } else { 0.01 };
    let r = match ext_of(name).as_str() {
        "svg" => svg::read(&text, fe),
        "dxf" => dxf::read(&text, fe),
        _ => Err("import reads SVG and DXF as 2D shapes".to_string()),
    };
    r.map_err(|e| ImportError::from(format!("import: cannot read \"{name}\": {e}")))
}
