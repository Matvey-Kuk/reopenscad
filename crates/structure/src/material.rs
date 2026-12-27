//! Materials, print settings and what they do to stiffness and strength.
//! Numbers are recommended defaults.

/// What a part is made of. Stiffness and strength in MPa, density in g/cm3.
/// Printed plastics are the same in every direction within a layer and
/// different across layers; metals are the same in every direction.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// False for metals: no layers, no infill, judged by von Mises against `s_xy`.
    pub printed: bool,
    /// Stiffness along the layers.
    pub e_xy: f64,
    /// Stiffness across the layers.
    pub e_z: f64,
    pub nu: f64,
    /// Shear stiffness between layers.
    pub g_z: f64,
    /// Strength along the layers (metals: yield).
    pub s_xy: f64,
    /// Strength pulling layers apart.
    pub s_z: f64,
    /// Shear strength between layers.
    pub s_sz: f64,
    pub density: f64,
    /// Metals: fatigue strength, MPa. `None` = not known: a cyclic load is then `unknown`.
    pub fatigue: Option<f64>,
    /// Rubber-like: results are only valid for small strains (see `STRAIN_WARN`, `STRAIN_LIMIT`).
    pub flexible: bool,
    /// Highest service temperature the numbers hold for, C.
    pub max_temp_c: f64,
}

/// Flexible materials: above this strain the result carries a warning.
pub const STRAIN_WARN: f64 = 0.05;
/// Flexible materials: above this strain the result is `unknown`.
pub const STRAIN_LIMIT: f64 = 0.10;

struct Row(&'static str, f64, f64, f64, f64, f64, Option<(f64, f64)>, f64, f64, bool);

/// name, E_xy, E_z, S_xy, S_z, nu, (G_xy, G_z) when the reference gives them, density, max temp, flexible
const PRINTED: &[Row] = &[
    Row("PLA", 2300.0, 2100.0, 35.0, 21.0, 0.35, None, 1.24, 45.0, false),
    Row("PETG", 1500.0, 1100.0, 34.0, 23.0, 0.38, None, 1.27, 55.0, false),
    Row("ABS", 2000.0, 1750.0, 30.0, 23.0, 0.35, None, 1.05, 80.0, false),
    Row("ASA", 2100.0, 1950.0, 32.0, 28.0, 0.35, None, 1.08, 80.0, false),
    Row("TPU95A", 33.0, 31.0, 3.0, 2.8, 0.45, Some((11.0, 10.0)), 1.20, 60.0, true),
    Row("TPU85A", 20.0, 20.0, 1.8, 1.8, 0.45, Some((7.0, 7.0)), 1.11, 60.0, true),
    Row("PA6", 400.0, 330.0, 32.0, 14.0, 0.42, None, 1.12, 70.0, false),
    Row("PA6-DRY", 2200.0, 1800.0, 49.0, 16.0, 0.39, None, 1.12, 70.0, false),
    Row("PA12", 1400.0, 1200.0, 43.0, 26.0, 0.40, None, 1.01, 65.0, false),
    Row("PA6-CF", 2500.0, 1050.0, 54.0, 25.0, 0.40, Some((900.0, 370.0)), 1.17, 120.0, false),
    Row("PA6-CF-DRY", 7400.0, 3700.0, 105.0, 54.0, 0.38, Some((2700.0, 1300.0)), 1.17, 120.0, false),
    Row("PA12-CF", 3100.0, 1600.0, 71.0, 26.0, 0.38, Some((1100.0, 580.0)), 1.06, 90.0, false),
    Row("PA12-CF-DRY", 3300.0, 1800.0, 77.0, 32.0, 0.38, Some((1200.0, 650.0)), 1.06, 90.0, false),
];

/// name, E, yield, nu, density, fatigue
const METALS: &[(&str, f64, f64, f64, f64, Option<f64>)] = &[
    ("AL6061-T6", 68900.0, 276.0, 0.33, 2.70, Some(96.5)),
    ("AL7075-T6", 71700.0, 503.0, 0.33, 2.81, Some(159.0)),
    ("ALSI10MG", 70000.0, 200.0, 0.33, 2.67, None),
];

/// One resin from a datasheet, in one post-cure state. Adding a resin is
/// adding a row to `RESINS`: nothing else in the crate names a resin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resin {
    /// The name to show and to look up, e.g. "Alpha Grey".
    pub name: &'static str,
    /// The post-cure the numbers are for.
    pub state: &'static str,
    /// Tensile modulus, MPa.
    pub e: f64,
    /// Ultimate tensile strength, MPa (the sheets give no yield point for these).
    pub s: f64,
    /// Elongation at break, percent.
    pub elongation: f64,
    /// Density, g/cm3, and whether it is of the cured part (true) or of the liquid resin.
    pub density: f64,
    pub density_cured: bool,
    /// Heat deflection temperature at 1.8 MPa, C: the numbers hold below it.
    pub hdt: f64,
    /// Datasheet revision and address.
    pub revision: &'static str,
    pub url: &'static str,
}

