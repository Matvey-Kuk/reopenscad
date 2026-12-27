//! Forces of the air on bodies, by momentum exchange: every population that
//! bounces off a wall link leaves its momentum change with the body behind
//! that link. The sums are kept per boundary cell by the flow step
//! (`Lattice::bforce`) and added here in cell order.
use crate::lattice::Lattice;
use crate::real::Real;
use crate::units::Units;

/// Force on body `tag` from the last step, N. Tag 0 sums all walls.
pub fn force<R: Real>(lat: &Lattice<R>, tag: u16, units: &Units) -> [f64; 3] {
    let f = lat.body_force(tag);
    let k = units.force();
    [f[0] * k, f[1] * k, f[2] * k]
}

/// Force coefficient: `force / (1/2 rho speed^2 area)`, SI units.
pub fn coefficient(force: f64, rho: f64, speed: f64, area: f64) -> f64 {
    force / (0.5 * rho * speed * speed * area)
}

/// Splits a force into drag (along the wind) and lift (along `up`, made
/// square to the wind).
pub fn drag_lift(force: [f64; 3], wind: [f64; 3], up: [f64; 3]) -> (f64, f64) {
    let n = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-300);
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let w = n(wind);
    let d = up[0] * w[0] + up[1] * w[1] + up[2] * w[2];
    let u = n([up[0] - d * w[0], up[1] - d * w[1], up[2] - d * w[2]]);
    (force[0] * w[0] + force[1] * w[1] + force[2] * w[2], force[0] * u[0] + force[1] * u[1] + force[2] * u[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boundary::Builder;
    use crate::collide::Model;
    use crate::par::Par;
    use crate::sim::Flow;

    #[test]
    fn a_body_at_rest_in_still_air_feels_nothing_and_a_duct_carries_the_body_force() {
        // Still air around a sphere: zero force to rounding.
        let mut b = Builder::new([16, 16, 16], [true; 3]);
        b.solid_fn(2, |p| ((p[0] - 7.3).powi(2) + (p[1] - 7.6).powi(2) + (p[2] - 8.1).powi(2)).sqrt() - 4.4);
        let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.6, 0.0);
        let par = Par::new(2);
        f.run(50, &par);
        let fo = f.lat.body_force(2);
        assert!(fo.iter().all(|v| v.abs() < 1e-6), "{fo:?}");
        // Driven duct at steady state: wall friction equals the body force
        // on the fluid.
        let b = Builder::new([4, 8, 8], [true, false, false]);
        let mut f = Flow::<f64>::new(b.build(), Model::Rr3b, 0.8, 0.0);
        f.lat.gforce = [1e-5, 0.0, 0.0];
        f.run(3000, &par);
        let wall = f.lat.body_force(0)[0];
        let pushed = 1e-5 * (4 * 8 * 8) as f64;
        assert!((wall / pushed - 1.0).abs() < 2e-3, "{wall} {pushed}");
        let (d, l) = drag_lift([1.0, 2.0, 3.0], [0.0, 0.0, 5.0], [0.0, 1.0, 0.3]);
        assert!((d - 3.0).abs() < 1e-12 && (l - 2.0).abs() < 1e-12);
    }
}
