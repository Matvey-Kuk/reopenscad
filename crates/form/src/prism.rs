//! `blend()` of solids that all stand between the same two planes with straight walls: ribs, a
//! plate and bosses of one width, flush on both sides. Seen along the walls the rolling ball is
//! a rolling disc, so the rounding is found in that view, exactly, and given the common depth:
//! the two flat sides stay one face each, and every rounding is a clean strip of an arc that
//! ends on a line. Nothing is found on a grid here.
//!
//! The disc's middle runs along the outline grown by r. Wherever that has an inner corner the
//! disc touches two places at once, and the arc between them is the rounding. The arcs and the
//! stretches of the outline behind them bound the fillings; one that lies between two of the
//! solids is kept, one in a corner of a single solid is not.

use crate::V3;
use reopenscad_geom::Mesh;
use reopenscad_shapes::{linear_extrude, offset, resolve, union_all, FillRule, Join, LinearExtrudeParams, Shape2D, Tess, P2};
use std::collections::HashMap;

/// The view along the walls: `a` is that direction, `e1` and `e2` the drawing's axes.
struct Slab {
    a: V3,
    e1: V3,
    e2: V3,
    /// `a` is this coordinate axis: the numbers of the solids then come back bit for bit.
    axis: Option<usize>,
    lo: f64,
    hi: f64,
    tol: f64,
}

impl Slab {
    fn flat(&self, p: V3) -> P2 {
        match self.axis {
            Some(k) => [p[(k + 1) % 3] + 0.0, p[(k + 2) % 3] + 0.0],
            None => [crate::dot(p, self.e1), crate::dot(p, self.e2)],
        }
    }
    fn solid(&self, p: P2, w: f64) -> V3 {
        match self.axis {
            Some(k) => {
                let mut out = [0.0; 3];
                out[k] = w;
                out[(k + 1) % 3] = p[0];
                out[(k + 2) % 3] = p[1];
                out
            }
            None => crate::add(crate::add(crate::mul(self.e1, p[0]), crate::mul(self.e2, p[1])), crate::mul(self.a, w)),
        }
    }
}

fn normal(m: &Mesh, t: &[u32; 3]) -> Option<V3> {
    let [a, b, c] = t.map(|i| m.verts[i as usize]);
    crate::unit(crate::cross(crate::sub(b, a), crate::sub(c, a)))
}

