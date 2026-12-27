//! `split(part, at=frame, pins=, fit=)`: cuts a part into pieces that plug
//! together.
//!
//! # Cutting
//!
//! Every frame cuts along its XY plane, in the order given, with the exact
//! mesh boolean. A cut that separates more than two bodies (a U cut across
//! both legs) gives one piece per body; the note list of the result says
//! so. A plane that does not cut anything is an error.
//!
//! # Order and names
//!
//! Pieces are numbered `"1"`, `"2"`, ... After a cut, the bodies below the
//! plane (the frame's -Z side) come before the bodies above it; bodies on
//! the same side are ordered by where their middle lies along the frame's
//! X, then Y, then Z. A later cut replaces each piece it cuts by its parts
//! in the same manner, in place.
//!
//! # Pins
//!
//! All cuts are made first; pins come after, so no later cut runs through
//! an earlier pin. Wherever a piece below a plane meets a piece above it,
//! each connected area of that face gets `pins` pins. A pin is a round peg
//! that is part of the piece below the plane, standing up from the cut
//! face, with a chamfered tip; the piece above has the matching hole.
//!
//! * Diameter: half the radius of the largest circle that fits in the cut
//!   face, at least 2 and at most 8 mm, reduced if needed so that the hole
//!   keeps `wall` (default 1.2 mm, at least 0.2) of material around it. Below 1.5 mm it
//!   is refused. `pin_d` overrides the rule.
//! * Length: equal to the diameter (`pin_len` overrides). When the piece
//!   above is too thin for the hole, three quarters and then half of that
//!   are tried, unless the length was given.
//! * Hole: radius larger by `fit`, deeper by `fit` or 0.2 mm, whichever is
//!   more, with a small lead-in at the mouth (at most half of `wall` and
//!   0.6 mm). Its facets lie outside the true circle, so the fit is never
//!   tighter than asked.
//! * Tip chamfer: a sixth of the diameter, at most a third of the length.
//! * Place: inside the cut face shrunk by hole radius + `wall`; one pin
//!   sits at the deepest point of the face, several are spread as far
//!   apart as possible (the two furthest apart, then always the place
//!   furthest from the pins already set), chosen among points on the rim
//!   of that shrunk face and on three rims further in. When spreading
//!   does not reach the number asked for, the first places in that list
//!   that keep their distance are taken instead. Every hole is then tested in the solid, not only
//!   on the face: the hole plus `wall` all round and beyond its bottom
//!   must lie inside the piece (an exact boolean), so a hole never breaks
//!   out of a wall that slopes away under the face.
//!
//! If a cut face has no room, the split fails and the error says how large
//! a pin would fit.
//!
//! # Printing
//!
//! Every piece comes with the direction that should face the bed: a piece
//! with holes lies on its cut face; a piece with pegs lies on the side
//! opposite its cut face, pegs up. The caller may override it.

use crate::bool2d::FxMap;
use crate::error::{finite, Result, ShapeError};
use crate::offset::{offset, Join};
use crate::predicates::P2;
use crate::project::projection;
use crate::revolve::{cylinder, rotate_extrude, CylinderParams, RotateExtrudeParams};
use crate::shape2d::{fmt_num, point_in_contour, polygon, Shape2D, Side};
use crate::solids::half;
use crate::tess::Tess;
use crate::transform::{transform, Affine, Frame, V3};
use crate::v3::*;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::{boolean, Mesh, Op};

/// Clearance used when none is given: 0.2 mm on the radius.
pub const SPLIT_FIT: f64 = 0.2;

/// Parameters of [`split`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitParams {
    /// Pins per connected area of every cut face. 0: just cut.
    pub pins: u32,
    /// Clearance between peg and hole, on the radius.
    pub fit: f64,
    /// Pin diameter; `None` for the rule in the module documentation.
    pub pin_d: Option<f64>,
    /// How far the peg stands out; `None` for the rule.
    pub pin_len: Option<f64>,
    /// Least material around every hole.
    pub wall: f64,
}

