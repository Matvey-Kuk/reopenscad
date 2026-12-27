//! `material(...)`: what a part is made of, for the structural checks. The table holds the
//! recommended defaults, one value per property.

use crate::diag::{did_you_mean, ErrorKind, Result};
use crate::eval::Interp;
use crate::funcs::{BFn, A, F};
use crate::sym::Sym;
use crate::value::{fmt_num, Record, Value};
use std::sync::Arc;

/// Standard gravity, m/s2: `weight_of()` and `gravity()` use the same number.
pub const GRAVITY: f64 = 9.80665;

/// One built-in material. Stiffness and strength in MPa, density g/cm3, conduction W/(m K).
pub struct Row {
    pub name: &'static str,
    /// `dry=true` picks this row instead (nylon is wet unless told otherwise).
    pub dry: bool,
    pub metal: bool,
    /// Cast by light: solid, no layers, no print settings.
    pub resin: bool,
    pub flexible: bool,
    pub e: f64,
    pub e_z: f64,
    pub nu: f64,
    /// Shear stiffness between layers when the reference gives one.
    pub g_z: Option<f64>,
    pub s: f64,
    pub s_z: f64,
    pub density: f64,
    pub k: Option<f64>,
    pub max_temp: Option<f64>,
    /// Endurance limit, MPa (metals).
    pub fatigue: Option<f64>,
    /// What data sheets span: E along / across, S along / across.
    pub e_range: &'static str,
    pub s_range: &'static str,
    /// Which of the numbers are estimates rather than measured on printed bars.
    pub note: &'static str,
}

const fn plastic(name: &'static str, dry: bool, v: [f64; 5], density: f64, k: f64, max_temp: f64, e_range: &'static str, s_range: &'static str, note: &'static str) -> Row {
    Row { name, dry, metal: false, resin: false, flexible: false, e: v[0], e_z: v[1], nu: v[4], g_z: None, s: v[2], s_z: v[3], density, k: Some(k), max_temp: Some(max_temp), fatigue: None, e_range, s_range, note }
}

const fn metal(name: &'static str, e: f64, s: f64, density: f64, k: Option<f64>, fatigue: Option<f64>, note: &'static str) -> Row {
    Row { name, dry: false, metal: true, resin: false, flexible: false, e, e_z: e, nu: 0.33, g_z: None, s, s_z: s, density, k, max_temp: Some(100.0), fatigue, e_range: "", s_range: "", note }
}

/// Formlabs data sheets V1; nu is assumed.
const fn resin(name: &'static str, e: f64, s: f64, density: f64, max_temp: f64, cure: &'static str) -> Row {
    Row { name, dry: false, metal: false, resin: true, flexible: false, e, e_z: e, nu: 0.35, g_z: None, s, s_z: s, density, k: None, max_temp: Some(max_temp), fatigue: None, e_range: "", s_range: "", note: cure }
}

