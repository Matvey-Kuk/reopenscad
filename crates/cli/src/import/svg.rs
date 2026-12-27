//! SVG drawings as 2D shapes.
//!
//! Read: `path` (M L H V C S Q T A Z, absolute and relative), `rect`, `circle`, `ellipse`,
//! `polygon`, `polyline`, groups, `transform`, `fill-rule`, and the document's size and
//! viewBox. Every shape counts as filled, whatever its paint: a drawing made for a laser
//! cutter has outlines only, and the outline is what is wanted. Open paths are closed with a
//! straight line, as filling does. Strokes have no width here; `line` is skipped.
//!
//! Units become mm: a length without a unit is a CSS pixel, 1/96 inch. Y points down in SVG
//! and up in a design, so the drawing is flipped: the bottom left corner of the page (or of
//! the viewBox) lands on the origin. Without a page size, y is negated.

use super::xml::{self, Element};
use reopenscad_shapes::{self as sh, FillRule, Shape2D};

type P = [f64; 2];
/// `[a, b, c, d, e, f]`: x' = a x + c y + e, y' = b x + d y + f.
type M = [f64; 6];
const ID: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

fn mul(m: &M, n: &M) -> M {
    [m[0] * n[0] + m[2] * n[1], m[1] * n[0] + m[3] * n[1], m[0] * n[2] + m[2] * n[3], m[1] * n[2] + m[3] * n[3], m[0] * n[4] + m[2] * n[5] + m[4], m[1] * n[4] + m[3] * n[5] + m[5]]
}

fn apply(m: &M, p: P) -> P {
    [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]]
}

/// Numbers of a list such as `1,2 3-4.5e1.5`: commas and spaces separate, and so does a sign
/// or a second decimal point.
pub fn numbers(s: &str) -> Vec<f64> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let start = i;
        if b[i] == b'+' || b[i] == b'-' {
            i += 1;
        }
        let mut digits = false;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits = true;
        }
        if i < b.len() && b[i] == b'.' {
            i += 1;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
                digits = true;
            }
        }
        if !digits {
            i = start + 1;
            continue;
        }
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            let mut j = i + 1;
            if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                j += 1;
            }
            if j < b.len() && b[j].is_ascii_digit() {
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                i = j;
            }
        }
        if let Ok(n) = s[start..i].parse::<f64>() {
            out.push(n);
        }
    }
    out
}

/// A length in mm. `user` is the size of one user unit in mm, for numbers without a unit.
fn length(s: &str, user: f64) -> Option<f64> {
    let s = s.trim();
    let split = s.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(s.len());
    // `1e3` is a number, not a unit
    let (num, unit) = match s[..split].parse::<f64>() {
        Ok(n) => (n, &s[split..]),
        Err(_) => (s.parse::<f64>().ok()?, ""),
    };
    let mm = match unit {
        "" => num * user,
        "px" => num * 25.4 / 96.0,
        "mm" => num,
        "cm" => num * 10.0,
        "in" => num * 25.4,
        "pt" => num * 25.4 / 72.0,
        "pc" => num * 25.4 / 6.0,
        "m" => num * 1000.0,
        _ => return None,
    };
    Some(mm)
}

