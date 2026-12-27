//! Small 3D vector helpers.
use crate::transform::V3;

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
pub(crate) fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}
/// Unit vector, or `None` for a zero or non-finite one.
pub(crate) fn unit(a: V3) -> Option<V3> {
    let l = len(a);
    (l > 0.0 && l.is_finite()).then(|| mul(a, 1.0 / l))
}
/// `a + b * k`
pub(crate) fn axpy(a: V3, b: V3, k: f64) -> V3 {
    [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k]
}
/// Turns `v` about the unit axis `k` by the angle with the given cosine
/// and sine.
pub(crate) fn turn(v: V3, k: V3, c: f64, s: f64) -> V3 {
    let kv = cross(k, v);
    let kd = dot(k, v) * (1.0 - c);
    [v[0] * c + kv[0] * s + k[0] * kd, v[1] * c + kv[1] * s + k[1] * kd, v[2] * c + kv[2] * s + k[2] * kd]
}
/// The smallest rotation that takes unit `from` to unit `to`, applied to `v`.
pub(crate) fn carry(v: V3, from: V3, to: V3) -> V3 {
    let axis = cross(from, to);
    let s = len(axis);
    let c = dot(from, to);
    match unit(axis) {
        Some(k) if s > 1e-300 => turn(v, k, c, s),
        _ => v,
    }
}
