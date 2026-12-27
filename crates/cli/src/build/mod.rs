//! The build pipeline: an evaluated scene in, finished parts out.
//!
//! ```text
//! Node tree ──mesher──► Geo (Mesh or Shape2D) ──assembly──► finished parts, states, print poses
//!                 ▲
//!               cache (memory, then .cache/ on disk), keyed by Node::fingerprint + engine version
//! ```

pub mod assembly;
pub mod cache;
pub mod error;
pub mod mesher;
pub mod par;
pub mod xform;

pub use assembly::{assemble, build_scene, Built, BuiltPart, BuiltPiece, BuiltState, PartGeo, Pose, PrintUnit};
pub use cache::Cache;
pub use error::BuildError;
pub use mesher::{Geo, Mesher, OpStats};
pub use par::Pool;
