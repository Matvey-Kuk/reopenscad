//! Frames: `frame`, `grid`, `around`, `along`, `apply`; the `helix` path; `scan` handles.

use crate::diag::Result;
use crate::eval::Interp;
use crate::funcs::{BFn, A};
use crate::nodeops::{rot_axis, rot_euler};
use crate::outline::arc_segments;
use crate::value::*;
use std::f64::consts::PI;
use std::sync::Arc;

fn frames(list: Vec<Frame>) -> Value {
    Value::List(Arc::new(list.into_iter().map(Value::frame).collect()))
}

fn f_frame(_: &mut Interp, a: &mut A) -> Result<Value> {
    let origin = if a.has(0) { a.vec3(0)? } else { [0.0; 3] };
    let m = if !a.has(1) {
        crate::nodeops::IDENTITY
    } else {
        match &a.v[1] {
            Value::Num(z) => rot_axis(2, *z),
            _ => rot_euler(a.vec3(1).map_err(|_| a.ty(format!("`rotate` must be [x, y, z] degrees, or one angle about Z, got {}", a.v[1].describe())))?),
        }
    };
    let mut f = Frame::from_matrix(&m);
    f.origin = origin;
    Ok(Value::frame(f))
}

fn pair(a: &A, i: usize, what: &str) -> Result<[f64; 2]> {
    match &a.v[i] {
        Value::Num(n) => Ok([*n, *n]),
        Value::Nums(n) if n.len() == 2 => Ok([n[0], n[1]]),
        v => Err(a.ty(format!("`{what}` must be a number or [x, y], got {}", v.describe()))),
    }
}

/// `grid(count, size)`: `count` frames spread over `size`, centred on the origin.
/// `grid([2, 2], [70, 40])` gives the four corners of a 70 x 40 rectangle.
/// `spacing=` gives the distance between neighbours instead of the overall size.
fn f_grid(_: &mut Interp, a: &mut A) -> Result<Value> {
    let c = pair(a, 0, "count")?;
    if c.iter().any(|n| *n < 1.0 || n.fract() != 0.0) {
        return Err(a.ty(format!("`count` must be whole numbers of 1 or more, got {}", a.v[0].repr())));
    }
    let (nx, ny) = (c[0] as usize, c[1] as usize);
    let step = match (a.has(1), a.has(2)) {
        (true, false) => {
            let s = pair(a, 1, "size")?;
            [if nx > 1 { s[0] / (nx - 1) as f64 } else { 0.0 }, if ny > 1 { s[1] / (ny - 1) as f64 } else { 0.0 }]
        }
        (false, true) => pair(a, 2, "spacing")?,
        _ => return Err(a.ty("needs either the overall `size` or `spacing=`")),
    };
    let mut out = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let mut f = Frame::IDENTITY;
            f.origin = [(i as f64 - (nx - 1) as f64 / 2.0) * step[0], (j as f64 - (ny - 1) as f64 / 2.0) * step[1], 0.0];
            out.push(f);
        }
    }
    Ok(frames(out))
}

/// `around(n, d)`: `n` frames on a circle of diameter `d`, each turned so its X axis points outward.
fn f_around(_: &mut Interp, a: &mut A) -> Result<Value> {
    let n = a.num(0)?;
    if n < 1.0 || n.fract() != 0.0 {
        return Err(a.ty(format!("`n` must be a whole number of 1 or more, got {}", fmt_num(n))));
    }
    let d = a.num(1)?;
    if d < 0.0 {
        return Err(a.ty("`d` cannot be negative"));
    }
    let start = a.num_or(2, 0.0)?;
    let span = a.num_or(3, 360.0)?;
    let n = n as usize;
    // a full turn does not repeat the first frame; a partial one includes both ends
    let step = if span.abs() >= 360.0 || n == 1 { span / n as f64 } else { span / (n - 1) as f64 };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let ang = start + step * i as f64;
        let mut f = Frame::from_matrix(&rot_axis(2, ang));
        f.origin = [f.x[0] * d / 2.0, f.x[1] * d / 2.0, 0.0];
        out.push(f);
    }
    Ok(frames(out))
}

