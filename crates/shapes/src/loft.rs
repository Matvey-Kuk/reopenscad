//! `loft([[z | frame, outline], ...], smooth=)` and `shell(wall, open=)`.
//!
//! # Matching
//!
//! A section is one outer outline and any number of holes; every section
//! must have the same number of holes, matched in the order given.
//!
//! * Plain point lists are joined point to point: counts must be equal.
//! * Outlines (from `outline([...])`) are joined item to item, so the
//!   third corner of one section meets the third corner of the next. Where
//!   an item gave a different number of points in two sections (a corner
//!   rounded with different radii, an arc of a different size), the
//!   shorter run gets extra points on its longest segments, so no section
//!   changes shape. A sharp corner that meets a rounded one repeats its
//!   point: the wall fans out from it.
//!
//! All sections must run the same way round. The first point (or item) of
//! each section is joined to the first of the next, so starting the
//! outlines at different corners twists the loft.
//!
//! # Between sections
//!
//! `smooth = false`: straight (ruled) walls. `smooth = true`: every point
//! travels on a C1 cubic through its positions in all sections
//! (Catmull-Rom with spacing by the distance between sections), cut into
//! steps by `$fe`. Sections are hit exactly.
//!
//! # Crossing
//!
//! The first and last section must be valid outlines (they are capped).
//! The finished mesh goes through the exact self-intersection test, so a
//! loft whose walls run through each other, or whose smooth curve
//! overshoots into itself, is an error and never a broken mesh.
//!
//! # Shell
//!
//! [`shell_loft`] and [`shell_extrude`] build the same solid hollow: an
//! inner skin through the exact inset (`offset(-wall)`, sharp corners) of
//! every section, a floor and a roof `wall` thick (measured along the
//! loft) where the end is closed, an open rim where it is open. The
//! inset must keep the section in one piece with all its holes, and every
//! corner of the inset must be the image of a corner of the section;
//! otherwise the wall is too thick there and the error says at which
//! section.

use crate::error::{finite, positive, Result, ShapeError};
use crate::extrude::LinearExtrudeParams;
use crate::offset::{offset, Join};
use crate::outline::ResolvedOutline;
use crate::predicates::P2;
use crate::selfx::refuse_crossing;
use crate::shape2d::{fmt_num, point_in_contour, Shape2D, Side};
use crate::skin::Skin;
use crate::tess::{sincos_deg, Tess};
use crate::transform::{Frame, V3};
use crate::v3::*;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// One outline of a loft section.
#[derive(Clone, Debug, PartialEq)]
pub enum LoftRing {
    /// A plain point list.
    Points(Vec<P2>),
    /// An outline value, with its corners.
    Outline(ResolvedOutline),
}

/// One section of a loft: where it is and its outlines.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftSection {
    /// The outlines lie in the XY plane of this frame.
    pub frame: Frame,
    /// The outer outline, then the holes.
    pub rings: Vec<LoftRing>,
}

impl LoftSection {
    /// `[z, outline]`
    pub fn at_z(z: f64, ring: LoftRing) -> LoftSection {
        LoftSection { frame: Frame { origin: [0.0, 0.0, z], ..Frame::IDENTITY }, rings: vec![ring] }
    }
    /// `[frame, outline]`
    pub fn at_frame(frame: Frame, ring: LoftRing) -> LoftSection {
        LoftSection { frame, rings: vec![ring] }
    }
    /// Adds a hole.
    pub fn hole(mut self, ring: LoftRing) -> LoftSection {
        self.rings.push(ring);
        self
    }
    /// All outlines of a shape as plain point lists.
    pub fn from_shape(frame: Frame, shape: &Shape2D) -> LoftSection {
        LoftSection { frame, rings: shape.contours().iter().map(|c| LoftRing::Points(c.clone())).collect() }
    }
}

/// `open=` of `shell`. The bottom is the first section, the top the last.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellOpen {
    Top,
    Bottom,
    Both,
    None,
}

impl ShellOpen {
    pub fn parse(s: &str) -> Result<ShellOpen> {
        match s {
            "top" => Ok(ShellOpen::Top),
            "bottom" => Ok(ShellOpen::Bottom),
            "both" => Ok(ShellOpen::Both),
            "none" => Ok(ShellOpen::None),
            _ => Err(ShapeError::param(format!("shell open must be \"top\", \"bottom\", \"both\" or \"none\", got \"{s}\""))),
        }
    }
}

/// A section after matching: every ring has the same number of points in
/// every section. Points may repeat.
struct Sec {
    frame: Frame,
    rings: Vec<Vec<P2>>,
}

/// The rings of all sections at one height.
#[derive(Clone)]
struct Level {
    /// How far along the loft.
    s: f64,
    flat: Vec<Vec<P2>>,
    space: Vec<Vec<V3>>,
}

