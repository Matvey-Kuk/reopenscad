//! Boolean operations on closed triangle meshes.
//!
//! The method is an exact mesh arrangement, between a welding step before
//! it and a tidying step after it:
//! 0. Make what nearly coincides in the two operands coincide (`weld`).
//! 1. Find the pairs of triangles (one from each operand) that can meet
//!    (`bvh`, `apart`), and compute their exact intersections (`arrange`).
//! 2. Subdivide every triangle that is touched so that the two meshes share
//!    vertices and edges along their whole intersection (`cdt`).
//! 3. Group each operand's faces into patches bounded by the intersection
//!    and classify each patch: the *other* solid's winding number just off
//!    the patch on either side (`classify`), by one exact ray cast, or for
//!    free from a neighbouring triangle that stays clear of the other solid.
//! 4. Keep a face as often as the result's winding number changes across it
//!    (`face_counts`). For valid solids that is the familiar rule: keep a
//!    face exactly when the result is solid on one side of it and empty on
//!    the other. Faces where the two surfaces coincide are decided by the
//!    same rule, so coincident and touching faces need no special care and
//!    no offset: a shared wall inside a union disappears, a cut flush with a
//!    face removes that face.
//! 5. Round new vertices to `f64` and make the result 2-manifold (`finish`).
//! 6. Take out the vertices that carry no shape and bring the triangles of
//!    each flat face into one standard arrangement (`tidy`); leave out
//!    bodies no thicker than the tolerance (`drop_negligible`).
//! 7. Search what was rounded, moved or re-triangulated for triangles that
//!    cross, touch or lie on each other (`selfx`).
//!
//! # The one tolerance
//!
//! Steps 1 to 5 and 7 decide everything by exact predicates. Steps 0 and 6
//! use one tolerance, [`crate::WELD`]: a billionth of the extent of the
//! two operands (the diagonal of the box around both; 1e-7 mm on a 100 mm
//! model, where rounding itself is 1e-14 mm), wherever they are, and at
//! least 8 units in the last place of their largest coordinate
//! ([`crate::tolerance`]). It means: *what lies closer together than
//! this is meant to be at the same place.* So
//!
//! - before the arrangement, vertices of the two operands within it of
//!   each other are put at one place, a vertex within it of an edge or a
//!   face of the other operand becomes a vertex of that edge or face, and
//!   faces within it of each other get the same vertices and the same
//!   triangles, so that they coincide bit for bit and cancel or fuse like
//!   faces that always did (`weld`);
//! - after it, a vertex within it of the straight edge or flat face it
//!   lies in is taken out, whatever sources meet there (`tidy`), and a
//!   body thinner than it is left out.
//!
//! No surface moves by more than the tolerance, and nothing farther apart
//! than it is ever joined. Features smaller than it are not kept apart
//! reliably: model in units in which they are not.
//!
//! Welding and tidying are attempts, checked like everything else. The
//! welded operands are used only if they are still closed and do not pass
//! through themselves where they were changed, and the operation on them
//! succeeds; else the operands are used as they are, and the result is
//! then searched for skins (below) wherever the two come near each
//! other. The tidied result is used only if it is valid and step 7 finds
//! nothing; tidying is tried at the tolerance, at a thousandth of it, and
//! at 16 units in the last place, and failing all three the result goes
//! out untidied, if step 7 finds nothing in it. Else the operation fails
//! ([`BoolError::self_crossing`]).
//!
//! # No skins
//!
//! A skin is two triangles that lie on each other: all corners of each
//! within the tolerance of the other's plane, and overlapping there in
//! more than a strip as wide as the tolerance (`selfx::skin`). Facing
//! opposite ways they are a wall or a gap of no thickness, a membrane
//! inside a solid that was meant to be one piece; facing the same way, a
//! face that is there twice. Neither changes the volume, so the volume
//! check does not see them; the surface area does. Step 7 looks for them
//! with the crossings, always, among everything rebuilt or changed, and
//! a result that has one is not returned. (What the weld joined has
//! none: faces that coincide cancel or fuse. The search is for what the
//! weld could not join.)
//!
//! # No result passes through itself
//!
//! For operands that neither pass through nor touch themselves, a result
//! has no two triangles that cross or touch (beyond the corners and edges
//! they share), or the operation fails. The argument: triangles kept whole
//! are triangles of one operand that come nowhere near the other; every
//! other triangle (one rebuilt where the operands meet, one made or
//! changed by tidying) is tested exactly against everything near it,
//! always (`selfx::hits_among`).
//! Operands that do pass through or touch themselves (two boxes face to
//! face in one mesh; a result re-rounded by a transformation until a thin
//! part of it folded) are not cut against themselves: what they have, the
//! result keeps, and if a crossing found in step 7 lies in such a place
//! the error says which operand it came from
//! ([`BoolError::operand_crosses_itself`]).
//!
//! The work follows the intersection, not the size of the operands. Only
//! the triangles that can meet the other operand go through steps 1 to 6.
//! All others are kept, dropped or reversed as they are, with their vertex
//! indices, in the order they had; what they need to know (the other
//! solid's winding number) is shared between triangles that share a vertex,
//! and the seam between them and the rebuilt part is checked edge by edge
//! (`boolean_general`). A large solid cut by a small one costs a few plain
//! passes over its arrays plus the work at the cut.
//!
//! # What rounding leaves behind
//!
//! A new vertex is rounded to the nearest numbers, up to a unit in the
//! last place away from where the cut really is. Three things follow.
//!
//! - A vertex put on a straight edge or in a flat face now lies a hair off
//!   it. Left in, the triangles around it are slivers, and the next cut
//!   along the same line meets a zig-zag. Step 6 takes such vertices out;
//!   a solid cut in two and joined again comes back with the triangles it
//!   had, however often that is repeated (`cut_and_rejoin_does_not_grow`),
//!   and a bar built from a hundred pieces end to end is a plain bar of
//!   twelve triangles.
//! - Faces that were made by one cut, in two solids, have the same
//!   vertices, and step 6 gives them the same triangles, so they coincide
//!   exactly and cancel when the solids are joined.
//! - Faces of two solids that are meant to coincide but were computed in
//!   different ways (the same face rotated as part of two different solids,
//!   `a - (a - b)` for `b`) differ by a few units in the last place; so do
//!   edges that are meant to meet (the seams of two round solids in one
//!   plane of symmetry, at 1e-16 instead of 0 because the sine of pi is
//!   not zero in floating point). To the exact method they are two faces,
//!   or two edges, a hair apart that cross each other, and the exact
//!   result has skins, steps and needles as thin as rounding. Step 0 is
//!   there for this: it makes them one face, or one edge, first. Where it
//!   cannot (the operand has features of its own as small as the
//!   tolerance, so that moving its vertices would fold it), the result is
//!   still closed and checked by step 7, and past `MEET_PER_TRIANGLE`
//!   meeting pairs per triangle an operation is refused with an
//!   explanation (`BoolError::nearly_coincident`).
//!
//! # Checks
//!
//! Every result is validated (`Mesh::validate_where`: everything
//! `Mesh::validate` checks, for the triangles that are new and their
//! edges; that the mesh is closed as a whole; the full validation
//! whenever either finds fault), searched for crossings and skins where
//! it is new (step 7), and its volume is checked against the operands';
//! one that is not a closed, consistently oriented mesh of plausible
//! volume that neither passes through itself nor has a skin is never
//! returned: the operation fails instead. Operands get one plain pass (array lengths, indices, supported
//! coordinates, directed edges cancelling) and a full validation when that
//! or the operation fails; `boolean_validated` validates them in full first.
//! Coordinates must be zero or normal numbers of size at most
//! `mesh::MAX_COORD`; within that range the results do not depend on the
//! size of the numbers.
//!
//! The same operands in the same order give the same result bit for bit
//! (the search of step 7 runs on several threads for large results; its
//! answer does not depend on them).
//! The order of an operand's triangles and vertices is not part of that:
//! it can change which of several equally good triangulations a cut face
//! gets, and so the number of triangles in the result, never its shape.
//!
//! Set `REOPENSCAD_GEOM_TRACE` for sizes and timings of every operation on
//! stderr, and `REOPENSCAD_GEOM_DUMP=<dir>` to save the operands of the
//! larger operations there (replay them with the `opsbench` example;
//! with `REOPENSCAD_GEOM_DUMP_ALL` set as well, of every operation).

