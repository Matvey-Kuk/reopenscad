//! Free forms: [`strut`] (a bar along a smooth curve), [`fillet`] and [`blend_prisms`] (the rounding
//! between solids that `blend()` adds) and [`members`] (a solid described as nodes and the bars between them).

mod blend;
pub mod members;
mod prism;
mod strut;

pub use blend::{fillet, without_voids};
pub use prism::blend_prisms;
pub use strut::{strut, Strut};

pub type V3 = [f64; 3];

pub(crate) fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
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
/// `None` for a vector without a direction.
pub(crate) fn unit(a: V3) -> Option<V3> {
    let l = len(a);
    (l > 1e-12).then(|| mul(a, 1.0 / l))
}
/// Some direction square to `t`.
pub(crate) fn square_to(t: V3) -> V3 {
    let k = (0..3).min_by(|a, b| t[*a].abs().total_cmp(&t[*b].abs())).unwrap();
    let mut e = [0.0; 3];
    e[k] = 1.0;
    unit(sub(e, mul(t, dot(e, t)))).unwrap()
}
