//! Signed deviation of a scan from a model, worst places first, and the model areas the scan
//! does not cover.

use crate::linalg::*;
use crate::query::{points, Region};
use reopenscad_analysis::{Location, MeshIndex};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviationOptions {
    /// Percentile of the absolute deviation to report, 0 to 100.
    pub p: f64,
    pub within: Option<Region>,
    /// Points sampled on the scan and on the model.
    pub scan_samples: usize,
    pub model_samples: usize,
    /// A model point counts as covered when scan surface lies within this distance of it, or
    /// straight above or below it (along the model's normal, facing the same way) within
    /// `normal_reach`. `None`: 1 mm, or twice the scan's own triangle edge when that is
    /// larger (at most 1% of the scan's diagonal). It depends on the scan only, never on how well the model fits.
    pub cover_distance: Option<f64>,
    /// `None`: 10 mm.
    pub normal_reach: Option<f64>,
    /// Most regions listed in each list.
    pub max_regions: usize,
}

impl Default for DeviationOptions {
    fn default() -> Self {
        DeviationOptions { p: 95.0, within: None, scan_samples: 400_000, model_samples: 100_000, cover_distance: None, normal_reach: None, max_regions: 20 }
    }
}

/// A patch of surface where the scan and the model disagree, or that the scan does not cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DevRegion {
    /// Where the deviation is largest (for an uncovered region: its centre).
    pub at: V3,
    pub bounds: (V3, V3),
    /// The deviation of largest size in the region, with its sign: positive where the scan
    /// lies outside the model (the model lacks material), negative where it lies inside.
    pub signed_max: f64,
    pub mean: f64,
    /// Surface area of the region, mm2 (samples times the area each one stands for).
    pub area: f64,
    pub samples: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Deviation {
    /// The `p`-th percentile of the absolute deviation, mm.
    pub value: f64,
    pub p: f64,
    pub median: f64,
    pub rms: f64,
    /// Most negative and most positive deviation, and where.
    pub min: (f64, V3),
    pub max: (f64, V3),
    pub samples: usize,
    /// Scan area compared, mm2, and the distance between neighbouring samples, mm.
    pub scan_area: f64,
    pub spacing: f64,
    /// Deviations beyond this were grouped into regions.
    pub region_threshold: f64,
    /// Worst first (by size of `signed_max`).
    pub regions: Vec<DevRegion>,
    pub regions_left_out: usize,
    /// Model surface with no scan within `cover_distance`, largest first.
    pub uncovered: Vec<DevRegion>,
    pub uncovered_left_out: usize,
    pub uncovered_area: f64,
    pub model_area: f64,
    pub cover_distance: f64,
    pub normal_reach: f64,
    /// The `p`-th percentile of the SIGNED deviation and its median (`value` and `median` are
    /// of the absolute deviation). Half the points deviate by less than `signed_median`.
    pub signed_value: f64,
    pub signed_median: f64,
    /// Share of the compared surface (0 to 1) that deviates by more than each threshold in mm:
    /// 0.1, 0.2, 0.5, 1, 2 and 5, by absolute distance.
    pub beyond: Vec<(f64, f64)>,
    /// With a box: points left out because the model surface nearest to them lies outside the
    /// box, where the comparison was not asked for (they would show as deviations on the box's
    /// faces).
    pub clipped: usize,
    /// The absolute deviation of every compared point, ascending. Each point stands for the
    /// same area of scan, so shares of points are shares of surface.
    pub sorted_abs: Vec<f64>,
}

/// The thresholds of [`Deviation::beyond`], mm.
pub const BEYOND: [f64; 6] = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0];

fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4)
}

/// Runs `f` over `0..n` on all cores; results come back in order.
fn par_map<T: Send + Default + Clone>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); n];
    let chunk = n.div_ceil(threads().max(1)).max(1);
    std::thread::scope(|s| {
        for (c, part) in out.chunks_mut(chunk).enumerate() {
            let f = &f;
            s.spawn(move || {
                for (k, o) in part.iter_mut().enumerate() {
                    *o = f(c * chunk + k);
                }
            });
        }
    });
    out
}

