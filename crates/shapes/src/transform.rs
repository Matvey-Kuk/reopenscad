//! Affine maps, frames and their application to meshes.

use crate::error::{finite, Result, ShapeError};
use crate::tess::sincos_deg;
use reopenscad_geom::Mesh;

pub type V3 = [f64; 3];

#[inline]
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub(crate) fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// A 3x4 affine map: rows of `[m00 m01 m02 tx]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [[f64; 4]; 3]);

impl Affine {
    pub const IDENTITY: Affine =
        Affine([[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]);

    pub fn translation(v: V3) -> Affine {
        Affine([[1.0, 0.0, 0.0, v[0]], [0.0, 1.0, 0.0, v[1]], [0.0, 0.0, 1.0, v[2]]])
    }

    pub fn scaling(v: V3) -> Affine {
        Affine([[v[0], 0.0, 0.0, 0.0], [0.0, v[1], 0.0, 0.0], [0.0, 0.0, v[2], 0.0]])
    }

    /// `rotate([x, y, z])` in degrees: about X, then Y, then Z (as OpenSCAD).
    /// Multiples of 90 degrees give exact matrices.
    pub fn rotation_euler(deg: V3) -> Affine {
        let (cx, sx) = sincos_deg(deg[0]);
        let (cy, sy) = sincos_deg(deg[1]);
        let (cz, sz) = sincos_deg(deg[2]);
        Affine([
            [cy * cz + 0.0, sx * sy * cz - cx * sz + 0.0, cx * sy * cz + sx * sz + 0.0, 0.0],
            [cy * sz + 0.0, sx * sy * sz + cx * cz + 0.0, cx * sy * sz - sx * cz + 0.0, 0.0],
            [-sy + 0.0, sx * cy + 0.0, cx * cy + 0.0, 0.0],
        ])
    }

    /// `rotate(a, v)`: `deg` degrees about the axis `axis` (right-handed).
    pub fn rotation_axis(deg: f64, axis: V3) -> Result<Affine> {
        finite("rotation angle", deg)?;
        let len = norm(axis);
        if !(len.is_finite() && len > 0.0) {
            return Err(ShapeError::param("rotation axis must not be the zero vector"));
        }
        let u = [axis[0] / len, axis[1] / len, axis[2] / len];
        let (c, s) = sincos_deg(deg);
        let t = 1.0 - c;
        Ok(Affine([
            [t * u[0] * u[0] + c, t * u[0] * u[1] - s * u[2], t * u[0] * u[2] + s * u[1], 0.0],
            [t * u[0] * u[1] + s * u[2], t * u[1] * u[1] + c, t * u[1] * u[2] - s * u[0], 0.0],
            [t * u[0] * u[2] - s * u[1], t * u[1] * u[2] + s * u[0], t * u[2] * u[2] + c, 0.0],
        ]))
    }

    /// Reflection in the plane through the origin with this normal.
    pub fn mirroring(normal: V3) -> Result<Affine> {
        let len2 = dot(normal, normal);
        if !(len2.is_finite() && len2 > 0.0) {
            return Err(ShapeError::param("mirror normal must not be the zero vector"));
        }
        let n = normal;
        let k = 2.0 / len2;
        Ok(Affine([
            [1.0 - k * n[0] * n[0], -k * n[0] * n[1] + 0.0, -k * n[0] * n[2] + 0.0, 0.0],
            [-k * n[1] * n[0] + 0.0, 1.0 - k * n[1] * n[1], -k * n[1] * n[2] + 0.0, 0.0],
            [-k * n[2] * n[0] + 0.0, -k * n[2] * n[1] + 0.0, 1.0 - k * n[2] * n[2], 0.0],
        ]))
    }

    /// The rotation with the smallest angle that turns +Z into `dir`.
    pub fn z_to(dir: V3) -> Result<Affine> {
        let len = norm(dir);
        if !(len.is_finite() && len > 0.0) {
            return Err(ShapeError::param("direction must not be the zero vector"));
        }
        let d = [dir[0] / len, dir[1] / len, dir[2] / len];
        if d[0] == 0.0 && d[1] == 0.0 {
            return Ok(if d[2] > 0.0 {
                Affine::IDENTITY
            } else {
                // half turn about X
                Affine([[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0]])
            });
        }
        let c = d[2];
        if c < -0.999_999 {
            // Nearly opposite: half turn about X, then the small rotation.
            let flip = Affine([[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, 0.0]]);
            let rest = Affine::z_to([d[0], -d[1], -d[2]])?;
            return Ok(flip.pre(&rest));
        }
        // v = z x d = (-dy, dx, 0); R = I + [v]x + [v]x^2 / (1 + c)
        let (vx, vy) = (-d[1], d[0]);
        let k = 1.0 / (1.0 + c);
        Ok(Affine([
            [1.0 - k * vy * vy, k * vx * vy, vy, 0.0],
            [k * vx * vy, 1.0 - k * vx * vx, -vx, 0.0],
            [-vy, vx, 1.0 - k * (vx * vx + vy * vy), 0.0],
        ]))
    }

    /// `multmatrix`: accepts the upper 3 rows of a 4x4 matrix.
    pub fn from_rows(rows: [[f64; 4]; 3]) -> Affine {
        Affine(rows)
    }

    /// The map "self first, then `after`".
    pub fn then(&self, after: &Affine) -> Affine {
        after.pre(self)
    }

    /// The map "`first` first, then self" (matrix product `self * first`).
    pub fn pre(&self, first: &Affine) -> Affine {
        let a = &self.0;
        let b = &first.0;
        let mut m = [[0.0; 4]; 3];
        for i in 0..3 {
            for j in 0..4 {
                let mut v = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
                if j == 3 {
                    v += a[i][3];
                }
                m[i][j] = v;
            }
        }
        Affine(m)
    }

    pub fn det(&self) -> f64 {
        let m = &self.0;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    #[inline]
    pub fn apply(&self, p: V3) -> V3 {
        let m = &self.0;
        [
            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2] + m[0][3] + 0.0,
            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2] + m[1][3] + 0.0,
            m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2] + m[2][3] + 0.0,
        ]
    }

    /// Applies only the linear part (for directions).
    pub fn apply_vector(&self, v: V3) -> V3 {
        let m = &self.0;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    }

    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|r| r.iter().all(|v| v.is_finite()))
    }
}

