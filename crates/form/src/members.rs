//! A solid described in words an engineer draws from: nodes, and the members between them with
//! their thickness and width along the way.
//!
//! The solid is cut into cells and thinned to its centre lines without breaking or closing
//! anything (only cells whose removal changes no connection go, outermost first). Where three
//! lines meet is a node. Sizes come from cuts through the real surface, square to the line.

use crate::{add, cross, dot, len, mul, square_to, sub, unit, V3};
use reopenscad_analysis::MeshIndex;
use reopenscad_geom::Mesh;
use std::collections::HashMap;

/// Where members meet or end.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub at: V3,
    /// Diameter of the largest ball inside the solid there.
    pub d: f64,
    /// The member runs into something that was given, not found: a plate, a boss.
    pub given: bool,
}

/// One place along a member.
#[derive(Clone, Debug, PartialEq)]
pub struct Station {
    pub at: V3,
    pub thick: f64,
    pub wide: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// Nodes it runs between, as indexes.
    pub from: usize,
    pub to: usize,
    pub length: f64,
    /// From end to end; straight between two of them is close enough.
    pub stations: Vec<Station>,
    /// The direction of its width.
    pub across: V3,
    /// How many members this one stands for, side by side. Its width then spans all of them.
    pub beside: usize,
}

impl Member {
    /// Clearly wider than thick: a rib or a plate.
    pub fn flat(&self) -> bool {
        let (t, w) = self.mean();
        w > 1.4 * t
    }
    /// Thickness and width, averaged along it.
    pub fn mean(&self) -> (f64, f64) {
        let (mut sum, mut all) = ((0.0, 0.0), 0.0);
        for w in self.stations.windows(2) {
            let l = len(sub(w[1].at, w[0].at)) + 1e-9;
            sum = (sum.0 + l * (w[0].thick + w[1].thick) / 2.0, sum.1 + l * (w[0].wide + w[1].wide) / 2.0);
            all += l;
        }
        (sum.0 / all, sum.1 / all)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub nodes: Vec<Node>,
    pub members: Vec<Member>,
    /// Edge of one cell, mm: nothing much smaller is seen.
    pub grid: f64,
}

/// One piece of a cut through the solid.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub at: V3,
    pub area: f64,
    pub thick: f64,
    pub wide: f64,
    /// The direction of its width.
    pub across: V3,
}

/// A place where material was taken away.
#[derive(Clone, Debug, PartialEq)]
pub struct Opening {
    pub at: V3,
    /// Diameter of the largest ball that fits there.
    pub d: f64,
    /// The axis along which one can look through it, if there is one.
    pub through: Option<usize>,
}

/// Cells of a box, x fastest.
#[derive(Clone)]
pub struct Cells {
    pub n: [usize; 3],
    pub origin: V3,
    pub h: f64,
    pub full: Vec<bool>,
}

impl Cells {
    /// The cells of a box whose middles are inside the solid, with two empty cells around.
    pub fn of(m: &MeshIndex, lo: V3, hi: V3, h: f64) -> Cells {
        let n = [0, 1, 2].map(|k| ((hi[k] - lo[k]) / h).ceil() as usize + 5);
        // off the round numbers, so that rays do not run along faces
        let origin = [0, 1, 2].map(|k| lo[k] - h * (2.0 + [0.0137, 0.0211, 0.0173][k]));
        let mut c = Cells { n, origin, h, full: vec![false; n[0] * n[1] * n[2]] };
        for j in 0..n[1] {
            for k in 0..n[2] {
                let from = add(c.middle(c.id([0, j, k])), [-h, 0.0, 0.0]);
                let mut depth = 0i32;
                let mut start = 0.0;
                let mut last: Option<(f64, bool)> = None;
                for hit in m.ray(from, [1.0, 0.0, 0.0], h * (n[0] + 3) as f64) {
                    // a ray through a shared edge meets both faces
                    if last.is_some_and(|(t, e)| e == hit.entering && (t - hit.t).abs() < 1e-9) {
                        continue;
                    }
                    last = Some((hit.t, hit.entering));
                    if hit.entering {
                        if depth == 0 {
                            start = hit.t;
                        }
                        depth += 1;
                    } else if depth > 0 {
                        depth -= 1;
                        if depth == 0 {
                            for i in 0..n[0] {
                                let t = h * (i + 1) as f64;
                                if t >= start && t <= hit.t {
                                    let id = c.id([i, j, k]);
                                    c.full[id] = true;
                                }
                            }
                        }
                    }
                }
            }
        }
        c
    }
    pub fn id(&self, q: [usize; 3]) -> usize {
        q[0] + self.n[0] * (q[1] + self.n[1] * q[2])
    }
    pub fn place(&self, i: usize) -> [usize; 3] {
        [i % self.n[0], i / self.n[0] % self.n[1], i / (self.n[0] * self.n[1])]
    }
    pub fn middle(&self, i: usize) -> V3 {
        let q = self.place(i);
        [0, 1, 2].map(|k| self.origin[k] + self.h * q[k] as f64)
    }
    /// Neighbours by a face, an edge or a corner. Never call it for a cell of the outermost layer.
    fn around(&self, i: usize) -> [usize; 27] {
        let (a, b) = (self.n[0] as isize, (self.n[0] * self.n[1]) as isize);
        std::array::from_fn(|k| (i as isize + (k % 3) as isize - 1 + a * ((k / 3 % 3) as isize - 1) + b * ((k / 9) as isize - 1)) as usize)
    }
    /// Distance from every cell to the nearest cell of the other kind `to`, mm.
    pub fn distance(&self, to: bool) -> Vec<f64> {
        let far = 1e12;
        let mut d: Vec<f64> = self.full.iter().map(|f| if *f == to { 0.0 } else { far }).collect();
        let stride = [1, self.n[0], self.n[0] * self.n[1]];
        for k in 0..3 {
            let (n, s) = (self.n[k], stride[k]);
            let (mut line, mut v, mut z) = (vec![0.0; n], vec![0usize; n], vec![0.0; n + 1]);
            for i in (0..d.len()).filter(|i| self.place(*i)[k] == 0) {
                (0..n).for_each(|q| line[q] = d[i + q * s]);
                // lower envelope of the parabolas (Felzenszwalb)
                let mut top = 0;
                (v[0], z[0], z[1]) = (0, f64::NEG_INFINITY, f64::INFINITY);
                for q in 1..n {
                    let meet = |p: usize| ((line[q] + (q * q) as f64) - (line[p] + (p * p) as f64)) / (2 * q - 2 * p) as f64;
                    let mut x = meet(v[top]);
                    while x <= z[top] {
                        top -= 1;
                        x = meet(v[top]);
                    }
                    top += 1;
                    (v[top], z[top], z[top + 1]) = (q, x, f64::INFINITY);
                }
                let mut at = 0;
                for q in 0..n {
                    while z[at + 1] < q as f64 {
                        at += 1;
                    }
                    let e = q as f64 - v[at] as f64;
                    d[i + q * s] = e * e + line[v[at]];
                }
            }
        }
        d.iter().map(|x| x.sqrt() * self.h).collect()
    }
}

