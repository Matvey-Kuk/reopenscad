//! Two grids, error bands and one-sided decisions.
use reopenscad_solve::par::Par;

use crate::engine::{solve_at, GridSize, Mode, Problem, Region, Solved, Unknown};
use crate::voxel::{dominant_axes, norm, V3};

/// The grid sizes a solve may use, mm: 0.1, 0.125, 0.16, 0.2, 0.25, 0.32,
/// 0.4, 0.5, 0.63, 0.8, then the same times ten, and so on.
const STEPS: [f64; 10] = [1.0, 1.25, 1.6, 2.0, 2.5, 3.2, 4.0, 5.0, 6.3, 8.0];

fn series(i: i64) -> f64 {
    let (d, m) = (i.div_euclid(10), i.rem_euclid(10));
    // Decimal text avoids sizes like 0.15999999.
    format!("{}e{}", STEPS[m as usize], d).parse().unwrap()
}

fn index_at_most(x: f64) -> i64 {
    let mut i = (10.0 * x.log10()).floor() as i64 + 2;
    while series(i) > x * (1.0 + 1e-12) {
        i -= 1;
    }
    i
}

/// The series size `steps` places from `h`: negative = finer. `h` itself is
/// first moved down to the series. Two steps change the size by about 1.6.
pub fn grid_series(h: f64, steps: i64) -> f64 {
    series(index_at_most(h) + steps)
}

/// A value with the range the true value is expected in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Banded {
    pub value: f64,
    pub lo: f64,
    pub hi: f64,
}

impl Banded {
    /// Half the width of the range.
    pub fn band(&self) -> f64 {
        0.5 * (self.hi - self.lo)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    AtMost,
    AtLeast,
}

#[derive(Clone, Debug)]
pub enum Quantity {
    /// Largest movement anywhere, mm.
    Deflection,
    /// Strength for the load's duration / stress, at the worst judged place.
    Safety,
    /// Size of the movement of a point, mm.
    DisplacementAt(V3),
    /// Angle between two surface regions, degrees.
    BendAngle(Region, Region),
}

#[derive(Clone, Debug)]
pub struct Limit {
    pub quantity: Quantity,
    pub sense: Sense,
    pub limit: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Fail,
    /// No decision; the reason says why (`TooClose`, or the quantity could not be read).
    Unknown(Unknown),
}

/// Pass when the whole range is on the right side of the limit, fail when
/// the whole range is on the wrong side, otherwise `None`: too close.
pub fn decide(v: &Banded, sense: Sense, limit: f64) -> Option<bool> {
    match sense {
        Sense::AtMost if v.hi <= limit => Some(true),
        Sense::AtMost if v.lo > limit => Some(false),
        Sense::AtLeast if v.lo >= limit => Some(true),
        Sense::AtLeast if v.hi < limit => Some(false),
        _ => None,
    }
}

/// Deflection, movement and angle: the true value lies within the larger of
/// `DEFLECTION_K` x (difference between the two grids) and `DEFLECTION_FLOOR` x value.
pub const DEFLECTION_K: f64 = 1.0;
pub const DEFLECTION_FLOOR: f64 = 0.07;
/// Peak stress: see `banded_safety`.
pub const STRESS_FLOOR: f64 = 0.15;
pub const STRESS_MOVED: f64 = 0.30;

fn banded(fine: f64, coarse: f64, k: f64, floor: f64) -> Banded {
    let b = (k * (fine - coarse).abs()).max(floor * fine.abs());
    Banded { value: fine, lo: fine - b, hi: fine + b }
}

/// Safety from the stress use U = 1 / safety on two grids whose cell sizes
/// differ by the factor `ratio`. First-order error leaves the finer value off
/// by (difference) / (ratio - 1): the band is the larger of that and
/// `STRESS_FLOOR` x U, and at least `STRESS_MOVED` x U when the worst place
/// or its mode is not the same on both grids. Put on U, so not symmetric in safety.
fn banded_safety(fine: f64, coarse: f64, ratio: f64, moved: bool) -> Banded {
    if fine.is_infinite() && coarse.is_infinite() {
        // No stress on either grid.
        return Banded { value: fine, lo: fine, hi: fine };
    }
    if !(fine > 0.0) || !(coarse > 0.0) || !fine.is_finite() || !coarse.is_finite() {
        return Banded { value: fine, lo: 0.0, hi: f64::INFINITY };
    }
    let (uf, uc) = (1.0 / fine, 1.0 / coarse);
    let mut b = ((uf - uc).abs() / (ratio - 1.0).clamp(0.05, 1.0)).max(STRESS_FLOOR * uf);
    if moved {
        b = b.max(STRESS_MOVED * uf);
    }
    Banded { value: fine, lo: 1.0 / (uf + b), hi: if uf - b > 0.0 { 1.0 / (uf - b) } else { f64::INFINITY } }
}

/// The answer with its error bands.
pub struct Report {
    /// The finer solve: fields, reactions, mass, warnings.
    pub solved: Solved,
    /// The coarser solve of the pair the bands come from.
    pub coarse: Solved,
    /// Cell sizes of the pair the bands come from, mm.
    pub grid: f64,
    pub coarse_grid: f64,
    pub deflection: Banded,
    /// Strength for the duration / stress. Compare with `safety_factor`.
    pub safety: Banded,
    pub mode: Mode,
    pub safety_at: V3,
    pub safety_factor: f64,
    /// Is `safety` at least `safety_factor`?
    pub safe: Verdict,
    /// One per limit given, in order: the value and the decision.
    pub limits: Vec<(Option<Banded>, Verdict)>,
    /// True when a limit was too close and a finer pair was solved.
    pub refined: bool,
    /// Cells through the thinnest loaded wall on the finer grid.
    pub cells_through_wall: f64,
    pub notes: Vec<String>,
}

fn read(q: &Quantity, s: &Solved) -> Option<f64> {
    match q {
        Quantity::Deflection => Some(s.max_deflection),
        Quantity::Safety => Some(s.safety),
        Quantity::DisplacementAt(p) => s.displacement_at(*p).map(norm),
        Quantity::BendAngle(a, b) => s.bend_angle(a, b),
    }
}

fn judge(l: &Limit, fine: &Solved, coarse: &Solved) -> (Option<Banded>, Option<bool>) {
    let (Some(vf), Some(vc)) = (read(&l.quantity, fine), read(&l.quantity, coarse)) else {
        return (None, None);
    };
    let b = match l.quantity {
        Quantity::Safety => {
            let far = 4.0 * coarse.frame.h;
            let moved = fine.mode != coarse.mode || norm(crate::voxel::sub(fine.safety_at, coarse.safety_at)) > far;
            banded_safety(vf, vc, coarse.frame.h / fine.frame.h, moved && vf.is_finite())
        }
        _ => banded(vf, vc, DEFLECTION_K, DEFLECTION_FLOOR),
    };
    (Some(b), decide(&b, l.sense, l.limit))
}

fn name(q: &Quantity) -> &'static str {
    match q {
        Quantity::Deflection => "deflection",
        Quantity::Safety => "safety",
        Quantity::DisplacementAt(_) => "movement",
        Quantity::BendAngle(..) => "bend angle",
    }
}