use crate::apart::{relation, Relation};
use crate::arrange::{ArrError, Face, Soup};
use crate::bvh::Aabb;
use crate::classify::{classify, patches, Groups, PatchClass, Rays};
use crate::finish::{finish, FinishError, OutFace};
use crate::hash::FastMap;
use crate::mesh::{supported, Mesh, MeshError, SourceId};
use crate::predicates::{centroid, Pt, P3};
use std::borrow::{Borrow, Cow};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Union,
    Difference,
    Intersection,
}

impl Op {
    /// The result's winding number where the operands' are `a` and `b`.
    ///
    /// For valid solids these are 0 (outside) or 1 (inside) and the formulas
    /// are the usual or / and-not / and. They are linear in each argument on
    /// purpose: the change across a face of one operand then depends only on
    /// the other operand's winding number there. That keeps the result a
    /// closed surface, and the volume identities exact, even for an operand
    /// that overlaps itself in places (rounding of an earlier result can
    /// leave overlaps thinner than a unit in the last place).
    #[inline]
    fn winding(self, a: i32, b: i32) -> i32 {
        match self {
            Op::Union => a + b - a * b,
            Op::Difference => a - a * b,
            Op::Intersection => a * b,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Op::Union => "union",
            Op::Difference => "difference",
            Op::Intersection => "intersection",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum BoolErrorKind {
    /// An operand is not a valid closed mesh (0 = first, 1 = second).
    InvalidOperand { operand: usize, error: MeshError },
    /// The operands' surfaces could not be combined consistently; in practice
    /// an operand intersects itself.
    Inconsistent(String),
    /// The result is not a valid closed mesh.
    InvalidResult(MeshError),
    /// The result's volume contradicts the operands' volumes.
    ImplausibleVolume { a: f64, b: f64, result: f64 },
}

/// A failed boolean. Names both operands by the source ids of their triangles.
#[derive(Clone, Debug, PartialEq)]
pub struct BoolError {
    pub op: Op,
    /// Distinct source ids of the first operand, ascending.
    pub a_sources: Vec<SourceId>,
    /// Distinct source ids of the second operand, ascending.
    pub b_sources: Vec<SourceId>,
    pub kind: BoolErrorKind,
}

impl fmt::Display for BoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn ids(v: &[SourceId]) -> String {
            let shown: Vec<String> = v.iter().take(12).map(|i| i.to_string()).collect();
            let more = if v.len() > 12 { format!(", ... {} more", v.len() - 12) } else { String::new() };
            format!("[{}{}]", shown.join(", "), more)
        }
        write!(
            f,
            "{} failed (first operand sources {}, second operand sources {}): ",
            self.op.name(),
            ids(&self.a_sources),
            ids(&self.b_sources)
        )?;
        match &self.kind {
            BoolErrorKind::InvalidOperand { operand, error } => {
                write!(f, "the {} operand is not a valid solid: {error}", if *operand == 0 { "first" } else { "second" })
            }
            BoolErrorKind::Inconsistent(m) => write!(f, "{m}"),
            BoolErrorKind::InvalidResult(e) => write!(f, "the result is not a valid solid: {e}"),
            BoolErrorKind::ImplausibleVolume { a, b, result } => write!(
                f,
                "the result has an implausible volume {result} (operands: {a} and {b})"
            ),
        }
    }
}

impl std::error::Error for BoolError {}

impl BoolError {
    /// The operation was refused because the operands' surfaces lie within
    /// rounding distance of each other over a large area without being
    /// equal (see `MEET_PER_TRIANGLE` in the source).
    /// The operation was refused because its result, once its new
    /// vertices are rounded, would pass through or touch itself.
    pub fn self_crossing(&self) -> bool {
        matches!(&self.kind, BoolErrorKind::Inconsistent(m) if m.starts_with(SELF_CROSSING))
    }

    /// The operation was refused because its result would pass through
    /// itself and one of the operands (0 or 1) already does.
    pub fn operand_crosses_itself(&self) -> Option<usize> {
        match &self.kind {
            BoolErrorKind::Inconsistent(m) if m.starts_with("the first ") && m.contains(OPERAND_CROSSES) => Some(0),
            BoolErrorKind::Inconsistent(m) if m.starts_with("the second ") && m.contains(OPERAND_CROSSES) => Some(1),
            _ => None,
        }
    }