/// Taking this cell away joins nothing and splits nothing: one piece of solid around it
/// (corners count) and one piece of air (faces count).
fn simple(near: &[bool; 27]) -> bool {
    let place = |i: usize| [i % 3, i / 3 % 3, i / 9];
    let off = |a: usize, b: usize| {
        let (p, q) = (place(a), place(b));
        let d = [0, 1, 2].map(|k| p[k].abs_diff(q[k]));
        (d[0].max(d[1]).max(d[2]), d[0] + d[1] + d[2])
    };
    let pieces = |of: &dyn Fn(usize) -> bool, joined: &dyn Fn(usize, usize) -> bool, counts: &dyn Fn(usize) -> bool| {
        let mut seen = [false; 27];
        let mut n = 0;
        for i in 0..27 {
            if seen[i] || !of(i) || !counts(i) {
                continue;
            }
            n += 1;
            let mut stack = vec![i];
            seen[i] = true;
            while let Some(a) = stack.pop() {
                for b in 0..27 {
                    if !seen[b] && of(b) && joined(a, b) {
                        seen[b] = true;
                        stack.push(b);
                    }
                }
            }
        }
        n
    };
    pieces(&|i| i != 13 && near[i], &|a, b| off(a, b).0 == 1, &|_| true) == 1
        && pieces(&|i| i != 13 && !near[i] && off(i, 13).1 <= 2, &|a, b| off(a, b).1 == 1, &|i| off(i, 13).1 == 1) == 1
}

/// The cells of the centre lines.
fn thinned(cells: &Cells, depth: &[f64]) -> Vec<bool> {
    let mut full = cells.full.clone();
    let mut order: Vec<usize> = (0..full.len()).filter(|i| full[*i]).collect();
    order.sort_by(|a, b| depth[*a].total_cmp(&depth[*b]).then(a.cmp(b)));
    loop {
        let mut gone = 0;
        // one layer of equal depth after another, so that both sides wear off alike
        order.retain(|&i| {
            let near = cells.around(i).map(|j| full[j]);
            let neighbours = near.iter().filter(|x| **x).count() - 1;
            if neighbours <= 1 || !simple(&near) {
                return true;
            }
            full[i] = false;
            gone += 1;
            false
        });
        if gone == 0 {
            return full;
        }
    }
}

