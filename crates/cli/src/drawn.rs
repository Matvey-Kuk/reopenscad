//! A part drawn by hand over the shape the solver suggests (`within()` in `lighten()`): how much
//! of the suggestion it has, what it has beside it, and what the suggestion is made of in words
//! and numbers to draw from.

use crate::lightening::LightenSolve;
use crate::report::{self, amount};
use reopenscad_form::members::{Held, Member, Opening, Place, Skeleton};
use reopenscad_geom::Mesh;
use reopenscad_lang::Mark;

/// Differences up to this do not count: half the thinnest member of the suggestion.
pub fn near(l: &LightenSolve) -> Option<f64> {
    l.result.as_ref().as_ref().ok().map(|r| (r.thinnest / 2.0).max(r.grid / 2.0))
}

/// The drawn part held against the suggestion; worked out once per run.
pub fn held<'a>(l: &'a LightenSolve, drawn: &Mesh) -> Option<&'a Held> {
    let r = l.result.as_ref().as_ref().ok()?;
    let near = near(l)?;
    Some(l.held.get_or_init(|| reopenscad_form::members::held(drawn, &r.mesh, near)))
}

/// The largest places as marks. Crumbs under a twentieth of the largest are left out.
pub fn marks(places: &[Place], part: &str, verb: &str) -> Vec<Mark> {
    let least = places.first().map_or(0.0, |p| p.volume / 20.0);
    places.iter().take(3).filter(|p| p.volume >= least).map(|p| Mark::on(p.at, part).labelled(&format!("{verb} {} mm³", amount(p.volume.round())))).collect()
}

/// Half a millimetre is as fine as anybody designs from.
fn half(x: f64) -> f64 {
    let r = (x * 2.0).round() / 2.0;
    if r == 0.0 { 0.0 } else { r }
}
fn num(x: f64) -> String {
    reopenscad_lang::fmt_num(half(x))
}
pub fn place(p: [f64; 3]) -> String {
    format!("[{}, {}, {}]", num(p[0]), num(p[1]), num(p[2]))
}
/// A direction, on an axis if it is nearly there.
pub fn direction(v: [f64; 3]) -> String {
    if let Some(k) = (0..3).find(|k| v[*k].abs() > 0.97) {
        return ["[1, 0, 0]", "[0, 1, 0]", "[0, 0, 1]"][k].to_string();
    }
    let r = |x: f64| reopenscad_lang::fmt_num((x * 100.0).round() / 100.0 + 0.0);
    format!("[{}, {}, {}]", r(v[0]), r(v[1]), r(v[2]))
}

/// A direction with its sign, for the side the bed is on.
pub fn way(v: [f64; 3]) -> String {
    let r = v.map(|x| reopenscad_lang::fmt_num((x * 1e4).round() / 1e4 + 0.0));
    format!("[{}, {}, {}]", r[0], r[1], r[2])
}

fn same(v: &[f64], off: f64) -> bool {
    v.iter().all(|x| (x - v[0]).abs() <= off)
}

/// The stations worth writing down: without those the nodes make redundant.
fn written(m: &Member) -> Vec<&reopenscad_form::members::Station> {
    let n = m.stations.len();
    let far = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
    m.stations
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            *i == 0 || *i == n - 1 || (far(s.at, m.stations[0].at) > 0.6 * s.thick.max(2.0) && far(s.at, m.stations[n - 1].at) > 0.6 * s.thick.max(2.0))
        })
        .map(|x| x.1)
        .collect()
}