fn dedup(ring: &[P2]) -> Vec<P2> {
    let mut out: Vec<P2> = Vec::with_capacity(ring.len());
    for p in ring {
        let p = [p[0] + 0.0, p[1] + 0.0];
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    while out.len() > 1 && out[0] == out[out.len() - 1] {
        out.pop();
    }
    out
}

/// Adds `extra` points to a run by halving, thirding ... its longest
/// segments. `lead` is the point before the run when the segment into the
/// run may be divided too.
fn densify(run: &[P2], lead: Option<P2>, target: usize) -> Vec<P2> {
    let extra = target - run.len();
    if extra == 0 {
        return run.to_vec();
    }
    // segments: (from, to), before run[i] for i >= first
    let mut segs: Vec<(P2, P2)> = Vec::new();
    if let Some(l) = lead {
        segs.push((l, run[0]));
    }
    for w in run.windows(2) {
        segs.push((w[0], w[1]));
    }
    let lens: Vec<f64> = segs.iter().map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1])).collect();
    if segs.is_empty() || lens.iter().all(|l| *l == 0.0) {
        // a single point: repeat it
        let mut out = run.to_vec();
        out.extend(std::iter::repeat_n(run[run.len() - 1], extra));
        return out;
    }
    let mut pieces = vec![1usize; segs.len()];
    for _ in 0..extra {
        let mut best = 0;
        for i in 1..segs.len() {
            if lens[i] / pieces[i] as f64 > lens[best] / pieces[best] as f64 {
                best = i;
            }
        }
        pieces[best] += 1;
    }
    let mut out: Vec<P2> = Vec::with_capacity(target);
    let offset = usize::from(lead.is_some());
    if lead.is_none() {
        out.push(run[0]);
    }
    for (i, (a, b)) in segs.iter().enumerate() {
        for k in 1..pieces[i] {
            let t = k as f64 / pieces[i] as f64;
            out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
        }
        out.push(run[i + 1 - offset]);
    }
    out
}

fn section_name(k: usize) -> String {
    format!("section {}", k + 1)
}

/// Brings all sections to matched rings, oriented outer counter-clockwise
/// and holes clockwise.
fn prepare(sections: &[LoftSection], what: &str) -> Result<Vec<Sec>> {
    if sections.len() < 2 {
        return Err(ShapeError::param(format!("{what} needs at least 2 sections, got {}", sections.len())));
    }
    let nr = sections[0].rings.len();
    if nr == 0 {
        return Err(ShapeError::param(format!("{what}: section 1 has no outline")));
    }
    for (k, s) in sections.iter().enumerate() {
        if s.rings.len() != nr {
            return Err(ShapeError::param(format!(
                "{what}: every section needs the same number of holes; section 1 has {} and {} has {}",
                nr - 1,
                section_name(k),
                s.rings.len().saturating_sub(1)
            )));
        }
        for v in s.frame.origin.iter().chain(s.frame.axes.iter().flatten()) {
            finite(&format!("{what} frame value"), *v)?;
        }
    }
    let mut secs: Vec<Sec> = sections.iter().map(|s| Sec { frame: s.frame, rings: Vec::with_capacity(nr) }).collect();
    for r in 0..nr {
        let ring_name = if r == 0 { "outline".to_string() } else { format!("hole {r}") };
        let all_outlines = sections.iter().all(|s| matches!(s.rings[r], LoftRing::Outline(_)));
        if all_outlines {
            let os: Vec<&ResolvedOutline> = sections
                .iter()
                .map(|s| match &s.rings[r] {
                    LoftRing::Outline(o) => o,
                    LoftRing::Points(_) => unreachable!("checked above"),
                })
                .collect();
            for (k, o) in os.iter().enumerate() {
                if !o.closed {
                    return Err(ShapeError::param(format!("{what}: the {ring_name} of {} is an open path; a loft needs closed outlines", section_name(k))));
                }
                if o.anchors.len() != os[0].anchors.len() {
                    return Err(ShapeError::param(format!(
                        "{what} joins outlines corner to corner, so they need the same number of items: \
                         the {ring_name} of section 1 has {} and that of {} has {}",
                        os[0].anchors.len(),
                        section_name(k),
                        o.anchors.len()
                    )));
                }
            }
            let items = os[0].anchors.len();
            let mut out: Vec<Vec<P2>> = vec![Vec::new(); os.len()];
            for j in 0..items {
                let target = os.iter().map(|o| o.anchors[j].end - o.anchors[j].start).max().unwrap_or(0);
                for (k, o) in os.iter().enumerate() {
                    let a = &o.anchors[j];
                    let run = &o.points[a.start..a.end];
                    if run.is_empty() {
                        // an item that left no point of its own: stand in with its corner
                        out[k].extend(std::iter::repeat_n(a.at, target));
                        continue;
                    }
                    // a curve ends in its written point and starts at the point before it
                    let curve = run.len() > 1 && run[run.len() - 1] == a.at;
                    let lead = if curve && !o.points.is_empty() {
                        Some(o.points[(a.start + o.points.len() - 1) % o.points.len()])
                    } else {
                        None
                    };
                    let lead = if run.len() == 1 { None } else { lead };
                    out[k].extend(densify(run, lead, target));
                }
            }
            for (k, ring) in out.into_iter().enumerate() {
                secs[k].rings.push(ring);
            }
        } else {
            let pts = |s: &LoftSection| -> Vec<P2> {
                match &s.rings[r] {
                    LoftRing::Points(p) => p.clone(),
                    LoftRing::Outline(o) => o.points.clone(),
                }
            };
            let first = pts(&sections[0]);
            for (k, s) in sections.iter().enumerate() {
                let p = pts(s);
                if p.len() != first.len() {
                    return Err(ShapeError::param(format!(
                        "{what} joins plain point lists point to point, so they need equal counts: \
                         the {ring_name} of section 1 has {} points and that of {} has {}",
                        first.len(),
                        section_name(k),
                        p.len()
                    )));
                }
                secs[k].rings.push(p);
            }
        }
        for (k, s) in secs.iter().enumerate() {
            for p in &s.rings[r] {
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return Err(ShapeError::param(format!("{what}: the {ring_name} of {} has a point that is not a finite number", section_name(k))));
                }
            }
            if dedup(&s.rings[r]).len() < 3 {
                return Err(ShapeError::geometry(format!("{what}: the {ring_name} of {} needs at least 3 different points", section_name(k))));
            }
        }
    }
    // orientation: as section 1 says, the same in all
    let first: Vec<Vec<P2>> = secs[0].rings.iter().map(|r| dedup(r)).collect();
    let shape = Shape2D::new(first.clone()).map_err(|e| ShapeError::geometry(format!("{what}: section 1 is not a valid outline: {}", e.message)))?;
    for r in 0..nr {
        let reverse = shape.contours()[r] != first[r];
        let sign0 = crate::shape2d::signed_area2(&first[r]) > 0.0;
        for (k, s) in secs.iter_mut().enumerate() {
            let a = crate::shape2d::signed_area2(&dedup(&s.rings[r]));
            if a == 0.0 {
                return Err(ShapeError::geometry(format!("{what}: an outline of {} has no area", section_name(k))));
            }
            if (a > 0.0) != sign0 {
                return Err(ShapeError::geometry(format!(
                    "{what}: {} runs the other way round than section 1 (clockwise against counter-clockwise); \
                     list its points in the same direction",
                    section_name(k)
                )));
            }
            if reverse {
                s.rings[r].reverse();
            }
        }
    }
    Ok(secs)
}