fn norm3(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}
fn unit3(v: [f64; 3]) -> [f64; 3] {
    let l = norm3(v);
    if l == 0.0 {
        v
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A frame whose X axis follows `t` and whose Z axis stays as upright as it can.
fn frame_along(origin: [f64; 3], t: [f64; 3]) -> Frame {
    let x = unit3(t);
    let up = if x[2].abs() > 1.0 - 1e-9 { [0.0, 1.0, 0.0] } else { [0.0, 0.0, 1.0] };
    let d = x[0] * up[0] + x[1] * up[1] + x[2] * up[2];
    let z = unit3([up[0] - d * x[0], up[1] - d * x[1], up[2] - d * x[2]]);
    let y = cross3(z, x);
    Frame { x, y, z, origin }
}

/// `along(path, n)`: `n` frames evenly spaced along a path, X axis following it.
fn f_along(_: &mut Interp, a: &mut A) -> Result<Value> {
    let closed = matches!(&a.v[0], Value::Outline(o) if o.closed);
    let mut pts = a.v[0].as_points3().ok_or_else(|| a.ty(format!("`path` must be a list of points or an outline, got {}", a.v[0].describe())))?;
    if pts.len() < 2 {
        return Err(a.ty("the path needs at least 2 points"));
    }
    let n = a.num(1)?;
    if n < 1.0 || n.fract() != 0.0 {
        return Err(a.ty(format!("`n` must be a whole number of 1 or more, got {}", fmt_num(n))));
    }
    let n = n as usize;
    if closed {
        pts.push(pts[0]);
    }
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        cum.push(cum[cum.len() - 1] + norm3([w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2]]));
    }
    let total = cum[cum.len() - 1];
    if total == 0.0 {
        return Err(a.ty("the path has no length"));
    }
    let mut out = Vec::with_capacity(n);
    let mut seg = 0usize;
    for i in 0..n {
        let s = if n == 1 {
            total / 2.0
        } else if closed {
            total * i as f64 / n as f64
        } else {
            total * i as f64 / (n - 1) as f64
        };
        while seg + 2 < cum.len() && cum[seg + 1] < s {
            seg += 1;
        }
        // skip zero-length segments
        let mut k = seg;
        while k + 2 < cum.len() && cum[k + 1] == cum[k] {
            k += 1;
        }
        let (p, q) = (pts[k], pts[k + 1]);
        let len = cum[k + 1] - cum[k];
        let u = if len > 0.0 { ((s - cum[k]) / len).clamp(0.0, 1.0) } else { 0.0 };
        let o = [p[0] + (q[0] - p[0]) * u, p[1] + (q[1] - p[1]) * u, p[2] + (q[2] - p[2]) * u];
        out.push(frame_along(o, [q[0] - p[0], q[1] - p[1], q[2] - p[2]]));
    }
    Ok(frames(out))
}

/// `apply(f, point)`: the point (or list of points) in assembly coordinates.
fn f_apply(_: &mut Interp, a: &mut A) -> Result<Value> {
    let f = match &a.v[0] {
        Value::Frame(f) => **f,
        v => return Err(a.ty(format!("`f` must be a frame, got {}", v.describe()))),
    };
    match &a.v[1] {
        Value::Mat(m) if m.cols == 2 || m.cols == 3 => {
            let mut d = Vec::with_capacity(m.rows() * 3);
            for r in m.iter_rows() {
                d.extend_from_slice(&f.apply([r[0], r[1], if m.cols == 3 { r[2] } else { 0.0 }]));
            }
            Ok(Value::mat(3, d))
        }
        _ => Ok(Value::vec3(f.apply(a.vec3(1)?))),
    }
}

/// `helix(d, pitch, turns)`: a path for `sweep`. Starts at `[d/2, 0, 0]`, climbs `pitch` per turn,
/// counter-clockwise seen from above.
fn f_helix(it: &mut Interp, a: &mut A) -> Result<Value> {
    let (d, pitch, turns) = (a.num(0)?, a.num(1)?, a.num(2)?);
    if d <= 0.0 || turns == 0.0 || !pitch.is_finite() || !turns.is_finite() {
        return Err(a.ty("`d` must be greater than 0 and `turns` not 0 (negative turns wind clockwise)"));
    }
    let (fe, fn_) = it.resolution(a.span)?;
    let per_turn = arc_segments(d / 2.0, 2.0 * PI, fe, fn_).max(3);
    let n = ((per_turn as f64 * turns.abs()) - 1e-9).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity((n + 1) * 3);
    for i in 0..=n {
        let t = turns * i as f64 / n as f64;
        let deg = 360.0 * t;
        out.extend_from_slice(&[d / 2.0 * crate::nodeops::cos_deg(deg), d / 2.0 * crate::nodeops::sin_deg(deg), pitch * t.abs()]);
    }
    let v = Value::mat(3, out);
    if let Value::Mat(m) = &v {
        it.helices.push((m.clone(), [d, pitch, turns]));
    }
    Ok(v)
}

/// `scan(file, rotate=, move=)`: a scan and its pose (rotate, then move). The file is read by the host.
fn f_scan(it: &mut Interp, a: &mut A) -> Result<Value> {
    let file = a.str(0)?.to_string();
    let rotate = if a.has(1) { a.vec3(1)? } else { [0.0; 3] };
    let translate = if a.has(2) { a.vec3(2)? } else { [0.0; 3] };
    let from = it.files.path(a.span.file).to_string();
    let path = it.loader.resolve(&file, if from.is_empty() { None } else { Some(&from) });
    Ok(Value::Scan(Arc::new(Scan { file, path, rotate, translate })))
}

const fn b(name: &'static str, params: &'static [&'static str], f: crate::funcs::F) -> BFn {
    BFn { name, params, f, sees_unknown: false, fast: None }
}

pub static FUNCS: &[BFn] = &[
    b("frame", &["origin?", "rotate?"], f_frame),
    b("grid", &["count", "size?", "spacing?"], f_grid),
    b("around", &["n", "d", "start?", "angle?"], f_around),
    b("along", &["path", "n"], f_along),
    b("apply", &["f", "point"], f_apply),
    b("helix", &["d", "pitch", "turns"], f_helix),
    b("scan", &["file", "rotate?", "move?"], f_scan),
];