/// A position and an orientation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: V3,
    /// Unit X, Y and Z directions of the frame in world coordinates.
    pub axes: [V3; 3],
}

impl Default for Frame {
    fn default() -> Self {
        Frame::IDENTITY
    }
}

impl Frame {
    pub const IDENTITY: Frame =
        Frame { origin: [0.0; 3], axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };

    /// `frame(origin, rotate)`: `rotate` are Euler angles in degrees, applied
    /// as in `rotate([x, y, z])`.
    pub fn new(origin: V3, rotate_deg: V3) -> Result<Frame> {
        for v in origin.iter().chain(rotate_deg.iter()) {
            finite("frame value", *v)?;
        }
        let r = Affine::rotation_euler(rotate_deg).0;
        Ok(Frame {
            origin,
            axes: [[r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]], [r[0][2], r[1][2], r[2][2]]],
        })
    }

    /// A frame at `origin` whose Z axis points along `z` (smallest rotation
    /// from world Z).
    pub fn looking(origin: V3, z: V3) -> Result<Frame> {
        let r = Affine::z_to(z)?.0;
        Ok(Frame {
            origin,
            axes: [[r[0][0], r[1][0], r[2][0]], [r[0][1], r[1][1], r[2][1]], [r[0][2], r[1][2], r[2][2]]],
        })
    }

    /// The map from frame coordinates to world coordinates.
    pub fn to_affine(&self) -> Affine {
        let a = &self.axes;
        Affine([
            [a[0][0], a[1][0], a[2][0], self.origin[0]],
            [a[0][1], a[1][1], a[2][1], self.origin[1]],
            [a[0][2], a[1][2], a[2][2], self.origin[2]],
        ])
    }

    /// `apply(f, point)`: converts a point from frame to world coordinates.
    pub fn apply(&self, p: V3) -> V3 {
        self.to_affine().apply(p)
    }
}

/// Applies an affine map to a mesh. A map that mirrors (negative
/// determinant) also flips the winding, so the result is still
/// counter-clockwise seen from outside. A map that flattens the solid
/// (determinant 0) is an error.
pub fn transform(mesh: &Mesh, m: &Affine) -> Result<Mesh> {
    let mut out = mesh.clone();
    transform_in_place(&mut out, m)?;
    Ok(out)
}

pub fn transform_in_place(mesh: &mut Mesh, m: &Affine) -> Result<()> {
    if !m.is_finite() {
        return Err(ShapeError::param("transform contains a value that is not a finite number"));
    }
    let det = m.det();
    if det == 0.0 {
        return Err(ShapeError::param(
            "transform flattens the solid (its determinant is 0); a scale factor of 0 is not allowed",
        ));
    }
    for v in &mut mesh.verts {
        *v = m.apply(*v);
    }
    if det < 0.0 {
        for t in &mut mesh.tris {
            t.swap(1, 2);
        }
    }
    Ok(())
}

pub fn translate(mesh: &Mesh, v: V3) -> Result<Mesh> {
    for c in v {
        finite("translate value", c)?;
    }
    transform(mesh, &Affine::translation(v))
}

/// `rotate([x, y, z])`.
pub fn rotate(mesh: &Mesh, deg: V3) -> Result<Mesh> {
    for c in deg {
        finite("rotate angle", c)?;
    }
    transform(mesh, &Affine::rotation_euler(deg))
}

/// `rotate(a, v)`.
pub fn rotate_about(mesh: &Mesh, deg: f64, axis: V3) -> Result<Mesh> {
    transform(mesh, &Affine::rotation_axis(deg, axis)?)
}

/// `scale([x, y, z])`. Negative factors mirror; zero is an error.
pub fn scale(mesh: &Mesh, v: V3) -> Result<Mesh> {
    for (c, axis) in v.iter().zip(["x", "y", "z"]) {
        finite("scale factor", *c)?;
        if *c == 0.0 {
            return Err(ShapeError::param(format!(
                "scale factor {axis} is 0, which would flatten the solid"
            )));
        }
    }
    transform(mesh, &Affine::scaling(v))
}

/// `mirror(v)`: reflects in the plane through the origin with normal `v`.
pub fn mirror(mesh: &Mesh, normal: V3) -> Result<Mesh> {
    transform(mesh, &Affine::mirroring(normal)?)
}

/// `multmatrix(m)`.
pub fn multmatrix(mesh: &Mesh, rows: [[f64; 4]; 3]) -> Result<Mesh> {
    transform(mesh, &Affine::from_rows(rows))
}

/// `place(f)`: moves geometry from the origin to a frame.
pub fn place(mesh: &Mesh, frame: &Frame) -> Result<Mesh> {
    transform(mesh, &frame.to_affine())
}