fn transform(s: &str) -> Result<M, String> {
    let mut m = ID;
    let mut rest = s.trim();
    while !rest.is_empty() {
        let open = rest.find('(').ok_or_else(|| format!("the transform `{s}` has no `(`"))?;
        let close = rest.find(')').ok_or_else(|| format!("the transform `{s}` has no `)`"))?;
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let v = numbers(&rest[open + 1..close]);
        let t: M = match (name, v.len()) {
            ("matrix", 6) => [v[0], v[1], v[2], v[3], v[4], v[5]],
            ("translate", 1) => [1.0, 0.0, 0.0, 1.0, v[0], 0.0],
            ("translate", 2) => [1.0, 0.0, 0.0, 1.0, v[0], v[1]],
            ("scale", 1) => [v[0], 0.0, 0.0, v[0], 0.0, 0.0],
            ("scale", 2) => [v[0], 0.0, 0.0, v[1], 0.0, 0.0],
            ("rotate", 1) | ("rotate", 3) => {
                let (s, c) = v[0].to_radians().sin_cos();
                let r: M = [c, s, -s, c, 0.0, 0.0];
                if v.len() == 3 {
                    mul(&mul(&[1.0, 0.0, 0.0, 1.0, v[1], v[2]], &r), &[1.0, 0.0, 0.0, 1.0, -v[1], -v[2]])
                } else {
                    r
                }
            }
            ("skewX", 1) => [1.0, 0.0, v[0].to_radians().tan(), 1.0, 0.0, 0.0],
            ("skewY", 1) => [1.0, v[0].to_radians().tan(), 0.0, 1.0, 0.0, 0.0],
            _ => return Err(format!("cannot read `{}` in the transform `{s}`", &rest[..=close])),
        };
        m = mul(&m, &t);
        rest = rest[close + 1..].trim();
    }
    Ok(m)
}

/// Points of a cubic curve after its start, close enough that the polyline stays within `fe`.
fn cubic(p0: P, p1: P, p2: P, p3: P, fe: f64, out: &mut Vec<P>) {
    let d = |a: P, b: P, c: P| ((a[0] - 2.0 * b[0] + c[0]).powi(2) + (a[1] - 2.0 * b[1] + c[1]).powi(2)).sqrt();
    // |B''| <= 6 * the largest second difference; a chord of a curve with that bound strays
    // at most |B''| h^2 / 8
    let bound = 6.0 * d(p0, p1, p2).max(d(p1, p2, p3));
    let n = ((bound / (8.0 * fe)).sqrt().ceil() as usize).clamp(1, 10_000);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let u = 1.0 - t;
        let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
        out.push(if i == n { p3 } else { [a * p0[0] + b * p1[0] + c * p2[0] + e * p3[0], a * p0[1] + b * p1[1] + c * p2[1] + e * p3[1]] });
    }
}

/// An elliptical arc from `from` to `to` as cubic curves (control, control, end), in the
/// arc's own coordinates. Follows the SVG implementation notes, F.6.
fn arc_cubics(from: P, r: P, rotation_deg: f64, large: bool, sweep: bool, to: P) -> Vec<[P; 3]> {
    let (mut rx, mut ry) = (r[0].abs(), r[1].abs());
    if rx == 0.0 || ry == 0.0 || from == to {
        return if from == to { Vec::new() } else { vec![[from, to, to]] };
    }
    let (sp, cp) = rotation_deg.to_radians().sin_cos();
    let (dx, dy) = ((from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0);
    let (x1, y1) = (cp * dx + sp * dy, -sp * dx + cp * dy);
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = (rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1).max(0.0);
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    let k = if den == 0.0 { 0.0 } else { (num / den).sqrt() * if large == sweep { -1.0 } else { 1.0 } };
    let (cxp, cyp) = (k * rx * y1 / ry, -k * ry * x1 / rx);
    let (cx, cy) = (cp * cxp - sp * cyp + (from[0] + to[0]) / 2.0, sp * cxp + cp * cyp + (from[1] + to[1]) / 2.0);
    let angle = |ux: f64, uy: f64| uy.atan2(ux);
    let t1 = angle((x1 - cxp) / rx, (y1 - cyp) / ry);
    let mut dt = angle((-x1 - cxp) / rx, (-y1 - cyp) / ry) - t1;
    let tau = std::f64::consts::TAU;
    if sweep && dt < 0.0 {
        dt += tau;
    } else if !sweep && dt > 0.0 {
        dt -= tau;
    }
    // pieces of at most 45 degrees: a cubic then strays from the ellipse by about 4e-6 of the radius
    let n = (dt.abs() / (std::f64::consts::PI / 4.0)).ceil().max(1.0) as usize;
    let step = dt / n as f64;
    let h = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |t: f64| -> (P, P) {
        let (s, c) = t.sin_cos();
        ([cx + cp * rx * c - sp * ry * s, cy + sp * rx * c + cp * ry * s], [-cp * rx * s - sp * ry * c, -sp * rx * s + cp * ry * c])
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let (a, da) = point(t1 + step * i as f64);
        let (b, db) = point(t1 + step * (i + 1) as f64);
        let end = if i + 1 == n { to } else { b };
        out.push([[a[0] + h * da[0], a[1] + h * da[1]], [b[0] - h * db[0], b[1] - h * db[1]], end]);
    }
    out
}

/// Collects the contours of one element, in mm.
struct Pen<'a> {
    m: &'a M,
    fe: f64,
    contours: Vec<Vec<P>>,
    current: Vec<P>,
}

