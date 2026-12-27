//! Small vector helpers.

pub type V3 = [f64; 3];

#[inline]
pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
#[inline]
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
#[inline]
pub fn dist(a: V3, b: V3) -> f64 {
    norm(sub(a, b))
}
/// Unit vector, or zero when `a` has no usable length.
#[inline]
pub fn unit(a: V3) -> V3 {
    let n = norm(a);
    if n > 0.0 && n.is_finite() {
        scale(a, 1.0 / n)
    } else {
        [0.0; 3]
    }
}
#[inline]
pub fn mid(a: V3, b: V3) -> V3 {
    [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])]
}
#[inline]
pub fn tri_normal(t: &[V3; 3]) -> V3 {
    cross(sub(t[1], t[0]), sub(t[2], t[0]))
}

/// A rigid motion `x -> m x + t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rigid {
    pub m: [[f64; 3]; 3],
    pub t: V3,
}

impl Rigid {
    pub const IDENTITY: Rigid = Rigid { m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], t: [0.0; 3] };

    pub fn translation(t: V3) -> Rigid {
        Rigid { t, ..Rigid::IDENTITY }
    }

    /// Rotation by `angle` radians about the line through `origin` along `axis` (right-handed).
    pub fn rotation_about(origin: V3, axis: V3, angle: f64) -> Rigid {
        let [x, y, z] = unit(axis);
        let (s, c) = angle.sin_cos();
        let k = 1.0 - c;
        let m = [
            [k * x * x + c, k * x * y - s * z, k * x * z + s * y],
            [k * x * y + s * z, k * y * y + c, k * y * z - s * x],
            [k * x * z - s * y, k * y * z + s * x, k * z * z + c],
        ];
        let r = Rigid { m, t: [0.0; 3] };
        let t = sub(origin, r.apply_vec(origin));
        Rigid { m, t }
    }

    /// `rotate=[rx, ry, rz]` in degrees about `pivot` (X first, then Y, then Z), then `move`.
    pub fn move_rotate(mv: V3, rotate_deg: V3, pivot: V3) -> Rigid {
        let d = std::f64::consts::PI / 180.0;
        let rx = Rigid::rotation_about(pivot, [1.0, 0.0, 0.0], rotate_deg[0] * d);
        let ry = Rigid::rotation_about(pivot, [0.0, 1.0, 0.0], rotate_deg[1] * d);
        let rz = Rigid::rotation_about(pivot, [0.0, 0.0, 1.0], rotate_deg[2] * d);
        Rigid::translation(mv).after(&rz.after(&ry.after(&rx)))
    }

    /// The motion that applies `first`, then `self`.
    pub fn after(&self, first: &Rigid) -> Rigid {
        let mut m = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = self.m[i][0] * first.m[0][j] + self.m[i][1] * first.m[1][j] + self.m[i][2] * first.m[2][j];
            }
        }
        Rigid { m, t: self.apply(first.t) }
    }

    #[inline]
    pub fn apply(&self, p: V3) -> V3 {
        add(self.apply_vec(p), self.t)
    }

    #[inline]
    pub fn apply_vec(&self, p: V3) -> V3 {
        [dot(self.m[0], p), dot(self.m[1], p), dot(self.m[2], p)]
    }
}