/// `least` is the thinnest member that matters, mm. `given` are solids the reader knows already,
/// such as mounting plates: they are left out, and members end where they run into one.
pub fn skeleton(mesh: &Mesh, given: &[&Mesh], least: f64) -> Skeleton {
    let given: Vec<MeshIndex> = given.iter().filter(|m| !m.is_empty()).map(|m| MeshIndex::new(m)).collect();
    let index = MeshIndex::new(mesh);
    let Some((lo, hi)) = index.bounds() else { return Skeleton::default() };
    let room = (0..3).map(|k| hi[k] - lo[k] + least).product::<f64>();
    let h = (least / 3.0).max((room / 1.5e6).cbrt());
    let mut cells = Cells::of(&index, lo, hi, h);
    for g in &given {
        let there = Cells::of(g, lo, hi, h);
        cells.full.iter_mut().zip(there.full).for_each(|(a, b)| *a &= !b);
    }
    let cells = cells;
    let depth = cells.distance(false);
    let full = thinned(&cells, &depth);

    // ---- cells to graph ----
    let near = |i: usize| -> Vec<usize> { cells.around(i).into_iter().filter(|j| *j != i && full[*j]).collect() };
    let line: Vec<usize> = (0..full.len()).filter(|i| full[*i]).collect();
    // cells that are not simply on the way, joined into one node where they touch
    let mut node_of: HashMap<usize, usize> = HashMap::new();
    let mut nodes: Vec<Vec<usize>> = Vec::new();
    for &i in line.iter().filter(|i| near(**i).len() != 2) {
        if node_of.contains_key(&i) {
            continue;
        }
        let k = nodes.len();
        let mut all = vec![i];
        node_of.insert(i, k);
        let mut at = 0;
        while at < all.len() {
            for j in near(all[at]) {
                if near(j).len() != 2 && !node_of.contains_key(&j) {
                    node_of.insert(j, k);
                    all.push(j);
                }
            }
            at += 1;
        }
        nodes.push(all);
    }
    let mut paths: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut walked = vec![false; full.len()];
    for k in 0..nodes.len() {
        for &i in &nodes[k] {
            for j in near(i) {
                if node_of.contains_key(&j) || walked[j] {
                    continue;
                }
                let (mut path, mut last) = (vec![j], i);
                walked[j] = true;
                let end = loop {
                    let here = *path.last().unwrap();
                    let Some(next) = near(here).into_iter().find(|n| *n != last && (node_of.contains_key(n) || !walked[*n])) else { break k };
                    if let Some(e) = node_of.get(&next) {
                        break *e;
                    }
                    walked[next] = true;
                    last = here;
                    path.push(next);
                };
                paths.push((k, end, path));
            }
        }
    }
    // rings without any node: open them at one cell
    for &i in &line {
        if walked[i] || node_of.contains_key(&i) {
            continue;
        }
        let k = nodes.len();
        nodes.push(vec![i]);
        node_of.insert(i, k);
        walked[i] = true;
        let (mut path, mut here) = (Vec::new(), i);
        while let Some(next) = near(here).into_iter().find(|n| !walked[*n]) {
            walked[next] = true;
            path.push(next);
            here = next;
        }
        paths.push((k, k, path));
    }
    let mut at: Vec<(V3, f64)> = nodes
        .iter()
        .map(|c| {
            let best = c.iter().copied().max_by(|a, b| depth[*a].total_cmp(&depth[*b])).unwrap();
            (cells.middle(best), depth[best])
        })
        .collect();
    let mut lines: Vec<(usize, usize, Vec<V3>)> = paths
        .into_iter()
        .map(|(a, b, p)| {
            let mut v = vec![at[a].0];
            v.extend(p.iter().map(|i| cells.middle(*i)));
            v.push(at[b].0);
            (a, b, v)
        })
        .collect();
    let long = |l: &[V3]| l.windows(2).map(|w| len(sub(w[1], w[0]))).sum::<f64>();

    // ---- without stubs, and with nodes inside one another as one ----
    loop {
        let mut degree = vec![0usize; at.len()];
        lines.iter().for_each(|l| [l.0, l.1].iter().for_each(|k| degree[*k] += 1));
        // a stub: its end lies hardly outside the ball at its root
        let stub = (0..lines.len())
            .filter_map(|i| {
                let (a, b, l) = &lines[i];
                let root = match (degree[*a], degree[*b]) {
                    (1, d) if d > 1 => *b,
                    (d, 1) if d > 1 => *a,
                    _ => return None,
                };
                let end = if root == *a { *b } else { *a };
                (long(l) + at[end].1 < 1.35 * at[root].1 + 2.0 * h).then_some((i, long(l)))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((i, _)) = stub {
            let (a, b, _) = lines.remove(i);
            // two lines that are left at a node are one
            let root = if degree[a] == 1 { b } else { a };
            let left: Vec<usize> = (0..lines.len()).filter(|k| lines[*k].0 == root || lines[*k].1 == root).collect();
            if let [x, y] = left[..] {
                if lines[x].0 != lines[x].1 && lines[y].0 != lines[y].1 {
                    let (mut second, mut first) = (lines.remove(y), lines.remove(x));
                    if first.1 != root {
                        first.2.reverse();
                        first = (first.1, first.0, first.2);
                    }
                    if second.0 != root {
                        second.2.reverse();
                        second = (second.1, second.0, second.2);
                    }
                    first.2.extend(second.2.into_iter().skip(1));
                    lines.push((first.0, second.1, first.2));
                }
            }
            continue;
        }
        let short = (0..lines.len())
            .filter(|i| lines[*i].0 != lines[*i].1 && degree[lines[*i].0] > 1 && degree[lines[*i].1] > 1)
            .map(|i| (i, long(&lines[i].2)))
            .filter(|(i, l)| *l < 0.8 * at[lines[*i].0].1.max(at[lines[*i].1].1) + h)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        let Some((i, _)) = short else { break };
        let (a, b, _) = lines.remove(i);
        let (keep, drop) = if at[a].1 >= at[b].1 { (a, b) } else { (b, a) };
        for l in lines.iter_mut() {
            if l.0 == drop {
                l.0 = keep;
                l.2.insert(0, at[keep].0);
            }
            if l.1 == drop {
                l.1 = keep;
                l.2.push(at[keep].0);
            }
        }
    }
    // loops that never leave the ball of their node are dents in the cells, not members
    lines.retain(|(a, b, l)| a != b || long(l) > 4.0 * at[*a].1);

    // a free end runs on into the skin; it ends where a bar with a round end has its last point
    let mut degree = vec![0usize; at.len()];
    lines.iter().for_each(|l| [l.0, l.1].iter().for_each(|k| degree[*k] += 1));
    for (a, b, l) in lines.iter_mut() {
        for turn in [false, true] {
            let end = if turn { *b } else { *a };
            if degree[end] != 1 || l.len() < 4 {
                continue;
            }
            if turn {
                l.reverse();
            }
            let inside: Vec<f64> = l.iter().map(|p| index.nearest(*p).map_or(0.0, |q| q.distance)).collect();
            let mut walked = 0.0;
            let mut most = inside[0];
            for i in 1..l.len() {
                walked += len(sub(l[i], l[i - 1]));
                if walked > 2.5 * most.max(h) {
                    break;
                }
                most = most.max(inside[i]);
            }
            let cut = inside.iter().position(|d| *d >= 0.93 * most).unwrap_or(0).min(l.len() - 3);
            l.drain(..cut);
            at[end] = (l[0], inside[cut]);
            if turn {
                l.reverse();
            }
        }
    }

    // what has no section of its own (a spur across a rib) goes, and a chain it leaves is one
    let had = lines.len();
    lines.retain(|(a, b, l)| sizes(&index, &centred(&index, l, at[*a].1, at[*b].1, h), at[*a].1, at[*b].1, h).is_some());
    if lines.len() < had {
        chained(&mut lines, at.len());
    }

    // ---- sizes ----
    let mut used: Vec<usize> = lines.iter().flat_map(|l| [l.0, l.1]).collect();
    if lines.is_empty() {
        used = (0..at.len()).max_by(|a, b| at[*a].1.total_cmp(&at[*b].1)).into_iter().collect();
    }
    used.sort_by(|a, b| {
        let key = |i: &usize| at[*i].0.map(|x| (x * 2.0).round() as i64);
        key(a).cmp(&key(b))
    });
    used.dedup();
    let number: HashMap<usize, usize> = used.iter().enumerate().map(|(k, i)| (*i, k)).collect();
    let mut members: Vec<Member> = lines
        .iter()
        .filter_map(|(a, b, l)| {
            let l = centred(&index, l, at[*a].1, at[*b].1, h);
            let (stations, across) = sizes(&index, &l, at[*a].1, at[*b].1, h)?;
            Some(Member { from: number[a], to: number[b], length: long(&l), stations, across, beside: 1 })
        })
        .collect();
    // what only runs along a given solid is its seam, not a member
    let seam = |m: &Member| given.iter().any(|g| m.stations.iter().all(|s| g.nearest_within(s.at, 0.75 * s.thick + 2.0 * h).is_some()));
    members.retain(|m| given.is_empty() || !seam(m));
    members.iter_mut().filter(|m| m.from > m.to).for_each(|m| {
        std::mem::swap(&mut m.from, &mut m.to);
        m.stations.reverse();
    });
    members.sort_by_key(|m| (m.from, m.to));
    // the cells place a node to about one of them; the members that meet there say it better
    for (k, i) in used.iter().enumerate() {
        let start = at[*i].0;
        let axes: Vec<(V3, V3)> = members
            .iter()
            .flat_map(|m| [(m.from, false), (m.to, true)].map(|(n, back)| (n, back, m)))
            .filter(|(n, _, m)| *n == k && m.from != m.to && m.stations.len() > 3)
            .filter_map(|(_, back, m)| {
                let n = m.stations.len();
                let (a, b) = if back { (n - 2, n - 3) } else { (1, 2) };
                Some((m.stations[a].at, unit(sub(m.stations[b].at, m.stations[a].at))?))
            })
            .collect();
        let hold = if axes.len() == 1 { 1e-6 } else { 0.05 };
        let mut m = [[0.0; 3]; 3];
        let mut v = mul(start, hold);
        (0..3).for_each(|a| m[a][a] = hold);
        for (p, d) in &axes {
            for a in 0..3 {
                for b in 0..3 {
                    let e = (a == b) as u8 as f64 - d[a] * d[b];
                    m[a][b] += e;
                    v[a] += e * p[b];
                }
            }
        }
        let det = dot(m[0], cross(m[1], m[2]));
        if axes.is_empty() || det.abs() < 1e-18 {
            continue;
        }
        // symmetric, so rows are columns
        let x = [dot(v, cross(m[1], m[2])) / det, dot(m[0], cross(v, m[2])) / det, dot(m[0], cross(m[1], v)) / det];
        if len(sub(x, start)) < at[*i].1.max(2.0 * h) && index.locate(x) == reopenscad_analysis::Location::Inside {
            at[*i].0 = x;
            for m in members.iter_mut() {
                let last = m.stations.len() - 1;
                if m.from == k {
                    m.stations[0].at = x;
                }
                if m.to == k {
                    m.stations[last].at = x;
                }
            }
        }
    }
    let mut nodes: Vec<Node> = used.iter().map(|i| Node { at: at[*i].0, d: 2.0 * index.nearest(at[*i].0).map_or(at[*i].1, |q| q.distance), given: false }).collect();
    for (k, n) in nodes.iter_mut().enumerate() {
        let touch = given.iter().filter_map(|g| Some((g.nearest_within(n.at, 0.75 * n.d.max(least) + 2.0 * h)?, g))).min_by(|a, b| a.0.distance.total_cmp(&b.0.distance));
        let Some((q, g)) = touch else { continue };
        n.given = true;
        // on along the member until it is inside
        let Some(m) = members.iter().find(|m| m.from == k || m.to == k) else { continue };
        let i = if m.from == k { 1 } else { m.stations.len() - 2 };
        let way = unit(sub(n.at, m.stations[i.min(m.stations.len() - 1)].at)).unwrap_or([0.0; 3]);
        let reach = 3.0 * q.distance + 0.5 * least;
        let hit = g.ray(n.at, way, reach).first().map_or(q.point, |r| r.point);
        if g.locate(n.at) == reopenscad_analysis::Location::Outside {
            n.at = hit;
        }
        for m in members.iter_mut() {
            let last = m.stations.len() - 1;
            if m.from == k {
                m.stations[0].at = n.at;
            }
            if m.to == k {
                m.stations[last].at = n.at;
            }
        }
    }
    // the end of a rib is on its middle line, not in one of its corners
    for (k, n) in nodes.iter_mut().enumerate() {
        let mut at_end = members.iter_mut().filter(|m| m.from == k || m.to == k);
        let (Some(m), None) = (at_end.next(), at_end.next()) else { continue };
        let last = m.stations.len() - 1;
        let (i, j) = if m.from == k { (0, last) } else { (last, 0) };
        let wide = m.stations[i].wide;
        let run = sub(m.stations[j].at, n.at);
        let (Some(way), true) = (unit(run), m.from != m.to && wide > 1.3 * m.stations[i].thick && len(run) > 1.6 * wide) else { continue };
        // the middles of two cuts further in give the line
        let middle = |s: f64| {
            let p = add(n.at, mul(way, s));
            pieces(&index, p, way).into_iter().filter(|c| c.wide < 1.6 * wide).min_by(|a, b| len(sub(a.at, p)).total_cmp(&len(sub(b.at, p)))).map(|c| c.at)
        };
        let (Some(p), Some(q)) = (middle(0.6 * wide), middle(0.9 * wide)) else { continue };
        let Some(d) = unit(sub(q, p)).filter(|d| dot(*d, way) > 0.8) else { continue };
        n.at = add(p, mul(d, dot(sub(n.at, p), d)));
        m.stations[i].at = n.at;
        if last > 2 {
            m.stations.remove(if i == 0 { 1 } else { last - 1 });
        }
    }
    // nodes that lost their members are no nodes; a lone lump keeps its one
    if !members.is_empty() {
        let mut left: Vec<usize> = members.iter().flat_map(|m| [m.from, m.to]).collect();
        left.sort_unstable();
        left.dedup();
        members.iter_mut().for_each(|m| {
            m.from = left.binary_search(&m.from).unwrap();
            m.to = left.binary_search(&m.to).unwrap();
        });
        nodes = left.iter().map(|i| nodes[*i].clone()).collect();
    }
    Skeleton { nodes, members, grid: h }
}

/// The same solid in fewer words: the shortest members shrink to a point until `most` are left,
/// and members that then run side by side between the same two nodes become one wide one.
pub fn simplified(s: &Skeleton, most: usize) -> Skeleton {
    let mut nodes = s.nodes.clone();
    let mut members = Vec::new();
    for m in &s.members {
        // a closed ring is two members between its start and its far side
        let far = (1..m.stations.len().saturating_sub(1)).max_by(|a, b| {
            let d = |i: usize| len(sub(m.stations[i].at, m.stations[0].at));
            d(*a).total_cmp(&d(*b))
        });
        match far {
            Some(i) if m.from == m.to => {
                nodes.push(Node { at: m.stations[i].at, d: m.stations[i].thick, given: false });
                let k = nodes.len() - 1;
                members.push(Member { to: k, stations: m.stations[..=i].to_vec(), ..m.clone() });
                members.push(Member { from: k, stations: m.stations[i..].to_vec(), ..m.clone() });
            }
            _ => members.push(m.clone()),
        }
    }
    let path = |m: &Member| m.stations.windows(2).map(|w| len(sub(w[1].at, w[0].at))).sum::<f64>();
    let size = (0..3).map(|k| nodes.iter().map(|n| n.at[k]).fold(f64::NEG_INFINITY, f64::max) - nodes.iter().map(|n| n.at[k]).fold(f64::INFINITY, f64::min)).fold(0.0, f64::max);
    loop {
        beside(&mut members);
        if members.len() <= most {
            break;
        }
        // a loose end that is short says less than a member that carries on
        let mut degree = vec![0usize; nodes.len()];
        members.iter().for_each(|m| [m.from, m.to].iter().for_each(|k| degree[*k] += 1));
        let loose = |k: usize| degree[k] == 1 && !nodes[k].given;
        let cost = |m: &Member| path(m) * if loose(m.from) || loose(m.to) { 0.6 } else { 1.0 };
        let Some((i, l)) = members.iter().enumerate().map(|(i, m)| (i, cost(m))).min_by(|a, b| a.1.total_cmp(&b.1)) else { break };
        // nodes beside each other: two ends in the same plate, or two webs that run in parallel
        let ends: Vec<usize> = (0..nodes.len()).filter(|k| degree[*k] > 0).collect();
        let pair = ends.iter().enumerate().flat_map(|(x, a)| ends[x + 1..].iter().map(move |b| (*a, *b))).map(|(a, b)| (a, b, len(sub(nodes[a].at, nodes[b].at)))).min_by(|x, y| x.2.total_cmp(&y.2));
        let pair = pair.filter(|p| p.2 < l);
        if pair.map_or(l, |p| p.2) > 0.3 * size {
            break;
        }
        let (a, b) = match pair {
            Some((a, b, _)) => (a, b),
            None => {
                let m = members.remove(i);
                (m.from, m.to)
            }
        };
        if a == b {
            continue;
        }
        // to where most of the plastic is; a loose end just goes
        let (va, vb) = (if loose(a) { 0.0 } else { nodes[a].d.powi(3) }, if loose(b) { 0.0 } else { nodes[b].d.powi(3) });
        // what is given stays where it is
        let (va, vb) = if nodes[a].given == nodes[b].given { (va, vb) } else { (nodes[a].given as u8 as f64, nodes[b].given as u8 as f64) };
        let t = if va + vb > 0.0 { vb / (va + vb) } else { 0.5 };
        let at = add(nodes[a].at, mul(sub(nodes[b].at, nodes[a].at), t));
        nodes[a] = Node { at, d: nodes[a].d.max(nodes[b].d), given: nodes[a].given || nodes[b].given };
        for m in members.iter_mut() {
            let last = m.stations.len() - 1;
            if m.from == b {
                m.from = a;
            }
            if m.to == b {
                m.to = a;
            }
            if m.from == a {
                m.stations[0].at = at;
            }
            if m.to == a {
                m.stations[last].at = at;
            }
        }
        members.retain(|m| m.from != m.to);
    }
    let mut used: Vec<usize> = members.iter().flat_map(|m| [m.from, m.to]).collect();
    used.sort_unstable();
    used.dedup();
    if used.is_empty() {
        return s.clone();
    }
    for m in members.iter_mut() {
        m.length = path(m);
        m.from = used.binary_search(&m.from).unwrap();
        m.to = used.binary_search(&m.to).unwrap();
        // points that a moved end has overtaken
        let (a, b) = (m.stations[0].at, m.stations[m.stations.len() - 1].at);
        let e = sub(b, a);
        let l2 = dot(e, e);
        if m.from != m.to && l2 > 0.0 {
            let n = m.stations.len();
            let mut last = 0.0;
            let mut i = 0;
            m.stations.retain(|s| {
                let t = dot(sub(s.at, a), e) / l2;
                i += 1;
                let good = i == 1 || i == n || (t > last + 0.03 && t < 0.97);
                if good {
                    last = t;
                }
                good
            });
        }
    }
    members.sort_by_key(|m| (m.from, m.to));
    Skeleton { nodes: used.iter().map(|i| nodes[*i].clone()).collect(), members, grid: s.grid }
}

/// Joins members between the same nodes that run close beside each other.
fn beside(members: &mut Vec<Member>) {
    let at = |m: &Member, t: f64| -> Station {
        let l: Vec<f64> = m.stations.windows(2).map(|w| len(sub(w[1].at, w[0].at))).collect();
        let mut left = t * l.iter().sum::<f64>();
        for (w, l) in m.stations.windows(2).zip(&l) {
            if left <= *l {
                let k = if *l > 0.0 { left / l } else { 0.0 };
                let mix = |x: f64, y: f64| x + k * (y - x);
                return Station { at: add(w[0].at, mul(sub(w[1].at, w[0].at), k)), thick: mix(w[0].thick, w[1].thick), wide: mix(w[0].wide, w[1].wide) };
            }
            left -= l;
        }
        m.stations[m.stations.len() - 1].clone()
    };
    /// How far a member's body reaches along a direction, to one side.
    fn reach(m: &Member, s: &Station, d: V3) -> f64 {
        let c = dot(m.across, d).abs();
        0.5 * (c * s.wide + (1.0 - c * c).max(0.0).sqrt() * s.thick)
    }
    'again: loop {
        for i in 0..members.len() {
            for j in i + 1..members.len() {
                let (a, mut b) = (members[i].clone(), members[j].clone());
                if (a.from, a.to) != (b.from, b.to) {
                    if (a.from, a.to) != (b.to, b.from) {
                        continue;
                    }
                    b.stations.reverse();
                }
                let gap = mul([0.25, 0.5, 0.75].iter().fold([0.0; 3], |g, t| add(g, sub(at(&b, *t).at, at(&a, *t).at))), 1.0 / 3.0);
                if a.from == a.to || len(gap) > 0.45 * a.length.min(b.length) {
                    continue;
                }
                let run = sub(a.stations[a.stations.len() - 1].at, a.stations[0].at);
                let gap = unit(run).map_or(gap, |t| sub(gap, mul(t, dot(gap, t))));
                let d = unit(gap).unwrap_or(a.across);
                let stations = (0..5)
                    .map(|k| {
                        let (x, y) = (at(&a, k as f64 / 4.0), at(&b, k as f64 / 4.0));
                        let (p, q) = (dot(x.at, d), dot(y.at, d));
                        let lo = (p - reach(&a, &x, d)).min(q - reach(&b, &y, d));
                        let hi = (p + reach(&a, &x, d)).max(q + reach(&b, &y, d));
                        let n = unit(sub(at(&a, 0.75).at, at(&a, 0.25).at)).map_or(d, |t| cross(t, d));
                        let thick = 2.0 * reach(&a, &x, n).max(reach(&b, &y, n));
                        Station { at: mul(add(x.at, y.at), 0.5), thick, wide: (hi - lo).max(thick) }
                    })
                    .collect::<Vec<_>>();
                let thin = stations.iter().map(|s| s.thick).sum::<f64>() / 5.0;
                members[i] = Member { stations: fewer(&stations, 0.15 * thin), across: d, beside: a.beside + b.beside, ..a };
                members.remove(j);
                continue 'again;
            }
        }
        return;
    }
}

/// A line of cell middles without its steps; the ends stay.
fn evened(l: &[V3]) -> Vec<V3> {
    let mut l = l.to_vec();
    for _ in 0..12 {
        let was = l.clone();
        for i in 1..l.len() - 1 {
            l[i] = mul(add(add(was[i - 1], was[i + 1]), mul(was[i], 2.0)), 0.25);
        }
    }
    l
}

/// The line through the middles of its own cuts. In a wide rib the cells wear off to some line
/// that is not in the middle; cuts square to it have their middles closer to it, and so on.
fn centred(m: &MeshIndex, l: &[V3], ra: f64, rb: f64, h: f64) -> Vec<V3> {
    let start = evened(l);
    let length = |l: &[V3]| l.windows(2).map(|w| len(sub(w[1], w[0]))).sum::<f64>();
    let mut l = start.clone();
    for _ in 0..4 {
        let mut along = vec![0.0];
        l.windows(2).for_each(|w| along.push(along.last().unwrap() + len(sub(w[1], w[0]))));
        let all = *along.last().unwrap();
        let n = ((all / (2.0 * h)).round() as usize).clamp(4, 40);
        let at = |s: f64| {
            let i = along.partition_point(|x| *x < s).clamp(1, l.len() - 1);
            let t = ((s - along[i - 1]) / (along[i] - along[i - 1]).max(1e-12)).clamp(0.0, 1.0);
            add(l[i - 1], mul(sub(l[i], l[i - 1]), t))
        };
        // direction over a stretch longer than the steps in it
        let w = (0.12 * all).max(2.0 * h);
        let (mut from, mut to) = (0.8 * ra, all - 0.8 * rb);
        if to - from < 0.3 * all {
            (from, to) = (0.0, all);
        }
        let mut cuts: Vec<(f64, V3, f64)> = Vec::new();
        for k in 1..n {
            let s = all * k as f64 / n as f64;
            if s < from || s > to {
                continue;
            }
            let (p, Some(t)) = (at(s), unit(sub(at((s + w).min(to)), at((s - w).max(from))))) else { continue };
            if let Some(c) = pieces(m, p, t).into_iter().min_by(|a, b| len(sub(a.at, p)).total_cmp(&len(sub(b.at, p)))).filter(|c| len(sub(c.at, p)) < c.wide) {
                cuts.push((s, c.at, c.area));
            }
        }
        if cuts.is_empty() {
            return l;
        }
        let mut areas: Vec<f64> = cuts.iter().map(|c| c.2).collect();
        areas.sort_by(f64::total_cmp);
        let middle = areas[areas.len() / 2];
        let mut next = vec![l[0]];
        next.extend(cuts.iter().filter(|c| c.2 < 2.0 * middle).map(|c| c.1));
        next.push(l[l.len() - 1]);
        for _ in 0..2 {
            let was = next.clone();
            // not with the nodes: they are seldom quite in line with the member
            for i in 2..next.len().max(4) - 2 {
                next[i] = mul(add(add(was[i - 1], was[i + 1]), mul(was[i], 2.0)), 0.25);
            }
        }
        // short and stubby places have no middle to speak of: cuts there wander off
        let far = next.iter().any(|p| start.iter().map(|q| len(sub(*p, *q))).fold(f64::INFINITY, f64::min) > 2.0 * ra.max(rb).max(2.0 * h));
        if far || length(&next) > 1.15 * length(&start) + h {
            return l;
        }
        l = next;
    }
    l
}

/// Joins the two lines that meet in a node where nothing else does.
fn chained(lines: &mut Vec<(usize, usize, Vec<V3>)>, nodes: usize) {
    for k in 0..nodes {
        let here: Vec<usize> = (0..lines.len()).filter(|i| lines[*i].0 == k || lines[*i].1 == k).collect();
        let [i, j] = here[..] else { continue };
        if lines[i].0 == lines[i].1 || lines[j].0 == lines[j].1 {
            continue;
        }
        let (a, b, mut second) = lines.remove(j);
        let (c, d, mut first) = lines.remove(i);
        if c == k {
            first.reverse();
        }
        if b == k {
            second.reverse();
        }
        first.extend(second.into_iter().skip(1));
        lines.push((if c == k { d } else { c }, if b == k { a } else { b }, first));
    }
}

fn sizes(m: &MeshIndex, l: &[V3], ra: f64, rb: f64, h: f64) -> Option<(Vec<Station>, V3)> {
    let mut along = vec![0.0];
    for w in l.windows(2) {
        along.push(along.last().unwrap() + len(sub(w[1], w[0])));
    }
    let all = *along.last()?;
    if all < 1e-9 {
        return None;
    }
    let at = |s: f64| {
        let i = along.partition_point(|x| *x < s).clamp(1, l.len() - 1);
        let t = ((s - along[i - 1]) / (along[i] - along[i - 1]).max(1e-12)).clamp(0.0, 1.0);
        add(l[i - 1], mul(sub(l[i], l[i - 1]), t))
    };
    // cuts between the balls of the two nodes, where only this member is cut
    let (mut from, mut to) = (0.9 * ra, all - 0.9 * rb);
    if to - from > 5.0 * h + 0.4 * (ra + rb) {
        (from, to) = (from + 0.4 * ra + h, to - 0.4 * rb - h);
    }
    if to - from < 2.0 * h {
        (from, to) = (0.45 * all, 0.55 * all);
    }
    let n = (((to - from) / (3.0 * h)).ceil() as usize).clamp(3, 24);
    let mut cuts: Vec<(f64, V3, Piece)> = Vec::new();
    for k in 0..n {
        let s = from + (to - from) * k as f64 / (n - 1) as f64;
        let w = (2.0 * h).max(0.05 * all);
        // the node itself is seldom quite in line with the member
        let Some(t) = unit(sub(at((s + w).min(to)), at((s - w).max(from)))) else { continue };
        let p = at(s);
        let Some(piece) = pieces(m, p, t).into_iter().min_by(|a, b| len(sub(a.at, p)).total_cmp(&len(sub(b.at, p)))) else { continue };
        // the line stays where it is when the cut caught something wide beside it
        if len(sub(piece.at, p)) < piece.wide {
            let at = if len(sub(piece.at, p)) < piece.thick.max(h) { piece.at } else { p };
            cuts.push((s, at, piece));
        }
    }
    if cuts.is_empty() {
        return None;
    }
    // a cut that catches a neighbour too is much larger than the ones around it
    let middle = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let area = middle(&mut cuts.iter().map(|c| c.2.area).collect());
    if cuts.iter().filter(|c| c.2.area < 2.5 * area).count() >= 2 {
        cuts.retain(|c| c.2.area < 2.5 * area);
    }
    // at the ends a cut may catch the edge of the next member
    for _ in 0..3 {
        if cuts.len() > 3 && cuts[0].2.area > 1.25 * cuts[1].2.area {
            cuts.remove(0);
        }
        if cuts.len() > 3 && cuts[cuts.len() - 1].2.area > 1.25 * cuts[cuts.len() - 2].2.area {
            cuts.pop();
        }
    }
    // a spur across a rib: its cut is the whole side of the part, so it is no member of its own
    if middle(&mut cuts.iter().map(|c| c.2.wide).collect()) > 5.0 * all {
        return None;
    }
    let mut sum = [0.0; 3];
    for (_, _, p) in &cuts {
        let a = if dot(p.across, sum) < 0.0 { mul(p.across, -1.0) } else { p.across };
        sum = add(sum, mul(a, p.wide - p.thick));
    }
    let across = unit(sum).unwrap_or([0.0, 1.0, 0.0]);
    // a cut that ran along a neighbour reads wider than the whole part is
    let (lo, hi) = m.verts().iter().map(|v| dot(*v, across)).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
    for c in &mut cuts {
        c.2.wide = c.2.wide.min(hi - lo).max(c.2.thick);
    }
    let first = Station { at: l[0], thick: cuts[0].2.thick, wide: cuts[0].2.wide };
    let last = cuts.last().unwrap();
    let mut s = vec![first];
    s.extend(cuts.iter().map(|(_, at, p)| Station { at: *at, thick: p.thick, wide: p.wide }));
    s.push(Station { at: l[l.len() - 1], thick: last.2.thick, wide: last.2.wide });
    let off = (0.12 * cuts.iter().map(|c| c.2.thick).sum::<f64>() / cuts.len() as f64).max(0.4 * h);
    // the first and the last cut stay: they give the direction at the nodes
    let n = s.len();
    let mut out = vec![s[0].clone()];
    out.extend(fewer(&s[1..n - 1], off));
    out.push(s[n - 1].clone());
    Some((out, across))
}

/// The stations that are needed to stay within `off` in place and in size.
fn fewer(s: &[Station], off: f64) -> Vec<Station> {
    if s.len() < 3 {
        return s.to_vec();
    }
    let (a, b) = (&s[0], &s[s.len() - 1]);
    let e = sub(b.at, a.at);
    let miss = |p: &Station| {
        let t = (dot(sub(p.at, a.at), e) / dot(e, e).max(1e-12)).clamp(0.0, 1.0);
        let mix = |x: f64, y: f64| x + t * (y - x);
        len(sub(p.at, add(a.at, mul(e, t)))).max(0.5 * (p.thick - mix(a.thick, b.thick)).abs()).max(0.25 * (p.wide - mix(a.wide, b.wide)).abs())
    };
    let (i, worst) = (1..s.len() - 1).map(|i| (i, miss(&s[i]))).max_by(|x, y| x.1.total_cmp(&y.1)).unwrap();
    if worst <= off {
        return vec![a.clone(), b.clone()];
    }
    let mut left = fewer(&s[..=i], off);
    left.pop();
    left.extend(fewer(&s[i..], off));
    left
}

/// The separate pieces where a plane cuts the solid.
pub fn pieces(m: &MeshIndex, origin: V3, normal: V3) -> Vec<Piece> {
    let Some(n) = unit(normal) else { return Vec::new() };
    let u = square_to(n);
    let v = cross(n, u);
    let flat: Vec<Vec<[f64; 2]>> = m.section(origin, n).loops.iter().map(|l| l.iter().map(|p| [dot(sub(*p, origin), u), dot(sub(*p, origin), v)]).collect()).collect();
    let area = |l: &[[f64; 2]]| (0..l.len()).map(|i| { let (a, b) = (l[i], l[(i + 1) % l.len()]); a[0] * b[1] - a[1] * b[0] }).sum::<f64>() / 2.0;
    let within = |p: [f64; 2], l: &[[f64; 2]]| {
        (0..l.len()).filter(|i| { let (a, b) = (l[*i], l[(i + 1) % l.len()]); (a[1] > p[1]) != (b[1] > p[1]) && p[0] < a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) }).count() % 2 == 1
    };
    let mut out = Vec::new();
    for l in flat.iter().filter(|l| l.len() > 2 && area(l) > 1e-6) {
        let holes = flat.iter().filter(|h| h.len() > 2 && area(h) < 0.0 && within(h[0], l) && area(h).abs() < area(l));
        // area, first and second moments, by triangles from the origin
        let mut s = [0.0f64; 6];
        for l in std::iter::once(l).chain(holes) {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                let c = a[0] * b[1] - a[1] * b[0];
                s[0] += c / 2.0;
                s[1] += c * (a[0] + b[0]) / 6.0;
                s[2] += c * (a[1] + b[1]) / 6.0;
                s[3] += c * (a[0] * a[0] + a[0] * b[0] + b[0] * b[0]) / 12.0;
                s[4] += c * (a[1] * a[1] + a[1] * b[1] + b[1] * b[1]) / 12.0;
                s[5] += c * (2.0 * a[0] * a[1] + a[0] * b[1] + b[0] * a[1] + 2.0 * b[0] * b[1]) / 24.0;
            }
        }
        if s[0] < 1e-6 {
            continue;
        }
        let c = [s[1] / s[0], s[2] / s[0]];
        let (xx, yy, xy) = (s[3] / s[0] - c[0] * c[0], s[4] / s[0] - c[1] * c[1], s[5] / s[0] - c[0] * c[1]);
        let turn = 0.5 * (2.0 * xy).atan2(xx - yy);
        let (sin, cos) = turn.sin_cos();
        let extent = |d: [f64; 2]| {
            let (lo, hi) = l.iter().map(|p| p[0] * d[0] + p[1] * d[1]).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
            hi - lo
        };
        let (a, b) = (extent([cos, sin]), extent([-sin, cos]));
        let (wide, dir) = if a >= b { (a, [cos, sin]) } else { (b, [-sin, cos]) };
        // thick enough for the same area, between a rounded bar and a sharp one of that width
        let k = 1.0 - std::f64::consts::FRAC_PI_4;
        let round = (wide - (wide * wide - 4.0 * k * s[0]).max(0.0).sqrt()) / (2.0 * k);
        out.push(Piece { at: add(origin, add(mul(u, c[0]), mul(v, c[1]))), area: s[0], thick: round.min(a.min(b)).min(wide), wide, across: add(mul(u, dir[0]), mul(v, dir[1])) });
    }
    out.sort_by(|a, b| b.area.total_cmp(&a.area));
    out
}