/// The two planes `m` stands between when all its other faces run along `a`. `normals` are
/// those of its triangles.
fn stands(m: &Mesh, normals: &[Option<V3>], a: V3, tol: f64) -> Option<(f64, f64)> {
    // most directions fail at the first few triangles
    if normals.iter().flatten().any(|n| {
        let c = crate::dot(*n, a).abs();
        c >= 1e-7 && c < 1.0 - 1e-9
    }) {
        return None;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in &m.verts {
        let w = crate::dot(*v, a);
        lo = lo.min(w);
        hi = hi.max(w);
    }
    if !(hi - lo > 100.0 * tol) {
        return None;
    }
    for (t, n) in m.tris.iter().zip(normals) {
        let Some(c) = n.map(|n| crate::dot(n, a)) else { continue };
        if c.abs() < 1e-7 {
            continue;
        }
        let side = if c > 0.0 { hi } else { lo };
        if t.iter().any(|i| (crate::dot(m.verts[*i as usize], a) - side).abs() > tol) {
            return None;
        }
    }
    Some((lo, hi))
}

/// The planes that the most of the solids stand between, and which solids those are; two at least.
fn slab(solids: &[&Mesh]) -> Option<(Slab, Vec<usize>)> {
    let size = solids.iter().flat_map(|m| m.verts.iter().flatten()).fold(1.0f64, |s, x| s.max(x.abs()));
    let tol = 1e-9 * size;
    let normals: Vec<Vec<Option<V3>>> = solids.iter().map(|m| m.tris.iter().map(|t| normal(m, t)).collect()).collect();
    let mut seen: HashMap<[i64; 3], ()> = HashMap::new();
    let mut best: Option<(Slab, Vec<usize>)> = None;
    for (i, first) in solids.iter().enumerate() {
        if best.as_ref().is_some_and(|b| b.1.len() >= solids.len() - i) {
            break;
        }
        seen.clear();
        for n in normals[i].iter().flatten() {
            let mut a = *n;
            let big = (0..3).max_by(|i, j| a[*i].abs().total_cmp(&a[*j].abs())).unwrap();
            if a[big] < 0.0 {
                a = crate::mul(a, -1.0);
            }
            let axis = (a[big] > 1.0 - 1e-12).then_some(big);
            if let Some(k) = axis {
                a = [0.0; 3];
                a[k] = 1.0;
            }
            if seen.insert(a.map(|x| (x * 1e9).round() as i64), ()).is_some() {
                continue;
            }
            let Some((lo, hi)) = stands(first, &normals[i], a, tol) else { continue };
            let with: Vec<usize> = (0..solids.len()).filter(|j| *j == i || stands(solids[*j], &normals[*j], a, tol).is_some_and(|(l, h)| (l - lo).abs() <= tol && (h - hi).abs() <= tol)).collect();
            if with.len() < 2 || best.as_ref().is_some_and(|b| b.1.len() >= with.len()) {
                continue;
            }
            let (e1, e2) = match axis {
                Some(k) => {
                    let mut e = [[0.0; 3]; 2];
                    e[0][(k + 1) % 3] = 1.0;
                    e[1][(k + 2) % 3] = 1.0;
                    (e[0], e[1])
                }
                None => {
                    let e1 = crate::square_to(a);
                    (e1, crate::cross(a, e1))
                }
            };
            best = Some((Slab { a, e1, e2, axis, lo, hi, tol }, with));
        }
    }
    best
}

/// What the solid looks like along the walls: the outline of its face on the upper plane.
fn view(m: &Mesh, s: &Slab) -> Option<Shape2D> {
    let mut edges: HashMap<(u32, u32), ()> = HashMap::new();
    for t in &m.tris {
        if normal(m, t).is_some_and(|n| crate::dot(n, s.a) > 0.5) {
            for k in 0..3 {
                edges.insert((t[k], t[(k + 1) % 3]), ());
            }
        }
    }
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut rim: Vec<(u32, u32)> = edges.keys().filter(|(a, b)| !edges.contains_key(&(*b, *a))).copied().collect();
    rim.sort_unstable();
    for (a, b) in &rim {
        next.entry(*a).or_default().push(*b);
    }
    let mut loops: Vec<Vec<P2>> = Vec::new();
    for (start, _) in &rim {
        let mut at = *start;
        let mut l: Vec<P2> = Vec::new();
        while let Some(to) = next.get_mut(&at).and_then(|v| v.pop()) {
            l.push(s.flat(m.verts[at as usize]));
            at = to;
        }
        if at != *start {
            return None;
        }
        if l.len() >= 3 {
            loops.push(l);
        }
    }
    resolve(&loops, FillRule::Positive).ok().filter(|s| !s.is_empty())
}

fn sub2(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn dot2(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len2(a: P2) -> f64 {
    dot2(a, a).sqrt()
}
fn along(a: P2, b: P2, t: f64) -> P2 {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// The nearest point of the segment a b to p, as its place along the segment, and how far it is.
fn foot(a: P2, b: P2, p: P2) -> (f64, f64) {
    let d = sub2(b, a);
    let t = (dot2(sub2(p, a), d) / dot2(d, d)).clamp(0.0, 1.0);
    (t, len2(sub2(p, along(a, b, t))))
}

/// A place on an outline: the contour, the edge that starts at this corner, and how far along.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
struct Place {
    c: usize,
    e: usize,
    t: f64,
}

/// What the disc leans on: the line of an edge, or a corner.
#[derive(Clone, Copy, Debug)]
enum Lean {
    Line(usize, usize),
    Corner(usize, usize),
}

struct Outline<'a> {
    c: &'a [Vec<P2>],
}

impl Outline<'_> {
    fn edge(&self, c: usize, e: usize) -> (P2, P2) {
        let l = &self.c[c];
        (l[e], l[(e + 1) % l.len()])
    }
    fn point(&self, p: Place) -> P2 {
        let (a, b) = self.edge(p.c, p.e);
        if p.t == 0.0 {
            a
        } else {
            along(a, b, p.t)
        }
    }
    fn nearest(&self, p: P2) -> (Place, f64) {
        let mut best = (Place { c: 0, e: 0, t: 0.0 }, f64::INFINITY);
        for c in 0..self.c.len() {
            for e in 0..self.c[c].len() {
                let (a, b) = self.edge(c, e);
                let (t, d) = foot(a, b, p);
                if d < best.1 {
                    best = (Place { c, e, t }, d);
                }
            }
        }
        best
    }
    /// Out of the solid, square to an edge.
    fn out(&self, c: usize, e: usize) -> P2 {
        let (a, b) = self.edge(c, e);
        let d = sub2(b, a);
        let l = len2(d);
        [d[1] / l, -d[0] / l]
    }
    fn inside(&self, p: P2) -> bool {
        let mut inside = false;
        for l in self.c {
            let mut a = l[l.len() - 1];
            for &b in l {
                if (a[1] > p[1]) != (b[1] > p[1]) && cross2(sub2(b, a), sub2(p, a)) * (b[1] - a[1]) > 0.0 {
                    inside = !inside;
                }
                a = b;
            }
        }
        inside
    }
    /// A place as the start of an edge when it is at its end, or a hair from a corner.
    fn tidy(&self, p: Place) -> Place {
        let (a, b) = self.edge(p.c, p.e);
        let l = len2(sub2(b, a));
        if (1.0 - p.t) * l < 1e-7 {
            Place { c: p.c, e: (p.e + 1) % self.c[p.c].len(), t: 0.0 }
        } else if p.t * l < 1e-7 {
            Place { t: 0.0, ..p }
        } else {
            p
        }
    }
    /// The corners passed on the way from one place on to another on the same contour, and a
    /// point in the middle of every edge or part of one on the way.
    fn stretch(&self, from: Place, to: Place) -> (Vec<Place>, Vec<P2>) {
        let n = self.c[from.c].len();
        let (mut corners, mut middles) = (Vec::new(), Vec::new());
        if from == to || from.c != to.c {
            return (corners, middles);
        }
        let mut at = from;
        for _ in 0..n + 2 {
            let here = self.point(at);
            if at.e == to.e && at.t <= to.t {
                if to.t > at.t {
                    middles.push(along(here, self.point(to), 0.5));
                }
                break;
            }
            let e = (at.e + 1) % n;
            let corner = self.c[from.c][e];
            middles.push(along(here, corner, 0.5));
            at = Place { c: from.c, e, t: 0.0 };
            if at == to {
                break;
            }
            corners.push(at);
        }
        (corners, middles)
    }
}

/// Where the middle of a disc of radius r is that leans on both, nearest to `near`.
fn middle(u: &Outline, one: Lean, two: Lean, r: f64, near: P2) -> Option<P2> {
    let line = |c: usize, e: usize| {
        let n = u.out(c, e);
        (n, dot2(n, u.edge(c, e).0) + r)
    };
    let best = |found: Vec<P2>| found.into_iter().min_by(|a, b| len2(sub2(*a, near)).total_cmp(&len2(sub2(*b, near))));
    match (one, two) {
        (Lean::Line(c, e), Lean::Line(d, f)) => {
            let ((n, p), (m, q)) = (line(c, e), line(d, f));
            let det = cross2(n, m);
            (det.abs() > 1e-12).then(|| [(p * m[1] - q * n[1]) / det, (q * n[0] - p * m[0]) / det])
        }
        (Lean::Line(c, e), Lean::Corner(d, f)) | (Lean::Corner(d, f), Lean::Line(c, e)) => {
            let (n, p) = line(c, e);
            let v = u.c[d][f];
            // on the line, r from the corner
            let h = p - dot2(n, v);
            let w = r * r - h * h;
            if w < 0.0 {
                return None;
            }
            let base = [v[0] + n[0] * h, v[1] + n[1] * h];
            let t = [-n[1] * w.sqrt(), n[0] * w.sqrt()];
            best(vec![[base[0] + t[0], base[1] + t[1]], [base[0] - t[0], base[1] - t[1]]])
        }
        (Lean::Corner(c, e), Lean::Corner(d, f)) => {
            let (v, w) = (u.c[c][e], u.c[d][f]);
            let half = len2(sub2(w, v)) / 2.0;
            if half < 1e-12 || half > r {
                return None;
            }
            let mid = along(v, w, 0.5);
            let k = (r * r - half * half).sqrt() / (2.0 * half);
            let t = [-(w[1] - v[1]) * k, (w[0] - v[0]) * k];
            best(vec![[mid[0] + t[0], mid[1] + t[1]], [mid[0] - t[0], mid[1] - t[1]]])
        }
    }
}

/// One place where the disc touches twice: it comes along `from` and goes on along `to`.
struct Kink {
    middle: P2,
    from: Place,
    to: Place,
}

fn kinks(u: &Outline, grown: &Shape2D, r: f64, slack: f64) -> Option<Vec<Kink>> {
    let lean = |p: P2| -> Option<Lean> {
        let (at, d) = u.nearest(p);
        if (d - r).abs() > slack {
            return None;
        }
        let (a, b) = u.edge(at.c, at.e);
        let l = len2(sub2(b, a));
        Some(if at.t * l < 1e-9 {
            Lean::Corner(at.c, at.e)
        } else if (1.0 - at.t) * l < 1e-9 {
            Lean::Corner(at.c, (at.e + 1) % u.c[at.c].len())
        } else {
            Lean::Line(at.c, at.e)
        })
    };
    let touch = |l: Lean, m: P2| -> Option<Place> {
        match l {
            Lean::Corner(c, e) => Some(Place { c, e, t: 0.0 }),
            Lean::Line(c, e) => {
                let n = u.out(c, e);
                let f = [m[0] - r * n[0], m[1] - r * n[1]];
                let (a, b) = u.edge(c, e);
                let d = sub2(b, a);
                let t = dot2(sub2(f, a), d) / dot2(d, d);
                if (-1e-9..=1.0 + 1e-9).contains(&t) {
                    return Some(u.tidy(Place { c, e, t: t.clamp(0.0, 1.0) }));
                }
                // on an edge further along the same line
                let (at, d) = u.nearest(f);
                (d < 1e-7).then(|| u.tidy(at))
            }
        }
    };
    let mut out = Vec::new();
    for l in grown.contours() {
        let n = l.len();
        for i in 0..n {
            let (before, here, after) = (l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
            let (d, e) = (sub2(here, before), sub2(after, here));
            if cross2(d, e) >= -1e-7 * len2(d) * len2(e) {
                continue;
            }
            let (one, two) = (lean(along(before, here, 0.5))?, lean(along(here, after, 0.5))?);
            let m = middle(u, one, two, r, here)?;
            if len2(sub2(m, here)) > 0.05 * r {
                return None;
            }
            let (from, to) = (touch(one, m)?, touch(two, m)?);
            if len2(sub2(u.point(from), u.point(to))) > 1e-7 {
                out.push(Kink { middle: m, from, to });
            }
        }
    }
    Some(out)
}

/// A way from one place on the outline over open room to another, with the solid on its left:
/// an arc of the disc, or what is left of two that cross.
struct Bridge {
    from: Place,
    to: Place,
    /// The points between its two ends.
    over: Vec<P2>,
}

fn bits(p: P2) -> [u64; 2] {
    [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits()]
}

/// The outline of the solids with the fillings between them, seen along the walls.
fn rounded(views: &[Shape2D], r: f64, tess: &Tess) -> Option<Shape2D> {
    let all: Vec<&Shape2D> = views.iter().collect();
    let joined = union_all(&all).ok()?;
    let u = Outline { c: joined.contours() };
    let fine = Tess { fe: tess.fe / 4.0, fn_: tess.fn_.map(|n| n.saturating_mul(4)) };
    let grown = offset(&joined, r, Join::Round, &fine).ok()?;
    let step = std::f64::consts::TAU / fine.segments(r) as f64;
    let kinks = kinks(&u, &grown, r, 1e-6 + 2.0 * r * (1.0 - (step / 2.0).cos()))?;

    // along every contour: where an arc ends (the disc goes on from there) and where one begins
    let mut marks: Vec<(Place, u8, usize)> = Vec::with_capacity(2 * kinks.len());
    for (i, k) in kinks.iter().enumerate() {
        marks.push((k.to, 0, i));
        marks.push((k.from, 1, i));
    }
    marks.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // behind the end of an arc lies a stretch of the outline that the disc never touches, back
    // to where another arc, or the same, began
    let mut back = vec![usize::MAX; kinks.len()];
    for c in 0..u.c.len() {
        let list: Vec<usize> = (0..marks.len()).filter(|m| marks[*m].0.c == c).collect();
        for (j, m) in list.iter().enumerate() {
            if marks[*m].1 == 0 {
                let before = marks[list[(j + list.len() - 1) % list.len()]];
                if before.1 != 1 {
                    return None;
                }
                back[marks[*m].2] = before.2;
            }
        }
    }
    if back.contains(&usize::MAX) {
        return None;
    }
    // a filling is kept when no single solid has all of the outline behind it
    let owners = |p: P2| -> Vec<bool> {
        views.iter().map(|v| v.contours().iter().any(|l| (0..l.len()).any(|e| foot(l[e], l[(e + 1) % l.len()], p).1 < 1e-7))).collect()
    };
    let shared = |points: &[P2]| -> bool {
        let mut one = vec![true; views.len()];
        for p in points {
            for (o, has) in one.iter_mut().zip(owners(*p)) {
                *o &= has;
            }
        }
        !one.contains(&true)
    };
    let arc = |k: &Kink| -> Option<Vec<P2>> {
        let (a, b) = (u.point(k.from), u.point(k.to));
        let angle = |p: P2| (p[1] - k.middle[1]).atan2(p[0] - k.middle[0]);
        let sweep = (angle(a) - angle(b)).rem_euclid(std::f64::consts::TAU);
        if sweep > std::f64::consts::PI + 1e-6 {
            return None;
        }
        let n = tess.arc_segments(r, sweep.to_degrees());
        Some((1..n).map(|s| angle(a) - sweep * s as f64 / n as f64).map(|t| [k.middle[0] + r * t.cos(), k.middle[1] + r * t.sin()]).collect())
    };

    // Every ring of arcs and the stretches behind them bounds what the disc cannot reach there.
    // Two arcs of a ring may cross, where the gap is only a little narrower than the disc: what
    // is left are pieces, each on one side of the gap.
    let mut bridges: Vec<Bridge> = Vec::new();
    let mut seen = vec![false; kinks.len()];
    for start in 0..kinks.len() {
        if seen[start] {
            continue;
        }
        // the ring as an outline of its own, the filling on its left: each point, the place on
        // the outline of the solids if it is one, and whether the edge that leaves it lies on that
        let mut ring: Vec<(P2, Option<Place>, bool)> = Vec::new();
        let mut i = start;
        loop {
            seen[i] = true;
            let k = &kinks[i];
            ring.push((u.point(k.from), Some(k.from), false));
            ring.extend(arc(k)?.into_iter().map(|p| (p, None, false)));
            let behind = u.stretch(kinks[back[i]].from, k.to).0;
            let lies = kinks[back[i]].from != k.to;
            ring.push((u.point(k.to), Some(k.to), lies));
            ring.extend(behind.iter().rev().map(|p| (u.point(*p), Some(*p), true)));
            i = back[i];
            if i == start {
                break;
            }
            if seen[i] {
                return None;
            }
        }
        let n = ring.len();
        let mut index: HashMap<[u64; 2], Vec<usize>> = HashMap::new();
        for (i, p) in ring.iter().enumerate() {
            index.entry(bits(p.0)).or_default().push(i);
        }
        let points: Vec<P2> = ring.iter().map(|p| p.0).collect();
        let pieces = match Shape2D::new(vec![points.clone()]) {
            Ok(s) => s,
            Err(_) => resolve(&[points], FillRule::Positive).ok()?,
        };
        for piece in pieces.contours() {
            let m = piece.len();
            // the edge of the ring that this edge of the piece is, when it lies on the outline
            let lying = |j: usize| -> Option<(usize, usize)> {
                let (a, b) = (index.get(&bits(piece[j]))?, index.get(&bits(piece[(j + 1) % m]))?);
                a.iter().find(|a| ring[**a].2 && b.contains(&((**a + 1) % n))).map(|a| (*a, (*a + 1) % n))
            };
            let on: Vec<Option<(usize, usize)>> = (0..m).map(lying).collect();
            let middles: Vec<P2> = (0..m).filter(|j| on[*j].is_some()).map(|j| along(piece[j], piece[(j + 1) % m], 0.5)).collect();
            if middles.is_empty() || !shared(&middles) {
                continue;
            }
            let mut own: Vec<Bridge> = Vec::new();
            for j in 0..m {
                // an arc leaves the outline where the edge before lay on it and this one does not
                let Some((_, at)) = on[(j + m - 1) % m] else { continue };
                if on[j].is_some() {
                    continue;
                }
                let mut over = Vec::new();
                let mut e = j;
                while on[(e + 1) % m].is_none() {
                    e = (e + 1) % m;
                    over.push(piece[e]);
                    if over.len() > m {
                        return None;
                    }
                }
                let (to, _) = on[(e + 1) % m]?;
                own.push(Bridge { from: ring[at].1?, to: ring[to].1?, over });
            }
            // Two arcs back to back with little between them: a web across a gap that is only
            // just too narrow for the disc. Thinner than half r it is left out, and the gap stays open.
            let line = |b: &Bridge| -> Vec<P2> { std::iter::once(u.point(b.from)).chain(b.over.iter().copied()).chain(std::iter::once(u.point(b.to))).collect() };
            let lines: Vec<Vec<P2>> = own.iter().map(line).collect();
            let apart = |a: &[P2], b: &[P2]| a.iter().flat_map(|p| b.windows(2).map(|w| foot(w[0], w[1], *p).1)).fold(f64::INFINITY, f64::min);
            let web = (0..lines.len()).flat_map(|i| (0..lines.len()).filter(move |j| *j != i).map(move |j| (i, j))).map(|(i, j)| apart(&lines[i][1..lines[i].len() - 1], &lines[j])).fold(f64::INFINITY, f64::min);
            if web >= 0.5 * r {
                bridges.extend(own);
            }
        }
    }

    // what is left of the outline, and the bridges
    let mut marks: Vec<(Place, u8, usize)> = Vec::with_capacity(2 * bridges.len());
    for (i, b) in bridges.iter().enumerate() {
        marks.push((b.to, 0, i));
        marks.push((b.from, 1, i));
    }
    marks.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mut contours: Vec<Vec<P2>> = Vec::new();
    // from the end of every bridge the outline runs on to where the next one begins
    let mut onward = vec![usize::MAX; bridges.len()];
    for c in 0..u.c.len() {
        let list: Vec<usize> = (0..marks.len()).filter(|m| marks[*m].0.c == c).collect();
        if list.is_empty() {
            let l = &u.c[c];
            // no disc ever touches it: a pocket closed all round. Filled when it lies between solids.
            let size = |e: &usize| len2(sub2(u.edge(c, *e).1, u.edge(c, *e).0));
            let e = (0..l.len()).max_by(|a, b| size(a).total_cmp(&size(b))).unwrap();
            let (a, b) = u.edge(c, e);
            let n = u.out(c, e);
            let m = along(a, b, 0.5);
            let at = [m[0] + r * n[0], m[1] + r * n[1]];
            let reached = !u.inside(at) && u.nearest(at).1 > r - 1e-6;
            let mids: Vec<P2> = (0..l.len()).map(|e| along(u.edge(c, e).0, u.edge(c, e).1, 0.5)).collect();
            if reached || !shared(&mids) {
                contours.push(l.clone());
            }
            continue;
        }
        for (j, m) in list.iter().enumerate() {
            if marks[*m].1 == 0 {
                let then = marks[list[(j + 1) % list.len()]];
                if then.1 != 1 {
                    return None;
                }
                onward[marks[*m].2] = then.2;
            }
        }
    }
    let mut done = vec![false; bridges.len()];
    let given: HashMap<[u64; 2], ()> = u.c.iter().flatten().map(|p| (bits(*p), ())).collect();
    // corners of the outline closer than this to the end of an arc go, when that moves nothing
    let short = 0.2 * r * step.min(0.5);
    for start in 0..bridges.len() {
        if done[start] {
            continue;
        }
        let mut l: Vec<P2> = Vec::new();
        let mut i = start;
        loop {
            done[i] = true;
            let k = &bridges[i];
            let b = u.point(k.to);
            l.push(u.point(k.from));
            l.extend(k.over.iter().copied());
            l.push(b);
            let next = onward[i];
            if next == usize::MAX {
                return None;
            }
            let end = u.point(bridges[next].from);
            let mut corners: Vec<P2> = u.stretch(k.to, bridges[next].from).0.iter().map(|p| u.point(*p)).collect();
            let off = |v: P2, a: P2, b: P2| (cross2(sub2(b, a), sub2(v, a)) / len2(sub2(b, a)).max(1e-300)).abs();
            if corners.first().is_some_and(|v| len2(sub2(*v, b)) < short && off(*v, b, *corners.get(1).unwrap_or(&end)) < 0.1 * tess.fe) {
                corners.remove(0);
            }
            if corners.last().is_some_and(|v| len2(sub2(*v, end)) < short && off(*v, end, if corners.len() > 1 { corners[corners.len() - 2] } else { b }) < 0.1 * tess.fe) {
                corners.pop();
            }
            l.extend(corners);
            i = next;
            if i == start {
                break;
            }
            if done[i] {
                return None;
            }
        }
        // two arcs that end a hair apart, or an arc that ends a hair from a corner: one point
        let mut i = 0;
        while i < l.len() && l.len() > 3 {
            let j = (i + 1) % l.len();
            let (given_i, given_j) = (given.contains_key(&bits(l[i])), given.contains_key(&bits(l[j])));
            if len2(sub2(l[j], l[i])) >= short || (given_i && given_j) {
                i += 1;
            } else if given_i {
                l.remove(j);
            } else if given_j {
                l.remove(i);
            } else {
                l[i] = along(l[i], l[j], 0.5);
                l.remove(j);
            }
        }
        contours.push(l);
    }
    let shape = Shape2D::new(contours).ok()?;
    (shape.area() >= joined.area() - 1e-9 * joined.area().abs()).then_some(shape)
}

/// `blend()` of the solids that stand between the same two planes, with all their other faces
/// square to those: their whole blend as one solid, exact, and which of `solids` it is made of
/// (the largest such set, two at least). `None` when there are none, or when their view along
/// the walls is too tangled to round this way; the rounding is then found in space.
pub fn blend_prisms(solids: &[&Mesh], r: f64, fe: f64, segments: Option<u32>, src: u32) -> Option<(Mesh, Vec<usize>)> {
    let full: Vec<usize> = (0..solids.len()).filter(|i| !solids[*i].is_empty()).collect();
    let some: Vec<&Mesh> = full.iter().map(|i| solids[*i]).collect();
    if some.len() < 2 || !(r > 0.0) {
        return None;
    }
    let (s, with) = slab(&some)?;
    let views: Option<Vec<Shape2D>> = with.iter().map(|i| view(some[*i], &s)).collect();
    let tess = Tess::new(fe, segments).ok()?;
    let shape = rounded(&views?, r, &tess)?;
    let h = s.hi - s.lo;
    let mut m = linear_extrude(&shape, &LinearExtrudeParams::new(h), &tess, src).ok()?;
    for v in &mut m.verts {
        let w = if v[2] <= 0.5 * s.tol { s.lo } else if v[2] >= h - 0.5 * s.tol { s.hi } else { s.lo + v[2] };
        *v = s.solid([v[0], v[1]], w);
    }
    m.validate().ok()?;
    Some((m, with.iter().map(|i| full[*i]).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(lo: V3, hi: V3) -> Mesh {
        let v = |i: usize| [[lo[0], hi[0]][i & 1], [lo[1], hi[1]][i >> 1 & 1], [lo[2], hi[2]][i >> 2]];
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Mesh { verts: (0..8).map(v).collect(), src: vec![0; tris.len()], tris }
    }

    #[test]
    fn two_flush_plates_get_an_exact_corner_and_keep_their_flat_sides() {
        let (a, b) = (block([0.0, -8.0, 0.0], [40.0, 8.0, 4.0]), block([0.0, -8.0, 0.0], [4.0, 8.0, 30.0]));
        let m = blend_prisms(&[&a, &b], 4.0, 0.02, None, 3).unwrap().0;
        // the two plates and a square corner less a quarter of a disc, 16 deep
        let want = (40.0 * 4.0 + 26.0 * 4.0 + (1.0 - std::f64::consts::FRAC_PI_4) * 16.0) * 16.0;
        // the chords of the arc lie on the open side: up to fe more
        assert!(m.volume() >= want && m.volume() - want < 0.1 * 16.0, "{} {want}", m.volume());
        // nothing but the two planes and the walls between them, and the planes on the numbers given
        assert!(m.verts.iter().all(|v| v[1] == -8.0 || v[1] == 8.0), "a point off the two sides");
        // the corners of the plates are still there, bit for bit
        for c in [[40.0, 4.0], [0.0, 30.0], [4.0, 30.0], [0.0, 0.0], [40.0, 0.0]] {
            assert!(m.verts.iter().any(|v| v[0] == c[0] && v[2] == c[1]), "{c:?}");
        }
        // the arc ends on the faces, 4 from the corner
        assert!(m.verts.iter().any(|v| (v[0] - 8.0).abs() < 1e-12 && (v[2] - 4.0).abs() < 1e-12));
        assert!(m.verts.iter().any(|v| (v[0] - 4.0).abs() < 1e-12 && (v[2] - 8.0).abs() < 1e-12));
        let shortest = m.tris.iter().flat_map(|t| (0..3).map(|k| crate::len(crate::sub(m.verts[t[k] as usize], m.verts[t[(k + 1) % 3] as usize])))).fold(f64::INFINITY, f64::min);
        assert!(shortest > 0.3, "{shortest}");
    }

    #[test]
    fn a_corner_of_one_solid_stays_sharp_and_its_hole_open() {
        // an L in one piece, with a hole smaller than the ball, and a bar on top of it
        let l = {
            let shape = Shape2D::new(vec![
                vec![[0.0, 0.0], [40.0, 0.0], [40.0, 6.0], [6.0, 6.0], [6.0, 30.0], [0.0, 30.0]],
                vec![[20.0, 2.0], [22.0, 2.0], [22.0, 4.0], [20.0, 4.0]],
            ])
            .unwrap();
            linear_extrude(&shape, &LinearExtrudeParams::new(10.0), &Tess::default(), 0).unwrap()
        };
        let bar = block([30.0, 6.0, 0.0], [34.0, 20.0, 10.0]);
        let m = blend_prisms(&[&l, &bar], 3.0, 0.02, None, 0).unwrap().0;
        let corner = (1.0 - std::f64::consts::FRAC_PI_4) * 9.0;
        let want = (40.0 * 6.0 + 24.0 * 6.0 - 4.0 + 14.0 * 4.0 + 2.0 * corner) * 10.0;
        assert!(m.volume() >= want && m.volume() - want < 1.5, "{} {want}", m.volume());
        assert!(m.verts.iter().any(|v| v[0] == 6.0 && v[1] == 6.0), "the corner of the L is gone");
    }

    #[test]
    fn of_solids_that_are_not_all_flush_the_flush_ones_are_joined() {
        // two plates of one width and a taller bar: the plates are joined exactly, the bar is left
        let (a, b) = (block([0.0, -8.0, 0.0], [40.0, 8.0, 4.0]), block([0.0, -8.0, 0.0], [4.0, 8.0, 30.0]));
        let bar = block([20.0, -8.0, 0.0], [24.0, 12.0, 20.0]);
        let (m, with) = blend_prisms(&[&a, &bar, &b], 4.0, 0.02, None, 0).unwrap();
        assert_eq!(with, vec![0, 2]);
        assert!(m.verts.iter().all(|v| v[1] == -8.0 || v[1] == 8.0));
    }

    #[test]
    fn a_web_across_a_gap_that_is_only_just_too_narrow_is_left_out() {
        // a bar 7.5 under a round boss, ball of 4: the two arcs cross and leave a cusp on each
        // side, or nearly meet and leave a thin web. Neither is drawn: the gap stays open.
        let bar = block([0.0, 0.0, 0.0], [60.0, 10.0, 5.0]);
        let plate = block([0.0, 0.0, 0.0], [4.0, 10.0, 40.0]);
        let boss = {
            let c = reopenscad_shapes::circle(6.0, &Tess::default()).unwrap().translated([30.0, 5.0 + 7.5 + 6.0]).unwrap();
            let m = linear_extrude(&c, &LinearExtrudeParams::new(10.0), &Tess::default(), 0).unwrap();
            // drawn in x, z and standing along y
            Mesh { verts: m.verts.iter().map(|v| [v[0], 10.0 - v[2], v[1]]).collect(), ..m }
        };
        let arm = block([4.0 - 1.0, 0.0, 16.0], [30.0, 10.0, 21.0]);
        for gap in [7.5, 7.0] {
            let boss = Mesh { verts: boss.verts.iter().map(|v| [v[0], v[1], v[2] + gap - 7.5]).collect(), ..boss.clone() };
            let arm = Mesh { verts: arm.verts.iter().map(|v| [v[0], v[1], v[2] + gap - 7.5]).collect(), ..arm.clone() };
            let (m, with) = blend_prisms(&[&bar, &plate, &boss, &arm], 4.0, 0.02, None, 0).unwrap();
            assert_eq!(with.len(), 4);
            // nothing under the boss but the bar
            assert!(!m.verts.iter().any(|v| v[0] > 27.0 && v[0] < 33.0 && v[2] > 5.0 + 1e-9 && v[2] < 5.0 + gap - 1e-9), "gap {gap}");
        }
    }

    #[test]
    fn solids_that_are_not_flush_are_left_to_the_grid() {
        let (a, b) = (block([0.0, -8.0, 0.0], [40.0, 8.0, 4.0]), block([0.0, -7.0, 0.0], [4.0, 8.0, 30.0]));
        assert!(blend_prisms(&[&a, &b], 4.0, 0.02, None, 0).is_none());
        assert!(blend_prisms(&[&a], 4.0, 0.02, None, 0).is_none());
    }

    #[test]
    fn a_gap_narrower_than_the_ball_is_filled_flat() {
        // two bars 3 apart on a plate, ball of 4: the slot between them closes, with one arc at its mouth
        let plate = block([0.0, 0.0, 0.0], [40.0, 10.0, 4.0]);
        let (a, b) = (block([10.0, 0.0, 2.0], [14.0, 10.0, 20.0]), block([17.0, 0.0, 2.0], [21.0, 10.0, 20.0]));
        let m = blend_prisms(&[&plate, &a, &b], 4.0, 0.02, None, 0).unwrap().0;
        // the arc over the mouth leans on the two inner top corners: its lowest point
        let dip = 20.0 + (16.0f64 - 2.25).sqrt() - 4.0;
        let low = m.verts.iter().filter(|v| v[0] > 14.5 && v[0] < 16.5).map(|v| v[2]).fold(f64::INFINITY, f64::min);
        assert!((low - dip).abs() < 0.03, "{low} {dip}");
    }
}
