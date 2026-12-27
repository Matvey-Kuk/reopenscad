//! DXF drawings as 2D shapes.
//!
//! Read from the ENTITIES section: LINE, LWPOLYLINE, POLYLINE (with bulges), CIRCLE, ARC,
//! ELLIPSE and SPLINE. Pieces whose ends meet are chained into closed loops; a loop inside
//! another is a hole (even-odd). A chain that does not close is an error that names the gap,
//! because a silently closed outline is a wrong part. Blocks (INSERT), text, hatches and
//! dimensions are not read. `$INSUNITS` in the header sets the unit; without it, mm.

use reopenscad_shapes::{self as sh, FillRule, Shape2D};

type P = [f64; 2];

/// Ends closer than this are the same point (mm). CAD programs write joined ends equal to
/// many digits; this only absorbs the rounding of their text.
pub const JOIN_TOLERANCE: f64 = 1e-6;

fn num(p: P) -> String {
    format!("[{}, {}]", reopenscad_lang::fmt_num(p[0]), reopenscad_lang::fmt_num(p[1]))
}

fn dist(a: P, b: P) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// How many straight pieces an arc of radius `r` over `sweep` radians needs to stay within `fe`.
fn arc_steps(r: f64, sweep: f64, fe: f64) -> usize {
    let r = r.abs();
    if r <= fe {
        return ((sweep.abs() / (std::f64::consts::PI / 2.0)).ceil() as usize).max(2);
    }
    let step = 2.0 * (1.0 - fe / r).acos();
    ((sweep.abs() / step).ceil() as usize).clamp(2, 100_000)
}

/// Points of an arc from `a` to `b` with the DXF bulge (tan of a quarter of the angle; left
/// turn when positive), after `a`, ending exactly on `b`.
fn bulge_arc(a: P, b: P, bulge: f64, fe: f64, out: &mut Vec<P>) {
    let chord = dist(a, b);
    if bulge == 0.0 || chord == 0.0 {
        out.push(b);
        return;
    }
    let angle = 4.0 * bulge.atan();
    let r = chord / (2.0 * (angle / 2.0).sin().abs());
    // the centre lies on the left of the chord for a left turn of less than half a circle
    let h = (r * r - chord * chord / 4.0).max(0.0).sqrt() * if bulge.abs() > 1.0 { -1.0 } else { 1.0 } * bulge.signum();
    let (mx, my) = ((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
    let (nx, ny) = (-(b[1] - a[1]) / chord, (b[0] - a[0]) / chord);
    let (cx, cy) = (mx + nx * h, my + ny * h);
    let start = (a[1] - cy).atan2(a[0] - cx);
    let n = arc_steps(r, angle, fe);
    for i in 1..n {
        let t = start + angle * i as f64 / n as f64;
        out.push([cx + r * t.cos(), cy + r * t.sin()]);
    }
    out.push(b);
}

#[derive(Default)]
struct Entity {
    kind: String,
    line: usize,
    /// group code, value
    codes: Vec<(i32, String)>,
}

impl Entity {
    fn f(&self, code: i32) -> Option<f64> {
        self.codes.iter().find(|c| c.0 == code).and_then(|c| c.1.trim().parse().ok())
    }
    fn all(&self, code: i32) -> Vec<f64> {
        self.codes.iter().filter(|c| c.0 == code).filter_map(|c| c.1.trim().parse().ok()).collect()
    }
    fn need(&self, code: i32, what: &str) -> Result<f64, String> {
        self.f(code).filter(|v| v.is_finite()).ok_or_else(|| format!("line {}: the {} has no {what} (group {code})", self.line, self.kind))
    }
}

/// A piece of outline: an open run of points, or a loop that is already closed.
struct Piece {
    points: Vec<P>,
    closed: bool,
    line: usize,
    kind: String,
}

/// A B-spline of the given degree at parameter `t` (de Boor), with optional weights.
fn de_boor(degree: usize, knots: &[f64], ctrl: &[[f64; 3]], t: f64) -> P {
    let n = ctrl.len();
    let mut k = degree;
    while k + 1 < n && knots[k + 1] <= t {
        k += 1;
    }
    let mut d: Vec<[f64; 3]> = (0..=degree).map(|j| ctrl[j + k - degree]).collect();
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i = j + k - degree;
            let den = knots[i + degree - r + 1] - knots[i];
            let a = if den == 0.0 { 0.0 } else { (t - knots[i]) / den };
            for c in 0..3 {
                d[j][c] = (1.0 - a) * d[j - 1][c] + a * d[j][c];
            }
        }
    }
    let p = d[degree];
    [p[0] / p[2], p[1] / p[2]]
}