pub static TABLE: &[Row] = &[
    plastic("PLA", false, [2300.0, 2100.0, 35.0, 21.0, 0.35], 1.24, 0.18, 45.0, "2308-3427 / 2131-3065", "35-52 / 21-41", "[M]"),
    plastic("PETG", false, [1500.0, 1100.0, 34.0, 23.0, 0.38], 1.27, 0.20, 55.0, "1460-2117 / 1120-1899", "34-51 / 23-43", "[M] nu [T]"),
    plastic("ABS", false, [2000.0, 1750.0, 30.0, 23.0, 0.35], 1.05, 0.17, 80.0, "1950-2470 / 1780-2300", "31-33 / 23-30", "[M] nu [T]; heated chamber"),
    plastic("ASA", false, [2100.0, 1950.0, 32.0, 28.0, 0.35], 1.08, 0.16, 80.0, "1620-2379 / 1850-2050", "27-44 / 28-35", "[M] nu [E]; heated chamber"),
    Row { flexible: true, g_z: Some(10.0), ..plastic("TPU95A", false, [33.0, 31.0, 3.0, 2.8, 0.45], 1.20, 0.20, 60.0, "34-48 / 47", "stress at 10 % strain", "E [M], rest [E]") },
    Row { flexible: true, g_z: Some(7.0), ..plastic("TPU85A", false, [20.0, 20.0, 1.8, 1.8, 0.45], 1.11, 0.20, 60.0, "20 / 27", "stress at 10 % strain", "E [M], rest [E]") },
    plastic("PA6", false, [400.0, 330.0, 32.0, 14.0, 0.42], 1.12, 0.33, 70.0, "395-724 / 334-660", "32-34 / 14-18", "wet; [M] nu [E]"),
    plastic("PA6", true, [2200.0, 1800.0, 49.0, 16.0, 0.39], 1.12, 0.33, 70.0, "2232-2703 / 1817-2209", "49-78 / 16-46", "dry; [M] nu [E]"),
    plastic("PA12", false, [1400.0, 1200.0, 43.0, 26.0, 0.40], 1.01, 0.19, 65.0, "1440-1510 / 1250", "43-49 / 42", "[M] S_z, nu [E]"),
    Row { g_z: Some(370.0), ..plastic("PA6-CF", false, [2500.0, 1050.0, 54.0, 25.0, 0.40], 1.17, 0.33, 120.0, "2508-5666 / 1056-4714", "55-82 / 26-64", "wet; [M] nu, G_z [E]") },
    Row { g_z: Some(1300.0), ..plastic("PA6-CF", true, [7400.0, 3700.0, 105.0, 54.0, 0.38], 1.17, 0.33, 120.0, "7453-8637 / 3760-4354", "105-109 / 54-68", "dry; [M] nu, G_z [E]") },
    Row { g_z: Some(580.0), ..plastic("PA12-CF", false, [3100.0, 1600.0, 71.0, 26.0, 0.38], 1.06, 0.58, 90.0, "3132 / 1622", "72 / 42", "wet; [M] S_z, nu, G_z [E]") },
    Row { g_z: Some(650.0), ..plastic("PA12-CF", true, [3300.0, 1800.0, 77.0, 32.0, 0.38], 1.06, 0.58, 90.0, "3311-9460 / 1807-3000", "77-92 / 33-52", "dry; [M] nu, G_z [E]") },
    metal("AL6061-T6", 68900.0, 276.0, 2.70, Some(167.0), Some(96.5), "[M] yield"),
    metal("AL7075-T6", 71700.0, 503.0, 2.81, Some(130.0), Some(159.0), "[M] yield"),
    metal("ALSI10MG", 70000.0, 200.0, 2.67, None, None, "laser melted; S [M], rest [E]; no fatigue number"),
    resin("Alpha Grey", 2150.0, 43.0, 1.22, 48.3, "default cure"),
    resin("Alpha Grey Max Cure", 2430.0, 50.0, 1.22, 50.6, "5 min at 60 C"),
    resin("Alpha White", 1690.0, 35.0, 1.21, 44.3, "default cure"),
    resin("Alpha White Max Cure", 2190.0, 45.0, 1.21, 48.3, "5 min at 60 C"),
    resin("Alpha Black", 2020.0, 42.0, 1.22, 48.1, "default cure"),
    resin("Alpha Black Max Cure", 2240.0, 46.0, 1.22, 50.4, "5 min at 60 C"),
    resin("Alpha Clear", 1870.0, 38.0, 1.22, 45.3, "default cure"),
    resin("Alpha Clear Max Cure", 2500.0, 52.0, 1.22, 49.5, "5 min at 60 C"),
    resin("Alpha Model", 1980.0, 40.0, 1.21, 44.3, "default cure"),
    resin("Alpha Model Max Cure", 2200.0, 44.0, 1.21, 45.6, "5 min at 60 C"),
    resin("Alpha Fast", 2230.0, 46.0, 1.22, 50.2, "default cure"),
    resin("Alpha Fast Max Cure", 2540.0, 54.0, 1.22, 52.8, "5 min at 60 C"),
];