fn place(frame: &Frame, p: P2) -> V3 {
    let a = &frame.axes;
    [
        frame.origin[0] + a[0][0] * p[0] + a[1][0] * p[1] + 0.0,
        frame.origin[1] + a[0][1] * p[0] + a[1][1] * p[1] + 0.0,
        frame.origin[2] + a[0][2] * p[0] + a[1][2] * p[1] + 0.0,
    ]
}

/// Cubic through `p[k]`, `p[k + 1]` with slopes `m` over a knot step `h`.
fn hermite<const N: usize>(p0: [f64; N], p1: [f64; N], m0: [f64; N], m1: [f64; N], h: f64, t: f64) -> [f64; N] {
    let (t2, t3) = (t * t, t * t * t);
    let (h00, h10, h01, h11) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
    let mut out = [0.0; N];
    for i in 0..N {
        out[i] = h00 * p0[i] + h10 * h * m0[i] + h01 * p1[i] + h11 * h * m1[i];
    }
    out
}

/// Slopes of the C1 interpolating cubic at every knot (three-point rule,
/// one-sided parabola at the ends).
fn slopes<const N: usize>(p: &[[f64; N]], knots: &[f64]) -> Vec<[f64; N]> {
    let n = p.len();
    let d = |k: usize| -> [f64; N] {
        let h = knots[k + 1] - knots[k];
        let mut out = [0.0; N];
        for i in 0..N {
            out[i] = (p[k + 1][i] - p[k][i]) / h;
        }
        out
    };
    let mut m = Vec::with_capacity(n);
    for k in 0..n {
        let mut out = [0.0; N];
        if n == 2 {
            out = d(0);
        } else if k == 0 || k == n - 1 {
            let (a, b) = if k == 0 { (0, 1) } else { (n - 2, n - 3) };
            let (ha, hb) = (knots[a + 1] - knots[a], knots[b + 1] - knots[b]);
            let (da, db) = (d(a), d(b));
            for i in 0..N {
                out[i] = da[i] * (2.0 * ha + hb) / (ha + hb) - db[i] * ha / (ha + hb);
            }
        } else {
            let (h0, h1) = (knots[k] - knots[k - 1], knots[k + 1] - knots[k]);
            let (d0, d1) = (d(k - 1), d(k));
            for i in 0..N {
                out[i] = (d0[i] * h1 + d1[i] * h0) / (h0 + h1);
            }
        }
        m.push(out);
    }
    m
}

