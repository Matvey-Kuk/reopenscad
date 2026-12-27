//! Binary STL.

use reopenscad_geom::Mesh;

/// A binary STL of one or more meshes. Normals are computed from the triangles.
pub fn binary(meshes: &[&Mesh], title: &str) -> Vec<u8> {
    let n: usize = meshes.iter().map(|m| m.tris.len()).sum();
    let mut out = Vec::with_capacity(84 + n * 50);
    let mut header = [0u8; 80];
    // must not start with "solid", which marks the text form
    let text = format!("ReOpenSCAD {title}");
    let bytes = text.as_bytes();
    let len = bytes.len().min(80);
    header[..len].copy_from_slice(&bytes[..len]);
    out.extend_from_slice(&header);
    out.extend_from_slice(&(n as u32).to_le_bytes());
    for m in meshes {
        for t in 0..m.tris.len() {
            let [a, b, c] = m.tri(t);
            let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let mut nrm = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let len = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
            if len > 0.0 {
                nrm = [nrm[0] / len, nrm[1] / len, nrm[2] / len];
            }
            for x in nrm.iter().chain(a.iter()).chain(b.iter()).chain(c.iter()) {
                out.extend_from_slice(&(*x as f32).to_le_bytes());
            }
            out.extend_from_slice(&[0, 0]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let m = Mesh { verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]], src: vec![0; 4] };
        let b = binary(&[&m], "t");
        assert_eq!(b.len(), 84 + 4 * 50);
        assert_eq!(u32::from_le_bytes(b[80..84].try_into().unwrap()), 4);
        assert!(!b.starts_with(b"solid"));
        // first triangle [0,2,1] faces -Z
        let nz = f32::from_le_bytes(b[92..96].try_into().unwrap());
        assert_eq!(nz, -1.0);
    }
}
