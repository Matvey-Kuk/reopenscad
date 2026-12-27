//! Outlines as values: `outline`, `corner`, `arc`, `tangent`, `intersect`, `spline`.
//! An outline is resolved to points at the `$fe` in effect, and remembers which points belong
//! to which corner so that `loft` can match outlines corner to corner.

use crate::diag::Result;
use crate::eval::Interp;
use crate::funcs::{BFn, A};
use crate::value::*;
use std::f64::consts::PI;
use std::sync::Arc;

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: P2, k: f64) -> P2 {
    [a[0] * k, a[1] * k]
}
fn dist(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn unit(a: P2) -> P2 {
    let l = a[0].hypot(a[1]);
    if l == 0.0 {
        [0.0, 0.0]
    } else {
        [a[0] / l, a[1] / l]
    }
}
fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub fn length(pts: &[P2], closed: bool) -> f64 {
    let mut l: f64 = pts.windows(2).map(|w| dist(w[0], w[1])).sum();
    if closed && pts.len() > 1 {
        l += dist(pts[pts.len() - 1], pts[0]);
    }
    l
}

pub fn signed_area(pts: &[P2]) -> f64 {
    let n = pts.len();
    (0..n).map(|i| cross(pts[i], pts[(i + 1) % n])).sum::<f64>() / 2.0
}

/// Number of straight segments for an arc so that the chord error stays within `fe`,
/// or the share of `fn_` segments per full turn when `fn_` is set.
pub fn arc_segments(r: f64, sweep: f64, fe: f64, fn_: u32) -> usize {
    let sweep = sweep.abs();
    if sweep < 1e-12 || r <= 0.0 {
        return 1;
    }
    if fn_ > 0 {
        return ((fn_ as f64 * sweep / (2.0 * PI)) - 1e-9).ceil().max(1.0) as usize;
    }
    let step = if fe >= r { PI / 2.0 } else { (2.0 * (1.0 - fe / r).acos()).min(PI / 2.0) };
    ((sweep / step) - 1e-9).ceil().max(1.0) as usize
}

#[derive(Clone, Copy, Debug)]
enum Seg {
    Line,
    /// centre, radius, start angle, signed sweep (radians)
    Arc(P2, f64, f64, f64),
}

#[derive(Clone, Copy, Debug)]
struct Vtx {
    p: P2,
    r: f64,
    chamfer: f64,
    item: usize,
    kind: OutlineItemKind,
    seg_in: Seg,
}

fn arc_point(c: P2, r: f64, a: f64) -> P2 {
    [c[0] + r * a.cos(), c[1] + r * a.sin()]
}

fn circumcenter(a: P2, b: P2, c: P2) -> Option<P2> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    let scale = dist(a, b).max(dist(b, c)).max(1e-300);
    if d.abs() < 1e-12 * scale * scale {
        return None;
    }
    let (a2, b2, c2) = (dot(a, a), dot(b, b), dot(c, c));
    Some([(a2 * (b[1] - c[1]) + b2 * (c[1] - a[1]) + c2 * (a[1] - b[1])) / d, (a2 * (c[0] - b[0]) + b2 * (a[0] - c[0]) + c2 * (b[0] - a[0])) / d])
}

fn f_corner(_: &mut Interp, a: &mut A) -> Result<Value> {
    let at = a.vec2(0)?;
    let r = a.num_or(1, 0.0)?;
    let ch = a.num_or(2, 0.0)?;
    if r < 0.0 || ch < 0.0 {
        return Err(a.ty("`r` and `chamfer` must be 0 or more"));
    }
    if r > 0.0 && ch > 0.0 {
        return Err(a.ty("takes `r=` or `chamfer=`, not both"));
    }
    Ok(Record::from_pairs(&[("kind", Value::str("corner")), ("at", Value::vec2(at)), ("r", Value::Num(r)), ("chamfer", Value::Num(ch))]))
}