pub const PATTERNS: &[&str] = &["gyroid", "cubic", "grid", "lines", "honeycomb"];

/// How a part is printed, as given to `material()`.
#[derive(Clone, Debug, PartialEq)]
pub struct PrintSettings {
    /// Percent.
    pub infill: f64,
    /// Perimeter lines.
    pub walls: u32,
    /// Layer height and line width, mm.
    pub layer: f64,
    pub line: f64,
    /// Solid layers; `None` is enough for 0.8 mm.
    pub top: Option<u32>,
    pub bottom: Option<u32>,
    pub pattern: String,
}

/// What a part is made of, with every number in effect.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    pub dry: bool,
    /// True for a name of the table.
    pub builtin: bool,
    /// Same in every direction, no creep factors, judged against yield.
    pub metal: bool,
    /// Rubber-like: only small strains can be answered.
    pub flexible: bool,
    pub e: f64,
    pub e_z: f64,
    pub nu: f64,
    pub g_z: f64,
    pub s: f64,
    pub s_z: f64,
    pub s_sz: f64,
    pub density: f64,
    pub k: Option<f64>,
    pub max_temp: Option<f64>,
    /// Endurance limit / yield.
    pub fatigue: Option<f64>,
    /// `None` for metals, and for a new material that is solid (no layers given).
    pub print: Option<PrintSettings>,
    /// Print settings that must be given and are not: the strength is then unknown.
    pub missing: Vec<&'static str>,
    /// The numbers given by the design instead of the table.
    pub overridden: Vec<String>,
}

const PARAMS: &[&str] = &[
    "name", "infill?", "walls?", "layer?", "line?", "top?", "bottom?", "pattern?", "dry?", "fibre?", "E?", "E_z?", "nu?", "G_z?", "S?", "S_z?", "S_sz?", "density?", "k?", "max_temp?", "fatigue?",
];
/// The numbers of a material, in the order of `PARAMS`.
const NUMBERS: [&str; 11] = ["E", "E_z", "nu", "G_z", "S", "S_z", "S_sz", "density", "k", "max_temp", "fatigue"];

fn at(name: &str) -> usize {
    PARAMS.iter().position(|p| p.trim_end_matches('?') == name).unwrap()
}

fn names() -> Vec<&'static str> {
    TABLE.iter().filter(|r| !r.dry && !r.name.ends_with("Max Cure")).map(|r| r.name).collect()
}

