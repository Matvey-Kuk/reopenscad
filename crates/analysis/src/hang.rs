//! Which overhanging faces a printer manages without supports: bridges, the roofs of small
//! holes and arches, and specks smaller than one printed line.
//!
//! Nothing here changes a shape. It only decides which of the faces that lean more than the
//! limit are left out of the count, and says how many.
//!
//! The faces that lean too far are grouped into patches by shared edges (whatever statement
//! made them). At each edge where a patch ends, the face beyond it either goes down or stays
//! level (the patch is held there: there is material under the edge) or goes up (the patch
//! ends in the air there). A patch is managed when every point of it can be crossed by a
//! straight line that is short enough and starts and ends on a held edge:
//!
//! - a level ceiling: a bridge, lines up to `bridge` mm;
//! - anything else (the roof of a round hole, an arch, a dome): lines up to `hole * cos(angle)`
//!   mm, which is how wide the part of a round hole of that diameter is that leans too far.
//!
//! The material that holds an edge must itself stand on something: straight below it the solid
//! must end on the bed, on a face that prints, or on a patch that is itself managed. A shelf
//! that sticks out of a wall ends in the air on three sides, so no direction serves: it is no
//! bridge.
//!
//! A speck is a patch no wider than one printed line that is held on at least one edge: a
//! line laid over it still rests on the layer below. One that hangs free is always counted.

use crate::surface::BED_TOLERANCE;
use crate::v::*;
use reopenscad_geom::Mesh;

/// Bridges up to this length are printed without supports, mm. The figure most guides give for
/// a 0.4 mm nozzle: Hydra Research's FFF design rules ("bridging < 10 mm"); Hubs has 5 mm as
/// the length below which a bridge shows no sag at all.
pub const BRIDGE: f64 = 10.0;
/// Round holes with a level axis up to this diameter are printed without supports, mm
/// (Stratasys / GrabCAD FDM design guide: no support in horizontal holes under 5 mm).
pub const HOLE: f64 = 5.0;
/// The width of one printed line, mm: a 0.4 mm nozzle.
pub const LINE: f64 = 0.4;

/// What counts as needing supports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// A face may lean this far from vertical, degrees.
    pub angle: f64,
    /// The longest bridge, mm; 0 counts every level ceiling.
    pub bridge: f64,
    /// The largest round hole whose roof is not counted, mm; 0 counts every roof.
    pub hole: f64,
    /// A held patch no wider than this is a speck, mm; 0 counts every speck.
    pub line: f64,
}

impl Limits {
    /// The usual limits for a 0.4 mm nozzle, with this angle.
    pub fn new(angle: f64) -> Limits {
        Limits { angle, bridge: BRIDGE, hole: HOLE, line: LINE }
    }

    /// Every face that leans too far counts.
    pub fn strict(angle: f64) -> Limits {
        Limits { angle, bridge: 0.0, hole: 0.0, line: 0.0 }
    }

    /// How wide the roof of the largest hole is: the part of it that leans too far.
    pub fn roof(&self) -> f64 {
        self.hole * self.angle.to_radians().cos()
    }
}

/// What was left out of the count, and why.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Excused {
    /// Level ceilings held at both ends.
    pub bridges: usize,
    pub bridge_area: f64,
    /// The longest of them, mm.
    pub longest_bridge: f64,
    /// Roofs of holes and arches.
    pub holes: usize,
    pub hole_area: f64,
    /// The widest of them, as the diameter of the round hole with such a roof, mm.
    pub widest_hole: f64,
    /// Patches smaller than one printed line.
    pub specks: usize,
    pub speck_area: f64,
}

