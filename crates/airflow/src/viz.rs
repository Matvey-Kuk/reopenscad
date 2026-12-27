//! What a viewer needs from a finished run: the fields on the grid, slices
//! of them, streamlines ("smoke lines") traced through the velocity field,
//! and compact byte forms of both.
//!
//! All positions are world millimetres. Speeds are m/s, pressure is Pa
//! against ambient, temperature is C.

/// The fields of a finished run. `n[0] * n[1] * n[2]` values each, x running
/// fastest; cell `(i, j, k)` has its centre at `origin + (i + 0.5, ...) dx`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub n: [usize; 3],
    /// Corner of the grid, mm.
    pub origin: [f64; 3],
    /// Cell size, mm.
    pub dx: f64,
    /// Air velocity averaged over the last `mean_samples` samples (one to
    /// two settle windows), m/s; zero inside solids.
    pub velocity: Vec<[f32; 3]>,
    pub mean_samples: usize,
    /// Air speed at the last step (not averaged), m/s; NaN inside solids.
    pub speed: Vec<f32>,
    /// Pressure against ambient at the last step, Pa; NaN inside solids.
    pub pressure: Vec<f32>,
    /// Temperature at the last step, C, of air and of parts that conduct;
    /// NaN elsewhere. Empty when the setup has no heat.
    pub temperature: Vec<f32>,
    /// Per cell, bits 0, 1, 2: a wall stands between this cell and its
    /// +x, +y, +z neighbour (also a thin one that fills no cell). Lines do
    /// not cross such a face. Empty: not known.
    pub blocked: Vec<u8>,
}

/// What a slice shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    /// Size of the time-averaged velocity, m/s.
    MeanSpeed = 0,
    /// Speed at the last step, m/s.
    Speed = 1,
    /// Pa against ambient, last step.
    Pressure = 2,
    /// C, last step.
    Temperature = 3,
}

/// One axis-aligned plane of cells. `values[a + n[0] * b]` belongs to the
/// cell whose centre is at `origin + (a + 0.5, b + 0.5) dx` in the plane's
/// two axes, which are the remaining world axes in x, y, z order (a slice
/// normal to y has a = x, b = z).
#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    /// 0, 1, 2: the world axis the plane is normal to.
    pub axis: usize,
    pub quantity: Quantity,
    /// World coordinate of the plane (centre of the cells shown), mm.
    pub position: f64,
    pub origin: [f64; 2],
    pub dx: f64,
    pub n: [usize; 2],
    /// NaN where there is no value.
    pub values: Vec<f32>,
    /// 1 where the cell is solid.
    pub solid: Vec<u8>,
}

/// A traced line. Vertex `i` is at `points[i]` (mm), where the air moves at
/// `speed[i]` (m/s) and arrives `time[i]` seconds after leaving the seed
/// (negative on the part traced upstream). Moving a marker so that it is at
/// vertex `i` at time `time[i]` shows the air at its true relative speed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polyline {
    pub points: Vec<[f32; 3]>,
    pub speed: Vec<f32>,
    pub time: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StreamOptions {
    /// Step along the line, in cells.
    pub step_cells: f64,
    /// Longest line, mm (each direction).
    pub max_length: f64,
    /// Most vertices per direction.
    pub max_points: usize,
    /// A line ends where the air is slower than this, m/s.
    pub min_speed: f64,
    /// Also trace upstream from every seed.
    pub both_ways: bool,
}

impl Default for StreamOptions {
    fn default() -> StreamOptions {
        StreamOptions { step_cells: 0.5, max_length: 1e9, max_points: 4000, min_speed: 1e-4, both_ways: false }
    }
}

impl Field {
    pub fn at(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.n[0] * (j + self.n[1] * k)
    }

    pub fn is_solid(&self, c: usize) -> bool {
        self.speed[c].is_nan()
    }

    /// Cell that holds a world point, if inside the grid.
    pub fn cell_of(&self, p: [f64; 3]) -> Option<[usize; 3]> {
        let mut c = [0usize; 3];
        for a in 0..3 {
            let x = (p[a] - self.origin[a]) / self.dx;
            if !(x >= 0.0 && x < self.n[a] as f64) {
                return None;
            }
            c[a] = x as usize;
        }
        Some(c)
    }