fn par_for(p: &Problem) -> Par {
    if p.threads == 0 {
        Par::all()
    } else {
        Par::new(p.threads)
    }
}

/// One solve on a grid of cell size `h` mm: no error band, no check of the
/// cells through walls. For studies and tests.
pub fn solve_on(p: &Problem, h: f64) -> Result<Solved, Unknown> {
    solve_at(p, dominant_axes(p.mesh), h, &par_for(p))
}

/// A rough cost of one solve, before solving.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Estimate {
    /// Solid cells: the mesh volume over the cell volume.
    pub cells: usize,
    /// Memory while solving, bytes (1000 per cell; 600 to 1010 were measured).
    pub bytes: usize,
    /// Wall time of one solve on 8 threads of an Apple M2, from the benches:
    /// good to a factor of about 3. Thin walls and many push-only rounds take longer.
    pub seconds: f64,
    /// 0: under 5 s, 1: under a minute, 2: minutes.
    pub class: u8,
    /// The supports include a push-only one: 8 to 15 solves instead of one.
    pub push_only: bool,
}

/// What `solve_on(p, h)` will cost, from the problem alone. `analyse` solves
/// two grids (h and 1.6 h): about 1.25 times this, and twice more on a close call.
/// The seconds are for a machine with nothing else running: with other jobs
/// on all cores (load average 90 to 130 on 8 cores) the same solves were
/// measured 3.4 to 5 times slower. Thin walls need more iterations than the
/// blocks and brackets this was measured on (up to 10 times at 2 000 000 cells).
pub fn estimate(p: &Problem, h: f64) -> Estimate {
    let cells = (p.mesh.volume() / h.powi(3)).max(0.0);
    let push_only = p.supports.iter().any(|s| matches!(s.kind, crate::SupportKind::Rest { .. } | crate::SupportKind::Screw { into: Some(_), .. }));
    // Measured: 4 microseconds per cell with one solve of 10 iterations
    // (blocks of 250 000 and 2 000 000 cells), 45 with screws and a rest
    // (brackets of 200 000 and 1 600 000 cells, 104 and 131 iterations).
    let threads = if p.threads == 0 { Par::hardware() } else { p.threads };
    let slower = (4.0 / threads.min(4) as f64).max(1.0);
    // Small problems cost more per cell (fixed set-up work, threads that do
    // not pay off): measured against 200 000 to 1 000 000 cells, 3 000 to
    // 8 000 cells take 2 to 2.5 times as long per cell, 50 000 to 64 000
    // cells 1.4 times. The term below follows that within 20 %; it is 1 at 350 000 cells.
    let small = (1.0 + (30_000.0 / cells.max(1.0)).cbrt()) / 1.44;
    let seconds = cells * if push_only { 45e-6 } else { 4e-6 } * slower * small;
    Estimate { cells: cells as usize, bytes: (cells * 1000.0) as usize, seconds, class: if seconds < 5.0 { 0 } else if seconds < 60.0 { 1 } else { 2 }, push_only }
}

