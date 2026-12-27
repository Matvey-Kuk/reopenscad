//! A fan as a disc that pushes with the pressure its datasheet curve gives
//! for the flow now passing. The run finds the working point by itself.
use crate::lattice::Lattice;
use crate::real::Real;

/// Pressure rise against flow, piecewise linear between datasheet points.
#[derive(Clone, Debug, PartialEq)]
pub struct FanCurve {
    /// (flow, pressure) points, flow ascending.
    pub points: Vec<[f64; 2]>,
}

impl FanCurve {
    pub fn new(mut points: Vec<[f64; 2]>) -> FanCurve {
        points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        FanCurve { points }
    }

    /// A fan that gives a fixed flow rate is not a curve; this one gives a
    /// fixed pressure rise.
    pub fn constant(dp: f64) -> FanCurve {
        FanCurve { points: vec![[0.0, dp]] }
    }

    /// Pressure at flow `q`. Outside the points the end segments are
    /// extended (so reverse flow meets a rising pressure, and flow beyond
    /// free delivery meets a negative one).
    pub fn pressure(&self, q: f64) -> f64 {
        let p = &self.points;
        match p.len() {
            0 => 0.0,
            1 => p[0][1],
            n => {
                let mut k = 0;
                while k + 2 < n && q > p[k + 1][0] {
                    k += 1;
                }
                let (a, b) = (p[k], p[k + 1]);
                a[1] + (b[1] - a[1]) * (q - a[0]) / (b[0] - a[0])
            }
        }
    }

    /// Flow where the curve meets a system curve `loss(q)` (rising in q),
    /// by bisection between 0 and the last point. The hand solution used in
    /// tests.
    pub fn meet<F: Fn(f64) -> f64>(&self, loss: F) -> f64 {
        let (mut lo, mut hi) = (0.0, self.points.last().map(|p| p[0]).unwrap_or(0.0) * 2.0 + 1e-30);
        for _ in 0..200 {
            let m = 0.5 * (lo + hi);
            if self.pressure(m) - loss(m) > 0.0 {
                lo = m;
            } else {
                hi = m;
            }
        }
        0.5 * (lo + hi)
    }
}

/// The cells of a fan and its state, in lattice units.
#[derive(Clone, Debug)]
pub struct FanDisc {
    pub cells: Vec<u32>,
    /// Unit vector the fan blows along.
    pub axis: [f64; 3],
    /// Open area of the disc in cells^2.
    pub area: f64,
    /// Curve in lattice units: flow in cells^3 per step, pressure as p_lb.
    pub curve: FanCurve,
    /// Smoothed flow through the disc.
    pub flow: f64,
    /// Pressure rise now applied.
    pub dp: f64,
    /// Smoothing factor per update (0..1].
    pub relax: f64,
    /// Links that leave the disc downstream; when given, the flow the
    /// fan answers to is the mass crossing them (what gates meter too).
    pub links: Vec<(u32, u8)>,
}

impl FanDisc {
    pub fn new(cells: Vec<u32>, axis: [f64; 3], area: f64, curve: FanCurve) -> FanDisc {
        FanDisc { cells, axis, area, curve, flow: 0.0, dp: 0.0, relax: 0.05, links: Vec::new() }
    }

    /// Flow through the disc now: mean axial speed over its cells x area.
    pub fn measure<R: Real>(&self, lat: &Lattice<R>) -> f64 {
        if !self.links.is_empty() {
            return lat.link_flux(&self.links);
        }
        let mut s = 0.0;
        for c in &self.cells {
            let u = lat.vel_at(*c as usize);
            s += u[0] * self.axis[0] + u[1] * self.axis[1] + u[2] * self.axis[2];
        }
        s / self.cells.len().max(1) as f64 * self.area
    }

    /// Reads the flow, looks up the curve and adds the push to the force
    /// field. Call once per step after other forces have been written.
    /// `add`: add to what is in the field (true) or overwrite (false).
    pub fn apply<R: Real>(&mut self, lat: &mut Lattice<R>, add: bool) {
        let q = self.measure(lat);
        self.flow += self.relax * (q - self.flow);
        self.dp = self.curve.pressure(self.flow);
        // Force density so that its volume integral is dp x area.
        let f = self.dp * self.area / self.cells.len().max(1) as f64;
        let v = [R::of(f * self.axis[0]), R::of(f * self.axis[1]), R::of(f * self.axis[2])];
        for c in &self.cells {
            let t = &mut lat.force[*c as usize];
            if add {
                t[0] += v[0];
                t[1] += v[1];
                t[2] += v[2];
            } else {
                *t = v;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_lookup_and_meeting_point() {
        let c = FanCurve::new(vec![[0.0, 32.0], [6.0, 24.0], [10.0, 12.0], [13.6, 0.0]]);
        assert_eq!(c.pressure(0.0), 32.0);
        assert!((c.pressure(3.0) - 28.0).abs() < 1e-12);
        assert!((c.pressure(8.0) - 18.0).abs() < 1e-12);
        assert!(c.pressure(15.0) < 0.0 && c.pressure(-1.0) > 32.0);
        // The fan duct of `cases`: loss 1.39 q^2 meets the curve near 4.3 m3/h, 26 Pa.
        let q = c.meet(|q| 1.39 * q * q);
        assert!((q - 4.3).abs() < 0.05 && (c.pressure(q) - 26.0).abs() < 0.5, "{q}");
    }
}