/// Signed distance from `p` to the model's surface: positive outside.
pub fn signed_distance(model: &MeshIndex, p: V3) -> Option<f64> {
    let near = model.nearest(p)?;
    if near.distance == 0.0 {
        return Some(0.0);
    }
    let n = model.normal(near.tri);
    let c = dot(sub(p, near.point), n) / near.distance;
    // Straight above or below the face: its normal gives the side. Nearest to an edge or a
    // corner, the normal of one face can mislead, so the point is located exactly instead.
    let outside = if c.abs() > 0.999 {
        c > 0.0
    } else {
        match model.locate(p) {
            Location::Inside => false,
            Location::Outside => true,
            Location::Boundary => return Some(0.0),
        }
    };
    Some(if outside { near.distance } else { -near.distance })
}

/// Groups points closer than `cell` (in a grid of that size, touching cells join).
fn cluster(pts: &[V3], cell: f64) -> Vec<Vec<u32>> {
    use std::collections::HashMap;
    let key = |p: &V3| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64, (p[2] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    for (i, p) in pts.iter().enumerate() {
        grid.entry(key(p)).or_default().push(i as u32);
    }
    let mut seen = vec![false; pts.len()];
    let mut out = Vec::new();
    for start in 0..pts.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut group = vec![start as u32];
        let mut head = 0;
        // Cells are taken whole, so each cell is expanded once.
        let mut done: std::collections::HashSet<(i64, i64, i64)> = std::collections::HashSet::new();
        while head < group.len() {
            let k = key(&pts[group[head] as usize]);
            head += 1;
            if !done.insert(k) {
                continue;
            }
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(v) = grid.get(&(k.0 + dx, k.1 + dy, k.2 + dz)) {
                            for &j in v {
                                if !seen[j as usize] {
                                    seen[j as usize] = true;
                                    group.push(j);
                                }
                            }
                        }
                    }
                }
            }
        }
        out.push(group);
    }
    out
}

fn region(pts: &[V3], vals: &[f64], ids: &[u32], each: f64, at_worst: bool) -> DevRegion {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let (mut worst, mut sum, mut centre) = (ids[0], 0.0, [0.0; 3]);
    for &i in ids {
        let p = pts[i as usize];
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
        centre = add(centre, p);
        sum += vals[i as usize];
        if vals[i as usize].abs() > vals[worst as usize].abs() {
            worst = i;
        }
    }
    let n = ids.len() as f64;
    DevRegion { at: if at_worst { pts[worst as usize] } else { scale(centre, 1.0 / n) }, bounds: (lo, hi), signed_max: vals[worst as usize], mean: sum / n, area: n * each, samples: ids.len() }
}

/// Signed distance from `p` to the surface of several solids taken together: negative inside
/// any of them (the depth below the nearest surface of the solids that contain it), otherwise
/// the distance to the nearest one.
pub fn signed_distance_any(models: &[&MeshIndex], p: V3) -> Option<f64> {
    let (mut outside, mut inside): (Option<f64>, Option<f64>) = (None, None);
    for m in models {
        let Some(d) = signed_distance(m, p) else { continue };
        if d < 0.0 {
            inside = Some(inside.map_or(d, |x: f64| x.min(d)));
        } else {
            outside = Some(outside.map_or(d, |x: f64| x.min(d)));
        }
    }
    inside.or(outside)
}