impl Pen<'_> {
    fn finish(&mut self) {
        let mut c = std::mem::take(&mut self.current);
        c.dedup();
        if c.len() > 1 && c.first() == c.last() {
            c.pop();
        }
        if c.len() >= 3 {
            self.contours.push(c);
        }
    }
    fn move_to(&mut self, p: P) {
        self.finish();
        self.current.push(apply(self.m, p));
    }
    fn line_to(&mut self, p: P) {
        self.current.push(apply(self.m, p));
    }
    /// A cubic from `from` (untransformed, the pen's position) through two controls to `to`.
    fn cubic_to(&mut self, from: P, c1: P, c2: P, to: P) {
        let (a, b, c, d) = (apply(self.m, from), apply(self.m, c1), apply(self.m, c2), apply(self.m, to));
        cubic(a, b, c, d, self.fe, &mut self.current);
    }
}

fn path(d: &str, pen: &mut Pen) -> Result<(), String> {
    let b = d.as_bytes();
    let mut i = 0;
    let (mut cur, mut start): (P, P) = ([0.0; 2], [0.0; 2]);
    // the last control point, for S and T
    let mut last_c: Option<(u8, P)> = None;
    let mut drawing = false;
    while i < b.len() {
        if b[i].is_ascii_whitespace() || b[i] == b',' {
            i += 1;
            continue;
        }
        let cmd = b[i];
        if !cmd.is_ascii_alphabetic() {
            return Err(format!("a path has `{}` where a command letter belongs", &d[i..(i + 12).min(d.len())]));
        }
        i += 1;
        let end = d[i..].find(|c: char| c.is_ascii_alphabetic() && c != 'e' && c != 'E').map_or(b.len(), |e| i + e);
        let v = numbers(&d[i..end]);
        i = end;
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        let per = match up {
            b'M' | b'L' | b'T' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'S' | b'Q' => 4,
            b'A' => 7,
            b'Z' => 0,
            _ => return Err(format!("a path uses the command `{}`, which SVG does not have", cmd as char)),
        };
        if up == b'Z' {
            pen.finish();
            cur = start;
            drawing = false;
            last_c = None;
            continue;
        }
        if v.is_empty() || v.len() % per != 0 {
            return Err(format!("the path command `{}` has {} numbers; it takes them {per} at a time", cmd as char, v.len()));
        }
        if up != b'M' && !drawing {
            // a command after Z continues from the start of the closed subpath
            pen.move_to(cur);
            start = cur;
            drawing = true;
        }
        for (k, a) in v.chunks(per).enumerate() {
            let pt = |x: f64, y: f64| if rel { [cur[0] + x, cur[1] + y] } else { [x, y] };
            match up {
                b'M' if k == 0 => {
                    cur = pt(a[0], a[1]);
                    start = cur;
                    pen.move_to(cur);
                    drawing = true;
                    last_c = None;
                }
                b'M' | b'L' => {
                    cur = pt(a[0], a[1]);
                    pen.line_to(cur);
                    last_c = None;
                }
                b'H' => {
                    cur = [if rel { cur[0] + a[0] } else { a[0] }, cur[1]];
                    pen.line_to(cur);
                    last_c = None;
                }
                b'V' => {
                    cur = [cur[0], if rel { cur[1] + a[0] } else { a[0] }];
                    pen.line_to(cur);
                    last_c = None;
                }
                b'C' | b'S' => {
                    let (c1, c2, to) = if up == b'C' {
                        (pt(a[0], a[1]), pt(a[2], a[3]), pt(a[4], a[5]))
                    } else {
                        let c1 = match last_c {
                            Some((b'C', c)) => [2.0 * cur[0] - c[0], 2.0 * cur[1] - c[1]],
                            _ => cur,
                        };
                        (c1, pt(a[0], a[1]), pt(a[2], a[3]))
                    };
                    pen.cubic_to(cur, c1, c2, to);
                    cur = to;
                    last_c = Some((b'C', c2));
                }
                b'Q' | b'T' => {
                    let (c, to) = if up == b'Q' {
                        (pt(a[0], a[1]), pt(a[2], a[3]))
                    } else {
                        let c = match last_c {
                            Some((b'Q', c)) => [2.0 * cur[0] - c[0], 2.0 * cur[1] - c[1]],
                            _ => cur,
                        };
                        (c, pt(a[0], a[1]))
                    };
                    // the same curve as a cubic
                    let c1 = [cur[0] + 2.0 / 3.0 * (c[0] - cur[0]), cur[1] + 2.0 / 3.0 * (c[1] - cur[1])];
                    let c2 = [to[0] + 2.0 / 3.0 * (c[0] - to[0]), to[1] + 2.0 / 3.0 * (c[1] - to[1])];
                    pen.cubic_to(cur, c1, c2, to);
                    cur = to;
                    last_c = Some((b'Q', c));
                }
                _ => {
                    let to = pt(a[5], a[6]);
                    let mut from = cur;
                    for [c1, c2, e] in arc_cubics(cur, [a[0], a[1]], a[2], a[3] != 0.0, a[4] != 0.0, to) {
                        pen.cubic_to(from, c1, c2, e);
                        from = e;
                    }
                    cur = to;
                    last_c = None;
                }
            }
        }
    }
    pen.finish();
    Ok(())
}

