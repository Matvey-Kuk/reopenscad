//! Structural analysis of one part: stiffness, strength and movement under
//! supports and loads, on a grid of cubes.
pub mod engine;
pub mod material;
pub mod report;
pub mod testparts;
pub mod voxel;

pub use engine::{sharp_inner_corner, solve_design, solve_design_with, DesignAnswer, surface_from_bytes, surface_to_bytes, DesignStep, VertexResult, SURFACE_BYTES_VERSION, GridSize, Load, LoadKind, Mode, Problem, Progress, Reaction, Region, Seat, Solved, Stats, StressAt, Support, SupportKind, Unknown};
pub use material::{Duration, Material, Pattern, Print, Resin, RESINS, RESIN_BRITTLE, RESIN_CYCLIC, RESIN_NU, RESIN_SUSTAINED};
pub use report::{analyse, decide, estimate, Estimate, grid_series, solve_on, Banded, Limit, Quantity, Report, Sense, Verdict};