    /// Time-averaged velocity at a world point, m/s: trilinear between cell
    /// centres, with solid cells counted as still (so the speed falls to
    /// zero towards a wall). `None` outside the grid or inside a solid cell.
    pub fn velocity_at(&self, p: [f64; 3]) -> Option<[f64; 3]> {
        let c = self.cell_of(p)?;
        if self.is_solid(self.at(c[0], c[1], c[2])) {
            return None;
        }
        let mut base = [0usize; 3];
        let mut w = [0.0f64; 3];
        for a in 0..3 {
            let x = ((p[a] - self.origin[a]) / self.dx - 0.5).clamp(0.0, self.n[a] as f64 - 1.0);
            base[a] = (x as usize).min(self.n[a].saturating_sub(2));
            w[a] = if self.n[a] > 1 { x - base[a] as f64 } else { 0.0 };
        }
        let mut u = [0.0f64; 3];
        for corner in 0..8 {
            let mut weight = 1.0;
            let mut ijk = base;
            for a in 0..3 {
                if corner >> a & 1 == 1 {
                    weight *= w[a];
                    ijk[a] = (base[a] + 1).min(self.n[a] - 1);
                } else {
                    weight *= 1.0 - w[a];
                }
            }
            let v = self.velocity[self.at(ijk[0], ijk[1], ijk[2])];
            for a in 0..3 {
                u[a] += weight * v[a] as f64;
            }
        }
        Some(u)
    }