/// Compares a scan with a model made of one or several solids. All must be in the same
/// coordinates (pose the scan first with `MeshIndex::transformed`).
///
/// Points are spread evenly over the scan (inside the region, if one is given) and the signed
/// distance of each to the model's surface is measured exactly. Points beyond the percentile
/// (and beyond 2.5 times the median size, so that plain noise is not listed; but never more
/// than half the worst deviation) are grouped into
/// regions where they lie within 2.5 sample spacings of each other; groups under five points
/// are dropped as scatter. Then points are spread over the model (those buried inside another
/// solid of the model are skipped), and those the scan does not cover are grouped the same way.
pub fn deviation(models: &[&MeshIndex], scan: &MeshIndex, o: &DeviationOptions) -> Result<Deviation, String> {
    if models.iter().all(|m| m.is_empty()) {
        return Err("the model has no surface".into());
    }
    if !(0.0..=100.0).contains(&o.p) {
        return Err("p must be between 0 and 100".into());
    }
    let set = points(scan, o.within.as_ref(), o.scan_samples.max(1));
    if set.len() < 10 {
        return Err(if o.within.is_some() { "the scan has no surface inside the box".into() } else { "the scan has no surface".into() });
    }
    let mut pos = set.positions_f64();
    let offered = pos.len();
    if let Some(r) = &o.within {
        // A point whose nearest model surface is outside the box is compared with something
        // the box was meant to leave out.
        let keep: Vec<bool> = par_map(pos.len(), |i| {
            let mut best: Option<(f64, V3)> = None;
            for m in models {
                if let Some(n) = m.nearest(pos[i]) {
                    if best.map_or(true, |b| n.distance < b.0) {
                        best = Some((n.distance, n.point));
                    }
                }
            }
            best.map_or(true, |b| r.contains(b.1))
        });
        let mut k = 0;
        pos.retain(|_| {
            k += 1;
            keep[k - 1]
        });
        if pos.len() < 10 {
            return Err("inside the box the scan has no surface that lies nearest to model surface inside the box".into());
        }
    }
    let clipped = offered - pos.len();
    // `set.area` counts whole triangles touching the region; the points kept are those inside.
    let each = set.area / o.scan_samples.max(1) as f64;
    let spacing = each.sqrt();
    let dev: Vec<f64> = par_map(pos.len(), |i| signed_distance_any(models, pos[i]).unwrap_or(0.0));
    let mut abs: Vec<f64> = dev.iter().map(|d| d.abs()).collect();
    abs.sort_by(|a, b| a.total_cmp(b));
    let pick = |f: f64| abs[(((abs.len() - 1) as f64) * f).round() as usize];
    let value = pick(o.p / 100.0);
    let median = pick(0.5);
    let beyond: Vec<(f64, f64)> = BEYOND.iter().map(|&t| (t, (abs.len() - abs.partition_point(|&a| a <= t)) as f64 / abs.len() as f64)).collect();
    let mut signed = dev.clone();
    signed.sort_by(|a, b| a.total_cmp(b));
    let spick = |f: f64| signed[(((signed.len() - 1) as f64) * f).round() as usize];
    let (signed_value, signed_median) = (spick(o.p / 100.0), spick(0.5));
    let rms = (dev.iter().map(|d| d * d).sum::<f64>() / dev.len() as f64).sqrt();
    let (mut imin, mut imax) = (0, 0);
    for i in 0..dev.len() {
        if dev[i] < dev[imin] {
            imin = i;
        }
        if dev[i] > dev[imax] {
            imax = i;
        }
    }
    // Never above half the worst deviation: where more of the surface than the percentile
    // leaves out is off by the same amount (a face moved as a whole), that is still listed.
    let worst = dev.iter().fold(0.0f64, |m, d| m.max(d.abs()));
    let threshold = value.max(2.5 * median).min(0.5 * worst);
    let mut regions = Vec::new();
    for positive in [true, false] {
        let ids: Vec<u32> = (0..dev.len() as u32).filter(|&i| dev[i as usize].abs() > threshold && (dev[i as usize] > 0.0) == positive).collect();
        let sub_pos: Vec<V3> = ids.iter().map(|&i| pos[i as usize]).collect();
        let sub_dev: Vec<f64> = ids.iter().map(|&i| dev[i as usize]).collect();
        for g in cluster(&sub_pos, 2.5 * spacing) {
            if g.len() >= 5 {
                regions.push(region(&sub_pos, &sub_dev, &g, each, true));
            }
        }
    }
    regions.sort_by(|a, b| b.signed_max.abs().total_cmp(&a.signed_max.abs()).then(b.area.total_cmp(&a.area)));
    let regions_left_out = regions.len().saturating_sub(o.max_regions);
    regions.truncate(o.max_regions);

    // Model surface the scan does not reach.
    let cover = o.cover_distance.unwrap_or_else(|| {
        // The scan's own triangle edge, from the mean area of up to 20 000 of its triangles.
        let n = scan.len().min(20_000).max(1);
        let mean: f64 = (0..n).map(|k| scan.tri((k as u64 * scan.len() as u64 / n as u64) as u32)).map(|t| 0.5 * norm(cross(sub(t[1], t[0]), sub(t[2], t[0])))).sum::<f64>() / n as f64;
        // A mesh of few large triangles (a design, not a scan) has surface everywhere on
        // them, so its triangle size says nothing: 1% of its diagonal is the most allowed.
        let diag = scan.bounds().map_or(0.0, |b| norm(sub(b.1, b.0)));
        (2.0 * 1.52 * mean.sqrt()).min(0.01 * diag).max(1.0)
    });
    let reach = o.normal_reach.unwrap_or(10.0);
    let total_model: f64 = models.iter().map(|m| crate::query::points(m, o.within.as_ref(), 1).area).sum();
    let (mut mpos, mut mnrm): (Vec<V3>, Vec<V3>) = (Vec::new(), Vec::new());
    let mut meach = 0.0;
    for (k, m) in models.iter().enumerate() {
        let area = crate::query::points(m, o.within.as_ref(), 1).area;
        if !(area > 0.0) {
            continue;
        }
        let n = ((o.model_samples.max(1) as f64 * area / total_model).round() as usize).max(1);
        let set = points(m, o.within.as_ref(), n);
        meach = total_model / o.model_samples.max(1) as f64;
        let (p, nr) = (set.positions_f64(), set.normals_f64());
        let keep: Vec<bool> = par_map(p.len(), |i| !models.iter().enumerate().any(|(j, other)| j != k && other.locate(p[i]) == Location::Inside));
        for i in 0..p.len() {
            if keep[i] {
                mpos.push(p[i]);
                mnrm.push(nr[i]);
            }
        }
    }
    let covered: Vec<bool> = par_map(mpos.len(), |i| {
        if scan.nearest_within(mpos[i], cover).is_some() {
            return true;
        }
        for sign in [1.0, -1.0] {
            let d = scale(mnrm[i], sign);
            if scan.ray(mpos[i], d, reach).iter().any(|h| dot(h.normal, mnrm[i]) > 0.3) {
                return true;
            }
        }
        false
    });
    let bare: Vec<V3> = (0..mpos.len()).filter(|&i| !covered[i]).map(|i| mpos[i]).collect();
    let zeros = vec![0.0; bare.len()];
    let mut uncovered: Vec<DevRegion> = cluster(&bare, 2.5 * meach.sqrt()).iter().filter(|g| g.len() >= 3).map(|g| region(&bare, &zeros, g, meach, false)).collect();
    uncovered.sort_by(|a, b| b.area.total_cmp(&a.area));
    let uncovered_left_out = uncovered.len().saturating_sub(o.max_regions);
    uncovered.truncate(o.max_regions);
    Ok(Deviation {
        value,
        p: o.p,
        median,
        rms,
        min: (dev[imin], pos[imin]),
        max: (dev[imax], pos[imax]),
        samples: dev.len(),
        scan_area: dev.len() as f64 * each,
        spacing,
        region_threshold: threshold,
        regions,
        regions_left_out,
        uncovered,
        uncovered_left_out,
        uncovered_area: bare.len() as f64 * meach,
        model_area: mpos.len() as f64 * meach,
        cover_distance: cover,
        normal_reach: reach,
        signed_value,
        signed_median,
        beyond,
        clipped,
        sorted_abs: abs,
    })
}