fn f_arc(_: &mut Interp, a: &mut A) -> Result<Value> {
    if !a.has(0) {
        return Err(a.ty("needs the end point `to=[x, y]`"));
    }
    let to = a.vec2(0)?;
    let mut f = vec![("kind", Value::str("arc")), ("to", Value::vec2(to))];
    match (a.has(1), a.has(2)) {
        (true, false) => f.push(("through", Value::vec2(a.vec2(1)?))),
        (false, true) => {
            f.push(("center", Value::vec2(a.vec2(2)?)));
            f.push(("cw", Value::Bool(a.bool_or(3, false)?)));
        }
        _ => return Err(a.ty("needs either `through=[x, y]` (a point on the arc) or `center=[x, y]`")),
    }
    Ok(Record::from_pairs(&f))
}

fn f_outline(it: &mut Interp, a: &mut A) -> Result<Value> {
    let closed = a.bool_or(1, true)?;
    let (fe, fn_) = it.resolution(a.span)?;
    let items = match a.v[0].elements() {
        Some(e) if a.v[0].is_list() => e,
        _ => return Err(a.ty(format!("`points` must be a list of points, corner(...) and arc(...), got {}", a.v[0].describe()))),
    };
    let mut vs: Vec<Vtx> = Vec::new();
    let mut n_items = 0usize;
    for (i, item) in items.iter().enumerate() {
        let item_idx = n_items;
        n_items += 1;
        match item {
            Value::Nums(p) if p.len() == 2 => vs.push(Vtx { p: [p[0], p[1]], r: 0.0, chamfer: 0.0, item: item_idx, kind: OutlineItemKind::Point, seg_in: Seg::Line }),
            Value::Mat(m) if m.cols == 2 => {
                for r in m.iter_rows() {
                    vs.push(Vtx { p: [r[0], r[1]], r: 0.0, chamfer: 0.0, item: item_idx, kind: OutlineItemKind::Curve, seg_in: Seg::Line });
                }
            }
            Value::Outline(o) => {
                for p in &o.points {
                    vs.push(Vtx { p: *p, r: 0.0, chamfer: 0.0, item: item_idx, kind: OutlineItemKind::Curve, seg_in: Seg::Line });
                }
            }
            Value::Record(rec) => {
                let kind = rec.get_str("kind").and_then(|k| k.as_str()).unwrap_or("");
                match kind {
                    "corner" => {
                        let at = rec.get_str("at").and_then(|v| v.as_vec2()).unwrap();
                        let r = rec.get_str("r").and_then(|v| v.as_num()).unwrap_or(0.0);
                        let ch = rec.get_str("chamfer").and_then(|v| v.as_num()).unwrap_or(0.0);
                        let kind = if r > 0.0 {
                            OutlineItemKind::Round
                        } else if ch > 0.0 {
                            OutlineItemKind::Chamfer
                        } else {
                            OutlineItemKind::Point
                        };
                        vs.push(Vtx { p: at, r, chamfer: ch, item: item_idx, kind, seg_in: Seg::Line });
                    }
                    "arc" => {
                        let Some(prev) = vs.last().map(|v| v.p) else {
                            return Err(a.ty("an outline cannot start with arc(...): the arc starts at the point before it"));
                        };
                        let to = rec.get_str("to").and_then(|v| v.as_vec2()).unwrap();
                        let seg = if let Some(th) = rec.get_str("through").and_then(|v| v.as_vec2()) {
                            let Some(c) = circumcenter(prev, th, to) else {
                                return Err(a.ty(format!("item {i}: the arc's start, `through` and `to` are on one straight line")));
                            };
                            let r = dist(c, prev);
                            let ccw = cross(sub(th, prev), sub(to, th)) > 0.0;
                            let a0 = (prev[1] - c[1]).atan2(prev[0] - c[0]);
                            let a1 = (to[1] - c[1]).atan2(to[0] - c[0]);
                            let mut sw = if ccw { (a1 - a0).rem_euclid(2.0 * PI) } else { -((a0 - a1).rem_euclid(2.0 * PI)) };
                            if sw == 0.0 {
                                sw = if ccw { 2.0 * PI } else { -2.0 * PI };
                            }
                            Seg::Arc(c, r, a0, sw)
                        } else {
                            let c = rec.get_str("center").and_then(|v| v.as_vec2()).unwrap();
                            let cw = rec.get_str("cw").and_then(|v| v.as_bool()).unwrap_or(false);
                            let r = dist(c, prev);
                            if r == 0.0 || (dist(c, to) - r).abs() > 1e-6 * r.max(1.0) {
                                return Err(a.ty(format!(
                                    "item {i}: the arc's start is {} from `center` but `to` is {}; both must be on the circle",
                                    fmt_num(r),
                                    fmt_num(dist(c, to))
                                )));
                            }
                            let a0 = (prev[1] - c[1]).atan2(prev[0] - c[0]);
                            let a1 = (to[1] - c[1]).atan2(to[0] - c[0]);
                            let mut sw = if !cw { (a1 - a0).rem_euclid(2.0 * PI) } else { -((a0 - a1).rem_euclid(2.0 * PI)) };
                            if sw == 0.0 {
                                sw = if cw { -2.0 * PI } else { 2.0 * PI };
                            }
                            Seg::Arc(c, r, a0, sw)
                        };
                        vs.push(Vtx { p: to, r: 0.0, chamfer: 0.0, item: item_idx, kind: OutlineItemKind::Arc, seg_in: seg });
                    }
                    _ => return Err(a.ty(format!("item {i} is a record that is neither corner(...) nor arc(...)"))),
                }
            }
            other => return Err(a.ty(format!("item {i} must be a point [x, y], corner(...), arc(...) or a curve, got {}", other.describe()))),
        }
    }
    // a closing duplicate of the first point is dropped
    if closed && vs.len() > 1 && dist(vs[0].p, vs[vs.len() - 1].p) < 1e-12 && matches!(vs[vs.len() - 1].seg_in, Seg::Line) {
        vs.pop();
    }
    let n = vs.len();
    if n < if closed { 3 } else { 2 } {
        return Err(a.ty(format!("{} outline needs at least {} points, got {n}", if closed { "a closed" } else { "an open" }, if closed { 3 } else { 2 })));
    }
    // segment i arrives at vertex i
    let seg_of = |i: usize| -> Option<(Seg, P2, P2)> {
        if i == 0 {
            if closed {
                Some((Seg::Line, vs[n - 1].p, vs[0].p))
            } else {
                None
            }
        } else {
            Some((vs[i].seg_in, vs[i - 1].p, vs[i].p))
        }
    };
    let seg_len = |s: &(Seg, P2, P2)| match s.0 {
        Seg::Line => dist(s.1, s.2),
        Seg::Arc(_, r, _, sw) => r * sw.abs(),
    };
    for i in 0..n {
        if let Some(s) = seg_of(i) {
            if seg_len(&s) < 1e-12 {
                return Err(a.ty(format!("two points in a row are the same: {}", Value::vec2(s.2).repr())));
            }
        }
    }
    let dir_end = |s: &(Seg, P2, P2)| -> P2 {
        match s.0 {
            Seg::Line => unit(sub(s.2, s.1)),
            Seg::Arc(_, _, a0, sw) => {
                let a1 = a0 + sw;
                if sw > 0.0 {
                    [-a1.sin(), a1.cos()]
                } else {
                    [a1.sin(), -a1.cos()]
                }
            }
        }
    };
    let dir_start = |s: &(Seg, P2, P2)| -> P2 {
        match s.0 {
            Seg::Line => unit(sub(s.2, s.1)),
            Seg::Arc(_, _, a0, sw) => {
                if sw > 0.0 {
                    [-a0.sin(), a0.cos()]
                } else {
                    [a0.sin(), -a0.cos()]
                }
            }
        }
    };
    // trims: how much of the arriving and leaving segment each corner uses
    let mut trim = vec![0.0f64; n];
    let mut turn = vec![0.0f64; n];
    for i in 0..n {
        let v = vs[i];
        if v.r == 0.0 && v.chamfer == 0.0 {
            continue;
        }
        let (Some(sin_), Some(sout)) = (seg_of(i), if i + 1 < n { seg_of(i + 1) } else if closed { seg_of(0) } else { None }) else {
            return Err(a.ty(format!("the corner at {} is an end of an open outline, so it cannot be rounded or chamfered", Value::vec2(v.p).repr())));
        };
        let (d_in, d_out) = (dir_end(&sin_), dir_start(&sout));
        let th = cross(d_in, d_out).atan2(dot(d_in, d_out));
        turn[i] = th;
        if th.abs() < 1e-9 {
            continue;
        }
        if (th.abs() - PI).abs() < 1e-9 {
            return Err(a.ty(format!("the corner at {} folds straight back, so it cannot be rounded", Value::vec2(v.p).repr())));
        }
        trim[i] = if v.r > 0.0 { v.r * (th.abs() / 2.0).tan() } else { v.chamfer };
    }
    for i in 0..n {
        let Some(s) = seg_of(i) else { continue };
        let prev = if i == 0 { n - 1 } else { i - 1 };
        let need = trim[i] + trim[prev];
        let have = seg_len(&s);
        if need > have * (1.0 + 1e-9) {
            let which = if trim[i] >= trim[prev] { i } else { prev };
            let v = vs[which];
            return Err(a.ty(format!(
                "the {} at {} does not fit: it needs {} mm of the edge from {} to {}, which is only {} mm long{}",
                if v.r > 0.0 { format!("radius {}", fmt_num(v.r)) } else { format!("chamfer {}", fmt_num(v.chamfer)) },
                Value::vec2(v.p).repr(),
                fmt_num((trim[which] * 1e4).round() / 1e4),
                Value::vec2(s.1).repr(),
                Value::vec2(s.2).repr(),
                fmt_num((have * 1e4).round() / 1e4),
                if trim[i] > 0.0 && trim[prev] > 0.0 { " and shared with the corner at its other end" } else { "" }
            )));
        }
    }
    // emit
    let mut pts: Vec<P2> = Vec::with_capacity(n * 2);
    let mut items: Vec<OutlineItem> = Vec::with_capacity(n_items);
    let push = |pts: &mut Vec<P2>, items: &mut Vec<OutlineItem>, p: P2, v: &Vtx| {
        if items.len() <= v.item {
            items.push(OutlineItem { kind: v.kind, start: pts.len() as u32, count: 0, at: v.p });
        }
        if let Some(last) = pts.last() {
            if dist(*last, p) < 1e-10 {
                return;
            }
        }
        items.last_mut().unwrap().count += 1;
        pts.push(p);
    };
    for i in 0..n {
        let v = vs[i];
        let prev = if i == 0 { n - 1 } else { i - 1 };
        let next = (i + 1) % n;
        let sin_ = seg_of(i);
        let sout = if i + 1 < n { seg_of(i + 1) } else if closed { seg_of(0) } else { None };
        // interior of an arriving arc
        if let Some((Seg::Arc(c, r, a0, sw), _, _)) = sin_ {
            let sg = sw.signum();
            let b0 = a0 + sg * trim[prev] / r;
            let b1 = a0 + sw - sg * trim[i] / r;
            let k = arc_segments(r, b1 - b0, fe, fn_);
            for j in 1..k {
                push(&mut pts, &mut items, arc_point(c, r, b0 + (b1 - b0) * j as f64 / k as f64), &v);
            }
        }
        if trim[i] == 0.0 {
            push(&mut pts, &mut items, v.p, &v);
            continue;
        }
        let (sin_, sout) = (sin_.unwrap(), sout.unwrap());
        let in_pt = match sin_.0 {
            Seg::Line => sub(v.p, mul(dir_end(&sin_), trim[i])),
            Seg::Arc(c, r, a0, sw) => arc_point(c, r, a0 + sw - sw.signum() * trim[i] / r),
        };
        let out_pt = match sout.0 {
            Seg::Line => add(v.p, mul(dir_start(&sout), trim[i])),
            Seg::Arc(c, r, a0, sw) => arc_point(c, r, a0 + sw.signum() * trim[i] / r),
        };
        let _ = next;
        if v.chamfer > 0.0 {
            push(&mut pts, &mut items, in_pt, &v);
            push(&mut pts, &mut items, out_pt, &v);
        } else {
            let d_in = dir_end(&sin_);
            let th = turn[i];
            let nrm = if th > 0.0 { [-d_in[1], d_in[0]] } else { [d_in[1], -d_in[0]] };
            let c = add(in_pt, mul(nrm, v.r));
            let s0 = (in_pt[1] - c[1]).atan2(in_pt[0] - c[0]);
            let k = arc_segments(v.r, th, fe, fn_);
            push(&mut pts, &mut items, in_pt, &v);
            for j in 1..k {
                push(&mut pts, &mut items, arc_point(c, v.r, s0 + th * j as f64 / k as f64), &v);
            }
            push(&mut pts, &mut items, out_pt, &v);
        }
    }
    if closed && pts.len() > 1 && dist(pts[0], pts[pts.len() - 1]) < 1e-10 {
        pts.pop();
        if let Some(l) = items.last_mut() {
            l.count = l.count.saturating_sub(1);
        }
    }
    if pts.len() < if closed { 3 } else { 2 } {
        return Err(a.ty("the outline collapses to fewer than 3 points"));
    }
    Ok(Value::Outline(Arc::new(Outline { points: pts, closed, items })))
}