/// Sections to levels: the sections themselves, with steps in between when
/// smooth.
fn levels(secs: &[Sec], smooth: bool, tess: &Tess, what: &str) -> Result<Vec<Level>> {
    let space: Vec<Vec<Vec<V3>>> = secs.iter().map(|s| s.rings.iter().map(|r| r.iter().map(|p| place(&s.frame, *p)).collect()).collect()).collect();
    // distance between the middles of consecutive sections
    let middle = |rings: &Vec<Vec<V3>>| -> V3 {
        let ring = &rings[0];
        let mut c = [0.0; 3];
        for p in ring {
            c = add(c, *p);
        }
        mul(c, 1.0 / ring.len() as f64)
    };
    let mut knots = vec![0.0f64];
    for k in 1..secs.len() {
        let step = len(sub(middle(&space[k]), middle(&space[k - 1])));
        // sections that only differ in shape still need a step to travel
        let mut far = 0.0f64;
        for (a, b) in space[k].iter().flatten().zip(space[k - 1].iter().flatten()) {
            far = far.max(len(sub(*a, *b)));
        }
        if !(far > 0.0) {
            return Err(ShapeError::geometry(format!("{what}: {} is the same as {}", section_name(k), section_name(k - 1))));
        }
        knots.push(knots[k - 1] + if step > 0.0 { step } else { far });
    }
    let level_of = |k: usize| Level { s: knots[k], flat: secs[k].rings.clone(), space: space[k].clone() };
    if !smooth || secs.len() == 2 {
        return Ok((0..secs.len()).map(level_of).collect());
    }
    // slopes per point
    let nr = secs[0].rings.len();
    let mut m3: Vec<Vec<Vec<V3>>> = vec![Vec::with_capacity(nr); secs.len()];
    let mut m2: Vec<Vec<Vec<P2>>> = vec![Vec::with_capacity(nr); secs.len()];
    for r in 0..nr {
        let n = secs[0].rings[r].len();
        for k in 0..secs.len() {
            m3[k].push(Vec::with_capacity(n));
            m2[k].push(Vec::with_capacity(n));
        }
        for i in 0..n {
            let p3: Vec<V3> = (0..secs.len()).map(|k| space[k][r][i]).collect();
            let p2: Vec<P2> = (0..secs.len()).map(|k| secs[k].rings[r][i]).collect();
            for (k, m) in slopes(&p3, &knots).into_iter().enumerate() {
                m3[k][r].push(m);
            }
            for (k, m) in slopes(&p2, &knots).into_iter().enumerate() {
                m2[k][r].push(m);
            }
        }
    }
    let mut out: Vec<Level> = Vec::new();
    out.push(level_of(0));
    for k in 0..secs.len() - 1 {
        let h = knots[k + 1] - knots[k];
        // how far the curves leave their chords
        let mut bow = 0.0f64;
        for r in 0..nr {
            for i in 0..space[k][r].len() {
                let (p0, p1) = (space[k][r][i], space[k + 1][r][i]);
                let b1 = axpy(p0, m3[k][r][i], h / 3.0);
                let b2 = axpy(p1, m3[k + 1][r][i], -h / 3.0);
                let dd = |a: V3, b: V3, c: V3| len(add(sub(a, mul(b, 2.0)), c));
                bow = bow.max(dd(p0, b1, b2)).max(dd(b1, b2, p1));
            }
        }
        let steps = match tess.fn_ {
            Some(f) => (f / 4).max(2) as usize,
            None => ((0.75 * bow / tess.fe).sqrt().ceil() as usize).clamp(1, 1024),
        };
        for j in 1..steps {
            let t = j as f64 / steps as f64;
            let mut lv = Level { s: knots[k] + h * t, flat: Vec::with_capacity(nr), space: Vec::with_capacity(nr) };
            for r in 0..nr {
                let n = space[k][r].len();
                lv.space.push((0..n).map(|i| hermite(space[k][r][i], space[k + 1][r][i], m3[k][r][i], m3[k + 1][r][i], h, t)).collect());
                lv.flat.push((0..n).map(|i| hermite(secs[k].rings[r][i], secs[k + 1].rings[r][i], m2[k][r][i], m2[k + 1][r][i], h, t)).collect());
            }
            out.push(lv);
        }
        out.push(level_of(k + 1));
    }
    Ok(out)
}

/// `loft(sections, smooth=)`.
pub fn loft(sections: &[LoftSection], smooth: bool, tess: &Tess, src: SourceId) -> Result<Mesh> {
    let secs = prepare(sections, "loft")?;
    let lv = levels(&secs, smooth, tess, "loft")?;
    let mut skin = Skin::default();
    for w in lv.windows(2) {
        for (a, b) in w[0].space.iter().zip(&w[1].space) {
            skin.strip(a, b, false);
        }
    }
    let last = lv.len() - 1;
    skin.cap(&lv[0].flat, &lv[0].space, true, "loft: section 1")?;
    skin.cap(&lv[last].flat, &lv[last].space, false, &format!("loft: {}", section_name(sections.len() - 1)))?;
    let mesh = skin.finish(src, "loft")?;
    refuse_crossing(mesh, "loft", "sections must not cross each other; check their order, direction and starting corners")
}