/// Poisson's ratio used for every resin. **An assumption**: no Formlabs sheet
/// gives one. 0.35 is the low end of what glassy photopolymers show (0.35 to
/// 0.42); the low end gives the larger movement where a part is confined.
pub const RESIN_NU: f64 = 0.35;
/// Sustained load on a resin: factor on strength, factor on stiffness.
/// **Estimates.** Stiffness: Formlabs' own 14-day creep graphs of five other
/// resins give an apparent modulus of 0.08 to 0.22 of the sheet value;
/// no creep data exists for
/// the Alpha resins. Strength: no creep-rupture data; the factor of the
/// printed plastics is used.
pub const RESIN_SUSTAINED: (f64, f64) = (0.4, 0.2);
/// Cyclic load on a resin: factor on strength. No fatigue data; the factor of the printed plastics.
pub const RESIN_CYCLIC: f64 = 0.2;
/// Below this elongation at break (percent) a resin is brittle and the
/// engine's yield criterion does not fit: `Material::builtin` still returns
/// it, and `Material::notes` says so. None of the built-in resins is.
pub const RESIN_BRITTLE: f64 = 5.0;

const fn alpha(name: &'static str, state: &'static str, e: f64, s: f64, elongation: f64, density: f64, hdt: f64, revision: &'static str, url: &'static str) -> Resin {
    Resin { name, state, e, s, elongation, density, density_cured: true, hdt, revision, url }
}

const DEFAULT_CURE: &str = "post-cured 1 min at room temperature in Form Cure, or 5 min in Form Studio Wash+Cure (the sheet's default)";
const MAX_CURE: &str = "post-cured 5 min at 60 C in Form Cure (the sheet's maximum)";