fn spline(e: &Entity, fe: f64) -> Result<Vec<P>, String> {
    let (xs, ys) = (e.all(10), e.all(20));
    if xs.len() != ys.len() {
        return Err(format!("line {}: the SPLINE has {} x and {} y values", e.line, xs.len(), ys.len()));
    }
    if xs.is_empty() {
        // only fit points: the curve through them is not stored, so they are joined straight
        let (fx, fy) = (e.all(11), e.all(21));
        if fx.len() < 2 || fx.len() != fy.len() {
            return Err(format!("line {}: the SPLINE has neither control points nor fit points", e.line));
        }
        return Ok(fx.iter().zip(&fy).map(|(x, y)| [*x, *y]).collect());
    }
    let degree = e.f(71).unwrap_or(3.0) as usize;
    let knots = e.all(40);
    let n = xs.len();
    if degree == 0 || n <= degree || knots.len() != n + degree + 1 {
        return Err(format!("line {}: the SPLINE has {n} control points, degree {degree} and {} knots; it needs control points + degree + 1 knots", e.line, knots.len()));
    }
    if knots.windows(2).any(|w| w[1] < w[0]) {
        return Err(format!("line {}: the SPLINE's knots go backwards", e.line));
    }
    let weights = e.all(41);
    let ctrl: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            let w = if weights.len() == n { weights[i] } else { 1.0 };
            [xs[i] * w, ys[i] * w, w]
        })
        .collect();
    let (t0, t1) = (knots[degree], knots[n]);
    // sample each knot span; double the count until the polyline stops moving by more than fe
    let mut out: Vec<P> = vec![de_boor(degree, &knots, &ctrl, t0)];
    for span in degree..n {
        let (a, b) = (knots[span], knots[span + 1]);
        if b <= a {
            continue;
        }
        let eval = |t: f64| de_boor(degree, &knots, &ctrl, t.min(t1 - (t1 - t0) * 1e-14).max(t0));
        let mut steps = 4usize;
        loop {
            // the largest distance from a midpoint of the curve to its chord's midpoint
            let mut worst: f64 = 0.0;
            for i in 0..steps {
                let (u0, u1) = (a + (b - a) * i as f64 / steps as f64, a + (b - a) * (i + 1) as f64 / steps as f64);
                let (p0, p1, pm) = (eval(u0), eval(u1), eval((u0 + u1) / 2.0));
                worst = worst.max(dist(pm, [(p0[0] + p1[0]) / 2.0, (p0[1] + p1[1]) / 2.0]));
            }
            if worst <= fe || steps >= 4096 {
                break;
            }
            steps *= 2;
        }
        for i in 1..=steps {
            out.push(eval(a + (b - a) * i as f64 / steps as f64));
        }
    }
    // the end of a clamped spline is its last control point, exactly
    if knots[n..].iter().all(|k| *k == t1) {
        *out.last_mut().unwrap() = [xs[n - 1], ys[n - 1]];
    }
    if knots[..=degree].iter().all(|k| *k == t0) {
        out[0] = [xs[0], ys[0]];
    }
    Ok(out)
}

fn polyline(verts: &[(P, f64)], closed: bool, fe: f64) -> Vec<P> {
    let mut pts = vec![verts[0].0];
    let n = verts.len();
    for i in 0..if closed { n } else { n - 1 } {
        bulge_arc(verts[i].0, verts[(i + 1) % n].0, verts[i].1, fe, &mut pts);
    }
    if closed {
        pts.pop();
    }
    pts
}