/// One `strut()` for a member.
pub fn strut(m: &Member) -> String {
    let s = written(m);
    let list = |v: Vec<f64>, off: f64| if same(&v, off) { num(v.iter().sum::<f64>() / v.len() as f64) } else { format!("[{}]", v.iter().map(|x| num(*x)).collect::<Vec<_>>().join(", ")) };
    let points = s.iter().map(|s| place(s.at)).collect::<Vec<_>>().join(", ");
    if m.flat() {
        let d = list(s.iter().map(|s| s.thick).collect(), 0.4);
        let wide = list(s.iter().map(|s| s.wide.max(s.thick)).collect(), 1.0);
        return format!("strut([{points}], d={d}, wide={wide}, across={});", direction(m.across));
    }
    // a round bar of the same area
    let d = list(s.iter().map(|s| (s.thick * s.wide).sqrt()).collect(), 0.4);
    format!("strut([{points}], d={d});")
}

/// What a `strut()` of each member in one `blend()` looks like: a start to draw from.
pub fn code(s: &Skeleton) -> Vec<String> {
    let mut thick: Vec<f64> = s.members.iter().map(|m| m.mean().0).collect();
    thick.sort_by(f64::total_cmp);
    let r = thick.get(thick.len() / 2).map_or(2.0, |t| half(t * 0.75).max(1.0));
    let mut out = vec![format!("blend(r={}) {{", num(r))];
    out.extend(s.members.iter().map(|m| format!("  {}  // {} to {}", strut(m), m.from + 1, m.to + 1)));
    out.push("}".into());
    out
}

