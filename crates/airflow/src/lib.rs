//! Airflow and heat on a regular grid: a lattice Boltzmann flow solver
//! (D3Q19), walls cut from meshes, fans, heat and forces.
pub mod api;
pub mod boundary;
pub mod cases;
pub mod collide;
pub mod fan;
pub mod forces;
#[cfg(target_os = "macos")]
pub mod gpu;
pub mod heat;
pub mod lattice;
pub mod monitor;
pub mod par;
pub mod real;
pub mod sim;
pub(crate) mod tiny;
pub mod units;
pub mod viz;
pub mod voxel;

pub use boundary::{Builder, TAG_BC, TAG_FLUID, TAG_WALL};
pub use collide::Model;
pub use lattice::{Bc, Lattice};
pub use par::Par;
pub use real::Real;
pub use sim::{gpu_available, gpu_touch_count, Flow, Gpu, GpuFail, RanOn};
