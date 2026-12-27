//! 4x4 matrices (row-major, as the language hands them over) and their use on geometry.

use reopenscad_geom::Mesh;
use reopenscad_shapes::{Affine, Shape2D};

pub type M4 = [[f64; 4]; 4];

pub const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

pub fn is_identity(m: &M4) -> bool {
    *m == IDENTITY
}

pub fn translation(v: [f64; 3]) -> M4 {
    let mut m = IDENTITY;
    m[0][3] = v[0];
    m[1][3] = v[1];
    m[2][3] = v[2];
    m
}

fn sincos(deg: f64) -> (f64, f64) {
    reopenscad_shapes::tess::sincos_deg(deg)
}

fn rot_axis(axis: usize, deg: f64) -> M4 {
    let (c, s) = sincos(deg);
    let mut m = IDENTITY;
    let (i, j) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    m[i][i] = c;
    m[i][j] = -s;
    m[j][i] = s;
    m[j][j] = c;
    m
}

/// Rotation by `[x, y, z]` degrees: about X first, then Y, then Z. The same as `rotate([x, y, z])`.
pub fn rot_euler(a: [f64; 3]) -> M4 {
    mul(&rot_axis(2, a[2]), &mul(&rot_axis(1, a[1]), &rot_axis(0, a[0])))
}

/// Rotation by `deg` about the line through `origin` along the unit vector `axis`.
pub fn rot_about_line(origin: [f64; 3], axis: [f64; 3], deg: f64) -> M4 {
    let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if n == 0.0 {
        return IDENTITY;
    }
    let (x, y, z) = (axis[0] / n, axis[1] / n, axis[2] / n);
    let (c, s) = sincos(deg);
    let t = 1.0 - c;
    let r: M4 = [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let back = translation([-origin[0], -origin[1], -origin[2]]);
    mul(&translation(origin), &mul(&r, &back))
}

pub fn apply(m: &M4, p: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3],
        m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3],
        m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3],
    ]
}

pub fn to_affine(m: &M4) -> Affine {
    Affine([m[0], m[1], m[2]])
}

/// Determinant of the linear 3x3 part.
pub fn det3(m: &M4) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// Bits of a matrix, as a map key.
pub fn key(m: &M4) -> [u64; 12] {
    let mut k = [0u64; 12];
    for i in 0..3 {
        for j in 0..4 {
            let v = if m[i][j] == 0.0 { 0.0 } else { m[i][j] };
            k[i * 4 + j] = v.to_bits();
        }
    }
    k
}

/// Moves a solid. A mirroring matrix turns the triangles round, and triangles that rounding
/// pressed flat are taken out by the geometry kernel, so a valid solid stays one.
pub fn transform_mesh(mesh: &Mesh, m: &M4) -> Result<Mesh, String> {
    reopenscad_geom::transform(mesh, &[m[0], m[1], m[2]]).map_err(|e| e.to_string())
}

/// A 2D shape stays in the XY plane: only the XY part of the matrix is used.
pub fn transform_shape(shape: &Shape2D, m: &M4) -> Result<Shape2D, String> {
    shape.transformed(&[[m[0][0], m[0][1], m[0][3]], [m[1][0], m[1][1], m[1][3]]]).map_err(|e| e.message)
}

/// The inverse of an affine matrix, or `None` if it flattens space.
pub fn inverse(m: &M4) -> Option<M4> {
    let d = det3(m);
    if d == 0.0 || !d.is_finite() {
        return None;
    }
    let a = |i: usize, j: usize| m[i][j];
    let mut r = IDENTITY;
    r[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) / d;
    r[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) / d;
    r[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) / d;
    r[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) / d;
    r[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) / d;
    r[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) / d;
    r[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) / d;
    r[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) / d;
    r[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) / d;
    for i in 0..3 {
        r[i][3] = -(r[i][0] * m[0][3] + r[i][1] * m[1][3] + r[i][2] * m[2][3]);
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_undoes_a_transform() {
        let m = mul(&translation([1.0, 2.0, 3.0]), &rot_euler([10.0, 20.0, 30.0]));
        let i = inverse(&m).unwrap();
        let p = apply(&i, apply(&m, [4.0, 5.0, 6.0]));
        assert!((p[0] - 4.0).abs() < 1e-12 && (p[1] - 5.0).abs() < 1e-12 && (p[2] - 6.0).abs() < 1e-12);
    }

    #[test]
    fn a_mirror_keeps_the_solid_the_right_way_out() {
        let cube = Mesh {
            verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]],
            src: vec![0; 4],
        };
        cube.validate().unwrap();
        let mut m = IDENTITY;
        m[0][0] = -1.0;
        let out = transform_mesh(&cube, &m).unwrap();
        out.validate().unwrap();
        assert!((out.volume() - cube.volume()).abs() < 1e-12 && out.volume() > 0.0);
    }

    #[test]
    fn hinge_rotation_keeps_the_axis() {
        let m = rot_about_line([1.0, 0.0, 0.0], [0.0, 0.0, 1.0], 90.0);
        let p = apply(&m, [2.0, 0.0, 5.0]);
        assert!((p[0] - 1.0).abs() < 1e-12 && (p[1] - 1.0).abs() < 1e-12 && p[2] == 5.0);
    }
}
