//! Measurements on finished meshes: gap, overlap, travel, thickness, overhang, edges.
//!
//! Every function takes plain meshes (or a [`MeshIndex`], the search tree built once per mesh
//! and shared between calls) and returns a result struct holding the value and where it occurs:
//! points in mm, triangle indices and source ids. A measurement that cannot be made returns
//! [`Unknown`] with the reason; it never returns a made-up number.

pub mod gap;
pub mod hang;
pub mod index;
pub mod surface;
pub mod thickness;
pub mod travel;
pub mod tritri;
mod v;

pub use gap::{gap, gap_moved, overlap, Gap, Overlap, Relation};
pub use hang::{Excused, Limits};
pub use index::{Aabb, Location, MeshIndex, Nearest, RayHit, Section, Tree};
pub use surface::{area, bodies, bounds, centroid, edges, overhang, overhang_with, volume, Body, EdgeChain, Overhang, OverhangRegion, OverhangSource, SharpEdges};
pub use thickness::{thickness, thickness_2d, Thickness, Thickness2d, ThicknessOptions};
pub use travel::{travel_helix, travel_helix_reference, travel_path, travel_rotate, Blocker, Travel, TravelMethod, TravelOptions};
pub use v::{Rigid, V3};

use std::fmt;

/// Why a measurement could not be made. Never counts as a pass.
#[derive(Clone, Debug, PartialEq)]
pub enum Unknown {
    /// The named input has no triangles.
    Empty(&'static str),
    /// A search stopped before it reached an answer.
    NotConverged(String),
    /// The boolean kernel could not build the shared region.
    Boolean(String),
    /// The request is outside what the function can measure.
    Unsupported(String),
    /// The part has no pair of opposing faces to measure a wall between.
    NoWalls(String),
    /// The geometry has no volume or area to measure.
    Degenerate(String),
}

impl fmt::Display for Unknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unknown::Empty(what) => write!(f, "the {what} is empty"),
            Unknown::NotConverged(s) | Unknown::Boolean(s) | Unknown::Unsupported(s) | Unknown::NoWalls(s) | Unknown::Degenerate(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for Unknown {}

/// Exact point-in-solid test; see [`MeshIndex::locate`].
pub fn locate(mesh: &reopenscad_geom::Mesh, p: V3) -> Location {
    MeshIndex::new(mesh).locate(p)
}