/// Formlabs Alpha resins (Form Studio 1), technical data sheets V1, printed at
/// 100 micron layers, ASTM D638 Type 1. Table values, not calibrated.
pub const RESINS: &[Resin] = &[
    // https://formlabs.com/materials/tds/alpha-grey-resin/ (V1, Sep 28 2026)
    alpha("Alpha Grey", DEFAULT_CURE, 2150.0, 43.0, 34.0, 1.22, 48.3, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-grey-resin/"),
    alpha("Alpha Grey Max Cure", MAX_CURE, 2430.0, 50.0, 29.0, 1.22, 50.6, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-grey-resin/"),
    // https://formlabs.com/materials/tds/alpha-white-resin/ (V1, Sep 28 2026)
    alpha("Alpha White", DEFAULT_CURE, 1690.0, 35.0, 26.0, 1.21, 44.3, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-white-resin/"),
    alpha("Alpha White Max Cure", MAX_CURE, 2190.0, 45.0, 23.0, 1.21, 48.3, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-white-resin/"),
    // https://formlabs.com/materials/tds/alpha-black-resin/ (V1, Sep 28 2026)
    alpha("Alpha Black", DEFAULT_CURE, 2020.0, 42.0, 36.0, 1.22, 48.1, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-black-resin/"),
    alpha("Alpha Black Max Cure", MAX_CURE, 2240.0, 46.0, 24.0, 1.22, 50.4, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-black-resin/"),
    // https://formlabs.com/materials/tds/alpha-clear-resin/ (V1, Sep 23 2026)
    alpha("Alpha Clear", DEFAULT_CURE, 1870.0, 38.0, 32.0, 1.22, 45.3, "V1, Sep 23 2026", "https://formlabs.com/materials/tds/alpha-clear-resin/"),
    alpha("Alpha Clear Max Cure", MAX_CURE, 2500.0, 52.0, 21.0, 1.22, 49.5, "V1, Sep 23 2026", "https://formlabs.com/materials/tds/alpha-clear-resin/"),
    // https://formlabs.com/materials/tds/alpha-model-resin/ (V1, Sep 28 2026)
    alpha("Alpha Model", DEFAULT_CURE, 1980.0, 40.0, 24.0, 1.21, 44.3, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-model-resin/"),
    alpha("Alpha Model Max Cure", MAX_CURE, 2200.0, 44.0, 18.0, 1.21, 45.6, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-model-resin/"),
    // https://formlabs.com/materials/tds/alpha-fast-resin/ (V1, Sep 28 2026)
    alpha("Alpha Fast", DEFAULT_CURE, 2230.0, 46.0, 34.0, 1.22, 50.2, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-fast-resin/"),
    alpha("Alpha Fast Max Cure", MAX_CURE, 2540.0, 54.0, 27.0, 1.22, 52.8, "V1, Sep 28 2026", "https://formlabs.com/materials/tds/alpha-fast-resin/"),
];

fn key(name: &str) -> String {
    name.chars().filter(|c| !c.is_whitespace() && *c != '_' && *c != '-').collect::<String>().to_uppercase()
}

impl Material {
    /// Names of the built-in resins, as they should be shown.
    pub fn resin_names() -> Vec<&'static str> {
        RESINS.iter().map(|r| r.name).collect()
    }

    /// The datasheet row of a built-in resin (case, spaces, `_` and `-` ignored).
    pub fn resin_row(name: &str) -> Option<&'static Resin> {
        let k = key(name);
        RESINS.iter().find(|r| key(r.name) == k)
    }

    /// A resin part: solid and the same in every direction. No walls, no
    /// infill, no weakness between layers: print settings do not apply, and
    /// a problem that gives them with a resin is refused (`BadInput`).
    /// Judged by von Mises stress against `s` (fits resins that stretch
    /// before breaking; see `RESIN_BRITTLE`). `max_temp_c`: the heat
    /// deflection temperature.
    ///
    /// A resin is told from a printed plastic by its numbers alone:
    /// `printed` with the same stiffness and strength along and across, and
    /// shear values that follow from them (`is_resin`).
    pub fn resin(name: &str, e: f64, s: f64, nu: f64, density: f64, max_temp_c: f64) -> Material {
        Material { name: name.to_string(), printed: true, e_xy: e, e_z: e, nu, g_z: e / (2.0 * (1.0 + nu)), s_xy: s, s_z: s, s_sz: s / 3f64.sqrt(), density, fatigue: None, flexible: false, max_temp_c }
    }

    /// True for what `Material::resin` builds: a plastic without layers.
    pub fn is_resin(&self) -> bool {
        self.printed && self.e_z == self.e_xy && self.s_z == self.s_xy && self.g_z == self.e_xy / (2.0 * (1.0 + self.nu)) && self.s_sz == self.s_xy / 3f64.sqrt()
    }

    /// Where a built-in resin's numbers come from, for printing:
    /// "Formlabs Alpha Grey technical data sheet V1, Sep 28 2026, https://...; post-cured ...".
    /// `None` for every other material.
    pub fn source(&self) -> Option<String> {
        let r = Material::resin_row(&self.name)?;
        Some(format!("Formlabs {} technical data sheet {}, {}; {}", r.name.trim_end_matches(" Max Cure"), r.revision, r.url, r.state))
    }

    /// What a reader must know about a built-in resin's numbers. Empty for other materials.
    pub fn notes(&self) -> Vec<String> {
        let Some(r) = Material::resin_row(&self.name) else { return Vec::new() };
        let mut v = vec![
            "table values from the datasheet, not calibrated; one typical value per property, no scatter".to_string(),
            format!("Poisson's ratio {RESIN_NU} is an assumption: the datasheet gives none"),
            format!("solid and the same in every direction; strength is the tensile strength {} MPa (no yield point on the sheet), elongation at break {} %", r.s, r.elongation),
            format!("sustained load: strength x {}, stiffness x {} (estimates: no creep data for this resin)", RESIN_SUSTAINED.0, RESIN_SUSTAINED.1),
            format!("cyclic load: strength x {RESIN_CYCLIC} (estimate: no fatigue data)"),
            format!("valid below {} C (heat deflection at 1.8 MPa); numbers are for a part {}", r.hdt, r.state),
        ];
        if !r.density_cured {
            v.push("density is of the liquid resin; the cured part is 0.04 to 0.11 g/cm3 denser".to_string());
        }
        if r.elongation < RESIN_BRITTLE {
            v.push("brittle: the yield criterion used here does not fit; treat the safety as an upper bound".to_string());
        }
        v
    }

    /// Names of the built-in materials. Nylons without `-DRY` are the
    /// conditioned (moist) state, which is what a part in a room is.
    /// Resins are listed by `resin_names`.
    pub fn names() -> Vec<&'static str> {
        PRINTED.iter().map(|r| r.0).chain(METALS.iter().map(|m| m.0)).collect()
    }

    /// A built-in material by name (case and spaces ignored). Every field of
    /// the result may be overwritten.
    pub fn builtin(name: &str) -> Option<Material> {
        let key: String = name.chars().filter(|c| !c.is_whitespace() && *c != '_').collect::<String>().to_uppercase();
        if let Some(r) = PRINTED.iter().find(|r| r.0 == key) {
            let g_z = match r.6 {
                Some((_, gz)) => gz,
                None => 0.85 * r.1 / (2.0 * (1.0 + r.5)),
            };
            return Some(Material {
                name: r.0.to_string(),
                printed: true,
                e_xy: r.1,
                e_z: r.2,
                nu: r.5,
                g_z,
                s_xy: r.3,
                s_z: r.4,
                s_sz: 0.6 * r.4,
                density: r.7,
                fatigue: None,
                flexible: r.9,
                max_temp_c: r.8,
            });
        }
        if let Some(m) = METALS.iter().find(|m| m.0 == key) {
            return Some(Material::metal(m.0, m.1, m.2, m.3, m.4, m.5));
        }
        Material::resin_row(name).map(|r| Material::resin(r.name, r.e, r.s, RESIN_NU, r.density, r.hdt))
    }

    /// A printed plastic from its datasheet stiffness `e` and strength `s`
    /// (MPa, along the layers). Across the layers: stiffness 0.8 e and
    /// strength 0.5 s (0.4 e, 0.3 s when `fibre` filled).
    pub fn printed(name: &str, e: f64, s: f64, nu: f64, density: f64, fibre: bool) -> Material {
        let (ke, ks) = if fibre { (0.4, 0.3) } else { (0.8, 0.5) };
        let e_z = ke * e;
        let g_z = if fibre { e_z / (2.0 * (1.0 + nu)) } else { 0.85 * e / (2.0 * (1.0 + nu)) };
        Material {
            name: name.to_string(),
            printed: true,
            e_xy: e,
            e_z,
            nu,
            g_z,
            s_xy: s,
            s_z: ks * s,
            s_sz: 0.6 * ks * s,
            density,
            fatigue: None,
            flexible: false,
            max_temp_c: f64::INFINITY,
        }
    }

    /// A metal: stiffness, yield strength (MPa), density (g/cm3) and, if
    /// known, fatigue strength (MPa).
    pub fn metal(name: &str, e: f64, yield_strength: f64, nu: f64, density: f64, fatigue: Option<f64>) -> Material {
        Material {
            name: name.to_string(),
            printed: false,
            e_xy: e,
            e_z: e,
            nu,
            g_z: e / (2.0 * (1.0 + nu)),
            s_xy: yield_strength,
            s_z: yield_strength,
            s_sz: yield_strength / 3f64.sqrt(),
            density,
            fatigue,
            flexible: false,
            max_temp_c: 100.0,
        }
    }

    /// Why the numbers cannot be used, if they cannot.
    pub fn problem(&self) -> Option<String> {
        let pos = [("e_xy", self.e_xy), ("e_z", self.e_z), ("g_z", self.g_z), ("s_xy", self.s_xy), ("s_z", self.s_z), ("s_sz", self.s_sz), ("density", self.density)];
        for (n, v) in pos {
            if !(v > 0.0) || !v.is_finite() {
                return Some(format!("material \"{}\": {n} must be a positive number, got {v}", self.name));
            }
        }
        if !(self.nu > -1.0 && self.nu < 0.5) {
            return Some(format!("material \"{}\": nu must be between -1 and 0.5, got {}", self.name, self.nu));
        }
        // The stiffness matrix must be positive: 1 - nu - 2 nu^2 E_z / E_xy > 0.
        if 1.0 - self.nu - 2.0 * self.nu * self.nu * self.e_z / self.e_xy <= 0.0 {
            return Some(format!("material \"{}\": e_xy, e_z and nu do not describe a stable solid", self.name));
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pattern {
    Gyroid,
    Cubic,
    /// Any other pattern: the infill law was fitted to gyroid and cubic, and
    /// the result says so.
    Other,
}

/// How a part is printed. Sizes in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
    /// Solid lines around every layer.
    pub walls: u32,
    /// Infill, percent of solid (15 to 100; below 15 the result carries a warning).
    pub infill: f64,
    pub line_width: f64,
    pub layer_height: f64,
    /// Solid layers on faces that look up / down in the print. `None`: enough for 0.8 mm.
    pub top_layers: Option<u32>,
    pub bottom_layers: Option<u32>,
    pub pattern: Pattern,
}

impl Print {
    /// Walls and infill as given; line 0.42 mm, layer 0.2 mm, top and bottom 0.8 mm, gyroid.
    pub fn new(walls: u32, infill: f64) -> Print {
        Print { walls, infill, line_width: 0.42, layer_height: 0.2, top_layers: None, bottom_layers: None, pattern: Pattern::Gyroid }
    }
    /// Shell thickness on side walls, mm.
    pub fn wall(&self) -> f64 {
        self.walls as f64 * self.line_width
    }
    pub fn top(&self) -> f64 {
        self.layer_height * self.top_layers.unwrap_or((0.8 / self.layer_height - 1e-9).ceil() as u32) as f64
    }
    pub fn bottom(&self) -> f64 {
        self.layer_height * self.bottom_layers.unwrap_or((0.8 / self.layer_height - 1e-9).ceil() as u32) as f64
    }
    /// Factors on (strength along layers, strength between layers) for layers
    /// thicker than 0.2 mm. Stiffness does not change.
    pub fn layer_knockdown(&self) -> (f64, f64) {
        let d = (self.layer_height - 0.2).max(0.0);
        ((1.0 - 0.5 * d).max(0.05), (1.0 - 2.0 * d).max(0.05))
    }
    /// Infill as a share of solid, 0 to 1.
    pub fn share(&self) -> f64 {
        (self.infill / 100.0).clamp(0.0, 1.0)
    }
}

/// How long the load acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Duration {
    /// Seconds to minutes.
    Short,
    /// Days to years: plastics creep.
    Sustained,
    /// Applied and removed many times.
    Cyclic,
}

impl Duration {
    pub fn name(self) -> &'static str {
        match self {
            Duration::Short => "short",
            Duration::Sustained => "sustained",
            Duration::Cyclic => "cyclic",
        }
    }
    /// (factor on strength, factor on stiffness), or `None` when the material
    /// has no number for this kind of load.
    pub fn factors(self, m: &Material) -> Option<(f64, f64)> {
        if m.is_resin() {
            return Some(match self {
                Duration::Short => (1.0, 1.0),
                Duration::Sustained => RESIN_SUSTAINED,
                Duration::Cyclic => (RESIN_CYCLIC, 1.0),
            });
        }
        Some(match (self, m.printed) {
            (Duration::Short, _) => (1.0, 1.0),
            (Duration::Sustained, true) => (0.4, 0.5),
            (Duration::Cyclic, true) => (0.2, 1.0),
            (Duration::Sustained, false) => (1.0, 1.0),
            (Duration::Cyclic, false) => ((2.0 * m.fatigue? / m.s_xy).min(1.0), 1.0),
        })
    }
}