/// Where material of `before` is gone in `after`: the largest balls, no two in one place.
pub fn openings(before: &Mesh, after: &Mesh, least: f64, most: usize) -> Vec<Opening> {
    let (b, a) = (MeshIndex::new(before), MeshIndex::new(after));
    let Some((lo, hi)) = b.bounds() else { return Vec::new() };
    let room = (0..3).map(|k| hi[k] - lo[k]).product::<f64>();
    let h = (least / 3.0).max((room / 1e6).cbrt());
    let solid = Cells::of(&b, lo, hi, h);
    let shape = Cells::of(&a, lo, hi, h);
    let clear = shape.distance(true);
    let mut order: Vec<usize> = (0..clear.len()).filter(|i| solid.full[*i] && !shape.full[*i] && 2.0 * clear[*i] >= least).collect();
    order.sort_by(|x, y| clear[*y].total_cmp(&clear[*x]).then(x.cmp(y)));
    let mut out: Vec<Opening> = Vec::new();
    for i in order {
        if out.len() == most {
            break;
        }
        let at = shape.middle(i);
        if out.iter().any(|o| len(sub(o.at, at)) < (o.d / 2.0 + clear[i]).max(0.6 * o.d)) {
            continue;
        }
        let Some(q) = a.nearest(at) else { break };
        let through = (0..3).find(|k| {
            let mut d = [0.0; 3];
            d[*k] = 1.0;
            a.ray(at, d, f64::INFINITY).is_empty() && a.ray(at, mul(d, -1.0), f64::INFINITY).is_empty()
        });
        out.push(Opening { at, d: 2.0 * q.distance, through });
    }
    out
}

