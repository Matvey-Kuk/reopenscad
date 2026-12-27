//! Primitive shapes, 2D outlines and 2D-to-3D operations.
//!
//! Every 3D function returns a closed, outward-oriented, indexed
//! [`Mesh`](reopenscad_geom::Mesh) built directly (no booleans), with shared
//! vertices, no duplicate vertices and no zero-area triangles, and stamps
//! the given `SourceId` on every triangle. Bad parameters give a
//! [`ShapeError`], never a broken mesh.
//!
//! The tessellation rule (`$fe`, `$fn`, inscribed facets) is documented in
//! [`tess`].
//!
//! The 2D kernel: [`Shape2D`] with exact booleans ([`bool2d`]), [`offset`]
//! and [`band`], convex hulls ([`hull`], also for 3D), outline values
//! ([`outline`]) and [`text`](font) from real fonts.
//!
//! Also here: [`thread`](thread::thread) (screw threads as one mesh),
//! [`projection`](project::projection) (shadow and cross-section),
//! [`minkowski2d`] / [`minkowski3d`], [`merge_coplanar`],
//! [`loft`](loft::loft) and the hollow [`shell_loft`] / [`shell_extrude`],
//! [`sweep`](sweep::sweep) with [`helix`], [`pipe`](sweep::pipe),
//! [`patch`](patch::patch), [`wrap`](wrap::wrap), and the exact
//! [`self_intersections`] test.
//!
//! Three things do use the mesh booleans of `reopenscad_geom`:
//! [`split`](split::split) (cutting a part into pieces with alignment
//! pins), [`shell_extrude`] when the extrusion has a chamfered or filleted
//! rim, and [`minkowski3d`].
//!
//! Exchange formats as bytes: [`write_glb`] and [`write_step`]
//! ([`exchange`]).
//!
//! Not built here: shaping of complex scripts and variable PostScript
//! (CFF2) fonts in `text`.

// `!(x > 0.0)` is deliberate throughout: it is also true for NaN.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod bool2d;
pub mod error;
pub mod exchange;
pub mod extrude;
pub mod font;
pub mod hull;
pub mod loft;
pub mod minkowski;
pub mod offset;
pub mod outline;
pub mod patch;
pub mod predicates;
pub mod project;
pub mod revolve;
pub mod shape2d;
pub mod simplify;
pub mod selfx;
pub mod solids;
pub mod split;
mod skin;
pub mod sweep;
mod v3;
pub mod wrap;
pub mod tess;
pub mod thread;
pub mod transform;
pub mod triangulate;

pub use bool2d::{difference, intersection, resolve, union, union_all, xor, FillRule};
pub use error::{ErrorKind, Result, ShapeError};
pub use extrude::{linear_extrude, LinearExtrudeParams};
pub use font::{parse_font_spec, text, textmetrics, Direction, FontSource, Fonts, HAlign, TextMetrics, TextParams, VAlign, DEFAULT_FONT};
pub use hull::{hull2d, hull3d, hull3d_points, hull_points};
pub use loft::{loft, shell_extrude, shell_loft, LoftRing, LoftSection, ShellOpen};
pub use exchange::{write_glb, write_step, ExportPart};
pub use minkowski::{is_convex_2d, is_convex_3d, minkowski2d, minkowski3d};
pub use offset::{band, offset, Join};
pub use outline::{arc_through, intersect_lines, spline_points, tangents, Anchor, Circle, Outline, OutlineItem, ResolvedOutline, Tangents};
pub use patch::patch;
pub use project::projection;
pub use wrap::wrap;
pub use predicates::{orient2d, P2};
pub use reopenscad_geom::mesh::SourceId;
pub use reopenscad_geom::Mesh;
pub use revolve::{
    capsule, cylinder, rotate_extrude, sphere, torus, tube, CylinderParams, RotateExtrudeParams, Span,
    TorusParams, TubeParams,
};
pub use shape2d::{
    circle, ellipse, ngon, polygon, sector, slot, square, treat_corners, Corner, NgonSize, SectorParams,
    Shape2D, SquareParams,
};
pub use simplify::merge_coplanar;
pub use selfx::{self_intersections, self_intersections_up_to};
pub use sweep::{helix, pipe, pipe_path, spline_path, sweep, Path3, PipeParams};
pub use split::{components, split, Piece, PieceCut, Split, SplitParams, SplitPin, SPLIT_FIT};
pub use solids::{cube, half, polyhedron, wedge, CubeParams, HalfSpace, WedgeParams};
pub use tess::Tess;
pub use thread::{default_thread_fit, thread, ThreadParams, THREAD_FIT};
pub use transform::{
    mirror, multmatrix, place, rotate, rotate_about, scale, transform, transform_in_place, translate, Affine,
    Frame, V3,
};
pub use triangulate::triangulate;