/// The inset of a section as rings matched point for point with the
/// section's own rings.
fn inset_rings(rings: &[Vec<P2>], wall: f64, tess: &Tess, name: &str) -> Result<Vec<Vec<P2>>> {
    let clean: Vec<Vec<P2>> = rings.iter().map(|r| dedup(r)).collect();
    let shape = Shape2D::new(clean.clone()).map_err(|e| ShapeError::geometry(format!("shell: {name} is not a valid outline: {}", e.message)))?;
    let thick = |why: &str| ShapeError::limit(format!("shell wall {} is too thick at {name}: {why}", fmt_num(wall)));
    let inner = offset(&shape, -wall, Join::Miter, tess)?;
    if inner.is_empty() {
        return Err(thick("nothing is left inside"));
    }
    if inner.contours().len() != rings.len() {
        return Err(thick(&format!(
            "the inside would fall into {} outlines where the section has {} (a neck closes, or a hole reaches another outline)",
            inner.contours().len(),
            rings.len()
        )));
    }
    // which inner outline belongs to which ring
    let mut used = vec![false; rings.len()];
    let mut out: Vec<Vec<P2>> = Vec::with_capacity(rings.len());
    let size = shape.bounds().map_or(1.0, |b| (b[1][0] - b[0][0]).max(b[1][1] - b[0][1]));
    for (r, ring) in rings.iter().enumerate() {
        let ccw = crate::shape2d::signed_area2(&clean[r]) > 0.0;
        let found = inner.contours().iter().enumerate().position(|(c, ic)| {
            if used[c] || (crate::shape2d::signed_area2(ic) > 0.0) != ccw {
                return false;
            }
            if ccw {
                point_in_contour(ic[0], &clean[r]) == Side::Inside
            } else {
                point_in_contour(clean[r][0], ic) == Side::Inside
            }
        });
        let Some(c) = found else { return Err(thick("the inside no longer follows every outline of the section")) };
        used[c] = true;
        let Some(mapped) = follow_inset(ring, &inner.contours()[c], wall, size) else {
            return Err(thick(
                "the inside gets corners that the section does not have (a very sharp inside corner), or loses its order",
            ));
        };
        out.push(mapped);
    }
    Ok(out)
}

/// Corners of a closed ring: the indices where it really turns. The edges
/// between two corners form one straight line.
fn corners(ring: &[P2]) -> Vec<usize> {
    let n = ring.len();
    (0..n)
        .filter(|&i| {
            let (a, p, b) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            let (u, v) = ([p[0] - a[0], p[1] - a[1]], [b[0] - p[0], b[1] - p[1]]);
            let (lu, lv) = (u[0].hypot(u[1]), v[0].hypot(v[1]));
            let cross = u[0] * v[1] - u[1] * v[0];
            let dot = u[0] * v[0] + u[1] * v[1];
            !(cross.abs() <= 1e-9 * lu * lv && dot > 0.0)
        })
        .collect()
}