impl Deviation {
    /// Share (0 to 1) of the compared scan surface further than `mm` from the model.
    pub fn share_beyond(&self, mm: f64) -> f64 {
        let n = self.sorted_abs.len().max(1);
        (self.sorted_abs.len() - self.sorted_abs.partition_point(|&a| a <= mm)) as f64 / n as f64
    }

    /// Exactly what `value` is, in words: for tools that must report the same number.
    pub fn definition(&self) -> String {
        use crate::pose::num;
        format!(
            "p{} of the ABSOLUTE distance from scan to model: {} points spread evenly by area over the scan (one per {} mm2), each measured to the nearest model surface (sign: + outside the model, - inside); the value is the sample at rank round((n - 1) x p / 100) of the sorted absolute distances",
            num(self.p), self.samples, num(self.spacing * self.spacing)
        )
    }

    /// The same comparison seen from the other side: every sign reversed.
    pub fn flipped(&self) -> Deviation {
        let mut d = self.clone();
        d.min = (-self.max.0, self.max.1);
        d.max = (-self.min.0, self.min.1);
        // the p-th percentile of -x is minus the (100 - p)-th of x, which is not kept
        d.signed_value = f64::NAN;
        d.signed_median = -self.signed_median;
        for r in &mut d.regions {
            r.signed_max = -r.signed_max;
            r.mean = -r.mean;
        }
        d
    }

