//! Geometry kernel: indexed triangle meshes and exact booleans.
mod apart;
mod arrange;
pub mod big;
pub mod boolean;
pub mod bvh;
pub mod cdt;
mod classify;
mod finish;
pub mod hash;
pub mod iv;
pub mod mesh;
pub mod predicates;
pub mod selfx;
#[doc(hidden)]
pub mod testkit;
mod tidy;
pub mod transform;
mod weld;
pub use boolean::{boolean, boolean_validated, difference_all, intersection_all, union_all, BoolError, BoolErrorKind, Op};
pub use mesh::{supported, BadEdge, Mesh, MeshError, SourceId, MAX_COORD};
pub use tidy::{tidy_all as tidy, tolerance as tidy_tolerance};
pub use weld::{bounds_near, tolerance, WELD};
pub use transform::{remove_flat_triangles, transform, Matrix, TransformError};