    pub fn nearly_coincident(&self) -> bool {
        matches!(&self.kind, BoolErrorKind::Inconsistent(m) if m.starts_with(NEARLY_COINCIDENT))
    }
}

/// What to say when the result has two triangles that cross or touch.
fn crossing_message(a: &Mesh, b: &Mesh, result: &Mesh, i: u32, j: u32) -> String {
    // An operand that does so itself is the cause.
    for (name, m) in [("first", a), ("second", b)] {
        if let Some(&(p, q)) = crate::selfx::self_intersections(m).first() {
            return format!(
                "the {name} {OPERAND_CROSSES}: the faces at {:?} and {:?} meet",
                middle(&m.tri(p as usize)),
                middle(&m.tri(q as usize))
            );
        }
    }
    format!(
        "{SELF_CROSSING}: after rounding, the faces at {:?} and {:?} would cross or lie on one another. The two solids have faces or edges a hair apart there; make them coincide exactly or move them clearly apart",
        middle(&result.tri(i as usize)),
        middle(&result.tri(j as usize))
    )
}

/// The error to give for a failed operation: an operand that passes
/// through itself is the cause of whatever went wrong, and is named.
fn blame(a: &Mesh, b: &Mesh, e: BoolError) -> BoolError {
    let BoolErrorKind::Inconsistent(m) = &e.kind else { return e };
    if m.contains(OPERAND_CROSSES) || m.starts_with(NEARLY_COINCIDENT) {
        return e;
    }
    for (name, m) in [("first", a), ("second", b)] {
        if let Some(&(p, q)) = crate::selfx::self_intersections(m).first() {
            let text = format!("the {name} {OPERAND_CROSSES}: the faces at {:?} and {:?} meet", middle(&m.tri(p as usize)), middle(&m.tri(q as usize)));
            return BoolError { kind: BoolErrorKind::Inconsistent(text), ..e };
        }
    }
    e
}

/// The middle of a triangle, for messages.
fn middle(t: &[[f64; 3]; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| (t[0][k] + t[1][k] + t[2][k]) / 3.0)
}

const OPERAND_CROSSES: &str = "operand passes through or touches itself";
const SELF_CROSSING: &str = "the result would pass through itself";
const INSIDE_OUT: &str = "a piece of the result would be inside out";

fn fail(a: &Mesh, b: &Mesh, op: Op, kind: BoolErrorKind) -> BoolError {
    // If an operand is itself broken, say so: that is the real cause.
    let kind = match kind {
        BoolErrorKind::InvalidOperand { .. } => kind,
        other => {
            if let Err(error) = a.validate() {
                BoolErrorKind::InvalidOperand { operand: 0, error }
            } else if let Err(error) = b.validate() {
                BoolErrorKind::InvalidOperand { operand: 1, error }
            } else {
                other
            }
        }
    };
    BoolError { op, a_sources: a.source_ids(), b_sources: b.source_ids(), kind }
}

/// Computes `a ∪ b`, `a − b` or `a ∩ b`.
///
/// Both operands must be valid closed meshes (see [`Mesh::validate`]). The
/// result is one too, or empty. Every output triangle carries the source id
/// of the input triangle it is a piece of.
pub fn boolean(a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, BoolError> {
    if !trace() {
        return boolean_whole(a, b, op);
    }
    let t0 = std::time::Instant::now();
    let r = boolean_whole(a, b, op);
    eprintln!("total boolean: {:.3} ms", t0.elapsed().as_secs_f64() * 1e3);
    r
}

fn boolean_whole(a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, BoolError> {
    for (operand, m) in [a, b].into_iter().enumerate() {
        if let Err(error) = quick_check(m) {
            return Err(BoolError {
                op,
                a_sources: if a.src.len() == a.tris.len() { a.source_ids() } else { Vec::new() },
                b_sources: if b.src.len() == b.tris.len() { b.source_ids() } else { Vec::new() },
                kind: BoolErrorKind::InvalidOperand { operand, error },
            });
        }
    }
    // Trivial cases.
    if a.is_empty() {
        return Ok(match op {
            Op::Union => b.clone(),
            _ => Mesh::new(),
        });
    }
    if b.is_empty() {
        return Ok(match op {
            Op::Intersection => Mesh::new(),
            _ => a.clone(),
        });
    }
    if let Some(dir) = std::env::var_os("REOPENSCAD_GEOM_DUMP") {
        if a.tris.len() + b.tris.len() > 40_000 || a.tris.len().min(b.tris.len()) > 300 || std::env::var_os("REOPENSCAD_GEOM_DUMP_ALL").is_some() {
            static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let base = format!("{}/{:03}_{}", dir.to_string_lossy(), n, op.name());
            let _ = std::fs::write(format!("{base}_a.mesh"), crate::testkit::dump(a));
            let _ = std::fs::write(format!("{base}_b.mesh"), crate::testkit::dump(b));
        }
    }
    // What nearly coincides is first made to coincide (see `weld`). The
    // welded operands are used if they are still valid solids that do not
    // pass through themselves where they were changed, and the operation
    // on them succeeds; else the operands as they are.
    let size = crate::tidy::largest(a).max(crate::tidy::largest(b));
    // The tolerance, as a fraction of the largest coordinate.
    let boxes = (a.bounds(), b.bounds());
    let frac = match boxes {
        (Some(ba), Some(bb)) if size > 0.0 => crate::weld::tolerance(&ba, &bb) / size,
        _ => crate::weld::WELD,
    };
    // Whether the weld found something to do (and the attempt failed).
    let found = std::cell::Cell::new(false);
    let welded = || -> Option<Result<Mesh, BoolError>> {
        let t_weld = std::time::Instant::now();
        let w = crate::weld::weld(a, b, size, frac);
        if trace() {
            eprintln!("weld: {:.2} ms{}", t_weld.elapsed().as_secs_f64() * 1e3, if w.is_some() { ", changed" } else { "" });
        }
        let w = w?;
        found.set(true);
        // (Closed: a quick test here; the result is validated in full.)
        let sound = |m: &Mesh, touched: &[bool]| edges_balanced(m) && crate::selfx::hits_among(m, touched, 1).is_empty();
        let t_sound = std::time::Instant::now();
        let ok = sound(&w.a, &w.touched[0]) && sound(&w.b, &w.touched[1]);
        if trace() {
            eprintln!(
                "weld: check {:.2} ms, {} + {} triangles changed{}",
                t_sound.elapsed().as_secs_f64() * 1e3,
                w.touched[0].iter().filter(|&&t| t).count(),
                w.touched[1].iter().filter(|&&t| t).count(),
                if ok { "" } else { "; left out, it would break an operand" }
            );
        }
        if !ok {
            if trace() {
                for (m, t) in [(&w.a, &w.touched[0]), (&w.b, &w.touched[1])] {
                    eprintln!("   closed {}, valid {:?}", edges_balanced(m), m.validate().map_err(|e| e.to_string().lines().next().unwrap_or("").to_string()));
                    for (i, j) in crate::selfx::hits_among(m, t, 2) {
                        eprintln!("   hit {i} {:?} {:?}\n       {j} {:?} {:?}", m.tris[i as usize], m.tri(i as usize), m.tris[j as usize], m.tri(j as usize));
                    }
                }
            }
            return None;
        }
        let r = combine(&w.a, &w.b, op, size, frac, None);
        if let (Err(e), true) = (&r, trace()) {
            eprintln!("weld: left out, the operation failed with it: {}", e.to_string().lines().next().unwrap_or(""));
        }
        Some(r)
    };
    if let Some(Ok(m)) = welded() {
        return Ok(m);
    }
    let both = match boxes {
        (Some(ba), Some(bb)) => Some((ba, bb)),
        _ => None,
    };
    let result = match combine(a, b, op, size, frac, both) {
        Ok(m) => m,
        Err(e) => return Err(blame(a, b, e)),
    };
    if found.get() {
        // The operands come within the tolerance of each other somewhere,
        // and could not be welded there. What the operation makes of them
        // as they are must not have the two surfaces lying on each other
        // unjoined (a wall or a gap of no thickness): looked for wherever
        // the two can be near each other.
        let (Some(ba), Some(bb)) = boxes else { return Ok(result) };
        let thin = frac * size;
        let (lo, hi) = ([0, 1, 2].map(|k| ba.0[k].max(bb.0[k]) - 2.0 * thin), [0, 1, 2].map(|k| ba.1[k].min(bb.1[k]) + 2.0 * thin));
        let marks: Vec<bool> = result
            .tris
            .iter()
            .map(|t| {
                let c = t.map(|v| result.verts[v as usize]);
                (0..3).all(|k| c[0][k].min(c[1][k]).min(c[2][k]) <= hi[k] && c[0][k].max(c[1][k]).max(c[2][k]) >= lo[k])
            })
            .collect();
        if let Some(&(i, j)) = crate::selfx::skins_among(&result, &marks, 1, thin).first() {
            if trace() {
                eprintln!("unwelded: a skin at {:?} and {:?}", result.tri(i as usize), result.tri(j as usize));
            }
            return Err(fail(a, b, op, BoolErrorKind::Inconsistent(crossing_message(a, b, &result, i, j))));
        }
    }
    Ok(result)
}

/// The operation on operands that are sound and not empty.
fn combine(a: &Mesh, b: &Mesh, op: Op, size: f64, frac: f64, boxes: Option<(Aabb, Aabb)>) -> Result<Mesh, BoolError> {
    // (The boxes of the two, if the caller has them.)
    let (ba, bb) = boxes.unwrap_or_else(|| (a.bounds().unwrap(), b.bounds().unwrap()));
    if !crate::bvh::boxes_overlap(&ba, &bb) {
        return Ok(match op {
            Op::Union => concat(a, b),
            Op::Difference => a.clone(),
            Op::Intersection => Mesh::new(),
        });
    }
    let (result, rebuilt) = boolean_general(a, b, op, &ba, &bb).map_err(|kind| fail(a, b, op, kind))?;
    // The triangles that can have come to cross or touch something: the
    // rebuilt ones. (The others are triangles of the operands as they
    // were, which come nowhere near the other operand.)
    let rounded: Vec<bool> = (0..result.tris.len()).map(|t| t >= rebuilt).collect();
    // Take out the vertices the result does not need (see `tidy`). Closed,
    // or an error: the result is validated in full, always. (The rebuilt
    // part and its seam were already checked edge by edge while
    // assembling; this does not rest on that.) Should tidying ever leave
    // an invalid mesh, the result goes out as it was before.
    let t_tidy = std::time::Instant::now();
    // The tidied result goes out if it is a valid mesh that does not pass
    // through itself. Tidying is tried with the welding tolerance first,
    // then with finer ones, down to the rounding of coordinates; if none
    // gives such a mesh, the result goes out as it was, on the same
    // conditions; else nothing does.
    // Volumes in units of the largest coordinate, so that the check means
    // the same for a solid of any size (in plain numbers the volume of a
    // very small solid is zero, and that of a very large one infinite),
    // measured from the middle of the box around both operands.
    let unit = if size > 0.0 { 1.0 / size } else { 1.0 };
    let centre = [0, 1, 2].map(|k| 0.5 * ba.0[k].min(bb.0[k]) + 0.5 * ba.1[k].max(bb.1[k]));
    let (va, vb) = (a.volume_about(&centre, unit), b.volume_about(&centre, unit));
    // What `Mesh::validate` checks, where the mesh is new (`marks`), and
    // that it is closed as a whole; gives its volume.
    let sound = |m: &Mesh, marks: &[bool]| -> Result<f64, MeshError> {
        m.validate_where(marks)?;
        if !edges_balanced(m) {
            m.validate()?;
        }
        let v = m.volume_about(&centre, unit);
        if v < 0.0 {
            // Inside-out, if it is more than rounding: the full
            // validation tells.
            m.validate()?;
        }
        Ok(v)
    };
    // What counts as a skin (see `selfx::skin`): the tolerance, in mm.
    let thin = frac * size;
    let mut out = None;
    for tol in [frac, 1e-3 * frac, (16.0 * f64::EPSILON).min(1e-6 * frac)] {
        let t0 = std::time::Instant::now();
        let mut tidied = result.clone();
        let mut touched = Vec::new();
        let n = crate::tidy::tidy(&mut tidied, rebuilt, &rounded, size, tol, &mut touched);
        let t1 = std::time::Instant::now();
        if n == 0 {
            continue;
        }
        let valid = sound(&tidied, &touched);
        let t2 = std::time::Instant::now();
        let hit = if valid.is_ok() { crate::selfx::hits_or_skins(&tidied, &touched, 1, thin).first().copied() } else { None };
        if trace() {
            eprintln!(
                "tidy to {tol:e}: {:.2} ms, validation {:.2} ms, crossing check {:.2} ms ({} triangles)",
                (t1 - t0).as_secs_f64() * 1e3,
                (t2 - t1).as_secs_f64() * 1e3,
                t2.elapsed().as_secs_f64() * 1e3,
                touched.iter().filter(|&&t| t).count()
            );
        }
        match valid {
            Ok(volume) => match hit {
                None => {
                    if trace() {
                        eprintln!("tidy: {} -> {} triangles", result.tris.len(), tidied.tris.len());
                    }
                    out = Some((tidied, touched, volume));
                    break;
                }
                Some((i, j)) if trace() => eprintln!(
                    "tidy to {tol:e}: left out, it made the surface pass through itself: {:?} {:?} and {:?} {:?}",
                    tidied.tris[i as usize],
                    tidied.tri(i as usize),
                    tidied.tris[j as usize],
                    tidied.tri(j as usize)
                ),
                Some(_) => {}
            },
            Err(e) if trace() => eprintln!("tidy to {tol:e}: left out, it gave an invalid mesh: {}", e.to_string().lines().next().unwrap_or("")),
            Err(_) => {}
        }
    }
    let (mut result, marks, mut vr) = match out {
        Some(m) => m,
        None => {
            let volume = match sound(&result, &rounded) {
                Ok(v) => v,
                Err(e) => return Err(fail(a, b, op, BoolErrorKind::InvalidResult(e))),
            };
            if let Some(&(i, j)) = crate::selfx::hits_or_skins(&result, &rounded, 1, thin).first() {
                if trace() {
                    eprintln!("untidied: {:?} {:?} and {:?} {:?}", result.tris[i as usize], result.tri(i as usize), result.tris[j as usize], result.tri(j as usize));
                }
                return Err(fail(a, b, op, BoolErrorKind::Inconsistent(crossing_message(a, b, &result, i, j))));
            }
            (result, rounded, volume)
        }
    };
    let dropped = match drop_negligible(&mut result, &marks, size, frac) {
        Ok(n) => n,
        Err(at) => {
            return Err(fail(
                a,
                b,
                op,
                BoolErrorKind::Inconsistent(format!("{INSIDE_OUT}: the piece at {at:?} would be a hollow with nothing around it. The two solids have faces or edges a hair apart there; make them coincide exactly or move them clearly apart")),
            ))
        }
    };
    if dropped > 0 {
        vr = result.volume_about(&centre, unit);
        if trace() {
            eprintln!("left out: {dropped} bodies thinner than the welding tolerance");
        }
    }
    if trace() {
        eprintln!(
            "tidy and its checks: {:.2} ms",
            t_tidy.elapsed().as_secs_f64() * 1e3
        );
    }
    let t_check = std::time::Instant::now();
    // Slack: a millionth of the operands' volume, plus what rounding of
    // coordinates and of the volume sums themselves can amount to.
    let n = (a.tris.len() + b.tris.len() + result.tris.len()) as f64;
    let tol = 1e-6 * (va.abs() + vb.abs()) + 64.0 * f64::EPSILON * 8.0 * n;
    let ok = match op {
        Op::Union => vr <= va + vb + tol && vr >= va.max(vb) - tol,
        Op::Intersection => vr >= -tol && vr <= va.min(vb) + tol,
        Op::Difference => vr >= -tol && vr <= va + tol && vr >= va - vb - tol,
    };
    if trace() {
        eprintln!("checks: {:.2} ms", t_check.elapsed().as_secs_f64() * 1e3);
    }
    if !ok {
        return Err(fail(a, b, op, BoolErrorKind::ImplausibleVolume { a: a.volume(), b: b.volume(), result: result.volume() }));
    }
    Ok(result)
}

/// Takes out of a result every body made in this operation (a part of
/// the surface, of new triangles only, that hangs together through shared
/// edges: a flake may have a vertex in common with the rest) that is no
/// thicker than the welding tolerance: its volume, of either sign, is at
/// most that of a plate of its own area and that thickness, with what
/// rounding does to the sum. Such a body is a skin or a flake between
/// surfaces that were meant to coincide; cavities that thin go the same
/// way. Returns how many went.
///
/// A body that stays and is inside out must be a hollow in something: the
/// rest of the surface must wind round it. If nothing does, a corner of
/// it is returned as the error (see `INSIDE_OUT`). Bodies that have
/// triangles of an operand left as they were are not looked at here.
fn drop_negligible(m: &mut Mesh, marks: &[bool], size: f64, thin: f64) -> Result<usize, P3> {
    // Only bodies made of new triangles alone (`marks`) are looked at: a
    // triangle kept from an operand as it was belongs to a body of that
    // operand's making. A body is what hangs together through shared
    // edges: a flake can have a corner in common with the solid it lies
    // on, and is a body of its own all the same.
    let new: Vec<u32> = (0..m.tris.len() as u32).filter(|&t| marks[t as usize]).collect();
    if new.is_empty() {
        return Ok(0);
    }
    // Per new triangle (by its place in `new`) the body it is of.
    let mut root: Vec<u32> = (0..new.len() as u32).collect();
    fn find(root: &mut [u32], mut v: u32) -> u32 {
        while root[v as usize] != v {
            root[v as usize] = root[root[v as usize] as usize];
            v = root[v as usize];
        }
        v
    }
    // Per edge: the first new triangle with it, and how many have it.
    let mut edges: FastMap<(u32, u32), (u32, u32)> = FastMap::default();
    for (i, &t) in new.iter().enumerate() {
        let c = m.tris[t as usize];
        for k in 0..3 {
            let (x, y) = (c[k], c[(k + 1) % 3]);
            let e = edges.entry((x.min(y), x.max(y))).or_insert((i as u32, 0));
            e.1 += 1;
            if e.0 != i as u32 {
                let (p, q) = (find(&mut root, e.0), find(&mut root, i as u32));
                // (The smaller number stays the root: the same for any order.)
                root[p.max(q) as usize] = p.min(q);
            }
        }
    }
    // A body with an edge that only one new triangle has goes on in an
    // old triangle there, and stays.
    let mut stays = vec![false; new.len()];
    let mut open: Vec<u32> = edges.values().filter(|e| e.1 % 2 == 1).map(|e| e.0).collect();
    open.sort_unstable();
    for i in open {
        let r = find(&mut root, i);
        stays[r as usize] = true;
    }
    let n = m.verts.len();
    // Volume and area of each body, about one of its own vertices (so that
    // a small body far from the origin is measured well), in units of the
    // largest coordinate (so that solids of any size are measured alike).
    let unit = if size > 0.0 { 1.0 / size } else { 1.0 };
    // (And what rounding can make of a volume that is nought: a flake
    // with all its corners in one line has no area either.)
    let mut volume: crate::hash::FastMap<u32, (f64, f64, f64)> = Default::default();
    for (i, &t) in new.iter().enumerate() {
        let t = &m.tris[t as usize];
        let r = find(&mut root, i as u32);
        if stays[r as usize] {
            continue;
        }
        let o = m.verts[m.tris[new[r as usize] as usize][0] as usize];
        let p: [[f64; 3]; 3] = [0, 1, 2].map(|k| {
            let v = m.verts[t[k] as usize];
            [(v[0] - o[0]) * unit, (v[1] - o[1]) * unit, (v[2] - o[2]) * unit]
        });
        let c = [
            p[1][1] * p[2][2] - p[1][2] * p[2][1],
            p[1][2] * p[2][0] - p[1][0] * p[2][2],
            p[1][0] * p[2][1] - p[1][1] * p[2][0],
        ];
        let e = volume.entry(r).or_insert((0.0, 0.0, 0.0));
        e.0 += (p[0][0] * c[0] + p[0][1] * c[1] + p[0][2] * c[2]) / 6.0;
        let (u, w) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
        let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
        e.1 += 0.5 * (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
        let len = |q: &[f64; 3]| (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
        e.2 += 64.0 * f64::EPSILON * len(&p[0]).max(len(&p[1])).max(len(&p[2])).powi(3);
    }
    let gone: crate::hash::FastMap<u32, ()> = volume.iter().filter(|(_, &(v, area, noise))| v.abs() <= 0.5 * thin * area + noise).map(|(&r, _)| (r, ())).collect();
    // A body that stays must not be inside out with nothing around it:
    // a hollow is a hollow in something. Looked at for the new bodies
    // with a volume below nought: where one is, how many times the rest
    // of the surface goes round it (the angle each triangle is seen under
    // from there, summed: in plain floating point, and far from a whole
    // number only on the surface itself).
    let mut inside_out: Vec<u32> = volume.iter().filter(|(r, &(v, _, _))| v < 0.0 && !gone.contains_key(r)).map(|(&r, _)| r).collect();
    inside_out.sort_unstable();
    for r in inside_out {
        // Seen from points of the hollow's own wall, the body itself
        // left out: the middles of its largest triangles (a hollow may
        // touch what is around it in a corner or along an edge, and seen
        // from there the surface around is edge on; in the middle of a
        // triangle it does not, or the two would have been one face).
        let mut body = vec![false; m.tris.len()];
        let mut probes: Vec<(f64, u32)> = Vec::new();
        for (i, &t) in new.iter().enumerate() {
            if find(&mut root, i as u32) == r {
                body[t as usize] = true;
                let [a, b, c] = m.tris[t as usize].map(|v| m.verts[v as usize]);
                let (u, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                let x = [u[1] * w[2] - u[2] * w[1], u[2] * w[0] - u[0] * w[2], u[0] * w[1] - u[1] * w[0]];
                probes.push((-(x[0] * x[0] + x[1] * x[1] + x[2] * x[2]), t));
            }
        }
        probes.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        probes.truncate(5);
        let mut enclosed = false;
        for &(_, t) in &probes {
            let [pa, pb, pc] = m.tris[t as usize].map(|v| m.verts[v as usize]);
            let o = [(pa[0] + pb[0] + pc[0]) / 3.0, (pa[1] + pb[1] + pc[1]) / 3.0, (pa[2] + pb[2] + pc[2]) / 3.0];
            let mut turns = 0.0f64;
            for (i, t) in m.tris.iter().enumerate() {
                if body[i] {
                    continue;
                }
                let [a, b, c] = t.map(|v| {
                    let q = m.verts[v as usize];
                    [q[0] - o[0], q[1] - o[1], q[2] - o[2]]
                });
                let len = |q: &[f64; 3]| (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
                let dot = |p: &[f64; 3], q: &[f64; 3]| p[0] * q[0] + p[1] * q[1] + p[2] * q[2];
                let (la, lb, lc) = (len(&a), len(&b), len(&c));
                let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
                let den = la * lb * lc + dot(&a, &b) * lc + dot(&b, &c) * la + dot(&c, &a) * lb;
                turns += 2.0 * det.atan2(den);
            }
            // (A solid's surface, seen from inside, is one whole turn:
            // the full sphere, with the sign of its facing.)
            if (turns / (4.0 * std::f64::consts::PI)).abs() > 0.5 {
                enclosed = true;
                break;
            }
        }
        if !enclosed {
            return Err(m.verts[m.tris[new[r as usize] as usize][0] as usize]);
        }
    }
    if gone.is_empty() {
        return Ok(0);
    }
    let count = gone.len();
    let mut keep = vec![true; m.tris.len()];
    for (i, &t) in new.iter().enumerate() {
        keep[t as usize] = !gone.contains_key(&find(&mut root, i as u32));
    }
    let mut number = vec![u32::MAX; n];
    let mut verts = Vec::new();
    let (mut tris, mut src) = (Vec::new(), Vec::new());
    for (i, t) in m.tris.iter().enumerate() {
        if keep[i] {
            tris.push(t.map(|v| {
                if number[v as usize] == u32::MAX {
                    number[v as usize] = verts.len() as u32;
                    verts.push(m.verts[v as usize]);
                }
                number[v as usize]
            }));
            src.push(m.src[i]);
        }
    }
    (m.verts, m.tris, m.src) = (verts, tris, src);
    Ok(count)
}

/// Like [`boolean`], and validates both operands in full first
/// (`Mesh::validate`: a sort of all edges of each). [`boolean`] itself
/// checks its operands only as far as one plain pass can (`quick_check`).
pub fn boolean_validated(a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, BoolError> {
    for (operand, m) in [a, b].into_iter().enumerate() {
        if !m.is_empty() {
            if let Err(error) = m.validate() {
                return Err(fail(a, b, op, BoolErrorKind::InvalidOperand { operand, error }));
            }
        }
    }
    boolean(a, b, op)
}

/// What one pass over an operand can tell: array lengths, vertex indices,
/// coordinates of supported size, and that its directed edges cancel
/// (`edges_balanced`). On any doubt the full validation gives the error.
fn quick_check(m: &Mesh) -> Result<(), MeshError> {
    let n = m.verts.len() as u32;
    let sound = m.src.len() == m.tris.len()
        && m.tris.iter().all(|t| t[0] < n && t[1] < n && t[2] < n)
        && m.verts.iter().all(|p| supported(p[0]) && supported(p[1]) && supported(p[2]))
        && edges_balanced(m);
    if sound {
        return Ok(());
    }
    m.validate()?;
    // Unused vertices that are not finite: `validate` does not mind them,
    // but the bounding box would.
    Err(MeshError::NonFinite { tri: 0, vert: 0, at: [f64::NAN; 3] })
}

/// One pass, no memory: in a closed, consistently oriented mesh every
/// directed edge `u -> v` comes with one `v -> u`. Each edge adds a
/// scrambled 64-bit value of its two ends, with the sign of its direction;
/// the sum must be zero. An open edge or a triangle facing the wrong way
/// leaves a non-zero sum (but for a chance of about 1 in 2^64). It does not
/// see an edge used by four triangles, two each way.
pub(crate) fn edges_balanced(m: &Mesh) -> bool {
    let mut sum = 0u64;
    for t in &m.tris {
        for k in 0..3 {
            let (u, v) = (t[k], t[(k + 1) % 3]);
            let (lo, hi) = if u < v { (u, v) } else { (v, u) };
            let mut x = ((lo as u64) << 32 | hi as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            x ^= x >> 31;
            sum = if u < v { sum.wrapping_add(x) } else { sum.wrapping_sub(x) };
        }
    }
    sum == 0
}

fn concat(a: &Mesh, b: &Mesh) -> Mesh {
    let mut m = a.clone();
    let off = m.verts.len() as u32;
    m.verts.extend_from_slice(&b.verts);
    m.tris.extend(b.tris.iter().map(|t| [t[0] + off, t[1] + off, t[2] + off]));
    m.src.extend_from_slice(&b.src);
    m
}

/// Set `REOPENSCAD_GEOM_TRACE` to get sizes and phase timings on stderr.
fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("REOPENSCAD_GEOM_TRACE").is_some())
}

/// The triangles of `m` whose box meets `other`, in order.
fn near(m: &Mesh, other: &Aabb) -> Vec<u32> {
    let (lo, hi) = other;
    let mut out = Vec::new();
    let code = crate::bvh::beyond(&m.verts, lo, hi, 0.0);
    for (t, tri) in m.tris.iter().enumerate() {
        if code[tri[0] as usize] & code[tri[1] as usize] & code[tri[2] as usize] == 0 {
            out.push(t as u32);
        }
    }
    out
}

/// How many meeting pairs of triangles an operation may have: this many per
/// input triangle, plus a base. Solids that cross each other meet in a
/// number of pairs of the order of their triangle counts; the fixtures stay
/// below one pair per triangle. Far more means two nearly coincident,
/// finely cut surfaces, whose exact arrangement has millions of pieces and
/// takes minutes: that is refused with an explanation instead.
const MEET_PER_TRIANGLE: usize = 50;
const MEET_BASE: usize = 20_000;
const NEARLY_COINCIDENT: &str = "the two surfaces nearly coincide";

/// The pairs of triangles (one of `a`, one of `b`, ascending) that can
/// meet: their boxes overlap and they are not obviously `apart`. `near` lists each mesh's triangles that reach the other's
/// box.
#[allow(clippy::type_complexity)]
fn candidates(a: &Mesh, b: &Mesh, near: [&[u32]; 2]) -> Result<(Vec<(u32, u32)>, [Vec<u32>; 2]), BoolErrorKind> {
    let limit = MEET_PER_TRIANGLE * (a.tris.len() + b.tris.len()) + MEET_BASE;
    let boxes = |m: &Mesh, list: &[u32]| -> Vec<Aabb> {
        list.iter().map(|&t| crate::bvh::tri_box(&m.tris[t as usize].map(|i| m.verts[i as usize]))).collect()
    };
    let bx = [boxes(a, near[0]), boxes(b, near[1])];
    let corners = |g: usize, t: u32| -> [[f64; 3]; 3] {
        let m = if g == 0 { a } else { b };
        m.tris[t as usize].map(|i| m.verts[i as usize])
    };
    // A tree over the shorter list, queried with the longer.
    let small = (near[1].len() < near[0].len()) as usize;
    let large = 1 - small;
    let tree = crate::bvh::Bvh::build(&bx[small]);
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    // Triangles that meet one of the other operand in a common corner and
    // nowhere else: nothing to intersect, but they are not clear of the
    // other surface.
    let mut corner: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
    for (i, q) in bx[large].iter().enumerate() {
        let tl = near[large][i];
        let cl = corners(large, tl);
        // (What is all on one side of this triangle's plane is apart
        // from it: not looked at one by one.)
        let slab = crate::bvh::Slab::of(&cl, 1.0, 0.0);
        tree.query_near(q, slab.as_ref(), |j| {
            let ts = near[small][j as usize];
            let cs = corners(small, ts);
            if pairs.len() > limit {
                return;
            }
            match relation(&cs, &cl) {
                Relation::Apart => {}
                Relation::Corner => {
                    for (g, t) in [(small, ts), (large, tl)] {
                        if corner[g].last() != Some(&t) {
                            corner[g].push(t);
                        }
                    }
                }
                Relation::Meet => {
                    pairs.push(if small == 1 { (tl, ts) } else { (ts, tl) })
                }
            }
        });
        if pairs.len() > limit {
            return Err(BoolErrorKind::Inconsistent(format!(
                "{NEARLY_COINCIDENT}: more than {limit} pairs of triangles meet. \
                 Two solids of this size cross in so many places only if their surfaces lie within rounding \
                 distance of each other over a large area without being exactly equal there \
                 (for example a solid and a copy of it moved by a hair). Make them coincide exactly or move them clearly apart"
            )));
        }
    }
    pairs.sort_unstable();
    for c in &mut corner {
        c.sort_unstable();
        c.dedup();
    }
    Ok((pairs, corner))
}

/// The general case.
///
/// Only the triangles that can meet a triangle of the other operand
/// (`candidates`) are intersected, subdivided and re-assembled (`finish`). Every
/// other triangle keeps clear of the other surface, so the other operand's
/// winding number is one constant over it and over all such triangles
/// connected to it through shared vertices (`Groups`): it is kept, dropped
/// or reversed as it is, with its vertices. That number comes for free from
/// a vertex outside the other operand's box or from a neighbouring piece
/// of a subdivided triangle; only a whole component floating inside the
/// other's box needs a ray of its own. So apart from a few plain passes
/// over the operands, the work is proportional to the part of the surface
/// where the two meet.
///
/// The seam between the two kinds of triangle is checked edge by edge.
/// Operands that overlap themselves (leftovers of rounding in earlier
/// operations) can make the seam ambiguous: two input vertices at one
/// place would have to become one, or a triangle would have to be kept
/// twice. Then, and after any failure, the operation is redone with all
/// triangles subdivided and re-assembled together (`whole`).
fn boolean_general(a: &Mesh, b: &Mesh, op: Op, ba: &Aabb, bb: &Aabb) -> Result<(Mesh, usize), BoolErrorKind> {
    // Triangles to subdivide although they do not meet the other operand.
    let mut extra: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
    for _ in 0..6 {
        match boolean_region(a, b, op, ba, bb, Some(&extra)) {
            Ok(Step::Done(m, kept)) => return Ok((m, kept)),
            Ok(Step::Widen(more)) => {
                // Rounding put a new vertex on the edge of a triangle
                // outside the region, which must therefore be split too.
                if trace() {
                    eprintln!("  widening the region by {} + {} triangles", more[0].len(), more[1].len());
                }
                if more[0].is_empty() && more[1].is_empty() {
                    break;
                }
                for g in 0..2 {
                    extra[g].extend_from_slice(&more[g]);
                    extra[g].sort_unstable();
                    extra[g].dedup();
                }
            }
            Ok(Step::Whole) => break,
            Err(BoolErrorKind::Inconsistent(m)) if m.starts_with(NEARLY_COINCIDENT) => {
                return Err(BoolErrorKind::Inconsistent(m))
            }
            Err(e) => {
                if trace() {
                    eprintln!("  {e:?}; redoing whole");
                }
                break;
            }
        }
    }
    match boolean_region(a, b, op, ba, bb, None)? {
        Step::Done(m, kept) => Ok((m, kept)),
        _ => Err(BoolErrorKind::Inconsistent("the combined surface does not close".to_string())),
    }
}

enum Step {
    /// The result, and where its rebuilt triangles start.
    Done(Mesh, usize),
    /// The seam cannot be closed as it is.
    Whole,
    /// Subdivide these triangles as well and try again.
    Widen([Vec<u32>; 2]),
}

/// `extra`: `None` to subdivide every triangle, else the triangles to
/// subdivide besides those that can meet the other operand.
fn boolean_region(
    a: &Mesh,
    b: &Mesh,
    op: Op,
    ba: &Aabb,
    bb: &Aabb,
    extra: Option<&[Vec<u32>; 2]>,
) -> Result<Step, BoolErrorKind> {
    let mut whole = extra.is_none();
    let t0 = std::time::Instant::now();
    let meshes = [a, b];
    let why = |m: &str| {
        if trace() {
            eprintln!("  {m}");
        }
    };
    let (na, nb) = (a.verts.len(), b.verts.len());
    let offset = [0u32, na as u32];
    let n_input = (na + nb) as u32;
    let region: Aabb = ([0, 1, 2].map(|k| ba.0[k].max(bb.0[k])), [0, 1, 2].map(|k| ba.1[k].min(bb.1[k])));
    let near = [near(a, bb), near(b, ba)];
    let t_near = t0.elapsed().as_secs_f64() * 1e3;
    let (mut pairs, corner) = candidates(a, b, [&near[0], &near[1]])?;
    let t_cand = t0.elapsed().as_secs_f64() * 1e3;
    let n_pairs = pairs.len();
    // The triangles to subdivide, ascending.
    let all = || -> [Vec<u32>; 2] { [(0..a.tris.len() as u32).collect(), (0..b.tris.len() as u32).collect()] };
    let pick: [Vec<u32>; 2] = if whole {
        all()
    } else {
        let mut pa: Vec<u32> = pairs.iter().map(|p| p.0).collect();
        pa.dedup();
        let mut pb: Vec<u32> = pairs.iter().map(|p| p.1).collect();
        pa.extend_from_slice(&corner[0]);
        pb.extend_from_slice(&corner[1]);
        if let Some(extra) = extra {
            pa.extend_from_slice(&extra[0]);
            pb.extend_from_slice(&extra[1]);
        }
        pa.sort_unstable();
        pa.dedup();
        pb.sort_unstable();
        pb.dedup();
        // With nearly everything involved there is nothing to save, and a
        // seam through such a tangle rarely closes.
        if 4 * (pa.len() + pb.len()) >= 3 * (a.tris.len() + b.tris.len()) {
            whole = true;
            all()
        } else {
            [pa, pb]
        }
    };
    let mut soup = Soup::new(meshes, [&pick[0], &pick[1]]);
    for p in &mut pairs {
        let ia = pick[0].binary_search(&p.0).expect("picked");
        let ib = pick[1].binary_search(&p.1).expect("picked");
        *p = (ia as u32, (soup.split + ib) as u32);
    }
    let t_soup = t0.elapsed().as_secs_f64() * 1e3;
    soup.intersect_pairs(&pairs);
    drop(pairs);
    let t_isect = t0.elapsed().as_secs_f64() * 1e3;
    soup.dedup();
    let faces: Vec<Face> = soup.faces().map_err(|e| {
        let ArrError::Cdt { tri, err } = e;
        let c = soup.corners(tri);
        BoolErrorKind::Inconsistent(format!(
            "could not subdivide a triangle of the {} operand at {:?} (source {}): {:?}",
            if soup.group_of(tri) == 0 { "first" } else { "second" },
            c[0],
            soup.src[tri as usize],
            err
        ))
    })?;
    let (patch, n) = patches(&faces, soup.split);
    let t_sub = t0.elapsed().as_secs_f64() * 1e3;
    let (n_touched, n_faces) = (soup.works.len(), faces.len());

    // The triangles left alone: join their vertices into sets with one
    // winding number each. A vertex outside the other's box settles it.
    let unknown = || BoolErrorKind::Inconsistent("could not tell inside from outside for part of the surface".to_string());
    let mut groups = Groups::new(na + nb);
    let outside = |v: u32| -> bool {
        let (p, (lo, hi)) = if (v as usize) < na { (a.verts[v as usize], bb) } else { (b.verts[v as usize - na], ba) };
        (0..3).any(|k| p[k] < lo[k] || p[k] > hi[k])
    };
    // A triangle that does not reach the other's box has all its corners
    // outside it, so only the others need joining.
    let mut alone = vec![false; na + nb];
    for g in 0..2 {
        let m = meshes[g];
        let mut next = pick[g].iter().copied().peekable();
        for &t in &near[g] {
            while next.peek().is_some_and(|&x| x < t) {
                next.next();
            }
            if next.peek() == Some(&t) {
                next.next();
                continue;
            }
            let v = m.tris[t as usize].map(|i| offset[g] + i);
            let mut joined = groups.union(v[0], v[1]) && groups.union(v[1], v[2]);
            for &i in &v {
                alone[i as usize] = true;
                if outside(i) {
                    joined &= groups.learn(i, 0);
                }
            }
            if !joined {
                return Err(unknown());
            }
        }
    }
    // Pieces with a corner at such a vertex belong to its set.
    let label = |f: &Face, p: u32| -> u32 {
        let (tv, to) = (soup.tris[f.tri as usize], soup.orig[f.tri as usize]);
        (0..3).find(|&j| tv[j] == p).map_or(crate::finish::NONE, |j| to[j])
    };
    let mut link = vec![crate::finish::NONE; n];
    if !whole {
        for (fi, f) in faces.iter().enumerate() {
            for &p in &f.v {
                let l = label(f, p);
                if l == crate::finish::NONE {
                    continue;
                }
                let free = !alone[l as usize] && outside(l);
                if free && !groups.learn(l, 0) {
                    return Err(unknown());
                }
                if alone[l as usize] || free {
                    let first = &mut link[patch[fi] as usize];
                    if *first == crate::finish::NONE {
                        *first = l;
                    } else if !groups.union(*first, l) {
                        return Err(unknown());
                    }
                }
            }
        }
    }
    let mut prism: Aabb = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &soup.xyz {
        for k in 0..3 {
            prism.0[k] = prism.0[k].min(p[k]);
            prism.1[k] = prism.1[k].max(p[k]);
        }
    }
    let mut rays = Rays::new(meshes, region, prism);
    let t_groups = t0.elapsed().as_secs_f64() * 1e3;
    let class = classify(&soup, &faces, &patch, &link, &mut groups, &mut rays).ok_or_else(unknown)?;
    let t_class = t0.elapsed().as_secs_f64() * 1e3;
    let count = face_counts(&soup, &faces, &patch, &class, op);
    let mut out: Vec<OutFace> = Vec::with_capacity(faces.len());
    for (fi, f) in faces.iter().enumerate() {
        let c = count[fi];
        if c == 0 {
            continue;
        }
        // Corners that are vertices of the face's own input triangle.
        let (v, orig) = if c < 0 {
            ([f.v[0], f.v[2], f.v[1]], [label(f, f.v[0]), label(f, f.v[2]), label(f, f.v[1])])
        } else {
            (f.v, f.v.map(|p| label(f, p)))
        };
        // How the face is wound in its plane, to notice if rounding turns
        // it over.
        let corners = soup.corners(f.tri);
        let (axis, sign) = crate::predicates::dominant_axis(&corners[0], &corners[1], &corners[2]);
        let facing = (axis as u8, (if c < 0 { -sign } else { sign }) as i8);
        for _ in 0..c.unsigned_abs() {
            out.push(OutFace { v, orig, src: soup.src[f.tri as usize], tri: f.tri, facing });
        }
    }
    // The triangles left alone: kept, dropped or reversed.
    let mut touched = vec![false; na + nb];
    for t in &soup.orig {
        for &v in t {
            touched[v as usize] = true;
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut src: Vec<SourceId> = Vec::new();
    let mut shared = vec![false; na + nb];
    // Directed edges of kept triangles between vertices of the region.
    let mut seam: FastMap<(u32, u32), u32> = FastMap::default();
    for g in 0..2 {
        let m = meshes[g];
        let mut next = pick[g].iter().copied().peekable();
        for (t, tri) in m.tris.iter().enumerate() {
            if next.peek() == Some(&(t as u32)) {
                next.next();
                continue;
            }
            let v = tri.map(|i| offset[g] + i);
            let w = match if outside(v[0]) { Some(0) } else { groups.known(v[0]) } {
                Some(w) => w,
                None => {
                    // A component that floats inside the other's box.
                    let c = tri.map(|i| m.verts[i as usize]);
                    let e = c.map(Pt::explicit);
                    let o = centroid(&e[0], &e[1], &e[2]);
                    let cl = rays.winding(1 - g, &o, &c, true).ok_or_else(unknown)?;
                    if cl.pos != cl.neg || !groups.learn(v[0], cl.pos) {
                        return Err(unknown());
                    }
                    cl.pos
                }
            };
            let c = if g == 0 { op.winding(1, w) - op.winding(0, w) } else { op.winding(w, 1) - op.winding(w, 0) };
            let v = match c {
                0 => continue,
                1 => v,
                -1 => [v[0], v[2], v[1]],
                _ => {
                    why("a triangle would be kept more than once");
                    return Ok(Step::Whole);
                }
            };
            for k in 0..3 {
                shared[v[k] as usize] = true;
                let (x, y) = (v[k], v[(k + 1) % 3]);
                if touched[x as usize] && touched[y as usize] {
                    *seam.entry((x, y)).or_insert(0) += 1;
                }
            }
            tris.push(v);
            src.push(m.src[t]);
        }
    }
    // A region edge may stay open if a kept triangle has its reverse (and
    // no kept triangle has the edge itself).
    let t_alone = t0.elapsed().as_secs_f64() * 1e3;
    let shared_edge = |p: u32, q: u32| -> bool { seam.contains_key(&(q, p)) && !seam.contains_key(&(p, q)) };
    let fin = match finish(&soup.pts, &out, &region, n_input, false, &|v| shared[v as usize], &shared_edge) {
        Ok(fin) => fin,
        Err(FinishError::Open { from, to }) => {
            return Err(BoolErrorKind::Inconsistent(format!(
                "the combined surface is open at the edge from {from:?} to {to:?}"
            )))
        }
        Err(FinishError::Cleanup(m)) => return Err(BoolErrorKind::Inconsistent(m.to_string())),
        Err(FinishError::Outside(edges)) => {
            // Find the triangles outside the region with these edges.
            let want: FastMap<(u32, u32), ()> =
                edges.iter().flat_map(|&(p, q)| [((p, q), ()), ((q, p), ())]).collect();
            let mut more: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
            for g in 0..2 {
                let mut next = pick[g].iter().copied().peekable();
                for (t, tri) in meshes[g].tris.iter().enumerate() {
                    if next.peek() == Some(&(t as u32)) {
                        next.next();
                        continue;
                    }
                    let v = tri.map(|i| offset[g] + i);
                    if (0..3).any(|k| want.contains_key(&(v[k], v[(k + 1) % 3]))) {
                        more[g].push(t as u32);
                    }
                }
            }
            return Ok(Step::Widen(more));
        }
    };
    if !fin.alias.is_empty() {
        why("two input vertices at one place");
        return Ok(Step::Whole);
    }
    // The seam: every edge of a kept triangle towards the region is closed
    // by exactly one region edge, and the other way round.
    let mut wanted = 0usize;
    for (&(x, y), &k) in &seam {
        if !seam.contains_key(&(y, x)) {
            if k != 1 {
                why("doubled seam edge");
                return Ok(Step::Whole);
            }
            wanted += 1;
        }
    }
    if fin.open.len() != wanted {
        why("seam edges do not pair up");
        return Ok(Step::Whole);
    }
    // No rebuilt edge may repeat an edge of a kept triangle.
    if !seam.is_empty() {
        for t in &fin.tris {
            for k in 0..3 {
                if seam.contains_key(&(t[k], t[(k + 1) % 3])) {
                    why("a rebuilt edge repeats a kept one");
                    return Ok(Step::Whole);
                }
            }
        }
    }
    let mut seen: FastMap<(u32, u32), ()> = FastMap::default();
    for &(p, q) in &fin.open {
        if !shared_edge(p, q) || seen.insert((p, q), ()).is_some() {
            why("a seam edge has no partner");
            return Ok(Step::Whole);
        }
    }
    let t_fin = t0.elapsed().as_secs_f64() * 1e3;
    let kept = tris.len();
    tris.extend_from_slice(&fin.tris);
    src.extend_from_slice(&fin.src);
    // Number the vertices in use, in order of first use.
    let mut id = vec![u32::MAX; na + nb + fin.new_verts.len()];
    let mut verts: Vec<[f64; 3]> = Vec::new();
    for t in &mut tris {
        for v in t.iter_mut() {
            let i = *v as usize;
            if id[i] == u32::MAX {
                id[i] = verts.len() as u32;
                verts.push(if i < na {
                    a.verts[i]
                } else if i < na + nb {
                    b.verts[i - na]
                } else {
                    fin.new_verts[i - na - nb]
                });
            }
            *v = id[i];
        }
    }
    let mesh = Mesh { verts, tris, src };
    if trace() {
        eprintln!(
            "  detail: near {:.2} cand {:.2} ({} pairs) soup {:.2} tritri {:.2} | groups {:.2} | alone {:.2} finish {:.2} assemble {:.2}",
            t_near,
            t_cand - t_near,
            n_pairs,
            t_soup - t_cand,
            t_isect - t_soup,
            t_groups - t_sub,
            t_alone - t_class,
            t_fin - t_alone,
            t0.elapsed().as_secs_f64() * 1e3 - t_fin
        );
        eprintln!(
            "boolean {:?}: {} + {} triangles, {} touched, {} faces, {} patches -> {} triangles; ms: intersect {:.2}, subdivide {:.2}, classify {:.2}, finish {:.2}; picked {}+{}, rays {}{}",
            op,
            a.tris.len(),
            b.tris.len(),
            n_touched,
            n_faces,
            n,
            mesh.tris.len(),
            t_isect,
            t_sub - t_isect,
            t_class - t_sub,
            t0.elapsed().as_secs_f64() * 1e3 - t_class,
            pick[0].len(),
            pick[1].len(),
            rays.cast,
            if whole { ", whole" } else { "" }
        );
    }
    Ok(Step::Done(mesh, kept))
}

/// How many times each face belongs to the result's boundary (negative:
/// reversed).
///
/// The result's winding number is `W(a, b)`, with `a` and `b` the operands'
/// winding numbers. Fix a direction of travel through a point of the combined
/// surface; `a` changes by `da` and `b` by `db` there (the faces of each
/// operand through the point), and `W` changes by
///
/// ```text
/// [W(a + da, b) - W(a, b)] + [W(a + da, b + db) - W(a + da, b)]
/// ```
///
/// `W` is linear in each argument, so the first bracket is `da` times
/// `W(1, b before) - W(0, b before)` and is shared out to the first
/// operand's faces, and the second is `db` times
/// `W(a after, 1) - W(a after, 0)` for the second operand's. Away from
/// coincident faces before and after are the same and this is the familiar
/// inside/outside test. The direction of travel only has to be the same for
/// all faces in one plane: it is against the plane's normal, taken with its
/// first non-zero component positive.
///
/// Where a patch of each operand covers the same region, the two are then
/// replaced by one (the first operand's) with the sum of their counts, so
/// that touching solids leave no doubled wall behind.
fn face_counts(soup: &Soup, faces: &[Face], patch: &[u32], class: &[PatchClass], op: Op) -> Vec<i32> {
    let own = |f: &Face, before: i32, after: i32| -> i32 {
        if soup.group_of(f.tri) == 0 {
            op.winding(1, before) - op.winding(0, before)
        } else {
            op.winding(after, 1) - op.winding(after, 0)
        }
    };
    let mut second = vec![false; class.len()];
    for (fi, f) in faces.iter().enumerate() {
        second[patch[fi] as usize] = soup.group_of(f.tri) == 1;
    }
    let mut count = vec![0i32; faces.len()];
    let mut coincident = false;
    for (fi, f) in faces.iter().enumerate() {
        let c = class[patch[fi] as usize];
        // Travel is from the positive side of the plane to the negative.
        count[fi] = own(f, c.pos, c.neg);
        coincident |= c.pos != c.neg;
    }
    if !coincident {
        return count;
    }
    // Patches lying in the other operand's surface. Such a patch is flat,
    // and its faces add up to a region with multiplicities (negative where
    // they face the other way). That region is determined by its outline:
    // the patch's edges, each counted +1 or -1 by direction, where the sum
    // is not zero.
    let mut edges: Vec<(u32, u64, i32)> = Vec::new();
    for (fi, f) in faces.iter().enumerate() {
        let p = patch[fi];
        if class[p as usize].pos == class[p as usize].neg {
            continue;
        }
        for k in 0..3 {
            let (a, b) = (f.v[k], f.v[(k + 1) % 3]);
            if a < b {
                edges.push((p, ((a as u64) << 32) | b as u64, 1));
            } else {
                edges.push((p, ((b as u64) << 32) | a as u64, -1));
            }
        }
    }
    edges.sort_unstable_by_key(|e| (e.0, e.1));
    // (outline, second operand?, patch, flip): the outline is stored with
    // its first entry positive; `flip` is -1 if that took negating it.
    let mut outlines: Vec<(Vec<(u64, i32)>, bool, u32, i32)> = Vec::new();
    let mut i = 0;
    while i < edges.len() {
        let p = edges[i].0;
        let mut outline: Vec<(u64, i32)> = Vec::new();
        while i < edges.len() && edges[i].0 == p {
            let key = edges[i].1;
            let mut net = 0;
            while i < edges.len() && edges[i].0 == p && edges[i].1 == key {
                net += edges[i].2;
                i += 1;
            }
            if net != 0 {
                outline.push((key, net));
            }
        }
        if outline.is_empty() {
            continue;
        }
        let flip = if outline[0].1 < 0 { -1 } else { 1 };
        if flip < 0 {
            for e in &mut outline {
                e.1 = -e.1;
            }
        }
        outlines.push((outline, second[p as usize], p, flip));
    }
    // Among equal outlines the first operand's patches lead.
    outlines.sort_unstable();
    // Patches with the same outline (up to sign) cover the same region: the
    // first takes the sum of their counts and the others drop out, so that
    // touching solids leave no doubled wall behind.
    let mut merged: Vec<Option<i32>> = vec![None; class.len()];
    let mut any = false;
    let mut i = 0;
    while i < outlines.len() {
        let mut j = i + 1;
        while j < outlines.len() && outlines[j].0 == outlines[i].0 {
            j += 1;
        }
        if j - i > 1 {
            let mut total = 0;
            for o in &outlines[i..j] {
                let q = o.2 as usize;
                let c = class[q];
                let each = if o.1 {
                    op.winding(c.neg, 1) - op.winding(c.neg, 0)
                } else {
                    op.winding(1, c.pos) - op.winding(0, c.pos)
                };
                total += o.3 * each;
                merged[q] = Some(0);
            }
            merged[outlines[i].2 as usize] = Some(outlines[i].3 * total);
            any = true;
        }
        i = j;
    }
    if any {
        for (fi, c) in count.iter_mut().enumerate() {
            if let Some(m) = merged[patch[fi] as usize] {
                *c = m;
            }
        }
    }
    count
}

/// Union of any number of solids (`&[Mesh]`, `&[&Mesh]`, `&[Arc<Mesh>]`...).
pub fn union_all<M: Borrow<Mesh>>(meshes: &[M]) -> Result<Mesh, BoolError> {
    // Pairwise rounds keep operands small and of similar size. Only results
    // are owned: the inputs are never copied, except a single one.
    let mut level: Vec<Cow<Mesh>> =
        meshes.iter().map(|m| m.borrow()).filter(|m| !m.is_empty()).map(Cow::Borrowed).collect();
    while level.len() > 1 {
        let mut next: Vec<Cow<Mesh>> = Vec::with_capacity(level.len() / 2 + 1);
        let mut it = level.into_iter();
        while let Some(x) = it.next() {
            match it.next() {
                Some(y) => next.push(Cow::Owned(boolean(&x, &y, Op::Union)?)),
                None => next.push(x),
            }
        }
        level = next;
    }
    Ok(level.pop().map(Cow::into_owned).unwrap_or_default())
}

/// `a` minus every solid in `cutters`: the cutters are united first (they
/// are usually small and apart), then taken out of `a` in one operation, so
/// a large `a` is gone through once and not once per cutter.
pub fn difference_all<M: Borrow<Mesh>>(a: &Mesh, cutters: &[M]) -> Result<Mesh, BoolError> {
    match cutters {
        [] => Ok(a.clone()),
        [one] => boolean(a, one.borrow(), Op::Difference),
        _ => boolean(a, &union_all(cutters)?, Op::Difference),
    }
}

/// The part common to all solids. Empty for an empty list.
pub fn intersection_all<M: Borrow<Mesh>>(meshes: &[M]) -> Result<Mesh, BoolError> {
    let Some((first, rest)) = meshes.split_first() else { return Ok(Mesh::new()) };
    let mut m: Cow<Mesh> = Cow::Borrowed(first.borrow());
    for c in rest {
        if m.is_empty() {
            break;
        }
        m = Cow::Owned(boolean(&m, c.borrow(), Op::Intersection)?);
    }
    Ok(m.into_owned())
}