impl SplitParams {
    pub fn new(pins: u32, fit: f64) -> SplitParams {
        SplitParams { pins, fit, pin_d: None, pin_len: None, wall: 1.2 }
    }
    pub fn pin_d(mut self, d: f64) -> Self {
        self.pin_d = Some(d);
        self
    }
    pub fn pin_len(mut self, l: f64) -> Self {
        self.pin_len = Some(l);
        self
    }
    pub fn wall(mut self, w: f64) -> Self {
        self.wall = w;
        self
    }
}

/// How a piece meets one cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PieceCut {
    /// Index into the `cuts` given to [`split`].
    pub cut: usize,
    /// The piece is on the frame's +Z side (it has the holes).
    pub above: bool,
    pub pegs: u32,
    pub holes: u32,
}

/// One piece of a split part.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// `"1"`, `"2"`, ...
    pub name: String,
    pub mesh: Mesh,
    /// The cuts this piece has a face on.
    pub cuts: Vec<PieceCut>,
    /// Suggested print orientation: this direction of the piece should
    /// face the bed.
    pub print_down: V3,
    /// The same as a rotation that turns `print_down` to -Z.
    pub print_rotation: Affine,
}

/// One pin, for reports and drawings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplitPin {
    pub cut: usize,
    /// Centre of the pin on the cut plane.
    pub at: V3,
    /// Direction the peg points (the frame's +Z).
    pub axis: V3,
    pub d: f64,
    pub length: f64,
}

/// The result of [`split`].
#[derive(Clone, Debug, PartialEq)]
pub struct Split {
    pub pieces: Vec<Piece>,
    pub pins: Vec<SplitPin>,
    /// Things worth telling the user (a cut that gave more than two pieces).
    pub notes: Vec<String>,
}

