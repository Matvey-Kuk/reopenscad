//! Moving a solid without breaking it.
//!
//! An affine map moves every vertex and rounds its coordinates again. A thin
//! triangle (booleans leave some: a sliver between two cuts a hair apart)
//! can come out of that with its corners exactly on one line or on one
//! point. Such a triangle has no area and a mesh with one is not valid.
//!
//! [`transform`] therefore checks every moved triangle exactly and, only if
//! some went flat, takes those out the way the boolean does after its own
//! rounding: a triangle with two corners on one point disappears with its
//! two other edges becoming partners, and a triangle `(p, m, q)` with `m`
//! between `p` and `q` disappears by splitting the triangle on the other
//! side of `p q` at `m`. Neither changes the surface as a set of points,
//! opens it, or leaves a T-junction. Triangles that then cover each other
//! exactly with opposite facing cancel. No tolerance is involved and the
//! result does not depend on anything but the input.

use crate::finish::{finish, FinishError, OutFace};
use crate::mesh::{Mesh, MeshError};
use crate::predicates::{collinear, Pt};
use std::fmt;

/// A 3x4 affine map: `out[r] = m[r][0] * x + m[r][1] * y + m[r][2] * z + m[r][3]`.
pub type Matrix = [[f64; 4]; 3];

#[derive(Clone, Debug, PartialEq)]
pub enum TransformError {
    /// The matrix or a moved vertex is not finite.
    NonFinite,
    /// The matrix flattens space (determinant zero).
    Flattens,
    /// Triangles went flat and could not be taken out with the surface
    /// staying closed. Does not happen for a valid solid.
    Unrepairable(String),
    /// After taking out flat triangles the mesh is not a valid solid (the
    /// input was not one, or the map pressed the whole solid flat).
    Invalid(MeshError),
}

impl fmt::Display for TransformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransformError::NonFinite => write!(f, "the transform or a transformed vertex is not a finite number of supported size (at most {:e})", crate::mesh::MAX_COORD),
            TransformError::Flattens => write!(f, "the transform flattens the solid (its determinant is 0)"),
            TransformError::Unrepairable(m) => write!(f, "triangles pressed flat by the transform could not be removed: {m}"),
            TransformError::Invalid(e) => write!(f, "the transformed solid is not valid: {e}"),
        }
    }
}

impl std::error::Error for TransformError {}

/// Applies an affine map. A mirroring map (negative determinant) also
/// reverses every triangle, so the solid stays the right way out. If the
/// input is a valid solid, so is the result: triangles that rounding
/// pressed flat are taken out (see the module text). When none went flat,
/// which is the usual case, the result has the input's triangles and
/// vertices one for one, in order.
pub fn transform(mesh: &Mesh, m: &Matrix) -> Result<Mesh, TransformError> {
    if m.iter().flatten().any(|v| !v.is_finite()) {
        return Err(TransformError::NonFinite);
    }
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if det == 0.0 || !det.is_finite() {
        return Err(TransformError::Flattens);
    }
    let mut out = Mesh { verts: Vec::with_capacity(mesh.verts.len()), tris: mesh.tris.clone(), src: mesh.src.clone() };
    for p in &mesh.verts {
        // Rounded as new vertices always are: nothing smaller than the
        // smallest normal number but zero.
        let q = [0, 1, 2].map(|r| {
            let c = m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3];
            if c.is_finite() && !c.is_normal() {
                0.0
            } else {
                c + 0.0
            }
        });
        if q.iter().any(|c| !crate::mesh::supported(*c)) {
            return Err(TransformError::NonFinite);
        }
        out.verts.push(q);
    }
    if det < 0.0 {
        for t in &mut out.tris {
            t.swap(1, 2);
        }
    }
    match remove_flat_triangles(&out)? {
        Some(fixed) => Ok(fixed),
        None => Ok(out),
    }
}

/// Takes out the triangles of a closed mesh whose corners lie on one line
/// or point (see the module text). `None` if there are none, which costs
/// one exact test per triangle and nothing else.
pub fn remove_flat_triangles(mesh: &Mesh) -> Result<Option<Mesh>, TransformError> {
    let n = mesh.verts.len();
    let corner = |i: u32| mesh.verts.get(i as usize);
    let mut any = false;
    for t in &mesh.tris {
        let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else {
            return Err(TransformError::Invalid(mesh.validate().unwrap_err()));
        };
        if collinear(a, b, c) {
            any = true;
            break;
        }
    }
    if !any {
        return Ok(None);
    }
    // The boolean's own clean-up, with every vertex an input vertex.
    let pts: Vec<Pt> = mesh.verts.iter().map(|&p| Pt::explicit([p[0] + 0.0, p[1] + 0.0, p[2] + 0.0])).collect();
    let faces: Vec<OutFace> = mesh
        .tris
        .iter()
        .enumerate()
        .map(|(i, t)| OutFace { v: *t, orig: *t, src: mesh.src.get(i).copied().unwrap_or_default(), tri: i as u32, facing: (0, 0) })
        .collect();
    let bounds = ([f64::NEG_INFINITY; 3], [f64::INFINITY; 3]);
    let region = finish(&pts, &faces, &bounds, n as u32, true, &|_| false, &|_, _| false).map_err(|e| match e {
        FinishError::Open { from, to } => {
            TransformError::Unrepairable(format!("the surface is open at the edge from {from:?} to {to:?}"))
        }
        FinishError::Cleanup(m) => TransformError::Unrepairable(m.to_string()),
        FinishError::Outside(_) => TransformError::Unrepairable("the surface is open".to_string()),
    })?;
    // Number the vertices in use, in order of first use.
    let mut id = vec![u32::MAX; n + region.new_verts.len()];
    let mut out = Mesh { verts: Vec::new(), tris: region.tris, src: region.src };
    for t in &mut out.tris {
        for v in t.iter_mut() {
            let i = *v as usize;
            if id[i] == u32::MAX {
                id[i] = out.verts.len() as u32;
                out.verts.push(if i < n { mesh.verts[i] } else { region.new_verts[i - n] });
            }
            *v = id[i];
        }
    }
    out.validate().map_err(TransformError::Invalid)?;
    Ok(Some(out))
}