fn f_material(_: &mut Interp, a: &mut A) -> Result<Value> {
    let name = a.str(0)?.trim().to_string();
    let bad = |m: String| a.err(ErrorKind::Arguments, m);
    let num = |key: &str| -> Result<Option<f64>> {
        let i = at(key);
        if !a.has(i) {
            return Ok(None);
        }
        let v = a.num(i)?;
        if !(v.is_finite() && (v > 0.0 || key == "infill")) {
            return Err(a.ty(format!("`{key}` must be a number above 0, got {}", fmt_num(v))));
        }
        Ok(Some(v))
    };
    let count = |key: &str| -> Result<Option<u32>> {
        let i = at(key);
        if !a.has(i) {
            return Ok(None);
        }
        let v = a.num(i)?;
        if !(v >= 0.0 && v.fract() == 0.0 && v < 1e6) {
            return Err(a.ty(format!("`{key}` must be a whole number of {}, got {}", if key == "walls" { "perimeter lines" } else { "layers" }, fmt_num(v))));
        }
        Ok(Some(v as u32))
    };
    let dry = a.bool_or(at("dry"), false)?;
    let fibre = a.bool_or(at("fibre"), false)?;
    let mut given: Vec<(&str, f64)> = Vec::new();
    for k in NUMBERS {
        if let Some(v) = num(k)? {
            given.push((k, v));
        }
    }
    let get = |k: &str| given.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    let upper = name.to_uppercase();
    let plain = |n: &str| n.chars().filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_')).collect::<String>().to_uppercase();
    let known: Vec<&Row> = TABLE.iter().filter(|r| r.name == upper || r.resin && plain(r.name) == plain(&name)).collect();
    let row = if known.is_empty() {
        None
    } else {
        match known.iter().find(|r| r.dry == dry) {
            Some(r) => Some(*r),
            None => {
                let which: Vec<&str> = TABLE.iter().filter(|r| r.dry).map(|r| r.name).collect();
                return Err(bad(format!("there are no dry numbers for \"{upper}\"; `dry=true` works for {}. Give your own E, S, ... instead", which.join(", "))));
            }
        }
    };
    let printing = ["infill", "walls", "layer", "line", "top", "bottom", "pattern"].into_iter().find(|k| a.has(at(k)));
    let mut m = match row {
        Some(r) => {
            if fibre {
                return Err(bad("`fibre=true` picks the rules for a new material; the table already has both directions for this one".into()));
            }
            // the same in every direction
            let even = r.metal || r.resin;
            let e = get("E").unwrap_or(r.e);
            let s = get("S").unwrap_or(r.s);
            // a table value across the layers is never better than what the design says along them
            let e_z = get("E_z").unwrap_or(if even { e } else { r.e_z.min(e) });
            let s_z = get("S_z").unwrap_or(if even { s } else { r.s_z.min(s) });
            let nu = get("nu").unwrap_or(r.nu);
            Material {
                name: r.name.to_string(),
                dry: r.dry,
                builtin: true,
                metal: r.metal,
                flexible: r.flexible,
                e,
                e_z,
                nu,
                // the table's own shear stiffness stays unless the design gives one. A design
                // that is softer than the table is softer in shear too; one that is stiffer
                // says nothing about the shear between its layers
                g_z: get("G_z").or(r.g_z.map(|g| g * (e / r.e).min(e_z / r.e_z).min(1.0))).unwrap_or(if even { e / (2.0 * (1.0 + nu)) } else { 0.85 * e / (2.0 * (1.0 + nu)) }),
                s,
                s_z,
                s_sz: get("S_sz").unwrap_or(if even { s / 3f64.sqrt() } else { 0.6 * s_z }),
                density: get("density").unwrap_or(r.density),
                k: get("k").or(r.k),
                max_temp: get("max_temp").or(r.max_temp),
                fatigue: get("fatigue").or(r.fatigue.map(|f| f / r.s)),
                print: None,
                missing: Vec::new(),
                overridden: given.iter().map(|(k, _)| k.to_string()).collect(),
            }
        }
        None => {
            let need = ["E", "nu", "S", "density"];
            let lacking: Vec<&str> = need.into_iter().filter(|k| get(k).is_none()).collect();
            if lacking.len() == need.len() {
                let list = names();
                return Err(bad(format!(
                    "unknown material \"{name}\"{}; built in: {}. A new material needs its numbers: material(\"{name}\", E=2200, nu=0.38, S=45, density=1.15)",
                    did_you_mean(&upper, list.iter().copied()),
                    list.join(", ")
                )));
            }
            if !lacking.is_empty() {
                return Err(bad(format!("\"{name}\" is not in the table, so it needs E (MPa), nu, S (MPa) and density (g/cm3); missing: {}", lacking.join(", "))));
            }
            if dry {
                return Err(bad("`dry=true` picks the dry numbers of a built-in nylon; a new material already has its own".into()));
            }
            let (e, nu, s) = (get("E").unwrap(), get("nu").unwrap(), get("S").unwrap());
            let is_metal = get("fatigue").is_some();
            // layers matter only when something says the part has them
            let layered = !is_metal && (printing.is_some() || fibre || ["E_z", "S_z", "G_z", "S_sz"].iter().any(|k| get(k).is_some()));
            let (ke, ks) = if !layered { (1.0, 1.0) } else if fibre { (0.4, 0.3) } else { (0.8, 0.5) };
            let e_z = get("E_z").unwrap_or(ke * e);
            let s_z = get("S_z").unwrap_or(ks * s);
            let iso = e / (2.0 * (1.0 + nu));
            Material {
                name: name.clone(),
                dry: false,
                builtin: false,
                metal: is_metal,
                flexible: false,
                e,
                e_z,
                nu,
                g_z: get("G_z").unwrap_or(if !layered { iso } else if fibre { e_z / (2.0 * (1.0 + nu)) } else { 0.85 * iso }),
                s,
                s_z,
                s_sz: get("S_sz").unwrap_or(if is_metal { s / 3f64.sqrt() } else { 0.6 * s_z }),
                density: get("density").unwrap(),
                k: get("k"),
                max_temp: get("max_temp"),
                fatigue: get("fatigue"),
                print: None,
                missing: Vec::new(),
                overridden: given.iter().map(|(k, _)| k.to_string()).collect(),
            }
        }
    };
    if name.is_empty() {
        return Err(bad("a material needs a name".into()));
    }
    if m.nu >= 0.5 {
        return Err(a.ty(format!("`nu` must be below 0.5, got {}", fmt_num(m.nu))));
    }
    if m.fatigue.map_or(false, |f| f > 1.0) {
        return Err(a.ty(format!("`fatigue` is the endurance limit as a share of the yield strength, 0 to 1 (0.35 for 6061), got {}", fmt_num(m.fatigue.unwrap()))));
    }
    // the stiffness must describe a solid that resists every deformation
    if 1.0 - m.nu - 2.0 * m.nu * m.nu * m.e_z / m.e <= 0.0 {
        return Err(a.ty(format!("E = {}, E_z = {} and nu = {} together do not describe a solid that can exist; lower nu or E_z", fmt_num(m.e), fmt_num(m.e_z), fmt_num(m.nu))));
    }
    if m.metal {
        if let Some(k) = printing {
            return Err(bad(format!("\"{}\" is not printed in layers of plastic; leave out `{k}=`", m.name)));
        }
        if let Some((k, _)) = given.iter().find(|(k, _)| matches!(*k, "E_z" | "S_z" | "G_z" | "S_sz")) {
            return Err(bad(format!("a metal is the same in every direction; leave out `{k}=`")));
        }
    } else if row.is_some_and(|r| r.resin) {
        if let Some(k) = printing {
            return Err(bad(format!("\"{}\" is a resin: its parts are solid and have no layers; leave out `{k}=`", m.name)));
        }
        if let Some((k, _)) = given.iter().find(|(k, _)| matches!(*k, "E_z" | "S_z" | "G_z" | "S_sz" | "fatigue")) {
            return Err(bad(format!("a resin is the same in every direction and has no endurance limit; leave out `{k}=`")));
        }
    } else if m.builtin || printing.is_some() || fibre || given.iter().any(|(k, _)| matches!(*k, "E_z" | "S_z" | "G_z" | "S_sz")) {
        if get("fatigue").is_some() {
            return Err(bad("`fatigue=` is for metals; a printed plastic under a cyclic load is judged at 0.2 of its strength".into()));
        }
        let infill = num("infill")?;
        if let Some(i) = infill {
            if !(0.0..=100.0).contains(&i) || (i > 0.0 && i <= 1.0) {
                let hint = if i > 0.0 && i <= 1.0 { format!("; write infill={} for {} %", fmt_num(i * 100.0), fmt_num(i * 100.0)) } else { String::new() };
                return Err(a.ty(format!("`infill` is a percentage from 0 to 100, written as 40, not 0.4 (nothing between 0 and 1 is taken); got {}{hint}", fmt_num(i))));
            }
        }
        let walls = count("walls")?;
        if infill == Some(0.0) && walls == Some(0) {
            return Err(bad("infill=0 and walls=0 leave nothing to carry a load".into()));
        }
        let pattern = if a.has(at("pattern")) { a.str(at("pattern"))?.to_string() } else { "gyroid".to_string() };
        if !PATTERNS.contains(&pattern.as_str()) {
            return Err(bad(format!("`pattern` must be one of {}, got \"{pattern}\"{}", PATTERNS.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(", "), did_you_mean(&pattern, PATTERNS.iter().copied()))));
        }
        let (layer, line) = (num("layer")?.unwrap_or(0.2), num("line")?.unwrap_or(0.42));
        if layer > line {
            return Err(a.ty(format!("`layer` is the layer height and cannot be more than the line width {}, got {}", fmt_num(line), fmt_num(layer))));
        }
        if infill.is_none() {
            m.missing.push("infill");
        }
        if walls.is_none() {
            m.missing.push("walls");
        }
        m.print = Some(PrintSettings { infill: infill.unwrap_or(0.0), walls: walls.unwrap_or(0), layer, line, top: count("top")?, bottom: count("bottom")?, pattern });
    }
    Ok(m.to_value())
}

