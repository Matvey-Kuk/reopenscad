//! The language's fit calls on a scan or a part: each takes the mesh, the query's `z` or `in=`
//! box, and gathers its own points. Fits on a caller's list of points are in [`crate::fit`].

use crate::fit::*;
use crate::linalg::*;
use crate::query::{points, section_z, Region, SectionCut};
use reopenscad_analysis::MeshIndex;

/// Which outlines of a section a fit should use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Every outline in the box.
    All,
    /// Surfaces facing away from the middle of the section: the outside of a hollow body.
    Outer,
    /// Surfaces facing the middle: its inside wall.
    Inner,
}

/// Outline points of the section at `z`, evenly spaced (at most about 10 000 of them, never
/// closer than 0.02 mm or farther apart than 0.25 mm).
pub fn outline_points(index: &MeshIndex, z: f64, within: Option<&Region>, side: Side) -> (SectionCut, Vec<V2>) {
    let cut = section_z(index, z, within);
    let spacing = (cut.total_length() / 10_000.0).clamp(0.02, 0.25);
    let pts = match side {
        Side::All => cut.sample_2d(spacing),
        Side::Outer => cut.sample_2d_facing(spacing, true),
        Side::Inner => cut.sample_2d_facing(spacing, false),
    };
    (cut, pts)
}

/// `fit_circle(of, z=, in=)`.
pub fn circle_at(index: &MeshIndex, z: f64, within: Option<&Region>, o: &FitOptions) -> Result<CircleFit, FitError> {
    fit_circle(&outline_points(index, z, within, Side::All).1, o)
}

/// `fit_rrect(of, z=, in=)`. With `Side::All` and a hollow body both walls are offered and the
/// fit takes whichever more points agree on; ask for one side to be sure.
pub fn rrect_at(index: &MeshIndex, z: f64, within: Option<&Region>, side: Side, o: &FitOptions) -> Result<RRectFit, FitError> {
    fit_rrect(&outline_points(index, z, within, side).1, o)
}

/// `fit_line(of, z=, in=)`: the line is in the plane of the section.
pub fn line_at(index: &MeshIndex, z: f64, within: Option<&Region>, o: &FitOptions) -> Result<LineFit, FitError> {
    let pts: Vec<V3> = outline_points(index, z, within, Side::All).1.iter().map(|p| [p[0], p[1], z]).collect();
    let mut f = fit_line(&pts, o)?;
    // Every point was at this height: keep the answer exactly in the section's plane.
    f.dir = unit([f.dir[0], f.dir[1], 0.0]);
    f.point[2] = z;
    f.ends[0][2] = z;
    f.ends[1][2] = z;
    Ok(f)
}

/// `fit_poly(of, degree=, z=, in=)`: y as a polynomial of x along the section's outlines.
pub fn poly_at(index: &MeshIndex, z: f64, within: Option<&Region>, degree: usize, o: &FitOptions) -> Result<PolyFit, FitError> {
    fit_poly(&outline_points(index, z, within, Side::All).1, degree, o)
}

/// `fit_plane(of, in=)`: through surface points in the box; the normal points the way the
/// surface faces.
pub fn plane_in(index: &MeshIndex, within: Option<&Region>, o: &FitOptions) -> Result<PlaneFit, FitError> {
    let set = points(index, within, o.max_points);
    let pos = set.positions_f64();
    let mut f = fit_plane(&pos, None, o)?;
    let mut facing = [0.0; 3];
    for n in set.normals_f64() {
        facing = add(facing, n);
    }
    if dot(facing, f.normal) < 0.0 {
        f.normal = scale(f.normal, -1.0);
        f.offset = -f.offset;
        f.v = scale(f.v, -1.0);
    }
    Ok(f)
}

/// `fit_cylinder(of, in=)`, as a cone when `cone` is set (the record then carries the draft).
pub fn cylinder_in(index: &MeshIndex, within: Option<&Region>, cone: bool, o: &FitOptions) -> Result<CylinderFit, FitError> {
    let set = points(index, within, o.max_points.min(50_000));
    fit_cylinder(&set.positions_f64(), Some(&set.normals_f64()), None, cone, o)
}

/// `fit_patch(of, n=, in=)`: an `nx` by `ny` grid over the box's x and y (over the mesh's own
/// extent without a box). Heights are those of all surface in the box, so the box should hold
/// one layer of surface: limit it in z where the mesh folds under itself.
pub fn patch_in(index: &MeshIndex, within: Option<&Region>, nx: usize, ny: usize, o: &FitOptions) -> Result<PatchFit, FitError> {
    let Some((blo, bhi)) = index.bounds() else { return Err(FitError::TooFewPoints { have: 0, need: 6 }) };
    let (mut lo, mut hi) = ([blo[0], blo[1]], [bhi[0], bhi[1]]);
    if let Some(r) = within {
        for k in 0..2 {
            lo[k] = lo[k].max(r.lo[k]);
            hi[k] = hi[k].min(r.hi[k]);
        }
    }
    // Points a little beyond the box feed the grid points on its border.
    let reach = ((hi[0] - lo[0]) / (nx.max(2) - 1) as f64).max((hi[1] - lo[1]) / (ny.max(2) - 1) as f64);
    let wide = match within {
        Some(r) => Region { lo: [lo[0] - reach, lo[1] - reach, r.lo[2]], hi: [hi[0] + reach, hi[1] + reach, r.hi[2]] },
        None => Region { lo: [lo[0] - reach, lo[1] - reach, f64::NEG_INFINITY], hi: [hi[0] + reach, hi[1] + reach, f64::INFINITY] },
    };
    let set = points(index, Some(&wide), o.max_points.max(60 * nx * ny));
    fit_patch(&set.positions_f64(), lo, hi, nx, ny, o)
}

/// `fit_corner(of, z=, in=)`: one rounded corner of the section's outline inside the box.
pub fn corner_at(index: &MeshIndex, z: f64, within: Option<&Region>, side: Side, o: &FitOptions) -> Result<crate::fit::CornerFit, FitError> {
    crate::fit::fit_corner(&outline_points(index, z, within, side).1, o)
}