    /// Whether a wall face recorded in `blocked` lies between the cells of
    /// two points at most one cell apart.
    fn wall_between(&self, p: [f64; 3], q: [f64; 3]) -> bool {
        if self.blocked.is_empty() {
            return false;
        }
        let (Some(a), Some(b)) = (self.cell_of(p), self.cell_of(q)) else { return false };
        for ax in 0..3 {
            if a[ax] != b[ax] {
                // The face is crossed from either of the two cells' rows.
                for other in [a, b] {
                    let mut low = other;
                    low[ax] = a[ax].min(b[ax]);
                    if self.blocked[self.at(low[0], low[1], low[2])] >> ax & 1 == 1 {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn trace_one(&self, seed: [f64; 3], sign: f64, o: &StreamOptions, out: &mut Polyline) {
        // At most one cell per step, so that no wall is stepped over.
        let h = o.step_cells.clamp(0.05, 1.0) * self.dx;
        let size = |u: [f64; 3]| (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
        let (mut p, mut t, mut len) = (seed, 0.0f64, 0.0f64);
        let Some(mut u) = self.velocity_at(p) else { return };
        for _ in 0..o.max_points {
            let s = size(u);
            if s < o.min_speed || len >= o.max_length {
                break;
            }
            // Classic Runge-Kutta on the direction field: a step of length h.
            let dir = |q: [f64; 3]| {
                self.velocity_at(q).and_then(|v| {
                    let l = size(v);
                    (l >= o.min_speed).then(|| [sign * v[0] / l, sign * v[1] / l, sign * v[2] / l])
                })
            };
            let add = |q: [f64; 3], d: [f64; 3], f: f64| [q[0] + f * d[0], q[1] + f * d[1], q[2] + f * d[2]];
            let Some(k1) = dir(p) else { break };
            let Some(k2) = dir(add(p, k1, 0.5 * h)) else { break };
            let Some(k3) = dir(add(p, k2, 0.5 * h)) else { break };
            let Some(k4) = dir(add(p, k3, h)) else { break };
            let step = [(k1[0] + 2.0 * k2[0] + 2.0 * k3[0] + k4[0]) / 6.0, (k1[1] + 2.0 * k2[1] + 2.0 * k3[1] + k4[1]) / 6.0, (k1[2] + 2.0 * k2[2] + 2.0 * k3[2] + k4[2]) / 6.0];
            let q = add(p, step, h);
            let Some(un) = self.velocity_at(q) else { break };
            if self.wall_between(p, q) {
                break;
            }
            let sn = size(un);
            if !sn.is_finite() {
                break;
            }
            // Time over the step at the mean of the two end speeds.
            t += sign * h * 1e-3 / (0.5 * (s + sn)).max(o.min_speed);
            len += h;
            p = q;
            u = un;
            out.points.push([p[0] as f32, p[1] as f32, p[2] as f32]);
            out.speed.push(sn as f32);
            out.time.push(t as f32);
        }
    }

    /// Traces one line per seed through the time-averaged velocity. A line
    /// ends at a solid, at the edge of the grid, in still air, or at the
    /// length or vertex limit. Seeds outside the air give no line. The
    /// result depends only on the field, the seeds and the options.
    pub fn streamlines(&self, seeds: &[[f64; 3]], o: &StreamOptions) -> Vec<Polyline> {
        let mut lines = Vec::new();
        for &seed in seeds {
            let Some(u) = self.velocity_at(seed) else { continue };
            let s = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt() as f32;
            let mut line = Polyline::default();
            if o.both_ways {
                let mut back = Polyline::default();
                self.trace_one(seed, -1.0, o, &mut back);
                for i in (0..back.points.len()).rev() {
                    line.points.push(back.points[i]);
                    line.speed.push(back.speed[i]);
                    line.time.push(back.time[i]);
                }
            }
            line.points.push([seed[0] as f32, seed[1] as f32, seed[2] as f32]);
            line.speed.push(s);
            line.time.push(0.0);
            self.trace_one(seed, 1.0, o, &mut line);
            if line.points.len() >= 2 {
                lines.push(line);
            }
        }
        lines
    }

    /// A regular rake of `count[0] x count[1]` seeds on the plane normal to
    /// `axis` at world coordinate `position`, spread over the grid's extent
    /// in the other two axes less `margin` (a share of the extent, each
    /// side).
    pub fn rake(&self, axis: usize, position: f64, count: [usize; 2], margin: f64) -> Vec<[f64; 3]> {
        let (a, b) = other_axes(axis);
        let mut seeds = Vec::with_capacity(count[0] * count[1]);
        for jb in 0..count[1] {
            for ja in 0..count[0] {
                let mut p = [0.0; 3];
                p[axis] = position;
                for (ax, j, m) in [(a, ja, count[0]), (b, jb, count[1])] {
                    let size = self.n[ax] as f64 * self.dx;
                    let t = if m > 1 { j as f64 / (m - 1) as f64 } else { 0.5 };
                    p[ax] = self.origin[ax] + size * (margin + (1.0 - 2.0 * margin) * t);
                }
                seeds.push(p);
            }
        }
        seeds
    }

    /// Seeds for a wind-tunnel look. `wind` is the stream direction (its
    /// largest component picks the axis). A rake of `count` seeds sits two
    /// cells inside the upwind face; with `body` (its bounding box, mm) the
    /// rake is drawn in to 1.5 body sizes around the body so that most
    /// lines pass close to it, and `near` more seeds are put on a ring just
    /// behind the body, to be traced both ways so the wake shows.
    /// Returns (rake seeds, wake seeds).
    pub fn wind_tunnel_seeds(&self, wind: [f64; 3], count: [usize; 2], body: Option<([f64; 3], [f64; 3])>, near: usize) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
        let axis = (0..3).max_by(|x, y| wind[*x].abs().total_cmp(&wind[*y].abs())).unwrap();
        let forward = wind[axis] >= 0.0;
        let end = self.origin[axis] + self.n[axis] as f64 * self.dx;
        let position = if forward { self.origin[axis] + 2.5 * self.dx } else { end - 2.5 * self.dx };
        let mut rake = self.rake(axis, position, count, 0.04);
        let mut wake = Vec::new();
        if let Some((lo, hi)) = body {
            let (a, b) = other_axes(axis);
            for p in rake.iter_mut() {
                for ax in [a, b] {
                    let (c, half) = (0.5 * (lo[ax] + hi[ax]), 0.5 * (hi[ax] - lo[ax]));
                    let g0 = self.origin[ax] + 0.04 * self.n[ax] as f64 * self.dx;
                    let g1 = self.origin[ax] + 0.96 * self.n[ax] as f64 * self.dx;
                    let t = (p[ax] - g0) / (g1 - g0).max(1e-30);
                    let (w0, w1) = ((c - 2.5 * half).max(g0), (c + 2.5 * half).min(g1));
                    p[ax] = w0 + (w1 - w0) * t;
                }
            }
            let size = hi[axis] - lo[axis];
            let behind = if forward { hi[axis] + 0.25 * size } else { lo[axis] - 0.25 * size };
            for k in 0..near {
                // Rings at 0.35 and 0.8 of the body's half size.
                let ang = std::f64::consts::TAU * (k as f64 + 0.5) / near as f64;
                let r = if k % 2 == 0 { 0.35 } else { 0.8 };
                let mut p = [0.0; 3];
                p[axis] = behind;
                p[a] = 0.5 * (lo[a] + hi[a]) + r * 0.5 * (hi[a] - lo[a]) * ang.cos();
                p[b] = 0.5 * (lo[b] + hi[b]) + r * 0.5 * (hi[b] - lo[b]) * ang.sin();
                wake.push(p);
            }
        }
        (rake, wake)
    }

    /// The plane of cells normal to `axis` that holds world coordinate
    /// `position` (clamped into the grid).
    pub fn slice(&self, axis: usize, position: f64, quantity: Quantity) -> Slice {
        let axis = axis.min(2);
        let (a, b) = other_axes(axis);
        let at = (((position - self.origin[axis]) / self.dx).floor().max(0.0) as usize).min(self.n[axis] - 1);
        let n = [self.n[a], self.n[b]];
        let mut values = Vec::with_capacity(n[0] * n[1]);
        let mut solid = Vec::with_capacity(n[0] * n[1]);
        for jb in 0..n[1] {
            for ja in 0..n[0] {
                let mut ijk = [0usize; 3];
                ijk[axis] = at;
                ijk[a] = ja;
                ijk[b] = jb;
                let c = self.at(ijk[0], ijk[1], ijk[2]);
                let s = self.is_solid(c);
                solid.push(s as u8);
                values.push(match quantity {
                    Quantity::MeanSpeed if s => f32::NAN,
                    Quantity::MeanSpeed => {
                        let v = self.velocity[c];
                        (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
                    }
                    Quantity::Speed => self.speed[c],
                    Quantity::Pressure => self.pressure[c],
                    Quantity::Temperature => self.temperature.get(c).copied().unwrap_or(f32::NAN),
                });
            }
        }
        Slice { axis, quantity, position: self.origin[axis] + (at as f64 + 0.5) * self.dx, origin: [self.origin[a], self.origin[b]], dx: self.dx, n, values, solid }
    }
}

/// What a viewer can show while a run is going: a coarse slice of speed
/// and a few lines, from the flow as it is at that moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub slice: Slice,
    pub lines: Vec<Polyline>,
}

impl Slice {
    /// The slice on a grid coarser by a whole factor so that neither side
    /// has more than `max_side` cells: each value is the mean of the air
    /// cells it covers; a coarse cell is solid when all of its cells are.
    pub fn decimated(&self, max_side: usize) -> Slice {
        let f = (self.n[0].max(self.n[1]) + max_side.max(1) - 1) / max_side.max(1);
        if f <= 1 {
            return self.clone();
        }
        let n = [(self.n[0] + f - 1) / f, (self.n[1] + f - 1) / f];
        let mut values = Vec::with_capacity(n[0] * n[1]);
        let mut solid = Vec::with_capacity(n[0] * n[1]);
        for b in 0..n[1] {
            for a in 0..n[0] {
                let (mut sum, mut cnt, mut air) = (0.0f64, 0usize, false);
                for bb in b * f..((b + 1) * f).min(self.n[1]) {
                    for aa in a * f..((a + 1) * f).min(self.n[0]) {
                        let i = aa + self.n[0] * bb;
                        air |= self.solid[i] == 0;
                        if !self.values[i].is_nan() {
                            sum += self.values[i] as f64;
                            cnt += 1;
                        }
                    }
                }
                values.push(if cnt > 0 { (sum / cnt as f64) as f32 } else { f32::NAN });
                solid.push(!air as u8);
            }
        }
        Slice { n, dx: self.dx * f as f64, values, solid, ..self.clone() }
    }
}

impl Polyline {
    /// The line with fewer vertices: a vertex is dropped while the line
    /// stays within `tol` mm of the dropped ones and the speed along the
    /// kept piece changes by less than a tenth of the larger end speed.
    /// Ends are kept; times and speeds of kept vertices are unchanged, so
    /// an animation still runs at the true pace.
    pub fn decimated(&self, tol: f64) -> Polyline {
        let n = self.points.len();
        if n < 3 {
            return self.clone();
        }
        let mut keep = vec![0usize];
        let mut last = 0;
        let mut i = 2;
        while i < n {
            // Can `last -> i` stand for everything between?
            let (a, b) = (self.points[last], self.points[i]);
            let ab = [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64, (b[2] - a[2]) as f64];
            let l2 = (ab[0] * ab[0] + ab[1] * ab[1] + ab[2] * ab[2]).max(1e-30);
            let mut ok = (self.speed[i] - self.speed[last]).abs() <= 0.1 * self.speed[i].max(self.speed[last]).max(1e-6) && i - last < 64;
            let mut j = last + 1;
            while ok && j < i {
                let p = self.points[j];
                let ap = [(p[0] - a[0]) as f64, (p[1] - a[1]) as f64, (p[2] - a[2]) as f64];
                let t = ((ap[0] * ab[0] + ap[1] * ab[1] + ap[2] * ab[2]) / l2).clamp(0.0, 1.0);
                let d2 = (ap[0] - t * ab[0]).powi(2) + (ap[1] - t * ab[1]).powi(2) + (ap[2] - t * ab[2]).powi(2);
                ok = d2 <= tol * tol;
                j += 1;
            }
            if !ok {
                last = i - 1;
                keep.push(last);
            }
            i += 1;
        }
        keep.push(n - 1);
        Polyline { points: keep.iter().map(|k| self.points[*k]).collect(), speed: keep.iter().map(|k| self.speed[*k]).collect(), time: keep.iter().map(|k| self.time[*k]).collect() }
    }
}

/// Decimates every line (`Polyline::decimated`) and, if the set still has
/// more than `max_vertices`, drops whole lines from the end until it fits
/// (at least one line is kept).
pub fn compact(lines: &[Polyline], tol: f64, max_vertices: usize) -> Vec<Polyline> {
    let mut out: Vec<Polyline> = lines.iter().map(|l| l.decimated(tol)).collect();
    let mut total: usize = out.iter().map(|l| l.points.len()).sum();
    while total > max_vertices && out.len() > 1 {
        total -= out.pop().unwrap().points.len();
    }
    out
}

impl Field {
    /// Up to `count` seeds in slow air (2 to 20 % of the fastest mean
    /// speed), taken on a regular stride through the grid: where wakes,
    /// corners and recirculation zones are. Trace them both ways.
    pub fn slow_seeds(&self, count: usize) -> Vec<[f64; 3]> {
        let top = self.velocity.iter().map(|v| v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).fold(0.0f32, f32::max).sqrt();
        let size = |c: usize| {
            let v = self.velocity[c];
            (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
        };
        let mut found = Vec::new();
        let stride = 3usize;
        for k in (1..self.n[2]).step_by(stride) {
            for j in (1..self.n[1]).step_by(stride) {
                for i in (1..self.n[0]).step_by(stride) {
                    let c = self.at(i, j, k);
                    if !self.is_solid(c) && size(c) > 0.02 * top && size(c) < 0.2 * top {
                        found.push([self.origin[0] + (i as f64 + 0.5) * self.dx, self.origin[1] + (j as f64 + 0.5) * self.dx, self.origin[2] + (k as f64 + 0.5) * self.dx]);
                    }
                }
            }
        }
        if found.len() <= count || count == 0 {
            found.truncate(count);
            return found;
        }
        (0..count).map(|m| found[m * found.len() / count]).collect()
    }
}

/// The two world axes of a plane normal to `axis`, in x, y, z order.
pub fn other_axes(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    }
}

/// Version of the byte layouts below.
pub const VIZ_BYTES_VERSION: u32 = 1;

fn nan32(f: f32) -> [u8; 4] {
    if f.is_nan() { f32::NAN } else { f }.to_le_bytes()
}

/// Byte form of a set of lines. Little-endian throughout:
/// `"RSAL"`, version (u32), line count (u32), total vertex count (u32);
/// then one u32 per line: its vertex count; then 20 bytes per vertex, lines
/// in order: x, y, z (mm), speed (m/s), time (s), f32 each.
/// The same lines give the same bytes.
pub fn streamlines_to_bytes(lines: &[Polyline]) -> Vec<u8> {
    let total: usize = lines.iter().map(|l| l.points.len()).sum();
    let mut b = Vec::with_capacity(16 + 4 * lines.len() + 20 * total);
    b.extend_from_slice(b"RSAL");
    b.extend_from_slice(&VIZ_BYTES_VERSION.to_le_bytes());
    b.extend_from_slice(&(lines.len() as u32).to_le_bytes());
    b.extend_from_slice(&(total as u32).to_le_bytes());
    assert!(lines.len() <= u32::MAX as usize && total <= u32::MAX as usize, "too many lines for the byte form");
    for l in lines {
        assert!(l.speed.len() == l.points.len() && l.time.len() == l.points.len(), "a line's speeds and times must match its points");
        b.extend_from_slice(&(l.points.len() as u32).to_le_bytes());
    }
    for l in lines {
        for i in 0..l.points.len() {
            for f in [l.points[i][0], l.points[i][1], l.points[i][2], l.speed[i], l.time[i]] {
                b.extend_from_slice(&nan32(f));
            }
        }
    }
    b
}

/// Reads what `streamlines_to_bytes` wrote; `None` for another version or a
/// damaged block.
pub fn streamlines_from_bytes(b: &[u8]) -> Option<Vec<Polyline>> {
    let u = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
    if b.get(0..4)? != b"RSAL" || u(4)? != VIZ_BYTES_VERSION {
        return None;
    }
    let (count, total) = (u(8)? as usize, u(12)? as usize);
    // Checked: the counts come from outside.
    let need = count.checked_mul(4)?.checked_add(total.checked_mul(20)?)?.checked_add(16)?;
    if b.len() != need {
        return None;
    }
    let f = |o: usize| f32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let mut o = 16 + 4 * count;
    let mut lines = Vec::with_capacity(count);
    let mut seen = 0;
    for l in 0..count {
        let n = u(16 + 4 * l)? as usize;
        seen += n;
        if seen > total {
            return None;
        }
        let mut line = Polyline::default();
        for _ in 0..n {
            let (p, t) = ([f(o), f(o + 4), f(o + 8)], f(o + 16));
            if !p.iter().all(|v| v.is_finite()) || !t.is_finite() {
                return None;
            }
            line.points.push(p);
            line.speed.push(f(o + 12));
            line.time.push(t);
            o += 20;
        }
        lines.push(line);
    }
    (seen == total).then_some(lines)
}

/// Byte form of a slice. Little-endian: `"RSAS"`, version (u32), axis (u8),
/// quantity (u8, the `Quantity` number), two zero bytes, n (2 x u32),
/// position, origin (2), dx (f64 each, mm); then `n[0] * n[1]` values (f32,
/// unknown = the one NaN 0x7fc00000), then as many solid-mask bytes (0 / 1).
pub fn slice_to_bytes(s: &Slice) -> Vec<u8> {
    let m = s.n[0] * s.n[1];
    assert!(s.values.len() == m && s.solid.len() == m && s.n[0] <= u32::MAX as usize && s.n[1] <= u32::MAX as usize, "slice arrays must match its size");
    let mut b = Vec::with_capacity(52 + 5 * m);
    b.extend_from_slice(b"RSAS");
    b.extend_from_slice(&VIZ_BYTES_VERSION.to_le_bytes());
    b.extend_from_slice(&[s.axis as u8, s.quantity as u8, 0, 0]);
    b.extend_from_slice(&(s.n[0] as u32).to_le_bytes());
    b.extend_from_slice(&(s.n[1] as u32).to_le_bytes());
    for v in [s.position, s.origin[0], s.origin[1], s.dx] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in &s.values {
        b.extend_from_slice(&nan32(*v));
    }
    b.extend_from_slice(&s.solid);
    b
}

/// Reads what `slice_to_bytes` wrote; `None` for another version or a
/// damaged block.
pub fn slice_from_bytes(b: &[u8]) -> Option<Slice> {
    if b.len() < 52 || &b[0..4] != b"RSAS" || u32::from_le_bytes(b[4..8].try_into().ok()?) != VIZ_BYTES_VERSION {
        return None;
    }
    let axis = b[8] as usize;
    let quantity = match b[9] {
        0 => Quantity::MeanSpeed,
        1 => Quantity::Speed,
        2 => Quantity::Pressure,
        3 => Quantity::Temperature,
        _ => return None,
    };
    let n = [u32::from_le_bytes(b[12..16].try_into().ok()?) as usize, u32::from_le_bytes(b[16..20].try_into().ok()?) as usize];
    let m = n[0].checked_mul(n[1])?;
    if axis > 2 || b.len() != m.checked_mul(5)?.checked_add(52)? {
        return None;
    }
    let d = |o: usize| f64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let values = (0..m).map(|i| f32::from_le_bytes(b[52 + 4 * i..56 + 4 * i].try_into().unwrap())).collect();
    let ok = [d(20), d(28), d(36), d(44)].iter().all(|v| v.is_finite()) && d(44) > 0.0 && b[52 + 4 * m..].iter().all(|v| *v <= 1);
    ok.then(|| Slice { axis, quantity, position: d(20), origin: [d(28), d(36)], dx: d(44), n, values, solid: b[52 + 4 * m..].to_vec() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Air turning about the z axis at one turn per `2 pi` seconds per
    /// metre... a rigid rotation: speed = radius, in mm/s scaled to m/s.
    fn rotation(n: usize) -> Field {
        let mut f = Field { n: [n, n, 2], origin: [-(n as f64) / 2.0, -(n as f64) / 2.0, 0.0], dx: 1.0, mean_samples: 1, ..Field::default() };
        for _k in 0..2 {
            for j in 0..n {
                for i in 0..n {
                    let (x, y) = (f.origin[0] + i as f64 + 0.5, f.origin[1] + j as f64 + 0.5);
                    // A solid post in one corner.
                    let solid = i < 3 && j < 3;
                    f.velocity.push(if solid { [0.0; 3] } else { [-y as f32 * 1e-3, x as f32 * 1e-3, 0.0] });
                    f.speed.push(if solid { f32::NAN } else { ((x * x + y * y).sqrt() * 1e-3) as f32 });
                    f.pressure.push(if solid { f32::NAN } else { 1.0 });
                }
            }
        }
        f
    }

    #[test]
    fn a_line_in_a_rigid_rotation_closes_on_itself_with_the_right_period() {
        let f = rotation(48);
        let o = StreamOptions { step_cells: 0.25, max_points: 252, ..StreamOptions::default() };
        // Radius 10 mm: one turn is 62.83 mm = 251.3 steps, and takes 2 pi s
        // (speed 0.01 m/s over 0.06283 m).
        let lines = f.streamlines(&[[10.0, 0.0, 1.0]], &o);
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        for p in &l.points {
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - 10.0).abs() < 0.02, "{r}");
        }
        let (p, t) = (l.points[251], l.time[251]);
        assert!((p[0] - 10.0).abs() < 0.05 && p[1].abs() < 0.2, "{p:?}");
        assert!((t - std::f32::consts::TAU).abs() < 0.02, "{t}");
        assert!((l.speed[100] - 0.01).abs() < 1e-5);
        // Both ways: the seed sits in the middle with time 0.
        let both = f.streamlines(&[[10.0, 0.0, 1.0]], &StreamOptions { both_ways: true, max_points: 20, ..o });
        assert_eq!(both[0].points.len(), 41);
        assert_eq!(both[0].time[20], 0.0);
        assert!(both[0].time[0] < 0.0 && both[0].time[40] > 0.0);
        // A seed in the post gives nothing; a line that runs into it stops.
        assert!(f.streamlines(&[[-23.0, -23.0, 1.0]], &o).is_empty());
        assert!(f.velocity_at([100.0, 0.0, 1.0]).is_none());
    }

    #[test]
    fn bytes_round_trip_and_reject_damage() {
        let f = rotation(16);
        let seeds = f.rake(0, 2.0, [3, 2], 0.2);
        assert_eq!(seeds.len(), 6);
        let lines = f.streamlines(&seeds, &StreamOptions { max_points: 30, ..StreamOptions::default() });
        assert!(!lines.is_empty());
        let b = streamlines_to_bytes(&lines);
        assert_eq!(streamlines_from_bytes(&b).as_ref(), Some(&lines));
        assert_eq!(b, streamlines_to_bytes(&lines));
        assert!(streamlines_from_bytes(&b[..b.len() - 1]).is_none());
        let mut other = b.clone();
        other[4] = 9;
        assert!(streamlines_from_bytes(&other).is_none());

        let s = f.slice(2, 0.5, Quantity::MeanSpeed);
        assert_eq!(s.n, [16, 16]);
        assert_eq!(s.solid[0], 1);
        assert!(s.values[0].is_nan() && s.values[255] > 0.0);
        assert_eq!(s.position, 0.5);
        let b = slice_to_bytes(&s);
        let back = slice_from_bytes(&b).unwrap();
        assert_eq!(slice_to_bytes(&back), b);
        assert_eq!(back.n, s.n);
        assert!(slice_from_bytes(&b[..b.len() - 2]).is_none());
        let p = f.slice(1, -100.0, Quantity::Pressure);
        assert_eq!(p.n, [16, 2]);
        assert_eq!(p.position, -7.5);
    }

    /// Review findings 21 and 22, missing test 10.
    #[test]
    fn lines_stop_at_thin_walls_and_hostile_bytes_are_refused() {
        // Air moving along +x everywhere; a thin wall after cell 3.
        let mut f = Field { n: [8, 4, 4], origin: [0.0; 3], dx: 1.0, mean_samples: 1, ..Field::default() };
        f.velocity = vec![[1.0, 0.0, 0.0]; 128];
        f.speed = vec![1.0; 128];
        let o = StreamOptions { step_cells: 5.0, ..StreamOptions::default() };
        let free = &f.streamlines(&[[0.5, 1.5, 1.5]], &o)[0];
        assert!(free.points.last().unwrap()[0] > 7.0);
        // Steps are held to one cell whatever was asked.
        assert!(free.points.windows(2).all(|w| (w[1][0] - w[0][0]).abs() <= 1.0 + 1e-5));
        f.blocked = vec![0; 128];
        for c in 0..128 {
            if c % 8 == 3 {
                f.blocked[c] = 1;
            }
        }
        let cut = &f.streamlines(&[[0.5, 1.5, 1.5]], &o)[0];
        assert!(cut.points.last().unwrap()[0] < 4.0, "{:?}", cut.points.last());
        // Both ways together respect the vertex limit.
        let both = &f.streamlines(&[[2.5, 1.5, 1.5]], &StreamOptions { both_ways: true, max_points: 4, step_cells: 0.25, ..StreamOptions::default() })[0];
        assert!(both.points.len() <= 9);
        // Still air and a seed outside give no line; a bad axis does not panic.
        f.velocity = vec![[0.0; 3]; 128];
        assert!(f.streamlines(&[[0.5, 1.5, 1.5], [99.0, 0.0, 0.0], [f64::NAN, 0.0, 0.0]], &o).is_empty());
        let _ = f.slice(7, 0.5, Quantity::Speed);
        // Hostile blocks.
        let head = |magic: &[u8; 4], a: u32, b: u32| {
            let mut v = magic.to_vec();
            v.extend_from_slice(&VIZ_BYTES_VERSION.to_le_bytes());
            v.extend_from_slice(&a.to_le_bytes());
            v.extend_from_slice(&b.to_le_bytes());
            v
        };
        assert!(streamlines_from_bytes(&head(b"RSAL", u32::MAX, u32::MAX)).is_none());
        assert!(streamlines_from_bytes(&head(b"RSAL", 1 << 30, 0)).is_none());
        let mut s = head(b"RSAS", 0, u32::MAX);
        s.extend_from_slice(&u32::MAX.to_le_bytes());
        s.extend_from_slice(&[0u8; 32]);
        assert!(slice_from_bytes(&s).is_none());
        let line = Polyline { points: vec![[0.0; 3], [1.0, 0.0, 0.0]], speed: vec![1.0, 1.0], time: vec![0.0, 1.0] };
        let mut bytes = streamlines_to_bytes(&[line.clone()]);
        assert_eq!(streamlines_from_bytes(&bytes).unwrap(), vec![line]);
        bytes[20..24].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(streamlines_from_bytes(&bytes).is_none());
        let good = slice_to_bytes(&f.slice(2, 0.5, Quantity::Speed));
        assert!(slice_from_bytes(&good).is_some());
        let mut bad = good.clone();
        bad[44..52].copy_from_slice(&(-1.0f64).to_le_bytes());
        assert!(slice_from_bytes(&bad).is_none());
        let mut bad = good.clone();
        *bad.last_mut().unwrap() = 7;
        assert!(slice_from_bytes(&bad).is_none());
    }

    #[test]
    fn decimation_keeps_shape_times_and_ends() {
        let f = rotation(48);
        let o = StreamOptions { step_cells: 0.25, max_points: 252, ..StreamOptions::default() };
        let line = &f.streamlines(&[[10.0, 0.0, 1.0]], &o)[0];
        let small = line.decimated(0.05);
        assert!(small.points.len() * 4 < line.points.len(), "{} {}", small.points.len(), line.points.len());
        assert_eq!((small.points[0], small.time[0]), (line.points[0], line.time[0]));
        assert_eq!(small.time.last(), line.time.last());
        for p in &small.points {
            assert!(((p[0] * p[0] + p[1] * p[1]).sqrt() - 10.0).abs() < 0.03);
        }
        assert!(small.time.windows(2).all(|w| w[1] > w[0]));
        let set = compact(&[line.clone(), line.clone(), line.clone()], 0.05, 2 * small.points.len());
        assert_eq!(set.len(), 2);
        // A slice shrinks by whole factors and keeps its extent.
        let s = f.slice(2, 0.5, Quantity::MeanSpeed);
        let d = s.decimated(16);
        assert_eq!((d.n, d.dx), ([16, 16], 3.0));
        assert_eq!(d.solid[0], 1);
        assert!(d.values[17] > 0.0);
        assert!(!f.slow_seeds(8).is_empty());
    }

    #[test]
    fn wind_tunnel_seeds_sit_upwind_and_behind_the_body() {
        let f = rotation(32);
        let (rake, wake) = f.wind_tunnel_seeds([0.0, 5.0, 0.0], [5, 1], Some(([-2.0, -2.0, 0.5], [2.0, 2.0, 1.5])), 4);
        assert_eq!((rake.len(), wake.len()), (5, 4));
        assert!(rake.iter().all(|p| (p[1] - (-16.0 + 2.5)).abs() < 1e-12 && p[0].abs() <= 5.0 + 1e-9));
        assert!(wake.iter().all(|p| (p[1] - 3.0).abs() < 1e-12));
    }
}