/// The separate bodies of a mesh (connected through shared vertices), in
/// the order of their first triangle. A closed cavity stays with the body
/// it is in.
pub fn components(mesh: &Mesh) -> Vec<Mesh> {
    let nv = mesh.verts.len();
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    }
    for t in &mesh.tris {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut index: FxMap<u32, usize> = FxMap::default();
    let mut out: Vec<Mesh> = Vec::new();
    let mut remap: Vec<u32> = vec![u32::MAX; nv];
    for (t, s) in mesh.tris.iter().zip(&mesh.src) {
        let root = find(&mut parent, t[0]);
        let ci = *index.entry(root).or_insert_with(|| {
            out.push(Mesh::default());
            out.len() - 1
        });
        let m = &mut out[ci];
        let mut tri = [0u32; 3];
        for k in 0..3 {
            let v = t[k] as usize;
            if remap[v] == u32::MAX {
                remap[v] = m.verts.len() as u32;
                m.verts.push(mesh.verts[v]);
            }
            tri[k] = remap[v];
        }
        m.tris.push(tri);
        m.src.push(*s);
    }
    // a shell turned inside out is a cavity: it belongs to the smallest body around it
    let volumes: Vec<f64> = out.iter().map(Mesh::volume).collect();
    if volumes.iter().all(|v| *v > 0.0) {
        return out;
    }
    let mut owner: Vec<Option<usize>> = vec![None; out.len()];
    for (ci, c) in out.iter().enumerate() {
        if volumes[ci] > 0.0 {
            continue;
        }
        let [a, b, d] = c.tri(0);
        let p = mul(add(add(a, b), d), 1.0 / 3.0);
        for (oi, o) in out.iter().enumerate() {
            if volumes[oi] > 0.0 && owner[ci].is_none_or(|x| volumes[oi] < volumes[x]) && inside(o, p) {
                owner[ci] = Some(oi);
            }
        }
    }
    let mut merged: Vec<Mesh> = Vec::new();
    let mut place: Vec<usize> = vec![usize::MAX; out.len()];
    for (ci, c) in out.iter().enumerate() {
        if owner[ci].is_none() {
            place[ci] = merged.len();
            merged.push(c.clone());
        }
    }
    for (ci, c) in out.iter().enumerate() {
        if let Some(o) = owner[ci] {
            let m = &mut merged[place[o]];
            let base = m.verts.len() as u32;
            m.verts.extend(&c.verts);
            m.tris.extend(c.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
            m.src.extend(&c.src);
        }
    }
    merged
}

/// Is the point inside the closed mesh? (Plain arithmetic along a ray in
/// a direction no model edge is likely to share: for points well away from
/// the surface.)
fn inside(mesh: &Mesh, p: V3) -> bool {
    const D: V3 = [0.381_966_011, 0.224_744_871, 0.896_575_472];
    let mut crossings = 0;
    for t in 0..mesh.tris.len() {
        let [a, b, c] = mesh.tri(t);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let h = cross(D, e2);
        let det = dot(e1, h);
        if det == 0.0 {
            continue;
        }
        let s = sub(p, a);
        let u = dot(s, h) / det;
        if !(0.0..=1.0).contains(&u) {
            continue;
        }
        let q = cross(s, e1);
        let v = dot(D, q) / det;
        if v < 0.0 || u + v > 1.0 {
            continue;
        }
        if dot(e2, q) / det > 0.0 {
            crossings += 1;
        }
    }
    crossings % 2 == 1
}

fn inverse(f: &Frame) -> Affine {
    let a = &f.axes;
    Affine([
        [a[0][0], a[0][1], a[0][2], -dot(a[0], f.origin)],
        [a[1][0], a[1][1], a[1][2], -dot(a[1], f.origin)],
        [a[2][0], a[2][1], a[2][2], -dot(a[2], f.origin)],
    ])
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// The connected areas of a shape: each outer outline with its holes.
fn areas(shape: &Shape2D) -> Vec<Shape2D> {
    let cs = shape.contours();
    let outer: Vec<usize> = (0..cs.len()).filter(|i| crate::shape2d::signed_area2(&cs[*i]) > 0.0).collect();
    let mut groups: Vec<Vec<Vec<P2>>> = outer.iter().map(|i| vec![cs[*i].clone()]).collect();
    for (i, c) in cs.iter().enumerate() {
        if outer.contains(&i) {
            continue;
        }
        // the smallest outer outline around it
        let mut best: Option<(f64, usize)> = None;
        for (g, &o) in outer.iter().enumerate() {
            if point_in_contour(c[0], &cs[o]) != Side::Outside {
                let a = crate::shape2d::signed_area2(&cs[o]);
                if best.is_none_or(|(b, _)| a < b) {
                    best = Some((a, g));
                }
            }
        }
        if let Some((_, g)) = best {
            groups[g].push(c.clone());
        }
    }
    groups.into_iter().map(Shape2D::from_valid).collect()
}

/// Radius of the largest circle that fits in the shape, and its centre.
fn deepest(shape: &Shape2D, tess: &Tess) -> Result<(f64, P2)> {
    let Some(b) = shape.bounds() else { return Ok((0.0, [0.0; 2])) };
    let mut lo = 0.0;
    let mut hi = (b[1][0] - b[0][0]).min(b[1][1] - b[0][1]) / 2.0;
    let mut at = shape.contours()[0][0];
    for _ in 0..28 {
        let mid = (lo + hi) / 2.0;
        let inner = offset(shape, -mid, Join::Round, tess)?;
        if inner.is_empty() {
            hi = mid;
        } else {
            lo = mid;
            // middle of what is left
            let pts: Vec<P2> = inner.contours().iter().flatten().copied().collect();
            let n = pts.len() as f64;
            let c = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
            // of the largest leftover outline only, when there are several
            at = if inner.contours().len() == 1 { c } else { inner.contours()[0][0] };
        }
    }
    // the bisection stops a hair short; a millionth is far below anything printable
    Ok(((lo * 1e6).round() / 1e6, at))
}

/// The radius that must be solid around a pin centre: hole radius plus
/// wall, measured to the corners of the faceted hole and of the test
/// cylinder (both lie outside the true circle).
fn need(d: f64, fit: f64, wall: f64, tess: &Tess) -> f64 {
    let hole_r = d / 2.0 + fit.max(0.0);
    let n = tess.segments(hole_r) as f64;
    (hole_r + wall) / (std::f64::consts::PI / n).cos()
}

struct PinSize {
    r: f64,
    hole_r: f64,
    length: f64,
    depth: f64,
    chamfer: f64,
}

/// `split`. See the module documentation for every rule.
///
/// `src` marks the new surfaces (cut faces, pegs and holes).
pub fn split(mesh: &Mesh, cuts: &[Frame], p: &SplitParams, tess: &Tess, src: SourceId) -> Result<Split> {
    finite("split fit", p.fit)?;
    finite("split wall", p.wall)?;
    if p.wall < 0.2 {
        return Err(ShapeError::param(format!("split wall must be at least 0.2, got {}", fmt_num(p.wall))));
    }
    if let Some(d) = p.pin_d {
        crate::error::positive("split pin_d", d)?;
    }
    if let Some(l) = p.pin_len {
        crate::error::positive("split pin_len", l)?;
    }
    if cuts.is_empty() {
        return Err(ShapeError::param("split needs at least one frame to cut at"));
    }
    if mesh.is_empty() {
        return Err(ShapeError::geometry("split needs a solid, got an empty one"));
    }
    if p.pins > 64 {
        return Err(ShapeError::param(format!("split pins must be at most 64 per cut face, got {}", p.pins)));
    }
    let Some((lo, hi)) = mesh.bounds() else { return Err(ShapeError::geometry("split needs a solid")) };
    let size = len(sub(hi, lo));
    let bool_err = |e: reopenscad_geom::BoolError| ShapeError::geometry(format!("split: {e}"));
    let mut notes: Vec<String> = Vec::new();
    let mut pins_out: Vec<SplitPin> = Vec::new();
    // ---- first all the cuts ----
    let mut cur: Vec<Mesh> = components(mesh);
    if cur.len() > 1 {
        notes.push(format!("the part consists of {} separate bodies before any cut", cur.len()));
    }
    for (k, frame) in cuts.iter().enumerate() {
        let h = half(*frame, src)?;
        let to_local = inverse(frame);
        let (o, n) = h.plane();
        let cutter = h.cutting_box([lo, hi])?;
        let mut next: Vec<Mesh> = Vec::with_capacity(cur.len() + 1);
        let mut any = false;
        for piece in cur {
            let (mut hmin, mut hmax) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in &piece.verts {
                let d = dot(sub(*v, o), n);
                hmin = hmin.min(d);
                hmax = hmax.max(d);
            }
            if !(hmin < -1e-9 * size && hmax > 1e-9 * size) {
                next.push(piece);
                continue;
            }
            let below = boolean(&piece, &cutter, Op::Intersection).map_err(bool_err)?;
            let above = boolean(&piece, &cutter, Op::Difference).map_err(bool_err)?;
            if below.is_empty() || above.is_empty() {
                next.push(piece);
                continue;
            }
            any = true;
            let mut lower = components(&below);
            let mut upper = components(&above);
            let key = |m: &Mesh| -> V3 {
                let mut c = [0.0; 3];
                for v in &m.verts {
                    c = add(c, to_local.apply(*v));
                }
                mul(c, 1.0 / m.verts.len() as f64)
            };
            let by_place = |a: &Mesh, b: &Mesh| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal);
            lower.sort_by(by_place);
            upper.sort_by(by_place);
            if lower.len() + upper.len() > 2 {
                notes.push(format!(
                    "cut {} separates {} bodies below its plane and {} above; each is a piece of its own",
                    k + 1,
                    lower.len(),
                    upper.len()
                ));
            }
            next.extend(lower);
            next.extend(upper);
        }
        if !any {
            return Err(ShapeError::param(format!(
                "split: cut {} misses the part: its plane (through [{}, {}, {}]) does not pass through any piece",
                k + 1,
                fmt_num(round3(o[0])),
                fmt_num(round3(o[1])),
                fmt_num(round3(o[2]))
            )));
        }
        cur = next;
    }
    // ---- then the faces the pieces meet on, and the pins ----
    let mut records: Vec<Vec<PieceCut>> = vec![Vec::new(); cur.len()];
    for (k, frame) in cuts.iter().enumerate() {
        let to_local = inverse(frame);
        let to_world = frame.to_affine();
        let n = frame.axes[2];
        // the section of every piece a hair inside it, in the frame's XY
        let hair = 1e-7 * size;
        let near = 1e-9 * size;
        let mut below_face: Vec<Option<Shape2D>> = vec![None; cur.len()];
        let mut above_face: Vec<Option<Shape2D>> = vec![None; cur.len()];
        for (i, piece) in cur.iter().enumerate() {
            let (mut hmin, mut hmax) = (f64::INFINITY, f64::NEG_INFINITY);
            for v in &piece.verts {
                let d = dot(sub(*v, frame.origin), n);
                hmin = hmin.min(d);
                hmax = hmax.max(d);
            }
            if hmax.abs() <= near && hmin < -near {
                // seen from below: turn it over, cut, and mirror the outline back
                let turned = transform(piece, &to_local.then(&Affine([[1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, -1.0, -hair]])))?;
                let face = projection(&turned, true)?;
                let back: Vec<Vec<P2>> = face.contours().iter().map(|c| c.iter().rev().map(|q| [q[0], -q[1]]).collect()).collect();
                let face = Shape2D::new(back)?;
                if !face.is_empty() {
                    below_face[i] = Some(face);
                    records[i].push(PieceCut { cut: k, above: false, pegs: 0, holes: 0 });
                }
            } else if hmin.abs() <= near && hmax > near {
                let face = projection(&transform(piece, &to_local.then(&Affine::translation([0.0, 0.0, -hair])))?, true)?;
                if !face.is_empty() {
                    above_face[i] = Some(face);
                    records[i].push(PieceCut { cut: k, above: true, pegs: 0, holes: 0 });
                }
            }
        }
        if p.pins == 0 {
            continue;
        }
        // where a piece below meets a piece above
        let mut contacts: Vec<(usize, usize, Shape2D)> = Vec::new();
        for bi in 0..cur.len() {
            let Some(fb) = &below_face[bi] else { continue };
            for ai in 0..cur.len() {
                let Some(fa) = &above_face[ai] else { continue };
                let both = crate::bool2d::intersection(fb, fa)?;
                for region in areas(&both) {
                    if region.area() > 1e-6 * size * size {
                        contacts.push((bi, ai, region));
                    }
                }
            }
        }
        if contacts.is_empty() {
            return Err(ShapeError::geometry(format!("split: cut {} leaves no cut face", k + 1)));
        }
        // one pin size for the whole cut: from its narrowest area
        let mut narrow = f64::INFINITY;
        let mut centres: Vec<(f64, P2)> = Vec::with_capacity(contacts.len());
        for (_, _, r) in &contacts {
            let (rho, at) = deepest(r, tess)?;
            narrow = narrow.min(rho);
            centres.push((rho, at));
        }
        // the largest diameter whose hole keeps its wall in the narrowest area
        let room = {
            let (mut a, mut b) = (0.0, 2.0 * narrow);
            for _ in 0..40 {
                let m = (a + b) / 2.0;
                if need(m, p.fit, p.wall, tess) <= narrow {
                    a = m;
                } else {
                    b = m;
                }
            }
            (a * 100.0).floor() / 100.0
        };
        let no_room = |why: String, width: bool| {
            ShapeError::limit(format!(
                "split: cut {} has no room for {} pin{} per cut face: {why}. {}",
                k + 1,
                p.pins,
                if p.pins == 1 { "" } else { "s" },
                if !width {
                    format!("The face is wide enough for a pin of d = {}; ask for fewer pins, a thinner or shorter pin (pin_d, pin_len), or cut where there is more material behind the face", fmt_num(room))
                } else if room > 0.0 {
                    format!("The largest pin that fits there has d = {} (with fit {} and {} of wall around the hole)", fmt_num(room), fmt_num(p.fit), fmt_num(p.wall))
                } else {
                    format!("No pin fits: the cut face is only {} wide at its narrowest area, and the hole needs {} of wall on each side", fmt_num(round3(2.0 * narrow)), fmt_num(p.wall))
                }
            ))
        };
        let d = match p.pin_d {
            Some(d) => {
                if need(d, p.fit, p.wall, tess) > narrow {
                    return Err(no_room(format!("pin_d = {} is too large", fmt_num(d)), true));
                }
                d
            }
            None => {
                let d = (0.5 * narrow).clamp(2.0, 8.0).min(room);
                if d < 1.5 {
                    return Err(no_room("a pin thinner than 1.5 mm would not survive".to_string(), true));
                }
                d
            }
        };
        let r = d / 2.0;
        let hole_r = r + p.fit.max(0.0);
        let clear = need(d, p.fit, p.wall, tess);
        let lengths: Vec<f64> = match p.pin_len {
            Some(l) => vec![l],
            None => vec![d, 0.75 * d, 0.5 * d],
        };
        let sizes: Vec<PinSize> =
            lengths.iter().map(|&length| PinSize { r, hole_r, length, depth: length + p.fit.max(0.2), chamfer: (d / 6.0).min(length / 3.0) }).collect();
        let embed = |s: &PinSize| s.chamfer.max(0.5);
        let column = |radius: f64, z0: f64, z1: f64, at: P2| -> Result<Mesh> {
            let c = cylinder(&CylinderParams::new(z1 - z0, radius), tess, src)?;
            transform(&c, &Affine::translation([at[0], at[1], z0]).then(&to_world))
        };
        // In space: the hole with its wall lies in the piece above, the root of the peg in the piece below.
        let fits = |cur: &[Mesh], s: &PinSize, at: P2, bi: usize, ai: usize| -> Result<bool> {
            // a few points first: cheap, and enough to turn most bad places down
            for z in [(s.depth + p.wall) * 0.999, (s.depth + p.wall) * 0.5] {
                for j in 0..8 {
                    let (sin, cos) = (std::f64::consts::FRAC_PI_4 * (j as f64 + 0.37)).sin_cos();
                    if !inside(&cur[ai], to_world.apply([at[0] + clear * 0.999 * cos, at[1] + clear * 0.999 * sin, z])) {
                        return Ok(false);
                    }
                }
            }
            let guard = column(clear, hair * 2.0, s.depth + p.wall, at)?;
            if !boolean(&guard, &cur[ai], Op::Difference).map_err(bool_err)?.is_empty() {
                return Ok(false);
            }
            let foot = column(s.r, -embed(s), -hair * 2.0, at)?;
            Ok(boolean(&foot, &cur[bi], Op::Difference).map_err(bool_err)?.is_empty())
        };
        let dist = |a: P2, b: P2| (a[0] - b[0]).hypot(a[1] - b[1]);
        let apart = 2.0 * clear - p.wall;
        let mut placed: Option<(usize, Vec<(P2, usize, usize)>)> = None;
        let mut why = String::new();
        'size: for (si, s) in sizes.iter().enumerate() {
            let mut all: Vec<(P2, usize, usize)> = Vec::new();
            for (ri, (bi, ai, region)) in contacts.iter().enumerate() {
                // candidates: the deepest point, then the outline of the allowed
                // area, then outlines further in (for walls that close in behind the face)
                let edge = clear * (1.0 + 1e-6) + 1e-6;
                let (rho, centre) = centres[ri];
                let mut cand: Vec<P2> = vec![centre];
                for further in [0.0, 0.25, 0.5, 0.75] {
                    let ring = offset(region, -(edge + further * (rho - edge).max(0.0)), Join::Round, tess)?;
                    for c in ring.contours() {
                        let step = (c.len() / 48).max(1);
                        cand.extend(c.iter().step_by(step).copied());
                        for i in (0..c.len()).step_by(step) {
                            let (a, b) = (c[i], c[(i + 1) % c.len()]);
                            cand.push([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]);
                        }
                    }
                    if rho <= edge {
                        break;
                    }
                }
                let mut state: Vec<Option<bool>> = vec![None; cand.len()];
                let check = |i: usize, state: &mut Vec<Option<bool>>| -> Result<bool> {
                    if state[i].is_none() {
                        state[i] = Some(fits(&cur, s, cand[i], *bi, *ai)?);
                    }
                    Ok(state[i] == Some(true))
                };
                let mut chosen: Vec<usize> = Vec::new();
                if p.pins == 1 {
                    // the deepest point, or failing that any place that holds
                    for i in 0..cand.len() {
                        if check(i, &mut state)? {
                            chosen.push(i);
                            break;
                        }
                    }
                } else {
                    // the two furthest apart, then always the one furthest from those taken
                    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
                    for i in 1..cand.len() {
                        for j in i + 1..cand.len() {
                            pairs.push((dist(cand[i], cand[j]), i, j));
                        }
                    }
                    pairs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then((a.1, a.2).cmp(&(b.1, b.2))));
                    for (dd, i, j) in pairs {
                        if dd < apart {
                            break;
                        }
                        if check(i, &mut state)? && check(j, &mut state)? {
                            chosen = vec![i, j];
                            break;
                        }
                    }
                    while !chosen.is_empty() && chosen.len() < p.pins as usize {
                        let mut order: Vec<(f64, usize)> = (0..cand.len())
                            .filter(|i| !chosen.contains(i))
                            .map(|i| (chosen.iter().map(|c| dist(cand[i], cand[*c])).fold(f64::INFINITY, f64::min), i))
                            .collect();
                        order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
                        let mut found = false;
                        for (dd, i) in order {
                            if dd < apart {
                                break;
                            }
                            if check(i, &mut state)? {
                                chosen.push(i);
                                found = true;
                                break;
                            }
                        }
                        if !found {
                            break;
                        }
                    }
                }
                if chosen.len() < p.pins as usize && p.pins > 1 {
                    // spreading painted itself into a corner: take the first places that keep their distance
                    let mut packed: Vec<usize> = Vec::new();
                    for i in 1..cand.len() {
                        if packed.len() == p.pins as usize {
                            break;
                        }
                        if packed.iter().all(|c| dist(cand[i], cand[*c]) >= apart) && check(i, &mut state)? {
                            packed.push(i);
                        }
                    }
                    if packed.len() > chosen.len() {
                        chosen = packed;
                    }
                }
                if chosen.len() < p.pins as usize {
                    why = format!(
                        "only {} pin{} of d = {} and length {} can be placed with {} of wall around every hole{}",
                        chosen.len(),
                        if chosen.len() == 1 { "" } else { "s" },
                        fmt_num(round3(d)),
                        fmt_num(round3(s.length)),
                        fmt_num(p.wall),
                        if chosen.is_empty() { " (the piece above the cut is too thin for the hole, its walls close in under the face, or another cut's pin is in the way)" } else { "" }
                    );
                    continue 'size;
                }
                all.extend(chosen.into_iter().map(|i| (cand[i], *bi, *ai)));
            }
            placed = Some((si, all));
            break;
        }
        let Some((si, all)) = placed else { return Err(no_room(why, false)) };
        let s = &sizes[si];
        let nseg = tess.segments(s.hole_r) as f64;
        let fat = s.hole_r / (std::f64::consts::PI / nseg).cos();
        // the lead-in at the mouth stays well inside the wall
        let mouth = s.chamfer.min(p.wall / 2.0).min(0.6);
        // Along the axes every coordinate is exact, and the lead-in starts
        // on the cut plane. Turned any other way a corner meant to be on
        // the plane would land a rounding error off it and leave slivers,
        // so there the lead-in cone runs on through the plane.
        let square_on = frame.axes.iter().flatten().all(|c| *c == 0.0 || c.abs() == 1.0);
        let profile = if mouth <= 0.0 {
            polygon(&[[0.0, -1.0], [fat, -1.0], [fat, s.depth], [0.0, s.depth]], None)?
        } else if square_on {
            polygon(&[[0.0, -1.0], [fat + mouth, -1.0], [fat + mouth, 0.0], [fat, mouth], [fat, s.depth], [0.0, s.depth]], None)?
        } else {
            polygon(&[[0.0, -1.0], [fat + mouth + 1.0, -1.0], [fat, mouth], [fat, s.depth], [0.0, s.depth]], None)?
        };
        let hole_tool = rotate_extrude(&profile, &RotateExtrudeParams::default(), tess, src)?;
        let e = embed(s);
        let mut peg_params = CylinderParams::new(s.length + e, s.r);
        peg_params.chamfer = [0.0, s.chamfer];
        let peg_tool = cylinder(&peg_params, tess, src)?;
        for (at, bi, ai) in all {
            let peg = transform(&peg_tool, &Affine::translation([at[0], at[1], -e]).then(&to_world))?;
            cur[bi] = boolean(&cur[bi], &peg, Op::Union).map_err(bool_err)?;
            let tool = transform(&hole_tool, &Affine::translation([at[0], at[1], 0.0]).then(&to_world))?;
            cur[ai] = boolean(&cur[ai], &tool, Op::Difference).map_err(bool_err)?;
            for (i, above) in [(bi, false), (ai, true)] {
                if let Some(rec) = records[i].iter_mut().find(|c| c.cut == k && c.above == above) {
                    if above {
                        rec.holes += 1;
                    } else {
                        rec.pegs += 1;
                    }
                }
            }
            pins_out.push(SplitPin { cut: k, at: to_world.apply([at[0], at[1], 0.0]), axis: n, d, length: s.length });
        }
    }
    let cur: Vec<(Mesh, Vec<PieceCut>)> = cur.into_iter().zip(records).collect();
    let mut pieces = Vec::with_capacity(cur.len());
    for (i, (mesh, record)) in cur.into_iter().enumerate() {
        mesh.validate().map_err(|e| ShapeError::geometry(format!("split: piece {} is not a valid solid ({e})", i + 1)))?;
        // a piece with pegs lies on the far side, pegs up; otherwise on its first cut face
        let down = match record.iter().find(|c| c.pegs > 0).or(record.first()) {
            Some(c) => {
                let z = cuts[c.cut].axes[2];
                // the cut face of a piece above the plane looks down the frame's Z
                if c.above || c.pegs > 0 {
                    mul(z, -1.0)
                } else {
                    z
                }
            }
            None => [0.0, 0.0, -1.0],
        };
        let up = Affine::z_to(mul(down, -1.0))?.0;
        // the inverse of a rotation is its transpose
        let print_rotation = Affine([[up[0][0], up[1][0], up[2][0], 0.0], [up[0][1], up[1][1], up[2][1], 0.0], [up[0][2], up[1][2], up[2][2], 0.0]]);
        pieces.push(Piece { name: (i + 1).to_string(), mesh, cuts: record, print_down: down, print_rotation });
    }
    Ok(Split { pieces, pins: pins_out, notes })
}