impl Material {
    /// `PETG, 40 % infill, 3 walls`
    pub fn summary(&self) -> String {
        let mut t = self.name.clone();
        if self.dry {
            t.push_str(" (dry)");
        }
        match &self.print {
            Some(p) if self.missing.is_empty() => t.push_str(&format!(", {} % infill, {} wall{}, {} mm layers", fmt_num(p.infill), p.walls, if p.walls == 1 { "" } else { "s" }, fmt_num(p.layer))),
            Some(_) => t.push_str(&format!(", no {}", self.missing.iter().map(|k| format!("{k}=")).collect::<Vec<_>>().join(" / "))),
            None => t.push_str(", solid"),
        }
        t
    }

    /// Name, value and unit of every number in effect.
    pub fn numbers(&self) -> Vec<(&'static str, f64, &'static str)> {
        let mut v = vec![("E", self.e, "MPa")];
        if self.print.is_some() {
            v.push(("E_z", self.e_z, "MPa"));
            v.push(("G_z", self.g_z, "MPa"));
        }
        v.push(("nu", self.nu, ""));
        v.push(("S", self.s, "MPa"));
        if self.print.is_some() {
            v.push(("S_z", self.s_z, "MPa"));
            v.push(("S_sz", self.s_sz, "MPa"));
        }
        v.push(("density", self.density, "g/cm3"));
        for (n, x, u) in [("k", self.k, "W/(m K)"), ("max_temp", self.max_temp, "C"), ("fatigue", self.fatigue, "of yield")] {
            if let Some(x) = x {
                v.push((n, x, u));
            }
        }
        v
    }