fn circle_arg(a: &A, i: usize) -> Result<(P2, f64)> {
    let bad = || a.ty(format!("a circle is `[x, y, r]` or `[[x, y], r]`, got {}", a.v[i].describe()));
    let (c, r) = match &a.v[i] {
        Value::Nums(n) if n.len() == 3 => ([n[0], n[1]], n[2]),
        Value::List(l) if l.len() == 2 => match (l[0].as_vec2(), l[1].as_num()) {
            (Some(c), Some(r)) => (c, r),
            _ => return Err(bad()),
        },
        Value::Record(rec) => {
            let c = rec.get_str("center").and_then(|v| v.as_vec2()).or_else(|| Some([rec.get_str("x")?.as_num()?, rec.get_str("y")?.as_num()?]));
            let r = rec.get_str("r").and_then(|v| v.as_num()).or_else(|| rec.get_str("d").and_then(|v| v.as_num()).map(|d| d / 2.0));
            match (c, r) {
                (Some(c), Some(r)) => (c, r),
                _ => return Err(bad()),
            }
        }
        _ => return Err(bad()),
    };
    if r < 0.0 {
        return Err(a.ty("a circle's radius cannot be negative"));
    }
    Ok((c, r))
}

/// `tangent(a, b, inner=false)`: the two lines that touch both circles, each as
/// `[point on a, point on b]`. The first line is on the left when going from a to b.
fn f_tangent(_: &mut Interp, a: &mut A) -> Result<Value> {
    let (c1, r1) = circle_arg(a, 0)?;
    let (c2, r2) = circle_arg(a, 1)?;
    let inner = a.bool_or(2, false)?;
    let d = dist(c1, c2);
    let k = if inner { r1 + r2 } else { r1 - r2 };
    if d <= k.abs() || d == 0.0 {
        return Err(a.ty(if inner {
            format!("the circles overlap (centres {} apart, radii {} and {}), so no tangent crosses between them", fmt_num(d), fmt_num(r1), fmt_num(r2))
        } else {
            format!("one circle is inside the other (centres {} apart, radii {} and {}), so they share no tangent", fmt_num(d), fmt_num(r1), fmt_num(r2))
        }));
    }
    let phi = (c2[1] - c1[1]).atan2(c2[0] - c1[0]);
    let beta = (k / d).acos();
    let line = |s: f64| -> Value {
        let ang = phi + s * beta;
        let u = [ang.cos(), ang.sin()];
        let p1 = add(c1, mul(u, r1));
        let p2 = if inner { sub(c2, mul(u, r2)) } else { add(c2, mul(u, r2)) };
        Value::points2(&[p1, p2])
    };
    Ok(Value::List(Arc::new(vec![line(1.0), line(-1.0)])))
}