impl Excused {
    pub fn area(&self) -> f64 {
        self.bridge_area + self.hole_area + self.speck_area
    }
    pub fn count(&self) -> usize {
        self.bridges + self.holes + self.specks
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bridge,
    Roof,
    Speck,
}

/// An edge where a patch ends, as its triangle runs it.
struct Rim {
    p: V3,
    q: V3,
    /// The face beyond it; `u32::MAX` where the mesh has none (or more than one).
    beyond: u32,
    held: bool,
    on_bed: bool,
}

const NONE: u32 = u32::MAX;

/// For every triangle: is it left out of the count. `leans[i]` says that triangle `i` leans
/// too far and is not on the bed.
pub(crate) fn excuse(mesh: &Mesh, leans: &[bool], areas: &[f64], bed: f64, lim: &Limits) -> (Vec<bool>, Excused) {
    let n = mesh.tris.len();
    let mut out = vec![false; n];
    let mut told = Excused::default();
    if !(lim.bridge > 0.0 || lim.hole > 0.0 || lim.line > 0.0) || !leans.iter().any(|l| *l) {
        return (out, told);
    }
    // the face across each edge, where exactly two share it
    let mut sides: Vec<(u32, u32, u32, u8)> = Vec::with_capacity(3 * n);
    for (i, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            sides.push((a.min(b), a.max(b), i as u32, k as u8));
        }
    }
    sides.sort_unstable();
    let mut beyond = vec![[NONE; 3]; n];
    let mut k = 0;
    while k < sides.len() {
        let mut e = k;
        while e < sides.len() && (sides[e].0, sides[e].1) == (sides[k].0, sides[k].1) {
            e += 1;
        }
        if e - k == 2 {
            beyond[sides[k].2 as usize][sides[k].3 as usize] = sides[k + 1].2;
            beyond[sides[k + 1].2 as usize][sides[k + 1].3 as usize] = sides[k].2;
        }
        k = e;
    }
    drop(sides);
    // patches: faces that lean too far and share an edge
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for i in 0..n {
        if !leans[i] {
            continue;
        }
        for k in 0..3 {
            let j = beyond[i][k];
            if j != NONE && leans[j as usize] {
                let (a, b) = (find(&mut parent, i as u32), find(&mut parent, j));
                if a != b {
                    parent[a.max(b) as usize] = a.min(b);
                }
            }
        }
    }
    let mut order: Vec<(u32, u32)> = (0..n).filter(|i| leans[*i]).map(|i| (find(&mut parent, i as u32), i as u32)).collect();
    order.sort_unstable();
    let (lo, hi) = mesh.bounds().unwrap_or(([0.0; 3], [0.0; 3]));
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(1.0, f64::max);
    let eps = 1e-9 * size;
    // each patch: what it could be, and the edges that hold it
    struct Patch {
        root: u32,
        kind: Option<Kind>,
        span: f64,
        area: f64,
        rims: Vec<Rim>,
    }
    let mut patches: Vec<Patch> = Vec::new();
    let mut k = 0;
    while k < order.len() {
        let mut e = k;
        while e < order.len() && order[e].0 == order[k].0 {
            e += 1;
        }
        let tris = &order[k..e];
        let mut rims: Vec<Rim> = Vec::new();
        let (mut area, mut level) = (0.0, true);
        let (mut zlo, mut zhi) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut blo, mut bhi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for (_, i) in tris {
            let i = *i as usize;
            let t = mesh.tri(i);
            area += areas[i];
            let nr = tri_normal(&t);
            level &= -nr[2] >= (1.0 - 1e-9) * norm(nr);
            for p in &t {
                zlo = zlo.min(p[2]);
                zhi = zhi.max(p[2]);
                for a in 0..2 {
                    blo[a] = blo[a].min(p[a]);
                    bhi[a] = bhi[a].max(p[a]);
                }
            }
            for s in 0..3 {
                let j = beyond[i][s];
                if j != NONE && leans[j as usize] {
                    continue;
                }
                let (p, q) = (t[s], t[(s + 1) % 3]);
                let on_bed = p[2] <= bed + BED_TOLERANCE && q[2] <= bed + BED_TOLERANCE;
                let held = on_bed || (j != NONE && !rises(mesh, j as usize, mesh.tris[i][s], mesh.tris[i][(s + 1) % 3]));
                rims.push(Rim { p, q, beyond: j, held, on_bed });
            }
        }
        level &= zhi - zlo <= 1e-6 * size.max(1.0);
        let limit = if level { lim.bridge } else { lim.roof() };
        let mut kind = None;
        let mut found = 0.0;
        if limit > 0.0 && rims.iter().any(|r| r.held) {
            // the largest faces first: a patch too wide is mostly found out by one of them
            let mut big: Vec<usize> = tris.iter().map(|t| t.1 as usize).collect();
            if big.len() > 16 {
                big.select_nth_unstable_by(15, |a, b| areas[*b].total_cmp(&areas[*a]));
                big.truncate(16);
            }
            let mut points = Vec::new();
            for i in &big {
                let t = mesh.tri(*i);
                points.push([(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0]);
            }
            if span(&rims, &points, eps, limit).is_some() {
                points.clear();
                for (_, i) in tris {
                    places(&mesh.tri(*i as usize), limit / 2.0, &mut points);
                }
                if let Some(s) = span(&rims, &points, eps, limit) {
                    kind = Some(if level { Kind::Bridge } else { Kind::Roof });
                    found = s;
                }
            }
        }
        if kind.is_none() && lim.line > 0.0 && rims.iter().any(|r| r.held) && (bhi[0] - blo[0]).hypot(bhi[1] - blo[1]) <= lim.line {
            kind = Some(Kind::Speck);
        }
        patches.push(Patch { root: order[k].0, kind, span: found, area, rims });
        k = e;
    }
    // what holds an edge must itself stand: straight below it the solid ends on the bed, on a
    // face that prints, or on a patch that is managed too
    if patches.iter().any(|p| p.kind.is_some()) {
        let below = Below::new(mesh, lo, hi);
        // (patch, the patch its holder stands on, or NONE for nothing found)
        let mut stands: Vec<(usize, u32)> = Vec::new();
        let slot_of = |root: u32| patches.binary_search_by(|p| p.root.cmp(&root)).ok();
        for (pi, p) in patches.iter().enumerate() {
            if p.kind.is_none() {
                continue;
            }
            for r in p.rims.iter().filter(|r| r.held && !r.on_bed) {
                let Some(start) = under(mesh, r) else {
                    stands.push((pi, NONE));
                    continue;
                };
                match below.first(mesh, start) {
                    None => stands.push((pi, NONE)),
                    Some(h) if leans[h as usize] => {
                        let root = find(&mut parent, h);
                        if root != p.root {
                            stands.push((pi, root));
                        }
                    }
                    Some(_) => {}
                }
            }
        }
        let mut ok: Vec<bool> = patches.iter().map(|p| p.kind.is_some()).collect();
        loop {
            let mut changed = false;
            for (pi, on) in &stands {
                if ok[*pi] && (*on == NONE || !slot_of(*on).is_some_and(|s| ok[s])) {
                    ok[*pi] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (p, ok) in patches.iter_mut().zip(&ok) {
            if !ok {
                p.kind = None;
            }
        }
    }
    let cos = lim.angle.to_radians().cos().max(1e-9);
    for p in &patches {
        match p.kind {
            None => {}
            Some(Kind::Bridge) => {
                told.bridges += 1;
                told.bridge_area += p.area;
                told.longest_bridge = told.longest_bridge.max(p.span);
            }
            Some(Kind::Roof) => {
                told.holes += 1;
                told.hole_area += p.area;
                told.widest_hole = told.widest_hole.max(p.span / cos);
            }
            Some(Kind::Speck) => {
                told.specks += 1;
                told.speck_area += p.area;
            }
        }
    }
    for (root, i) in &order {
        if patches.binary_search_by(|p| p.root.cmp(root)).ok().is_some_and(|s| patches[s].kind.is_some()) {
            out[*i as usize] = true;
        }
    }
    (out, told)
}

/// Does face `j` go up from its edge `a`-`b`: then nothing lies under that edge.
fn rises(mesh: &Mesh, j: usize, a: u32, b: u32) -> bool {
    let t = mesh.tris[j];
    let Some(far) = t.iter().find(|v| **v != a && **v != b) else { return true };
    let (p, q, f) = (mesh.verts[a as usize], mesh.verts[b as usize], mesh.verts[*far as usize]);
    let e = sub(q, p);
    let ee = dot(e, e);
    if !(ee > 0.0) {
        return true;
    }
    let w = sub(sub(f, p), scale(e, dot(sub(f, p), e) / ee));
    let l = norm(w);
    !(l > 0.0) || w[2] > 1e-7 * l
}

/// A point inside the solid that holds an edge: just behind the face beyond it.
fn under(mesh: &Mesh, r: &Rim) -> Option<V3> {
    if r.beyond == NONE {
        return None;
    }
    let t = mesh.tri(r.beyond as usize);
    let nr = tri_normal(&t);
    let l = norm(nr);
    if !(l > 0.0) {
        return None;
    }
    let nr = scale(nr, 1.0 / l);
    // into the face, away from the edge
    let c = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
    let e = unit(sub(r.q, r.p));
    let m = mid(r.p, r.q);
    let w = sub(sub(c, m), scale(e, dot(sub(c, m), e)));
    let lw = norm(w);
    if !(lw > 0.0) {
        return None;
    }
    let step = 1e-3f64.min(lw / 2.0);
    Some(add(add(m, scale(w, step / lw)), scale(nr, -step)))
}

/// Can every point of a patch be crossed by a straight line no longer than `limit` that
/// starts and ends on a held edge? Then the longest line needed, each point taking its best
/// direction. `points` are places in the patch, seen from above. The directions tried are a fan
/// of twelve, the edges that end in the air (a line may run along such an edge, never end on
/// it) and the longest edges with their normals.
fn span(rims: &[Rim], points: &[[f64; 2]], eps: f64, limit: f64) -> Option<f64> {
    let flat = |r: &Rim| [r.q[0] - r.p[0], r.q[1] - r.p[1]];
    let len = |d: [f64; 2]| d[0].hypot(d[1]);
    let mut dirs: Vec<[f64; 2]> = Vec::new();
    let add = |d: [f64; 2], dirs: &mut Vec<[f64; 2]>| {
        let d = [d[0] / len(d), d[1] / len(d)];
        if !dirs.iter().any(|o| (o[0] * d[1] - o[1] * d[0]).abs() < 1e-9) {
            dirs.push(d);
        }
    };
    let mut free: Vec<[f64; 2]> = rims.iter().filter(|r| !r.held).map(flat).filter(|d| len(*d) > eps).collect();
    free.sort_by(|a, b| len(*b).total_cmp(&len(*a)));
    for d in free.iter().take(8) {
        add(*d, &mut dirs);
    }
    let mut long: Vec<[f64; 2]> = rims.iter().filter(|r| r.held).map(flat).filter(|d| len(*d) > eps).collect();
    long.sort_by(|a, b| len(*b).total_cmp(&len(*a)));
    for d in long.iter().take(8) {
        add(*d, &mut dirs);
        add([-d[1], d[0]], &mut dirs);
    }
    for k in 0..12 {
        let a = std::f64::consts::PI * k as f64 / 12.0;
        add([a.cos(), a.sin()], &mut dirs);
    }
    let mut need = vec![f64::INFINITY; points.len()];
    let mut order: Vec<(f64, f64, u32)> = Vec::with_capacity(points.len());
    for d in dirs {
        order.clear();
        order.extend(points.iter().enumerate().filter(|(k, _)| need[*k] > 0.0).map(|(k, p)| (p[1] * d[0] - p[0] * d[1], p[0] * d[0] + p[1] * d[1], k as u32)));
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        lines(rims, d, eps, &order, &mut need);
    }
    let worst = need.iter().copied().fold(0.0, f64::max);
    (worst <= limit * (1.0 + 1e-9) + eps).then_some(worst)
}

/// For each point (t across the lines, u along them, its number; sorted by t): the stretch of
/// the patch through it along direction `d`. Where it starts and ends on a held edge and is
/// shorter than what the point has in `need`, it is written there.
fn lines(rims: &[Rim], d: [f64; 2], eps: f64, points: &[(f64, f64, u32)], need: &mut [f64]) {
    // (t0, u0, t1, u1, turn, held): t0 < t1
    let mut es: Vec<(f64, f64, f64, f64, i32, bool)> = Vec::with_capacity(rims.len());
    let mut ts: Vec<f64> = Vec::with_capacity(2 * rims.len());
    for r in rims {
        let (t0, u0) = (r.p[1] * d[0] - r.p[0] * d[1], r.p[0] * d[0] + r.p[1] * d[1]);
        let (t1, u1) = (r.q[1] * d[0] - r.q[0] * d[1], r.q[0] * d[0] + r.q[1] * d[1]);
        if (t1 - t0).abs() <= eps {
            continue;
        }
        es.push(if t0 < t1 { (t0, u0, t1, u1, 1, r.held) } else { (t1, u1, t0, u0, -1, r.held) });
        ts.push(t0);
        ts.push(t1);
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|b, a| *b - *a <= eps);
    es.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut active, mut next, mut at_point) = (Vec::<usize>::new(), 0, 0);
    let mut xs: Vec<(f64, usize)> = Vec::new();
    for w in ts.windows(2) {
        let (a, b) = (w[0], w[1]);
        while next < es.len() && es[next].0 <= a + eps {
            active.push(next);
            next += 1;
        }
        active.retain(|k| es[*k].2 >= b - eps);
        while at_point < points.len() && points[at_point].0 < a {
            at_point += 1;
        }
        if at_point == points.len() {
            break;
        }
        if points[at_point].0 >= b {
            continue;
        }
        let cross = |k: usize, t: f64| {
            let e = es[k];
            e.1 + (e.3 - e.1) * ((t - e.0) / (e.2 - e.0))
        };
        xs.clear();
        xs.extend(active.iter().map(|k| (cross(*k, (a + b) / 2.0), *k)));
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        while at_point < points.len() && points[at_point].0 < b {
            let (t, u, k) = points[at_point];
            at_point += 1;
            let (mut wind, mut from) = (0, (0.0, false));
            for x in &xs {
                let (was, here) = (wind, cross(x.1, t));
                wind += es[x.1].4;
                if was == 0 && wind != 0 {
                    from = (here, es[x.1].5);
                } else if was != 0 && wind == 0 && u <= here {
                    if u >= from.0 && from.1 && es[x.1].5 {
                        need[k as usize] = need[k as usize].min(here - from.0);
                    }
                    break;
                }
            }
        }
    }
}

/// Places in a triangle, seen from above, close enough together that a stretch `step` wide is
/// not missed: its corners and the points of a lattice between them, each pulled a little
/// towards the middle so that none lies on an edge.
fn places(t: &[V3; 3], step: f64, out: &mut Vec<[f64; 2]>) {
    let side = |a: V3, b: V3| (b[0] - a[0]).hypot(b[1] - a[1]);
    let longest = side(t[0], t[1]).max(side(t[1], t[2])).max(side(t[2], t[0]));
    let n = ((longest / step.max(1e-12)).ceil() as usize).clamp(1, 6);
    let c = [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0];
    out.push(c);
    for i in 0..=n {
        for j in 0..=n - i {
            let (a, b, k) = (i as f64 / n as f64, j as f64 / n as f64, (n - i - j) as f64 / n as f64);
            let p = [a * t[0][0] + b * t[1][0] + k * t[2][0], a * t[0][1] + b * t[1][1] + k * t[2][1]];
            out.push([p[0] + (c[0] - p[0]) * 1e-3, p[1] + (c[1] - p[1]) * 1e-3]);
        }
    }
}

/// The faces that look down, sorted into a grid seen from above: what lies straight below a point.
struct Below {
    lo: [f64; 2],
    cell: [f64; 2],
    n: [usize; 2],
    cells: Vec<Vec<u32>>,
}

impl Below {
    fn new(mesh: &Mesh, lo: V3, hi: V3) -> Below {
        let side = ((mesh.tris.len() as f64 / 2.0).sqrt().ceil() as usize).clamp(1, 256);
        let n = [side, side];
        let cell = [((hi[0] - lo[0]) / side as f64).max(1e-12), ((hi[1] - lo[1]) / side as f64).max(1e-12)];
        let mut cells = vec![Vec::new(); side * side];
        let at = |x: f64, a: usize| (((x - lo[a]) / cell[a]).floor().max(0.0) as usize).min(n[a] - 1);
        for i in 0..mesh.tris.len() {
            let t = mesh.tri(i);
            if !(tri_normal(&t)[2] < 0.0) {
                continue;
            }
            let (x0, x1) = (at(t[0][0].min(t[1][0]).min(t[2][0]), 0), at(t[0][0].max(t[1][0]).max(t[2][0]), 0));
            let (y0, y1) = (at(t[0][1].min(t[1][1]).min(t[2][1]), 1), at(t[0][1].max(t[1][1]).max(t[2][1]), 1));
            for y in y0..=y1 {
                for x in x0..=x1 {
                    cells[x + side * y].push(i as u32);
                }
            }
        }
        Below { lo: [lo[0], lo[1]], cell, n, cells }
    }

    /// The first face that looks down straight below `p`: where the solid `p` is in ends.
    fn first(&self, mesh: &Mesh, p: V3) -> Option<u32> {
        let at = |a: usize| (((p[a] - self.lo[a]) / self.cell[a]).floor().max(0.0) as usize).min(self.n[a] - 1);
        let mut best: Option<(f64, u32)> = None;
        for i in &self.cells[at(0) + self.n[0] * at(1)] {
            let t = mesh.tri(*i as usize);
            let side = |a: V3, b: V3| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
            let (s0, s1, s2) = (side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0]));
            let sum = s0 + s1 + s2;
            if sum == 0.0 || !((s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0) || (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0)) {
                continue;
            }
            let z = (s1 * t[0][2] + s2 * t[1][2] + s0 * t[2][2]) / sum;
            if z < p[2] && best.map_or(true, |b| z > b.0) {
                best = Some((z, *i));
            }
        }
        best.map(|b| b.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rims(rings: &[(&[[f64; 2]], bool)]) -> Vec<Rim> {
        let mut out = Vec::new();
        for (p, held) in rings {
            for k in 0..p.len() {
                let (a, b) = (p[k], p[(k + 1) % p.len()]);
                out.push(Rim { p: [a[0], a[1], 0.0], q: [b[0], b[1], 0.0], beyond: NONE, held: *held, on_bed: false });
            }
        }
        out
    }

    #[test]
    fn the_line_each_point_needs() {
        // a 10 x 4 rectangle held all round: 4 across, wherever
        let r = rims(&[(&[[0.0, 0.0], [0.0, 4.0], [10.0, 4.0], [10.0, 0.0]], true)]);
        assert_eq!(span(&r, &[[5.0, 2.0], [1.0, 1.0]], 1e-9, 5.0), Some(4.0));
        assert_eq!(span(&r, &[[5.0, 2.0]], 1e-9, 3.0), None);
        // its short ends in the air: still 4, from one long side to the other
        let mut open = r;
        for k in [0, 2] {
            open[k].held = false;
        }
        assert_eq!(span(&open, &[[5.0, 2.0], [0.1, 2.0]], 1e-9, 20.0), Some(4.0));
        // its long sides in the air: lines must run along them, 10 from end to end
        let mut open = rims(&[(&[[0.0, 0.0], [0.0, 4.0], [10.0, 4.0], [10.0, 0.0]], true)]);
        for k in [1, 3] {
            open[k].held = false;
        }
        assert_eq!(span(&open, &[[5.0, 2.0], [9.0, 0.5]], 1e-9, 20.0), Some(10.0));
        // three sides in the air: a shelf, no line serves
        open[0].held = false;
        assert_eq!(span(&open, &[[5.0, 2.0]], 1e-9, 20.0), None);
        assert_eq!(span(&open, &[[9.9, 2.0]], 1e-9, 20.0), None);
        // a ring 2 wide round a hole of 20: each point is crossed the short way
        let circle = |r: f64, back: bool| -> Vec<[f64; 2]> {
            (0..64).map(|k| { let a = std::f64::consts::TAU * (if back { 64 - k } else { k }) as f64 / 64.0; [r * a.cos(), r * a.sin()] }).collect()
        };
        let (outer, inner) = (circle(12.0, true), circle(10.0, false));
        let ring = rims(&[(&outer, true), (&inner, true)]);
        let s = span(&ring, &[[11.0, 0.0], [0.0, 11.0], [-7.8, 7.8]], 1e-9, 5.0).unwrap();
        assert!(s > 1.9 && s < 2.2, "{s}");
    }
}