    fn to_value(&self) -> Value {
        let opt = |v: Option<f64>| v.map_or(Value::Undef, Value::Num);
        let mut f: Vec<(&str, Value)> = vec![
            ("name", Value::str(&self.name)),
            ("E", Value::Num(self.e)),
            ("S", Value::Num(self.s)),
            ("E_z", Value::Num(self.e_z)),
            ("S_z", Value::Num(self.s_z)),
            ("S_sz", Value::Num(self.s_sz)),
            ("G_z", Value::Num(self.g_z)),
            ("nu", Value::Num(self.nu)),
            ("density", Value::Num(self.density)),
            ("k", opt(self.k)),
            ("max_temp", opt(self.max_temp)),
            ("fatigue", opt(self.fatigue)),
        ];
        if let Some(p) = &self.print {
            f.extend([
                ("infill", if self.missing.contains(&"infill") { Value::Undef } else { Value::Num(p.infill) }),
                ("walls", if self.missing.contains(&"walls") { Value::Undef } else { Value::Num(p.walls as f64) }),
                ("layer", Value::Num(p.layer)),
                ("line", Value::Num(p.line)),
                ("top", opt(p.top.map(|x| x as f64))),
                ("bottom", opt(p.bottom.map(|x| x as f64))),
                ("pattern", Value::str(&p.pattern)),
            ]);
        }
        f.extend([
            ("dry", Value::Bool(self.dry)),
            ("_builtin", Value::Bool(self.builtin)),
            ("_metal", Value::Bool(self.metal)),
            ("_flexible", Value::Bool(self.flexible)),
            ("_overridden", Value::list(self.overridden.iter().map(|s| Value::str(s)).collect())),
        ]);
        Value::Record(Arc::new(Record { fields: f.into_iter().map(|(n, v)| (Sym::new(n), v)).collect(), label: Some(Arc::from(format!("material({})", self.summary()))), params: 0 }))
    }

