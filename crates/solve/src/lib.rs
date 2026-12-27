//! Structural solver core (T0 spike): voxel grid, 8-node cubes, matrix-free
//! operator, multigrid-preconditioned conjugate gradients, stress recovery.
//! Std only. Same bits for any thread count.
pub mod cases;
pub mod element;
pub mod grid;
pub mod material;
pub mod model;
pub mod multigrid;
pub mod operator;
pub mod par;
pub mod pcg;
pub mod stress;

pub use element::Formulation;
pub use grid::Grid;
pub use model::{Boundary, Model, Precond, Solution, SolveOpts};
pub use multigrid::{Coarsening, Cycle, MgOpts};
pub use par::Par;