/// `fill-rule` from the attribute or the style, if the element sets one.
fn fill_rule(e: &Element) -> Option<FillRule> {
    let from_style = e.attr("style").and_then(|s| s.split(';').find_map(|kv| kv.split_once(':').filter(|(k, _)| k.trim() == "fill-rule").map(|(_, v)| v.trim().to_string())));
    match from_style.as_deref().or(e.attr("fill-rule")) {
        Some("evenodd") => Some(FillRule::EvenOdd),
        Some("nonzero") => Some(FillRule::NonZero),
        _ => None,
    }
}

struct Walk {
    fe: f64,
    shapes: Vec<Shape2D>,
}

fn ellipse_path(cx: f64, cy: f64, rx: f64, ry: f64) -> String {
    format!("M{} {}A{rx} {ry} 0 1 0 {} {}A{rx} {ry} 0 1 0 {} {}Z", cx + rx, cy, cx - rx, cy, cx + rx, cy)
}

fn walk(e: &Element, m: &M, rule: FillRule, w: &mut Walk) -> Result<(), String> {
    if matches!(e.name.as_str(), "defs" | "clipPath" | "mask" | "symbol" | "pattern" | "marker" | "metadata" | "title" | "desc" | "style" | "text") {
        return Ok(());
    }
    let m = match e.attr("transform") {
        Some(t) => mul(m, &transform(t)?),
        None => *m,
    };
    let rule = fill_rule(e).unwrap_or(rule);
    // lengths on shapes are in user units; real units are rare here and read as px-based mm
    let n = |k: &str| e.attr(k).and_then(|v| numbers(v).first().copied()).unwrap_or(0.0);
    let d: Option<String> = match e.name.as_str() {
        "path" => Some(e.attr("d").unwrap_or("").to_string()),
        "rect" => {
            let (x, y, wd, h) = (n("x"), n("y"), n("width"), n("height"));
            let (mut rx, mut ry) = (e.attr("rx").map(|_| n("rx")), e.attr("ry").map(|_| n("ry")));
            if rx.is_none() {
                rx = ry;
            }
            if ry.is_none() {
                ry = rx;
            }
            let (rx, ry) = (rx.unwrap_or(0.0).min(wd / 2.0).max(0.0), ry.unwrap_or(0.0).min(h / 2.0).max(0.0));
            if wd <= 0.0 || h <= 0.0 {
                None
            } else if rx == 0.0 || ry == 0.0 {
                Some(format!("M{x} {y}h{wd}v{h}h{}Z", -wd))
            } else {
                Some(format!(
                    "M{} {y}h{}a{rx} {ry} 0 0 1 {rx} {ry}v{}a{rx} {ry} 0 0 1 {} {ry}h{}a{rx} {ry} 0 0 1 {} {}v{}a{rx} {ry} 0 0 1 {rx} {}Z",
                    x + rx,
                    wd - 2.0 * rx,
                    h - 2.0 * ry,
                    -rx,
                    -(wd - 2.0 * rx),
                    -rx,
                    -ry,
                    -(h - 2.0 * ry),
                    -ry
                ))
            }
        }
        "circle" => (n("r") > 0.0).then(|| ellipse_path(n("cx"), n("cy"), n("r"), n("r"))),
        "ellipse" => (n("rx") > 0.0 && n("ry") > 0.0).then(|| ellipse_path(n("cx"), n("cy"), n("rx"), n("ry"))),
        "polygon" | "polyline" => {
            let v = numbers(e.attr("points").unwrap_or(""));
            (v.len() >= 6).then(|| format!("M{}Z", v.chunks(2).filter(|c| c.len() == 2).map(|c| format!("{} {}", c[0], c[1])).collect::<Vec<_>>().join(" L")))
        }
        _ => None,
    };
    if let Some(d) = d {
        let mut pen = Pen { m: &m, fe: w.fe, contours: Vec::new(), current: Vec::new() };
        path(&d, &mut pen)?;
        if !pen.contours.is_empty() {
            let s = sh::resolve(&pen.contours, rule).map_err(|err| format!("a <{}> could not be filled: {}", e.name, err.message))?;
            if !s.is_empty() {
                w.shapes.push(s);
            }
        }
    }
    for c in &e.children {
        walk(c, &m, rule, w)?;
    }
    Ok(())
}