    /// The text `reopenscad compare` prints: the answer first, then the worst places.
    pub fn text(&self) -> String {
        self.text_between("scan", "the model", "+ scan outside the model, - inside", "the scan", "the model")
    }

    /// As [`Deviation::text`] with the two sides named. `sampled` is the side the points were
    /// taken on, `sign` explains the signs, `coverer` and `covered` name the mesh that should
    /// cover and the one whose surface was checked for cover.
    pub fn text_between(&self, sampled: &str, _model: &str, sign: &str, coverer: &str, covered: &str) -> String {
        use crate::pose::num;
        let v3 = |p: V3| format!("[{}, {}, {}]", num1(p[0]), num1(p[1]), num1(p[2]));
        let size = |b: (V3, V3)| format!("{} x {} x {}", num1(b.1[0] - b.0[0]), num1(b.1[1] - b.0[1]), num1(b.1[2] - b.0[2]));
        let mut s = format!(
            "deviation p{} = {} mm of the absolute distance (median {}, rms {}), from {} to +{} mm, over {} mm2 of {sampled} ({} points, {} mm apart)\n",
            num(self.p),
            num(self.value),
            num(self.median),
            num(self.rms),
            num(self.min.0.min(0.0)),
            num(self.max.0.max(0.0)),
            num1(self.scan_area),
            self.samples,
            num(self.spacing)
        );
        s += &format!("  signed: median {}{}; beyond", num(self.signed_median), if self.signed_value.is_finite() { format!(", p{} {}", num(self.p), num(self.signed_value)) } else { String::new() });
        for (k, (t, share)) in self.beyond.iter().enumerate() {
            s += &format!("{} {} mm: {:.1}%", if k == 0 { "" } else { "," }, num(*t), 100.0 * share);
        }
        s += "\n";
        if self.clipped > 0 {
            s += &format!("  {} points left out: the model surface nearest to them is outside the box\n", self.clipped);
        }
        if self.regions.is_empty() {
            s += &format!("  no region deviates by more than {} mm\n", num(self.region_threshold));
        } else {
            s += &format!("  worst places (beyond {} mm; {sign}):\n", num(self.region_threshold));
            for r in &self.regions {
                s += &format!("    {}{} mm at {}, {} mm2 spanning {} mm, mean {}\n", if r.signed_max > 0.0 { "+" } else { "" }, num(r.signed_max), v3(r.at), num1(r.area), size(r.bounds), num(r.mean));
            }
            if self.regions_left_out > 0 {
                s += &format!("    ... {} smaller regions not shown\n", self.regions_left_out);
            }
        }
        if self.uncovered_area > 0.0 {
            s += &format!("  surface of {covered} not covered by {coverer} (nothing within {} mm, nor within {} mm along the normal): {} of {} mm2 ({:.0}%)\n", num(self.cover_distance), num(self.normal_reach), num1(self.uncovered_area), num1(self.model_area), 100.0 * self.uncovered_area / self.model_area.max(1e-300));
            for r in &self.uncovered {
                s += &format!("    {} mm2 around {}, spanning {} mm\n", num1(r.area), v3(r.at), size(r.bounds));
            }
            if self.uncovered_left_out > 0 {
                s += &format!("    ... {} smaller areas not shown\n", self.uncovered_left_out);
            }
        } else {
            s += &format!("  {coverer} covers all the surface of {covered} (within {} mm)\n", num(self.cover_distance));
        }
        s
    }
}

fn num1(x: f64) -> String {
    let s = format!("{:.1}", x);
    if s == "-0.0" {
        "0.0".into()
    } else {
        s
    }
}