    /// The material a `material(...)` record stands for; `None` for any other value.
    pub fn from_value(v: &Value) -> Option<Material> {
        let r = v.as_record()?;
        if !r.label.as_deref()?.starts_with("material(") {
            return None;
        }
        let num = |k: &str| r.get_str(k).and_then(|v| v.as_num());
        let flag = |k: &str| r.get_str(k).and_then(|v| v.as_bool());
        let print = match num("layer") {
            Some(layer) => Some(PrintSettings {
                infill: num("infill").unwrap_or(0.0),
                walls: num("walls").unwrap_or(0.0) as u32,
                layer,
                line: num("line")?,
                top: num("top").map(|x| x as u32),
                bottom: num("bottom").map(|x| x as u32),
                pattern: r.get_str("pattern")?.as_str()?.to_string(),
            }),
            None => None,
        };
        let missing = if print.is_some() { ["infill", "walls"].into_iter().filter(|k| num(k).is_none()).collect() } else { Vec::new() };
        Some(Material {
            name: r.get_str("name")?.as_str()?.to_string(),
            dry: flag("dry")?,
            builtin: flag("_builtin")?,
            metal: flag("_metal")?,
            flexible: flag("_flexible")?,
            e: num("E")?,
            e_z: num("E_z")?,
            nu: num("nu")?,
            g_z: num("G_z")?,
            s: num("S")?,
            s_z: num("S_z")?,
            s_sz: num("S_sz")?,
            density: num("density")?,
            k: num("k"),
            max_temp: num("max_temp"),
            fatigue: num("fatigue"),
            print,
            missing,
            overridden: r.get_str("_overridden")?.elements()?.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).collect(),
        })
    }
}

/// The table as `guide materials` prints it.
pub fn material_table() -> String {
    let mut t = String::new();
    t.push_str("  name                  E / E_z       S / S_z    nu    density  max C  data sheets: E along / across    S along / across   source\n");
    for r in TABLE {
        let name = if r.dry { format!("{} dry", r.name) } else { r.name.to_string() };
        let (e, s) = if r.metal { (fmt_num(r.e), format!("{} yield", fmt_num(r.s))) } else if r.resin { (fmt_num(r.e), fmt_num(r.s)) } else { (format!("{} / {}", fmt_num(r.e), fmt_num(r.e_z)), format!("{} / {}", fmt_num(r.s), fmt_num(r.s_z))) };
        let max = r.max_temp.map_or(String::new(), fmt_num);
        t.push_str(format!("  {name:<20}  {e:<12}  {s:<9}  {:<4}  {:<7}  {max:<5}  {:<29}  {:<17}  {}", fmt_num(r.nu), fmt_num(r.density), if r.metal || r.resin { "-" } else { r.e_range }, if r.metal || r.resin { "-" } else { r.s_range }, r.note).trim_end());
        t.push('\n');
    }
    t
}

fn f_weight_of(_: &mut Interp, a: &mut A) -> Result<Value> {
    let kg = a.num(0)?;
    if !(kg >= 0.0 && kg.is_finite()) {
        return Err(a.ty(format!("`kg` must be a mass of 0 kg or more, got {}", fmt_num(kg))));
    }
    Ok(Value::Num(kg * GRAVITY))
}

const fn b(name: &'static str, params: &'static [&'static str], f: F) -> BFn {
    BFn { name, params, f, sees_unknown: false, fast: None }
}

pub(crate) static FUNCS: &[BFn] = &[b("material", PARAMS, f_material), b("weight_of", &["kg"], f_weight_of)];