/// Fewer cells than this through the thinnest loaded wall is `TooCoarse`.
pub const WALL_CELLS_MIN: f64 = 3.0;
/// Compared with this much slack: a wall of exactly 3 cells comes back from
/// cells x grid / grid as 2.9999999999999996 at grids 0.35, 0.7 and 1.4.
const WALL_CELLS_SLACK: f64 = 1e-9;
/// The automatic grid aims for this many.
pub const WALL_CELLS_AIM: f64 = 4.0;
/// The automatic grid uses at least this many solid cells.
pub const AUTO_CELLS: f64 = 250_000.0;

/// Solves on two grids and reports values with error bands and decisions.
///
/// Grid: `GridSize::Size(h)` uses `h` and the series size two steps coarser.
/// `GridSize::Auto` uses the largest series size with at least 250 000 solid
/// cells and 4 cells through the thinnest loaded wall, within the cell
/// budget. Fewer than 3 cells through that wall is `Unknown::TooCoarse`.
///
/// A limit whose band contains the limit is solved once more on a pair two
/// steps finer (if the budget allows); if it is still inside, its verdict is
/// `Unknown(TooClose)`.
pub fn analyse(p: &Problem, limits: &[Limit]) -> Result<Report, Unknown> {
    let par = par_for(p);
    let axes = dominant_axes(p.mesh);
    let volume = p.mesh.volume();
    let budget = p.cell_budget as f64;
    let mut notes = Vec::new();
    let cells_at = |h: f64| volume / h.powi(3);
    let finest_in_budget = || {
        let mut i = index_at_most((volume / budget).cbrt());
        while cells_at(series(i)) > budget {
            i += 1;
        }
        series(i)
    };
    let auto = p.grid == GridSize::Auto;
    let mut h1 = match p.grid {
        GridSize::Size(h) => {
            if !(h > 0.0) || !h.is_finite() {
                return Err(Unknown::BadInput(format!("grid size must be positive, got {h}")));
            }
            h
        }
        GridSize::Auto => {
            if !(volume > 0.0) {
                return Err(Unknown::BadInput("the part is empty or not a closed solid with outward faces".into()));
            }
            series(index_at_most((volume / AUTO_CELLS).cbrt())).max(finest_in_budget())
        }
    };
    let mut coarse = solve_at(p, axes, grid_series(h1 * 1.0000001, 2), &par);
    if auto {
        // The first solve shows which walls carry the load.
        if let Ok(c) = &coarse {
            let wall = c.thinnest_loaded_wall;
            if wall.is_finite() && wall / h1 < WALL_CELLS_AIM {
                let want = series(index_at_most(wall / WALL_CELLS_AIM));
                let floor = finest_in_budget();
                if want >= floor {
                    h1 = want;
                } else if wall / floor >= WALL_CELLS_MIN - WALL_CELLS_SLACK {
                    notes.push(format!("the wall at {:?} is {:.2} mm: {:.1} cells at grid {floor} mm, the finest the cell budget allows", c.thinnest_loaded_wall_at, wall, wall / floor));
                    h1 = floor;
                } else {
                    return Err(Unknown::TooCoarse { at: c.thinnest_loaded_wall_at, wall, cells: wall / floor, grid: floor, try_grid: None });
                }
                coarse = solve_at(p, axes, grid_series(h1, 2), &par);
            }
        }
    }
    let mut fine = solve_at(p, axes, h1, &par)?;
    let mut coarse = match coarse {
        Ok(c) => c,
        // The coarser grid of the pair may lose what the finer one resolves: come closer.
        Err(Unknown::Cancelled) => return Err(Unknown::Cancelled),
        Err(_) => solve_at(p, axes, grid_series(h1 * 1.0000001, 1), &par)?,
    };
    let through = |s: &Solved| s.thinnest_loaded_wall / s.frame.h;
    let too_coarse = |s: &Solved| -> Option<Unknown> {
        if through(s) >= WALL_CELLS_MIN - WALL_CELLS_SLACK {
            return None;
        }
        let want = series(index_at_most(s.thinnest_loaded_wall / WALL_CELLS_AIM));
        Some(Unknown::TooCoarse {
            at: s.thinnest_loaded_wall_at,
            wall: s.thinnest_loaded_wall,
            cells: through(s),
            grid: s.frame.h,
            try_grid: (cells_at(want) <= budget).then_some(want),
        })
    };
    let judged = |s: &Solved| -> Result<(), Unknown> {
        if s.judged_share > 0.0 {
            return Ok(());
        }
        Err(Unknown::NotJudged {
            reason: format!(
                "at grid {} mm every place of the part lies within two cells of a support or a load patch; use a smaller grid, or smaller supports and load patches",
                s.frame.h
            ),
        })
    };
    if let Some(e) = too_coarse(&fine) {
        return Err(e);
    }
    judged(&fine)?;
    judged(&coarse)?;
    let safety_limit = Limit { quantity: Quantity::Safety, sense: Sense::AtLeast, limit: p.safety_factor };
    let mut all: Vec<&Limit> = vec![&safety_limit];
    all.extend(limits.iter());
    let mut res: Vec<(Option<Banded>, Option<bool>)> = all.iter().map(|l| judge(l, &fine, &coarse)).collect();
    let mut refined = false;
    if res.iter().any(|r| r.0.is_some() && r.1.is_none()) {
        let h2 = grid_series(fine.frame.h, -2);
        if fine.solid_cells as f64 * (fine.frame.h / h2).powi(3) <= budget {
            match solve_at(p, axes, h2, &par) {
                Ok(finer) => {
                    // The finer grid may resolve a thinner loaded wall, or leave nothing to judge.
                    if let Some(e) = too_coarse(&finer) {
                        return Err(e);
                    }
                    judged(&finer)?;
                    coarse = fine;
                    fine = finer;
                    refined = true;
                    res = all.iter().map(|l| judge(l, &fine, &coarse)).collect();
                }
                Err(Unknown::Cancelled) => return Err(Unknown::Cancelled),
                Err(e) => notes.push(format!("a finer grid ({h2} mm) was tried for a close call and gave no answer: {e}")),
            }
        } else {
            notes.push(format!("a close call could not be refined: grid {h2} mm is over the cell budget"));
        }
    }
    let verdicts: Vec<(Option<Banded>, Verdict)> = all
        .iter()
        .zip(&res)
        .map(|(l, (b, d))| {
            let v = match (b, d) {
                (_, Some(true)) => Verdict::Pass,
                (_, Some(false)) => Verdict::Fail,
                (Some(b), None) => Verdict::Unknown(Unknown::TooClose { what: name(&l.quantity).into(), value: b.value, band: b.band(), limit: l.limit }),
                (None, None) => Verdict::Unknown(Unknown::BadInput(format!("the {} cannot be read: a point or region is not on the part", name(&l.quantity)))),
            };
            (*b, v)
        })
        .collect();
    if fine.mount_zone_safety < fine.safety {
        notes.push(format!(
            "stress next to supports and load patches is not judged (it would read safety {:.2} there)",
            fine.mount_zone_safety
        ));
    }
    notes.extend(fine.warnings.iter().cloned());
    Ok(Report {
        grid: fine.frame.h,
        coarse_grid: coarse.frame.h,
        deflection: banded(fine.max_deflection, coarse.max_deflection, DEFLECTION_K, DEFLECTION_FLOOR),
        safety: verdicts[0].0.unwrap_or(Banded { value: fine.safety, lo: fine.safety, hi: fine.safety }),
        mode: fine.mode,
        safety_at: fine.safety_at,
        safety_factor: p.safety_factor,
        safe: verdicts[0].1.clone(),
        limits: verdicts[1..].to_vec(),
        refined,
        cells_through_wall: through(&fine),
        notes,
        solved: fine,
        coarse,
    })
}
