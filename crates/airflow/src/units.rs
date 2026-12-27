//! Physical units (mm, m/s, Pa, m3/h, C, W) to lattice units and back, with
//! the time step chosen under a Mach limit, and the resolution indicators.

/// Dry air at 1 atm (Cengel, table A-9).
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// kg/m3
    pub rho: f64,
    /// kinematic viscosity, m2/s
    pub nu: f64,
    /// J/(kg K)
    pub cp: f64,
    /// W/(m K)
    pub k: f64,
    /// thermal expansion, 1/K
    pub beta: f64,
}

impl Air {
    /// Properties at `t` C, linear between the table rows (20, 25, 30 C) and
    /// extrapolated outside them.
    pub fn at(t: f64) -> Air {
        let x = (t - 20.0) / 10.0;
        Air {
            rho: 1.204 + x * (1.164 - 1.204),
            nu: 1.516e-5 + x * (1.608e-5 - 1.516e-5),
            cp: 1007.0,
            k: 0.02514 + x * (0.02588 - 0.02514),
            beta: 1.0 / (t + 273.15),
        }
    }
    pub fn alpha(&self) -> f64 {
        self.k / (self.rho * self.cp)
    }
    pub fn prandtl(&self) -> f64 {
        self.nu / self.alpha()
    }
}

/// Limits used when the time step is chosen.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Largest lattice speed for the fastest expected air (Mach = 1.73 x this).
    pub u_max: f64,
    /// Largest relaxation time (slow flows are run with a smaller step).
    pub tau_max: f64,
    /// Largest density change allowed from the expected pressure drop (the
    /// solver's air is slightly compressible; slow, viscous flow in a long
    /// passage is what this limit catches).
    pub density_swing: f64,
    /// Narrowest passage and length of the path through it, m; 0 = unknown.
    pub passage: f64,
    pub path: f64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { u_max: 0.08, tau_max: 1.0, density_swing: 0.02, passage: 0.0, path: 0.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Units {
    /// Cell size, m.
    pub dx: f64,
    /// Time step, s.
    pub dt: f64,
    /// Air density, kg/m3.
    pub rho: f64,
    /// Air viscosity, m2/s.
    pub nu: f64,
    /// Fastest expected air, m/s, and its lattice speed.
    pub u_ref: f64,
    pub u_lb: f64,
    pub tau: f64,
}

impl Units {
    /// `dx_mm`: cell size; `u_ref`: fastest air expected, m/s.
    pub fn choose(dx_mm: f64, u_ref: f64, air: &Air, lim: &Limits) -> Units {
        let dx = dx_mm * 1e-3;
        let u_ref = u_ref.max(1e-6);
        // Expected pressure drop in lattice units: about u^2 (1/2 + 32 L nu
        // / (D^2 u)), dynamic plus laminar friction; density moves 3 x that.
        let mut u_lb = lim.u_max;
        if lim.passage > 0.0 && lim.path > 0.0 {
            let k = 0.5 + 32.0 * lim.path * air.nu / (lim.passage * lim.passage * u_ref);
            u_lb = u_lb.min((lim.density_swing / (3.0 * k)).sqrt());
        }
        let mut dt = u_lb * dx / u_ref;
        let dt_visc = (lim.tau_max - 0.5) / 3.0 * dx * dx / air.nu;
        if dt > dt_visc {
            dt = dt_visc;
        }
        let nu_lb = air.nu * dt / (dx * dx);
        Units { dx, dt, rho: air.rho, nu: air.nu, u_ref, u_lb: u_ref * dt / dx, tau: 3.0 * nu_lb + 0.5 }
    }

    /// Lattice viscosity.
    pub fn nu_lb(&self) -> f64 {
        (self.tau - 0.5) / 3.0
    }
    pub fn mach(&self) -> f64 {
        self.u_lb * 3f64.sqrt()
    }
    /// m/s per lattice speed unit.
    pub fn vel(&self) -> f64 {
        self.dx / self.dt
    }
    /// Pa per unit of lattice density difference (p = drho / 3).
    pub fn pressure(&self) -> f64 {
        self.rho * self.vel() * self.vel() / 3.0
    }
    /// N per lattice force unit.
    pub fn force(&self) -> f64 {
        self.rho * self.dx.powi(4) / (self.dt * self.dt)
    }
    /// N/m3 per lattice force-density unit.
    pub fn force_density(&self) -> f64 {
        self.rho * self.dx / (self.dt * self.dt)
    }
    /// m3/h per lattice flow unit (cells x lattice speed).
    pub fn flow_m3h(&self) -> f64 {
        self.dx * self.dx * self.vel() * 3600.0
    }
    /// Reynolds number of a length (m) at the reference speed.
    pub fn reynolds(&self, length: f64) -> f64 {
        self.u_ref * length / self.nu
    }
    /// Reynolds number of one cell at the reference speed.
    pub fn cell_reynolds(&self) -> f64 {
        self.u_ref * self.dx / self.nu
    }
    /// Distance of the first cell centre from a wall in wall units, from the
    /// flat-plate friction law over `length` (m). Above about 5 the wall
    /// layer is not resolved.
    pub fn y_plus(&self, length: f64) -> f64 {
        let re = self.reynolds(length).max(1.0);
        let cf = if re < 5e5 { 0.664 / re.sqrt() } else { 0.0592 / re.powf(0.2) };
        let cf = cf.max(0.0592 / re.powf(0.2));
        let u_tau = self.u_ref * (0.5 * cf).sqrt();
        u_tau * 0.5 * self.dx / self.nu
    }
}

pub fn m3h_to_m3s(q: f64) -> f64 {
    q / 3600.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_follows_the_mach_limit_then_the_viscous_limit() {
        let air = Air::at(20.0);
        let u = Units::choose(1.0, 8.0, &air, &Limits::default());
        assert!((u.u_lb - 0.08).abs() < 1e-12);
        assert!((u.dt - 1e-5).abs() < 1e-12);
        assert!((u.tau - (0.5 + 3.0 * 1.516e-5 * 1e-5 / 1e-6)).abs() < 1e-12);
        assert!((u.cell_reynolds() - 8.0 * 1e-3 / 1.516e-5).abs() < 1e-9);
        // Slow air: the step is capped so that tau stays at 1.
        let s = Units::choose(1.0, 0.001, &air, &Limits::default());
        assert!((s.tau - 1.0).abs() < 1e-12 && s.u_lb < 0.08);
        // 1 Pa round trip.
        assert!((u.pressure() - 1.204 * 100.0 * 100.0 / 3.0).abs() < 1e-9);
        assert!((Air::at(20.0).prandtl() - 0.7309).abs() < 2e-3);
        // Slow air in a long narrow passage: the step shrinks to keep the
        // density change from friction under 2 %.
        let lim = Limits { passage: 0.01, path: 0.06, ..Limits::default() };
        let v = Units::choose(1.0, 0.075, &air, &lim);
        assert!(v.u_lb < 0.04 && v.u_lb > 0.02, "{}", v.u_lb);
        let fast = Units::choose(1.0, 8.0, &air, &lim);
        assert!((fast.u_lb - 0.08).abs() < 1e-12);
    }
}
