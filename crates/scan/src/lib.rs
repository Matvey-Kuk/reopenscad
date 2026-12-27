//! Scans: mesh import and cleaning, caching, pose proposals, raw queries, robust fits,
//! feature listing and deviation against a model.
//!
//! A scan is a triangle mesh that may have holes. It is never repaired: holes stay open and no
//! surface is invented. Every query also works on a finished part through its
//! [`reopenscad_analysis::MeshIndex`].

pub mod cache;
pub mod hash;
pub mod deviation;
pub mod features;
pub mod fit;
pub mod import;
pub mod linalg;
pub mod measure;
pub mod pose;
pub mod query;

pub use cache::{from_bytes, index_mesh, open, OpenTimings, Origin, Scan, ENGINE_VERSION};
pub use deviation::{deviation, signed_distance, signed_distance_any, DevRegion, Deviation, DeviationOptions, BEYOND};
pub use features::{features, report_text, CylinderFeature, FeatureOptions, Features, PlaneFeature, PrincipalAxes, RoundKind};
pub use fit::{fit_circle, fit_cylinder, fit_line, fit_patch, fit_plane, fit_poly, fit_corner, fit_rrect, plane_through, CornerFit, CircleFit, CylinderFit, FitError, FitOptions, LineFit, PatchFit, PlaneFit, PolyFit, Quality, RRectFit};
pub use import::{BoundaryLoop, CleanReport, Format, RawMesh};
pub use measure::{circle_at, corner_at, cylinder_in, line_at, outline_points, patch_in, plane_in, poly_at, rrect_at, Side};
pub use pose::{level_on_points, propose_pose, Confidence, PoseAlternative, PoseProposal, level_on, level_on_box, Levelled};
pub use query::{heights, points, ray, section, section_z, Heights, Outline, PointSet, Region, SectionCut};

use std::fmt;

/// Why a scan could not be opened.
#[derive(Clone, Debug, PartialEq)]
pub enum ScanError {
    Io(String),
    Format(String),
    Empty(String),
}

impl fmt::Display for ScanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanError::Io(s) | ScanError::Format(s) | ScanError::Empty(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for ScanError {}