/// For every point of `ring` (points may repeat) the point of its inset
/// `inner` it belongs to: corners go to the corner where the insets of
/// their two edges meet; where edges have vanished, to the corner that
/// replaced them; points along a straight edge go straight across.
/// `None` when the inset's edges are not the section's edges in order.
fn follow_inset(ring: &[P2], inner: &[P2], wall: f64, size: f64) -> Option<Vec<P2>> {
    // distinct points and where each full index went
    let mut uniq: Vec<P2> = Vec::with_capacity(ring.len());
    let mut of_full: Vec<usize> = Vec::with_capacity(ring.len());
    for p in ring {
        if uniq.last() != Some(p) {
            uniq.push(*p);
        }
        of_full.push(uniq.len() - 1);
    }
    while uniq.len() > 1 && uniq[0] == uniq[uniq.len() - 1] {
        uniq.pop();
        let last = uniq.len();
        for k in of_full.iter_mut() {
            if *k == last {
                *k = 0;
            }
        }
    }
    let (c, d) = (corners(&uniq), corners(inner));
    let (nc, nd) = (c.len(), d.len());
    if nc < 3 || nd < 3 {
        return None;
    }
    let tol = 1e-7 * size.max(wall);
    // which line of the section each line of the inset is
    let mut line_of: Vec<usize> = Vec::with_capacity(nd);
    let mut inset_of: Vec<Option<usize>> = vec![None; nc];
    for m in 0..nd {
        let (u, v) = (inner[d[m]], inner[d[(m + 1) % nd]]);
        let mut best: Option<(f64, usize)> = None;
        for l in 0..nc {
            let (a, b) = (uniq[c[l]], uniq[c[(l + 1) % nc]]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len = dx.hypot(dy);
            let (dx, dy) = (dx / len, dy / len);
            if (v[0] - u[0]) * dx + (v[1] - u[1]) * dy <= 0.0 {
                continue;
            }
            // to the left of the edge, by the wall
            let off = |p: P2| -(p[0] - a[0]) * dy + (p[1] - a[1]) * dx;
            if (off(u) - wall).abs() > tol || (off(v) - wall).abs() > tol {
                continue;
            }
            let along = |p: P2| (p[0] - a[0]) * dx + (p[1] - a[1]) * dy;
            let overlap = along(v).min(len) - along(u).max(0.0);
            if best.is_none_or(|(o, _)| overlap > o) {
                best = Some((overlap, l));
            }
        }
        let (_, l) = best?;
        if inset_of[l].is_some() {
            return None;
        }
        inset_of[l] = Some(m);
        line_of.push(l);
    }
    // in the same order round
    if (0..nd).filter(|&m| line_of[(m + 1) % nd] < line_of[m]).count() != 1 {
        return None;
    }
    // the line each distinct point lies on (for a corner: the line it starts)
    let mut q: Vec<P2> = vec![[0.0; 2]; uniq.len()];
    for l in 0..nc {
        let (from, to) = (c[l], c[(l + 1) % nc]);
        let count = (to + uniq.len() - from - 1) % uniq.len() + 1;
        // the corner at the start of line l: between the surviving lines around it
        let after = (0..nc).map(|k| (l + k) % nc).find(|x| inset_of[*x].is_some())?;
        q[from] = inner[d[inset_of[after]?]];
        // points along the line
        for k in 1..count {
            let i = (from + k) % uniq.len();
            q[i] = match inset_of[l] {
                Some(m) => {
                    let (u, v) = (inner[d[m]], inner[d[(m + 1) % nd]]);
                    let (dx, dy) = (v[0] - u[0], v[1] - u[1]);
                    let t = (((uniq[i][0] - u[0]) * dx + (uniq[i][1] - u[1]) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                    if t == 0.0 {
                        u
                    } else if t == 1.0 {
                        v
                    } else {
                        [u[0] + dx * t, u[1] + dy * t]
                    }
                }
                // the line is gone: its points go to the corner after it
                None => {
                    let next = (1..=nc).map(|k| (l + k) % nc).find(|x| inset_of[*x].is_some())?;
                    inner[d[inset_of[next]?]]
                }
            };
        }
    }
    Some(of_full.iter().map(|k| q[*k]).collect())
}

/// `shell(wall, open=) loft(...)`: the loft as a hollow part.
pub fn shell_loft(sections: &[LoftSection], smooth: bool, wall: f64, open: ShellOpen, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("shell wall", wall)?;
    let mut secs = prepare(sections, "shell")?;
    let nr = secs[0].rings.len();
    for (k, s) in secs.iter_mut().enumerate() {
        let inner = inset_rings(&s.rings, wall, tess, &section_name(k))?;
        s.rings.extend(inner);
    }
    let lv = levels(&secs, smooth, tess, "shell")?;
    let last = lv.len() - 1;
    let total = lv[last].s;
    let (open_bottom, open_top) = (matches!(open, ShellOpen::Bottom | ShellOpen::Both), matches!(open, ShellOpen::Top | ShellOpen::Both));
    let from = if open_bottom { 0.0 } else { wall };
    let to = if open_top { total } else { total - wall };
    if !(to - from > 1e-9 * total) {
        return Err(ShapeError::limit(format!(
            "shell wall {} leaves no room inside: the part is only {} long between its first and last section",
            fmt_num(wall),
            fmt_num((total * 1000.0).round() / 1000.0)
        )));
    }
    // the levels of the cavity: cut at `from` and `to`
    let at = |s: f64| -> Level {
        let k = (1..=last).find(|k| lv[*k].s >= s).unwrap_or(last);
        let (a, b) = (&lv[k - 1], &lv[k]);
        let t = ((s - a.s) / (b.s - a.s)).clamp(0.0, 1.0);
        if t == 0.0 {
            return a.clone();
        }
        if t == 1.0 {
            return b.clone();
        }
        Level {
            s,
            flat: a.flat.iter().zip(&b.flat).map(|(x, y)| x.iter().zip(y).map(|(p, q)| [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]).collect()).collect(),
            space: a.space.iter().zip(&b.space).map(|(x, y)| x.iter().zip(y).map(|(p, q)| axpy(*p, sub(*q, *p), t)).collect()).collect(),
        }
    };
    let mut cavity: Vec<Level> = vec![at(from)];
    cavity.extend(lv.iter().filter(|l| l.s > from && l.s < to).cloned());
    cavity.push(at(to));

    let mut skin = Skin::default();
    for w in lv.windows(2) {
        for r in 0..nr {
            skin.strip(&w[0].space[r], &w[1].space[r], false);
        }
    }
    for w in cavity.windows(2) {
        for r in nr..2 * nr {
            skin.strip(&w[0].space[r], &w[1].space[r], true);
        }
    }
    let rev = |v: &[Vec<P2>]| -> Vec<Vec<P2>> { v.iter().map(|c| c.iter().rev().copied().collect()).collect() };
    let rev3 = |v: &[Vec<V3>]| -> Vec<Vec<V3>> { v.iter().map(|c| c.iter().rev().copied().collect()).collect() };
    for (end, is_open, flip) in [(0usize, open_bottom, true), (last, open_top, false)] {
        let name = if end == 0 { "shell: section 1".to_string() } else { format!("shell: {}", section_name(sections.len() - 1)) };
        let l = &lv[end];
        if is_open {
            // the rim: between the outline and its inset
            let mut flat: Vec<Vec<P2>> = l.flat[..nr].to_vec();
            flat.extend(rev(&l.flat[nr..]));
            let mut space: Vec<Vec<V3>> = l.space[..nr].to_vec();
            space.extend(rev3(&l.space[nr..]));
            skin.cap(&flat, &space, flip, &name)?;
        } else {
            skin.cap(&l.flat[..nr], &l.space[..nr], flip, &name)?;
            let c = if end == 0 { &cavity[0] } else { &cavity[cavity.len() - 1] };
            skin.cap(&c.flat[nr..], &c.space[nr..], !flip, &format!("{name} (inside)"))?;
        }
    }
    let mesh = skin.finish(src, "shell")?;
    refuse_crossing(mesh, "shell", "the wall is too thick for the shape somewhere between two sections, or the loft crosses itself")
}

/// `shell(wall, open=) linear_extrude(...) shape`: the extrusion as a
/// hollow part. Twist and scale are followed.
///
/// With `chamfer=` or `fillet=` the inner skin follows the treated outer
/// skin at `wall`, measured square to the surface:
///
/// * the sides are inset by `wall` (sharp corners stay sharp, like the
///   plain shell);
/// * closed end, fillet `r`: the inside is rounded with `r - wall`
///   (sharp when the wall is thicker than the fillet);
/// * closed end, chamfer `c`: the inside gets the parallel chamfer, which
///   is `c - 0.586 wall` wide (sharp when that is not positive); a flare
///   (`c < 0`) of `|c| - 1.414 wall`;
/// * open end, chamfer `c`: the inner skin runs parallel to the chamfer
///   down to the end plane, so the rim is flat, lies in the end plane and
///   is `1.414 wall` wide; a flare likewise, as far as it reaches inside
///   (`|c| - 0.414 wall`);
/// * open end, fillet `r`: the inside is rounded with `r - wall` and the
///   opening is the outline inset by `r` (by `wall` when the wall is
///   thicker): the rounded edge turns in under the part and ends in a lip
///   `wall` thick.
///
/// The treated shell is made as the solid extrusion minus the cavity
/// (exact boolean). Rim treatments together with twist or scale are
/// refused.
pub fn shell_extrude(shape: &Shape2D, p: &LinearExtrudeParams, wall: f64, open: ShellOpen, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("shell wall", wall)?;
    finite("linear_extrude h", p.h)?;
    if !(p.h > 0.0) {
        return Err(ShapeError::param(format!("linear_extrude h must be greater than 0, got {}", fmt_num(p.h))));
    }
    if shape.is_empty() {
        return Err(ShapeError::geometry("shell needs an extrusion of a 2D shape, got an empty one"));
    }
    if p.chamfer != [0.0, 0.0] || p.fillet != [0.0, 0.0] {
        return shell_extrude_rims(shape, p, wall, open, tess, src);
    }
    finite("linear_extrude twist", p.twist)?;
    for s in p.scale {
        finite("linear_extrude scale", s)?;
        if !(s > 0.0) {
            return Err(ShapeError::limit("shell of an extrusion that tapers to nothing (scale = 0) is not supported"));
        }
    }
    let mut far = 0.0f64;
    let mut edge = 0.0f64;
    for c in shape.contours() {
        for (i, q) in c.iter().enumerate() {
            far = far.max(q[0].hypot(q[1]));
            let n = c[(i + 1) % c.len()];
            edge = edge.max((n[0] - q[0]).hypot(n[1] - q[1]));
        }
    }
    let grow = p.scale[0].max(p.scale[1]).max(1.0);
    let slices = match p.slices {
        Some(s) => s.max(1),
        None => {
            // the same rule as linear_extrude
            let arcs = if p.twist != 0.0 { tess.arc_segments(far * grow, p.twist.abs()) } else { 1 };
            let warp = if tess.fn_.is_none() {
                let turn = edge * grow * p.twist.abs().to_radians() + edge * (p.scale[0] - p.scale[1]).abs();
                (turn / (4.0 * tess.fe)).ceil().clamp(1.0, 1e6) as u32
            } else {
                1
            };
            arcs.max(warp)
        }
    };
    if slices > 100_000 {
        return Err(ShapeError::limit("shell: the twisted extrusion needs more than 100000 layers at this $fe; set slices= or use a larger $fe"));
    }
    let z0 = if p.center { -p.h / 2.0 } else { 0.0 };
    let mut sections: Vec<LoftSection> = Vec::with_capacity(slices as usize + 1);
    for k in 0..=slices {
        let t = k as f64 / slices as f64;
        let (sx, sy) = (1.0 + (p.scale[0] - 1.0) * t, 1.0 + (p.scale[1] - 1.0) * t);
        let (c, s) = if p.twist != 0.0 { sincos_deg(-p.twist * t) } else { (1.0, 0.0) };
        let rings = shape
            .contours()
            .iter()
            .map(|ring| {
                LoftRing::Points(
                    ring.iter()
                        .map(|q| {
                            let (x, y) = (q[0] * sx, q[1] * sy);
                            [x * c - y * s + 0.0, x * s + y * c + 0.0]
                        })
                        .collect(),
                )
            })
            .collect();
        sections.push(LoftSection { frame: Frame { origin: [0.0, 0.0, z0 + p.h * t], ..Frame::IDENTITY }, rings });
    }
    shell_loft(&sections, false, wall, open, tess, src).map_err(|mut e| {
        // sections are layers here
        if slices == 1 {
            e.message = e.message.replace("section 1", "the bottom").replace("section 2", "the top");
        }
        e
    })
}

/// The shell of an extrusion with treated rims: see [`shell_extrude`].
fn shell_extrude_rims(shape: &Shape2D, p: &LinearExtrudeParams, wall: f64, open: ShellOpen, tess: &Tess, src: SourceId) -> Result<Mesh> {
    use crate::extrude::linear_extrude;
    if p.twist != 0.0 || p.scale != [1.0, 1.0] {
        return Err(ShapeError::limit(
            "shell of an extrusion with chamfer= or fillet= together with twist= or scale= is not supported; \
             drop the rim treatment or the twist and scale",
        ));
    }
    let outer = linear_extrude(shape, p, tess, src)?;
    let inner = crate::offset::offset(shape, -wall, crate::offset::Join::Miter, tess)?;
    if inner.is_empty() {
        return Err(ShapeError::geometry(format!("shell: the wall of {} leaves no room inside the shape", fmt_num(wall))));
    }
    let (open_bottom, open_top) = match open {
        ShellOpen::Top => (false, true),
        ShellOpen::Bottom => (true, false),
        ShellOpen::Both => (true, true),
        ShellOpen::None => (false, false),
    };
    let z0 = if p.center { -p.h / 2.0 } else { 0.0 };
    let root2 = std::f64::consts::SQRT_2;
    // per end: where the cavity starts (measured in from the end), its chamfer and fillet, and a neck to the outside
    let mut start = [0.0f64; 2];
    let mut chamfer = [0.0f64; 2];
    let mut fillet = [0.0f64; 2];
    let mut neck: [Option<f64>; 2] = [None, None];
    for (i, is_open) in [open_bottom, open_top].into_iter().enumerate() {
        let (c, r) = (p.chamfer[i], p.fillet[i]);
        if is_open {
            if r > wall {
                start[i] = wall;
                fillet[i] = r - wall;
                neck[i] = Some(r);
            } else if c > 0.0 {
                chamfer[i] = c + (root2 - 1.0) * wall;
                if crate::offset::offset(shape, -(c + root2 * wall), crate::offset::Join::Miter, tess)?.is_empty() {
                    return Err(ShapeError::geometry(format!(
                        "shell: the chamfer of {} at the open {} closes the opening completely with a wall of {}; open the other end, or use a smaller chamfer or a thinner wall",
                        fmt_num(c),
                        if i == 0 { "bottom" } else { "top" },
                        fmt_num(wall)
                    )));
                }
            } else if c < 0.0 {
                chamfer[i] = -(-c - (root2 - 1.0) * wall).max(0.0);
            }
        } else {
            start[i] = wall;
            if r > 0.0 {
                fillet[i] = (r - wall).max(0.0);
            } else if c > 0.0 {
                chamfer[i] = (c - (2.0 - root2) * wall).max(0.0);
            } else if c < 0.0 {
                chamfer[i] = -(-c - root2 * wall).max(0.0);
            }
        }
    }
    let h = p.h - start[0] - start[1];
    if !(h > 0.0) {
        return Err(ShapeError::geometry(format!("shell: the wall of {} leaves no room inside: the extrusion is only {} high", fmt_num(wall), fmt_num(p.h))));
    }
    let named = |mut e: ShapeError| {
        e.message = format!("shell: the inside of the treated rim cannot be built ({}); use a thinner wall or a smaller chamfer or fillet", e.message);
        e
    };
    let mut q = LinearExtrudeParams::new(h);
    q.chamfer = chamfer;
    q.fillet = fillet;
    let cavity = linear_extrude(&inner, &q, tess, src).map_err(named)?;
    let mut cavity = crate::transform::translate(&cavity, [0.0, 0.0, z0 + start[0]])?;
    if open_top && neck[1].is_none() {
        // the cavity must end exactly in the end plane, not a rounding error short of it
        let top = cavity.verts.iter().map(|v| v[2]).fold(f64::NEG_INFINITY, f64::max);
        for v in cavity.verts.iter_mut().filter(|v| v[2] == top) {
            v[2] = z0 + p.h;
        }
    }
    let bool_err = |e: reopenscad_geom::BoolError| ShapeError::geometry(format!("shell: {e}"));
    for (i, n) in neck.into_iter().enumerate() {
        let Some(r) = n else { continue };
        // the opening: the outline inset by the fillet, from the end plane into the cavity
        let mouth = crate::offset::offset(shape, -r, crate::offset::Join::Miter, tess)?;
        if mouth.is_empty() {
            return Err(ShapeError::geometry(format!(
                "shell: the fillet of {} at the open {} closes the opening completely; open the other end or use a smaller fillet",
                fmt_num(r),
                if i == 0 { "bottom" } else { "top" }
            )));
        }
        let reach = wall + 0.5 * fillet[i].min(h);
        // one unit past the end plane, so that nothing has to coincide there
        let plug = linear_extrude(&mouth, &LinearExtrudeParams::new(reach + 1.0), tess, src)?;
        let z = if i == 0 { z0 - 1.0 } else { z0 + p.h - reach };
        let plug = crate::transform::translate(&plug, [0.0, 0.0, z])?;
        cavity = reopenscad_geom::boolean(&cavity, &plug, reopenscad_geom::Op::Union).map_err(bool_err)?;
    }
    let mesh = reopenscad_geom::boolean(&outer, &cavity, reopenscad_geom::Op::Difference).map_err(bool_err)?;
    mesh.validate().map_err(|e| ShapeError::geometry(format!("shell: the result is not a valid solid ({e})")))?;
    Ok(mesh)
}