pub fn read(text: &str, fe: f64) -> Result<Shape2D, String> {
    // pairs of lines: a group code, then its value
    let mut pairs: Vec<(i32, &str, usize)> = Vec::new();
    let mut lines = text.lines().enumerate();
    while let Some((ln, code)) = lines.next() {
        let Some((_, value)) = lines.next() else { break };
        let code: i32 = code.trim().parse().map_err(|_| format!("line {}: `{}` is not a group code; is this a text DXF? (binary DXF is not read)", ln + 1, code.trim().chars().take(20).collect::<String>()))?;
        pairs.push((code, value.trim_end_matches('\r'), ln + 1));
    }
    let mut unit = 1.0;
    let mut section = "";
    let mut entities: Vec<Entity> = Vec::new();
    let mut i = 0;
    while i < pairs.len() {
        let (code, value, ln) = pairs[i];
        let v = value.trim();
        if code == 0 && v == "SECTION" {
            section = pairs.get(i + 1).filter(|p| p.0 == 2).map_or("", |p| p.1.trim());
            i += 2;
            continue;
        }
        if code == 0 && v == "ENDSEC" {
            section = "";
        } else if section == "HEADER" && code == 9 && v == "$INSUNITS" {
            unit = match pairs.get(i + 1).and_then(|p| p.1.trim().parse::<i32>().ok()).unwrap_or(0) {
                1 => 25.4,
                2 => 304.8,
                5 => 10.0,
                6 => 1000.0,
                8 => 0.0000254,
                9 => 0.0254,
                10 => 914.4,
                13 => 0.001,
                14 => 100.0,
                _ => 1.0,
            };
        } else if section == "ENTITIES" {
            if code == 0 {
                entities.push(Entity { kind: v.to_string(), line: ln, codes: Vec::new() });
            } else if let Some(e) = entities.last_mut() {
                e.codes.push((code, value.to_string()));
            }
        }
        i += 1;
    }
    if entities.is_empty() {
        return Err("it has no ENTITIES section with anything in it".into());
    }

    let tau = std::f64::consts::TAU;
    let mut pieces: Vec<Piece> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut k = 0;
    while k < entities.len() {
        let e = &entities[k];
        k += 1;
        let mut add = |points: Vec<P>, closed: bool| pieces.push(Piece { points, closed, line: e.line, kind: e.kind.clone() });
        match e.kind.as_str() {
            "LINE" => add(vec![[e.need(10, "start x")?, e.need(20, "start y")?], [e.need(11, "end x")?, e.need(21, "end y")?]], false),
            "CIRCLE" => {
                let (c, r) = ([e.need(10, "centre x")?, e.need(20, "centre y")?], e.need(40, "radius")?);
                let n = arc_steps(r * unit, tau, fe).max(8);
                add((0..n).map(|i| [c[0] + r * (tau * i as f64 / n as f64).cos(), c[1] + r * (tau * i as f64 / n as f64).sin()]).collect(), true);
            }
            "ARC" => {
                let (c, r) = ([e.need(10, "centre x")?, e.need(20, "centre y")?], e.need(40, "radius")?);
                let (a0, a1) = (e.need(50, "start angle")?.to_radians(), e.need(51, "end angle")?.to_radians());
                let mut sweep = (a1 - a0).rem_euclid(tau);
                if sweep == 0.0 {
                    sweep = tau;
                }
                let n = arc_steps(r * unit, sweep, fe);
                add((0..=n).map(|i| [c[0] + r * (a0 + sweep * i as f64 / n as f64).cos(), c[1] + r * (a0 + sweep * i as f64 / n as f64).sin()]).collect(), false);
            }
            "ELLIPSE" => {
                let c = [e.need(10, "centre x")?, e.need(20, "centre y")?];
                let major = [e.need(11, "major axis x")?, e.need(21, "major axis y")?];
                let ratio = e.need(40, "axis ratio")?;
                let (t0, t1) = (e.f(41).unwrap_or(0.0), e.f(42).unwrap_or(tau));
                let minor = [-major[1] * ratio, major[0] * ratio];
                let mut sweep = (t1 - t0).rem_euclid(tau);
                let full = sweep == 0.0 || (tau - sweep).abs() < 1e-12;
                if full {
                    sweep = tau;
                }
                let n = arc_steps(dist([0.0; 2], major) * unit, sweep, fe).max(8);
                let at = |t: f64| [c[0] + major[0] * t.cos() + minor[0] * t.sin(), c[1] + major[1] * t.cos() + minor[1] * t.sin()];
                if full {
                    add((0..n).map(|i| at(t0 + sweep * i as f64 / n as f64)).collect(), true);
                } else {
                    add((0..=n).map(|i| at(t0 + sweep * i as f64 / n as f64)).collect(), false);
                }
            }
            "LWPOLYLINE" => {
                // vertices in order: each 10 starts one, 20 and 42 belong to it
                let mut verts: Vec<(P, f64)> = Vec::new();
                for (code, v) in &e.codes {
                    let v: f64 = v.trim().parse().unwrap_or(f64::NAN);
                    match code {
                        10 => verts.push(([v, 0.0], 0.0)),
                        20 => {
                            if let Some(l) = verts.last_mut() {
                                l.0[1] = v
                            }
                        }
                        42 => {
                            if let Some(l) = verts.last_mut() {
                                l.1 = v
                            }
                        }
                        _ => {}
                    }
                }
                if verts.len() < 2 || verts.iter().any(|v| !v.0[0].is_finite() || !v.0[1].is_finite() || !v.1.is_finite()) {
                    return Err(format!("line {}: the LWPOLYLINE has fewer than two readable points", e.line));
                }
                let closed = e.f(70).unwrap_or(0.0) as i64 & 1 == 1;
                add(polyline(&verts, closed, fe / unit), closed);
            }
            "POLYLINE" => {
                let closed = e.f(70).unwrap_or(0.0) as i64 & 1 == 1;
                let mut verts: Vec<(P, f64)> = Vec::new();
                while k < entities.len() && entities[k].kind == "VERTEX" {
                    let v = &entities[k];
                    verts.push(([v.need(10, "x")?, v.need(20, "y")?], v.f(42).unwrap_or(0.0)));
                    k += 1;
                }
                if k < entities.len() && entities[k].kind == "SEQEND" {
                    k += 1;
                }
                if verts.len() < 2 {
                    return Err(format!("line {}: the POLYLINE has fewer than two points", e.line));
                }
                add(polyline(&verts, closed, fe / unit), closed);
            }
            "SPLINE" => {
                let pts = spline(e, fe / unit)?;
                let closed = e.f(70).unwrap_or(0.0) as i64 & 1 == 1 && dist(pts[0], *pts.last().unwrap()) > JOIN_TOLERANCE / unit;
                add(pts, closed);
            }
            "POINT" | "SEQEND" | "VERTEX" => {}
            other => {
                if !skipped.iter().any(|s| s == other) {
                    skipped.push(other.to_string());
                }
            }
        }
    }
    if unit != 1.0 {
        for p in &mut pieces {
            for q in &mut p.points {
                *q = [q[0] * unit, q[1] * unit];
            }
        }
    }

    // chain the open pieces end to end
    let mut loops: Vec<Vec<P>> = Vec::new();
    let mut open: Vec<Piece> = Vec::new();
    for p in pieces {
        if p.closed || (p.points.len() > 2 && dist(p.points[0], *p.points.last().unwrap()) <= JOIN_TOLERANCE) {
            let mut pts = p.points;
            if !p.closed {
                pts.pop();
            }
            loops.push(pts);
        } else {
            open.push(p);
        }
    }
    let mut used = vec![false; open.len()];
    for first in 0..open.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut chain = open[first].points.clone();
        let mut members = vec![first];
        loop {
            let end = *chain.last().unwrap();
            if chain.len() > 2 && dist(end, chain[0]) <= JOIN_TOLERANCE {
                chain.pop();
                loops.push(std::mem::take(&mut chain));
                break;
            }
            // the unused piece with an end nearest to this chain's end
            let mut best: Option<(usize, bool, f64)> = None;
            for (j, q) in open.iter().enumerate() {
                if used[j] {
                    continue;
                }
                for (rev, p) in [(false, q.points[0]), (true, *q.points.last().unwrap())] {
                    let d = dist(end, p);
                    if best.map_or(true, |b| d < b.2) {
                        best = Some((j, rev, d));
                    }
                }
            }
            match best {
                Some((j, rev, d)) if d <= JOIN_TOLERANCE => {
                    used[j] = true;
                    members.push(j);
                    if rev {
                        chain.extend(open[j].points.iter().rev().skip(1));
                    } else {
                        chain.extend(open[j].points.iter().skip(1));
                    }
                }
                _ => {
                    let gap = dist(end, chain[0]);
                    let near = match best {
                        Some((j, _, d)) if d < gap => format!("; the nearest other end is {} mm away, on the {} at line {}", reopenscad_lang::fmt_num(d), open[j].kind, open[j].line),
                        _ => String::new(),
                    };
                    let m = &open[*members.last().unwrap()];
                    return Err(format!(
                        "the outline that starts with the {} at line {} is not closed: it ends at {} (the {} at line {}), {} mm from its start at {}{near}. Join the ends in the drawing; import closes nothing",
                        open[first].kind,
                        open[first].line,
                        num(end),
                        m.kind,
                        m.line,
                        reopenscad_lang::fmt_num(gap),
                        num(chain[0]),
                    ));
                }
            }
        }
    }
    for l in &mut loops {
        l.dedup_by(|a, b| dist(*a, *b) <= JOIN_TOLERANCE);
    }
    loops.retain(|l| l.len() >= 3);
    if loops.is_empty() {
        let what = if skipped.is_empty() { String::new() } else { format!(" (not read: {})", skipped.join(", ")) };
        return Err(format!("it has no outline; LINE, LWPOLYLINE, POLYLINE, CIRCLE, ARC, ELLIPSE and SPLINE are read{what}"));
    }
    sh::resolve(&loops, FillRule::EvenOdd).map_err(|e| e.message)
}