fn line_arg(a: &A, i: usize) -> Result<(P2, P2)> {
    match &a.v[i] {
        Value::Mat(m) if m.cols == 2 && m.rows() == 2 => Ok(([m.data[0], m.data[1]], [m.data[2], m.data[3]])),
        v => Err(a.ty(format!("a line is two points `[[x0, y0], [x1, y1]]`, got {}", v.describe()))),
    }
}

/// `intersect(a, b)`: the point where two infinite lines cross.
fn f_intersect(_: &mut Interp, a: &mut A) -> Result<Value> {
    let (p1, p2) = line_arg(a, 0)?;
    let (p3, p4) = line_arg(a, 1)?;
    let (d1, d2) = (sub(p2, p1), sub(p4, p3));
    let den = cross(d1, d2);
    if den.abs() <= 1e-12 * dist(p1, p2) * dist(p3, p4) {
        return Err(a.ty("the lines are parallel, so they do not cross"));
    }
    let t = cross(sub(p3, p1), d2) / den;
    Ok(Value::vec2(add(p1, mul(d1, t))))
}

/// `spline(points, closed=false)`: a smooth curve through the points (Catmull-Rom).
/// 2D points give an outline; 3D points give a list of points.
fn f_spline(it: &mut Interp, a: &mut A) -> Result<Value> {
    let closed = a.bool_or(1, false)?;
    let (fe, fn_) = it.resolution(a.span)?;
    let (cols, data): (usize, Vec<f64>) = match &a.v[0] {
        Value::Mat(m) if m.cols == 2 || m.cols == 3 => (m.cols, m.data.clone()),
        Value::Outline(o) => (2, o.points.iter().flatten().copied().collect()),
        v => return Err(a.ty(format!("`points` must be a list of [x, y] or [x, y, z] points, got {}", v.describe()))),
    };
    let n = data.len() / cols;
    if n < if closed { 3 } else { 2 } {
        return Err(a.ty(format!("needs at least {} points, got {n}", if closed { 3 } else { 2 })));
    }
    let pt = |i: isize| -> [f64; 3] {
        let j = if closed { i.rem_euclid(n as isize) as usize } else { i.clamp(0, n as isize - 1) as usize };
        let mut p = [0.0; 3];
        p[..cols].copy_from_slice(&data[j * cols..(j + 1) * cols]);
        p
    };
    let spans = if closed { n } else { n - 1 };
    let mut out: Vec<f64> = Vec::new();
    let mut starts: Vec<u32> = Vec::with_capacity(n);
    for s in 0..spans as isize {
        let (p0, p1, p2, p3) = (pt(s - 1), pt(s), pt(s + 1), pt(s + 2));
        if (0..3).all(|k| p1[k] == p2[k]) {
            return Err(a.ty(format!("two points in a row are the same: {}", Value::nums(p1[..cols].to_vec()).repr())));
        }
        // second derivative at both ends of the span bounds the chord error
        let mut m: f64 = 0.0;
        for t in [0.0, 1.0] {
            let mut q = 0.0;
            for k in 0..3 {
                let a2 = 2.0 * p0[k] - 5.0 * p1[k] + 4.0 * p2[k] - p3[k];
                let a3 = -p0[k] + 3.0 * p1[k] - 3.0 * p2[k] + p3[k];
                let dd: f64 = a2 + 3.0 * a3 * t;
                q += dd * dd;
            }
            m = m.max(q.sqrt());
        }
        let segs = if fn_ > 0 { fn_ as usize } else { ((m / (8.0 * fe)).sqrt().ceil() as usize).clamp(1, 10_000) };
        starts.push((out.len() / cols) as u32);
        for j in 0..segs {
            let t = j as f64 / segs as f64;
            for k in 0..cols {
                let v = 0.5 * (2.0 * p1[k] + (p2[k] - p0[k]) * t + (2.0 * p0[k] - 5.0 * p1[k] + 4.0 * p2[k] - p3[k]) * t * t + (-p0[k] + 3.0 * p1[k] - 3.0 * p2[k] + p3[k]) * t * t * t);
                out.push(v);
            }
        }
    }
    if !closed {
        starts.push((out.len() / cols) as u32);
        out.extend_from_slice(&data[(n - 1) * cols..]);
    }
    if cols == 3 {
        return Ok(Value::mat(3, out));
    }
    let points: Vec<P2> = out.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
    let total = points.len() as u32;
    let items = (0..n)
        .map(|i| {
            let start = starts[i];
            let end = if i + 1 < starts.len() { starts[i + 1] } else { total };
            OutlineItem { kind: OutlineItemKind::Curve, start, count: end - start, at: [data[i * 2], data[i * 2 + 1]] }
        })
        .collect();
    Ok(Value::Outline(Arc::new(Outline { points, closed, items })))
}

const fn b(name: &'static str, params: &'static [&'static str], f: crate::funcs::F) -> BFn {
    BFn { name, params, f, sees_unknown: false, fast: None }
}

pub static FUNCS: &[BFn] = &[
    b("outline", &["points", "closed?"], f_outline),
    b("corner", &["at", "r?", "chamfer?"], f_corner),
    b("arc", &["to?", "through?", "center?", "cw?"], f_arc),
    b("tangent", &["a", "b", "inner?"], f_tangent),
    b("intersect", &["a", "b"], f_intersect),
    b("spline", &["points", "closed?"], f_spline),
];