/// The side view of a flat part as a drawing to start from: one outline, its windows, extruded.
/// `None` for a part that is not flat, or not the same all through.
pub fn side_view(mesh: &Mesh, least: f64) -> Option<Vec<String>> {
    let (lo, hi) = mesh.bounds()?;
    let size = [0, 1, 2].map(|k| hi[k] - lo[k]);
    let k = (0..3).min_by(|a, b| size[*a].total_cmp(&size[*b]))?;
    let (u, v) = [(1, 2), (0, 2), (0, 1)][k];
    if size[k] > 0.5 * size[u].min(size[v]) {
        return None;
    }
    let index = reopenscad_analysis::MeshIndex::new(mesh);
    let mut normal = [0.0; 3];
    normal[k] = 1.0;
    // screw holes run across the view: the fullest section has the fewest of them
    let cuts: Vec<_> = [0.2, 0.35, 0.5, 0.65, 0.8].iter().map(|t| index.section(normal.map(|n| n * (lo[k] + t * size[k])), normal)).filter(|s| s.open_chains == 0).collect();
    let full = cuts.iter().max_by(|a, b| a.area.total_cmp(&b.area))?;
    if cuts.len() < 5 || mesh.volume().abs() < 0.7 * full.area * size[k] {
        return None;
    }
    let area = |l: &[[f64; 2]]| (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum::<f64>() / 2.0;
    let mut loops: Vec<(f64, Vec<[f64; 2]>)> = full.loops.iter().map(|l| l.iter().map(|p| [p[u], p[v]]).collect::<Vec<_>>()).map(|l| (area(&l), l)).filter(|l| l.0.abs() > least * least).collect();
    loops.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    let plus = loops.first()?.0.signum();
    let loose = (least / 4.0).clamp(0.4, 1.0);
    let drawn = |l: &[[f64; 2]]| {
        let p = few(l, loose);
        (p.len() > 2).then(|| format!("polygon(outline([{}]));", corners(&p, loose).join(", ")))
    };
    let (mut solid, mut windows) = (Vec::new(), Vec::new());
    for (a, l) in &loops {
        if let Some(t) = drawn(l) {
            if a.signum() == plus { solid.push(t) } else { windows.push(t) }
        }
    }
    if solid.is_empty() {
        return None;
    }
    let at = [format!("translate([{}, 0, 0]) rotate([90, 0, 90])", num(lo[0])), format!("translate([0, {}, 0]) rotate([90, 0, 0])", num(hi[1])), format!("translate([0, 0, {}])", num(lo[2]))];
    let mut out = vec!["module view() difference() {".to_string(), "  union() {".to_string()];
    out.extend(solid.iter().map(|t| format!("    {t}")));
    out.push("  }".into());
    out.extend(windows.iter().map(|t| format!("  {t}")));
    out.push("}".into());
    out.push(format!("{} linear_extrude({}) view();", at[k], num(size[k])));
    Some(out)
}

/// The corners of a closed line, without those that lie within `loose` of the line between others.
fn few(l: &[[f64; 2]], loose: f64) -> Vec<[f64; 2]> {
    let far = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let off = |p: [f64; 2], a: [f64; 2], b: [f64; 2]| {
        let (d, w) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
        let t = ((w[0] * d[0] + w[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-12)).clamp(0.0, 1.0);
        far(p, [a[0] + t * d[0], a[1] + t * d[1]])
    };
    let farthest = |from: [f64; 2]| (0..l.len()).max_by(|a, b| far(l[*a], from).total_cmp(&far(l[*b], from))).unwrap_or(0);
    if l.len() < 3 {
        return Vec::new();
    }
    let a = farthest(l[0]);
    let ring: Vec<[f64; 2]> = (0..=l.len()).map(|i| l[(a + i) % l.len()]).collect();
    let b = (farthest(l[a]) + l.len() - a) % l.len();
    let mut keep = vec![0, b, l.len()];
    let mut open = vec![(0, b), (b, l.len())];
    while let Some((i, j)) = open.pop() {
        if let Some(m) = (i + 1..j).max_by(|x, y| off(ring[*x], ring[i], ring[j]).total_cmp(&off(ring[*y], ring[i], ring[j]))).filter(|m| off(ring[*m], ring[i], ring[j]) > loose) {
            keep.push(m);
            open.extend([(i, m), (m, j)]);
        }
    }
    keep.sort_unstable();
    keep.pop();
    let mut out: Vec<[f64; 2]> = keep.iter().map(|i| ring[*i].map(half)).collect();
    out.dedup();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}

/// The corners as text, each rounded as far as its sides have room and the line stays close.
fn corners(p: &[[f64; 2]], loose: f64) -> Vec<String> {
    let n = p.len();
    (0..n)
        .map(|i| {
            let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
            let (d, e) = ([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
            let turn = (d[0] * e[1] - d[1] * e[0]).atan2(d[0] * e[0] + d[1] * e[1]).abs();
            let room = 0.45 * d[0].hypot(d[1]).min(e[0].hypot(e[1])) / (turn / 2.0).tan().max(1e-9);
            let close = 1.5 * loose / (1.0 / (turn / 2.0).cos().max(1e-9) - 1.0).max(1e-9);
            let r = (room.min(close).min(40.0) * 2.0).floor() / 2.0;
            let at = format!("[{}, {}]", num(b[0]), num(b[1]));
            if r < 0.5 || turn < 0.05 { at } else { format!("corner({at}, r={})", reopenscad_lang::fmt_num(r)) }
        })
        .collect()
}

fn range(v: impl Iterator<Item = f64> + Clone) -> String {
    let (a, b) = (v.clone().fold(f64::INFINITY, f64::min), v.fold(0.0, f64::max));
    if half(a) == half(b) { num(a) } else { format!("{} to {}", num(a), num(b)) }
}

pub fn skeleton_lines(s: &Skeleton) -> Vec<String> {
    let mut out = Vec::new();
    for (i, n) in s.nodes.iter().enumerate() {
        let of = s.members.iter().filter(|m| m.from == i || m.to == i).count();
        out.push(format!("  node {:<3} {}  {}, a ball of {} mm fits", i + 1, place(n.at), if n.given { "runs into what is kept".into() } else if of == 1 { "an end".into() } else { format!("{of} members meet") }, num(n.d)));
    }
    for m in &s.members {
        let thick = range(m.stations.iter().map(|s| s.thick));
        let size = if m.flat() { format!("rib {thick} mm thick, {} mm wide along {}", range(m.stations.iter().map(|s| s.wide)), direction(m.across)) } else { format!("bar {} mm thick", range(m.stations.iter().map(|s| (s.thick * s.wide).sqrt()))) };
        let bend = written(m);
        let through = if bend.len() > 2 { format!(", through {}", bend[1..bend.len() - 1].iter().map(|s| place(s.at)).collect::<Vec<_>>().join(", ")) } else { String::new() };
        let size = if m.beside > 1 { format!("{} members side by side, as one {size}", m.beside) } else { size };
        out.push(format!("  member {} to {}: {size}, {} mm long{through}", m.from + 1, m.to + 1, num(m.length)));
    }
    out
}

pub fn opening_line(o: &Opening) -> String {
    let way = o.through.map_or(String::new(), |k| format!(", open through along {}", ["X", "Y", "Z"][k]));
    format!("  removed   {}  a ball of {} mm fits{way}", place(o.at), num(o.d))
}

pub fn piece_line(p: &reopenscad_form::members::Piece) -> String {
    let size = if p.wide > 1.4 * p.thick { format!("{} mm thick, {} mm wide along {}", num(p.thick), num(p.wide), direction(p.across)) } else { format!("{} mm thick", num((p.thick * p.wide).sqrt())) };
    format!("    {}  {size}, {} mm²", place(p.at), amount(p.area))
}

/// `covers` and `excess` in words, with the largest places.
pub fn held_lines(h: &Held) -> Vec<String> {
    let mut out = vec![format!("  has {:.0} % of the suggested plastic; {:.0} % of its own is where the suggestion has none (differences up to {} mm do not count)", 100.0 * h.covers, 100.0 * h.excess, amount((h.near * 100.0).round() / 100.0))];
    for (verb, list) in [("lacks", &h.lacking), ("extra", &h.extra)] {
        let least = list.first().map_or(0.0, |p| p.volume / 20.0);
        out.extend(list.iter().take(4).filter(|p| p.volume >= least).map(|p| format!("  {verb:<6} {:>6} mm³ around {}", amount(p.volume.round()), report::point(p.at.map(|x| (x * 10.0).round() / 10.0)))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use reopenscad_form::members::Station;

    #[test]
    fn a_flat_part_is_written_as_its_side_view() {
        let slab = |lo: [f64; 3], hi: [f64; 3]| {
            let v = (0..8).map(|i| [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]).collect();
            let t = vec![[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]];
            Mesh { verts: v, tris: t, src: vec![0; 12] }
        };
        let v = side_view(&slab([0.0, -6.0, -20.0], [80.0, 6.0, 20.0]), 4.0).unwrap().join(" ");
        assert!(v.contains("[80, -20]") && v.contains("[0, 20]") && v.ends_with("translate([0, 6, 0]) rotate([90, 0, 0]) linear_extrude(12) view();"), "{v}");
        assert!(side_view(&slab([0.0; 3], [20.0; 3]), 4.0).is_none(), "a cube is not flat");
    }

    #[test]
    fn a_member_is_written_as_a_strut() {
        let st = |x: f64, thick: f64, wide: f64| Station { at: [x, 0.04, 10.2], thick, wide };
        let mut m = Member { from: 0, to: 1, length: 40.0, stations: vec![st(0.0, 4.1, 4.1), st(1.0, 4.0, 4.1), st(20.0, 5.1, 5.2), st(40.0, 6.0, 6.1)], across: [0.0, -0.99, 0.1], beside: 1 };
        assert_eq!(strut(&m), "strut([[0, 0, 10], [20, 0, 10], [40, 0, 10]], d=[4, 5, 6]);");
        m.stations.iter_mut().for_each(|s| (s.thick, s.wide) = (3.1, 18.2));
        assert_eq!(strut(&m), "strut([[0, 0, 10], [20, 0, 10], [40, 0, 10]], d=3, wide=18, across=[0, 1, 0]);");
    }
}