/// A connected place, by its volume and a cell well inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub at: V3,
    pub volume: f64,
}

/// One solid held against another.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// Share of the pattern that the drawn solid also has, give or take `near`.
    pub covers: f64,
    /// Share of the drawn solid that the pattern has not.
    pub excess: f64,
    /// Largest first.
    pub lacking: Vec<Place>,
    pub extra: Vec<Place>,
    pub near: f64,
}

/// Holds a drawn solid against the pattern it follows; differences up to `near` do not count.
pub fn held(drawn: &Mesh, pattern: &Mesh, near: f64) -> Held {
    let (d, p) = (MeshIndex::new(drawn), MeshIndex::new(pattern));
    let none = Held { covers: 0.0, excess: 0.0, lacking: Vec::new(), extra: Vec::new(), near };
    let (Some(x), Some(y)) = (d.bounds(), p.bounds()) else { return none };
    let (lo, hi) = ([0, 1, 2].map(|k| x.0[k].min(y.0[k])), [0, 1, 2].map(|k| x.1[k].max(y.1[k])));
    let h = (near / 2.0).max(((0..3).map(|k| hi[k] - lo[k]).product::<f64>() / 1.5e6).cbrt());
    let (a, b) = (Cells::of(&d, lo, hi, h), Cells::of(&p, lo, hi, h));
    let missing = |of: &Cells, other: &Cells, tree: &MeshIndex| -> (f64, Vec<Place>) {
        let far: Vec<bool> = (0..of.full.len()).map(|i| of.full[i] && !other.full[i] && tree.nearest_within(of.middle(i), near).is_none()).collect();
        let all = of.full.iter().filter(|f| **f).count().max(1) as f64;
        let lost = Cells { full: far.clone(), ..of.clone() };
        let deep = lost.distance(false);
        let mut seen = vec![false; far.len()];
        let mut places = Vec::new();
        for i in 0..far.len() {
            if !far[i] || seen[i] {
                continue;
            }
            seen[i] = true;
            let (mut stack, mut n, mut best) = (vec![i], 0usize, i);
            while let Some(c) = stack.pop() {
                n += 1;
                if deep[c] > deep[best] {
                    best = c;
                }
                for j in lost.around(c) {
                    if far[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
            places.push(Place { at: of.middle(best), volume: n as f64 * h * h * h });
        }
        places.sort_by(|a, b| b.volume.total_cmp(&a.volume));
        (far.iter().filter(|f| **f).count() as f64 / all, places)
    };
    let (lack, lacking) = missing(&b, &a, &d);
    let (excess, extra) = missing(&a, &b, &p);
    Held { covers: 1.0 - lack, excess, lacking, extra, near }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{strut, Strut};
    use reopenscad_geom::{boolean, Op};

    fn bar(a: V3, b: V3, d: f64, wide: Option<f64>) -> Mesh {
        strut(&Strut { points: vec![a, b], d: vec![d; 2], wide: wide.map(|w| vec![w; 2]), across: wide.map(|_| [0.0, 1.0, 0.0]), edge: None }, 0.05, None, 0).unwrap()
    }
    fn joined(m: &[Mesh]) -> Mesh {
        m[1..].iter().fold(m[0].clone(), |a, b| boolean(&a, b, Op::Union).unwrap())
    }

    #[test]
    fn three_bars_are_three_members_with_their_sizes() {
        let c = [30.0, 0.0, 10.0];
        let m = joined(&[bar([0.0; 3], c, 5.0, None), bar(c, [60.0, 0.0, 0.0], 7.0, None), bar(c, [30.0, 0.0, 50.0], 4.0, Some(12.0))]);
        let s = skeleton(&m, &[], 4.0);
        assert_eq!((s.nodes.len(), s.members.len()), (4, 3), "{s:#?}");
        assert!(s.nodes.iter().any(|n| len(sub(n.at, c)) < 3.0), "{s:#?}");
        let mut sizes: Vec<(f64, f64)> = s.members.iter().map(|m| m.mean()).collect();
        sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (got, want) in sizes.iter().zip([(4.0, 12.0), (5.0, 5.0), (7.0, 7.0)]) {
            assert!((got.0 - want.0).abs() < 0.3 && (got.1 - want.1).abs() < 0.4, "{got:?} {want:?}");
        }
        for want in [[0.0; 3], c, [60.0, 0.0, 0.0], [30.0, 0.0, 50.0]] {
            assert!(s.nodes.iter().any(|n| len(sub(n.at, want)) < 5.0), "{want:?} {s:#?}");
        }
        let rib = s.members.iter().find(|m| m.flat()).unwrap();
        assert!(rib.across[1].abs() > 0.99, "{rib:?}");
    }

    #[test]
    fn two_webs_side_by_side_are_one_wide_member() {
        let web = |y: f64| bar([0.0, y, 0.0], [60.0, y, 0.0], 4.0, None);
        let tie = |x: f64| bar([x, -5.0, 0.0], [x, 5.0, 0.0], 4.0, None);
        let s = skeleton(&joined(&[web(-5.0), web(5.0), tie(0.0), tie(60.0)]), &[], 4.0);
        let s = simplified(&s, 1);
        assert_eq!((s.nodes.len(), s.members.len(), s.members[0].beside), (2, 1, 2), "{s:#?}");
        let (t, w) = s.members[0].mean();
        assert!((t - 4.0).abs() < 0.6 && (w - 14.0).abs() < 2.0 && s.members[0].across[1].abs() > 0.95, "{t} {w} {:?}", s.members[0].across);
    }

    #[test]
    fn members_end_where_they_run_into_what_is_given() {
        let plate = strut(&Strut { points: vec![[0.0, 0.0, -12.0], [0.0, 0.0, 12.0]], d: vec![5.0; 2], wide: Some(vec![30.0; 2]), across: Some([0.0, 1.0, 0.0]), edge: None }, 0.05, None, 0).unwrap();
        let m = joined(&[plate.clone(), bar([0.0; 3], [40.0, 0.0, 6.0], 5.0, None)]);
        let s = skeleton(&m, &[&plate], 4.0);
        assert_eq!((s.nodes.len(), s.members.len()), (2, 1), "{s:#?}");
        assert!(s.nodes[0].given && !s.nodes[1].given && (s.nodes[0].at[0] - 2.5).abs() < 1.0, "{s:#?}");
    }

    #[test]
    fn a_chain_of_lines_is_one() {
        let p = |x: f64| [x, 0.0, 0.0];
        // 0 - 1 - 2, the second written backwards, and a branch at 2
        let mut l = vec![(0, 1, vec![p(0.0), p(1.0)]), (2, 1, vec![p(2.0), p(1.0)]), (2, 3, vec![p(2.0), p(3.0)]), (4, 2, vec![p(4.0), p(2.0)])];
        chained(&mut l, 5);
        assert_eq!(l.len(), 3);
        assert_eq!(l[2], (0, 2, vec![p(0.0), p(1.0), p(2.0)]));
    }

    #[test]
    fn a_frame_keeps_its_opening() {
        let p = [[0.0; 3], [40.0, 0.0, 0.0], [40.0, 0.0, 30.0], [0.0, 0.0, 30.0]];
        let m = joined(&[bar(p[0], p[1], 5.0, None), bar(p[1], p[2], 5.0, None), bar(p[2], p[3], 5.0, None), bar(p[3], p[0], 5.0, None)]);
        let s = skeleton(&m, &[], 4.0);
        assert!((s.members.iter().map(|m| m.length).sum::<f64>() - 140.0).abs() < 14.0, "{s:#?}");
        let block = strut(&Strut { points: vec![[0.0, 0.0, 15.0], [40.0, 0.0, 15.0]], d: vec![5.0; 2], wide: Some(vec![34.0; 2]), across: Some([0.0, 0.0, 1.0]), edge: None }, 0.05, None, 0).unwrap();
        let o = openings(&joined(&[block, m.clone()]), &m, 4.0, 5);
        assert!(o.iter().any(|o| o.through == Some(1) && (o.d - 25.0).abs() < 2.0 && len(sub(o.at, [20.0, 0.0, 15.0])) < 9.0), "{o:?}");
        let cut = pieces(&MeshIndex::new(&m), [20.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(cut.len(), 2);
        assert!(cut.iter().all(|c| (c.thick - 5.0).abs() < 0.2 && (c.wide - 5.0).abs() < 0.2), "{cut:?}");
    }

    #[test]
    fn what_is_missing_and_what_is_too_much() {
        let (a, b, c) = (bar([0.0; 3], [40.0, 0.0, 0.0], 6.0, None), bar([20.0, 0.0, 0.0], [20.0, 0.0, 30.0], 6.0, None), bar([20.0, 0.0, 0.0], [20.0, 30.0, 0.0], 6.0, None));
        let h = held(&joined(&[a.clone(), c]), &joined(&[a.clone(), b]), 1.5);
        assert!(h.covers > 0.5 && h.covers < 0.75 && h.excess > 0.25 && h.excess < 0.5, "{h:?}");
        assert!(h.lacking[0].at[2] > 5.0 && h.extra[0].at[1] > 5.0, "{h:?}");
        let same = held(&a, &a, 1.5);
        assert!(same.covers > 0.999 && same.excess < 1e-9);
    }
}