pub fn read(text: &str, fe: f64) -> Result<Shape2D, String> {
    let root = xml::parse(text)?;
    if root.name != "svg" {
        return Err(format!("it starts with <{}>, not <svg>", root.name));
    }
    let px = 25.4 / 96.0;
    let view = root.attr("viewBox").map(numbers).filter(|v| v.len() == 4 && v[2] > 0.0 && v[3] > 0.0);
    let width = root.attr("width").filter(|w| !w.contains('%')).and_then(|w| length(w, px));
    let height = root.attr("height").filter(|h| !h.contains('%')).and_then(|h| length(h, px));
    // user units to mm, with y up and the page's bottom left corner on the origin
    let page: M = match (&view, width, height) {
        (Some(v), w, h) => {
            let sx = w.map_or(px, |w| w / v[2]);
            let sy = h.map_or(sx, |h| h / v[3]);
            let sx = if w.is_none() && h.is_some() { sy } else { sx };
            [sx, 0.0, 0.0, -sy, -v[0] * sx, (v[1] + v[3]) * sy]
        }
        (None, _, Some(h)) => [px, 0.0, 0.0, -px, 0.0, h],
        (None, _, None) => [px, 0.0, 0.0, -px, 0.0, 0.0],
    };
    let mut w = Walk { fe, shapes: Vec::new() };
    walk(&root, &page, FillRule::NonZero, &mut w)?;
    if w.shapes.is_empty() {
        return Err("it has no closed shape (paths, rectangles, circles, ellipses and polygons are read; text and strokes are not)".into());
    }
    let refs: Vec<&Shape2D> = w.shapes.iter().collect();
    sh::union_all(&refs).map_err(|e| e.message)
}
