//! Functions that need finished geometry, scans or fonts. The language only declares them and
//! checks their arguments; a host supplies the answers. Without a host every answer is "unknown".

use crate::diag::Span;
use crate::ir::Args;
use crate::table::{Def, Ty, P};
use crate::value::Value;
use std::collections::HashMap;
use std::sync::OnceLock;

/// Where a host function may be called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Avail {
    /// Anywhere: the answer does not depend on built geometry (scans, fonts).
    Anywhere,
    /// Only in checks, measurement files and on the command line.
    CheckOnly,
}

#[derive(Clone, Copy, Debug)]
pub struct HostFn {
    pub name: &'static str,
    pub params: &'static [P],
    pub avail: Avail,
    /// Index of a parameter that takes a scan, a list of points, or (in checks and measurement
    /// files only) a part name.
    pub target: Option<usize>,
}

const fn p(name: &'static str, ty: Ty, def: Def) -> P {
    P { name, ty, def }
}
use Def::*;
use Ty::*;

const fn check(name: &'static str, params: &'static [P]) -> HostFn {
    HostFn { name, params, avail: Avail::CheckOnly, target: None }
}
const fn query(name: &'static str, params: &'static [P]) -> HostFn {
    HostFn { name, params, avail: Avail::Anywhere, target: Some(0) }
}

/// `in=` is a box `[[x0, y0], [x1, y1]]` or `[[x0, y0, z0], [x1, y1, z1]]`.
pub static HOST_FUNCTIONS: &[HostFn] = &[
    // ---- checks ----
    check("gap", &[p("a", Str, Req), p("b", Str, Req), p("move", Vec3, Opt), p("rotate", Vec3, Opt), p("about", Any, Opt)]),
    check("overlap", &[p("a", Str, Req), p("b", Str, Req)]),
    // how many pairs of parts share volume, in every state or in the one state= names
    check("overlaps", &[p("parts", Any, Opt), p("except", Any, Opt)]),
    check("travel", &[p("part", Str, Req), p("path", Any, Opt), p("turn", Num, Opt), p("around", Frame, Opt), p("angle", Num, Opt), p("about", Any, Opt)]),
    check("thickness", &[p("part", Str, Req), p("spacing", Pos, Opt)]),
    check("overhang", &[p("part", Str, Req), p("angle", Num, Opt)]),
    // every overhanging region, worst first: records {area, angle, position}
    check("overhangs", &[p("part", Str, Req), p("angle", Num, Opt)]),
    // the separate pieces of a part, largest first: records {volume, bounds, triangles}
    check("bodies", &[p("part", Str, Req)]),
    check("edges", &[p("part", Str, Req), p("angle", Num, N(60.0))]),
    check("deviation", &[p("parts", Any, Req), p("scan", Any, Req), p("p", Num, N(95.0)), p("in", Any, Opt), p("beyond", Any, Opt)]),
    check("bounds", &[p("part", Str, Req)]),
    check("volume", &[p("part", Str, Req)]),
    check("area", &[p("part", Str, Req)]),
    // ---- structural checks: read from a solved loads() setup ----
    check("safety", &[p("part", Str, Req), p("setup", Str, Req)]),
    check("deflection", &[p("part", Str, Req), p("setup", Str, Req), p("in", Any, Opt), p("along", Vec3, Opt)]),
    check("displacement", &[p("part", Str, Req), p("at", Vec3, Req), p("setup", Str, Req)]),
    // the turn of the surface in one box against that in another, degrees
    check("bend", &[p("part", Str, Req), p("setup", Str, Req), p("in", Any, Req), p("from", Any, Opt)]),
    check("stress", &[p("part", Str, Req), p("setup", Str, Req), p("at", Vec3, Opt), p("in", Any, Opt)]),
    check("reaction", &[p("part", Str, Req), p("setup", Str, Req), p("at", Vec3, Opt)]),
    check("mass", &[p("part", Str, Req)]),
    // ---- read from a lighten() ----
    check("saved", &[p("part", Str, Req)]),
    check("thinnest", &[p("part", Str, Req)]),
    check("density", &[p("part", Str, Req), p("in", Any, Opt)]),
    // ---- read from a lighten() with within(): the part as drawn against the solver's shape ----
    check("covers", &[p("part", Str, Req)]),
    check("excess", &[p("part", Str, Req)]),
    // ---- airflow checks: read from a solved flow() setup ----
    check("flow_rate", &[p("opening", Str, Req), p("setup", Str, Req)]),
    check("fan_pressure", &[p("fan", Str, Req), p("setup", Str, Req)]),
    check("pressure_drop", &[p("from", Str, Req), p("to", Str, Req), p("setup", Str, Req)]),
    // `at` is a probe's name or a point
    check("speed", &[p("at", Any, Req), p("setup", Str, Req)]),
    check("velocity", &[p("at", Any, Req), p("setup", Str, Req)]),
    check("direction", &[p("at", Any, Req), p("setup", Str, Req)]),
    check("max_speed", &[p("setup", Str, Req), p("in", Any, Opt)]),
    check("min_speed", &[p("setup", Str, Req), p("in", Any, Req)]),
    // `of` is a part or a probe
    check("temperature", &[p("of", Str, Req), p("setup", Str, Req)]),
    check("max_temperature", &[p("setup", Str, Req)]),
    check("drag", &[p("part", Str, Req), p("setup", Str, Req)]),
    check("lift", &[p("part", Str, Req), p("setup", Str, Req), p("up", Vec3, Opt)]),
    check("air_force", &[p("part", Str, Req), p("setup", Str, Req)]),
    // ---- raw scan data ----
    query("section", &[p("of", Any, Req), p("z", Num, Opt), p("at", Frame, Opt), p("in", Any, Opt)]),
    query("points", &[p("of", Any, Req), p("in", Any, Opt), p("n", PosInt, Opt)]),
    query("ray", &[p("of", Any, Req), p("from", Vec3, Req), p("dir", Vec3, Req), p("in", Any, Opt)]),
    query("heights", &[p("of", Any, Req), p("step", Pos, Opt), p("in", Any, Opt)]),
    query("profile", &[p("of", Any, Req), p("from", Any, Req), p("to", Any, Req), p("step", Pos, Opt)]),
    query("features", &[p("of", Any, Req), p("in", Any, Opt), p("kind", Str, Opt)]),
    // ---- fits ----
    query("fit_line", &[p("of", Any, Req), p("z", Num, Opt), p("in", Any, Opt)]),
    query("fit_plane", &[p("of", Any, Req), p("in", Any, Opt)]),
    query("fit_circle", &[p("of", Any, Req), p("z", Num, Opt), p("in", Any, Opt)]),
    query("fit_cylinder", &[p("of", Any, Req), p("in", Any, Opt), p("cone", Bool, B(false))]),
    query("fit_rrect", &[p("of", Any, Req), p("z", Num, Opt), p("in", Any, Opt), p("side", Str, S("outer")), p("sides", Any, Opt), p("corners", Any, Opt)]),
    query("fit_corner", &[p("of", Any, Req), p("z", Num, Opt), p("in", Any, Opt)]),
    query("fit_poly", &[p("of", Any, Req), p("degree", PosInt, N(2.0)), p("z", Num, Opt), p("in", Any, Opt)]),
    query("fit_patch", &[p("of", Any, Req), p("n", Any, Opt), p("in", Any, Opt)]),
    // ---- fonts ----
    HostFn {
        name: "textmetrics",
        params: &[
            p("text", Str, Req),
            p("size", Pos, N(10.0)),
            p("font", Str, Opt),
            p("halign", Str, S("left")),
            p("valign", Str, S("baseline")),
            p("spacing", Pos, N(1.0)),
            p("direction", Str, S("ltr")),
            p("language", Str, Opt),
            p("script", Str, Opt),
        ],
        avail: Avail::Anywhere,
        target: None,
    },
];

pub fn host_fn(name: &str) -> Option<&'static HostFn> {
    static MAP: OnceLock<HashMap<&'static str, &'static HostFn>> = OnceLock::new();
    MAP.get_or_init(|| HOST_FUNCTIONS.iter().map(|b| (b.name, b)).collect()).get(name).copied()
}

/// One call of a host function, with arguments already checked against [`HOST_FUNCTIONS`].
#[derive(Debug)]
pub struct HostCall<'a> {
    pub name: &'static str,
    pub args: &'a Args,
    /// The state the check runs in (`"assembled"` by default). Empty outside checks.
    pub state: &'a str,
    /// True in checks, measurement files and command-line expressions: part names are allowed.
    pub in_check: bool,
    pub fe: f64,
    pub fn_: u32,
    pub span: Span,
}

/// One place a measurement refers to, in mm, in assembly coordinates of the state measured in.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mark {
    pub at: [f64; 3],
    /// The part this point lies on, if the host knows.
    pub part: Option<String>,
    /// What the point is: "closest point", "contact", ...
    pub label: Option<String>,
    /// The far end, when what was measured is the distance from `at` to here: a line between
    /// the two shows the measurement. At most one mark of a measurement has it, and then the
    /// last two marks are its two ends.
    pub to: Option<[f64; 3]>,
}

impl Mark {
    pub fn new(at: [f64; 3]) -> Mark {
        Mark { at, ..Mark::default() }
    }
    pub fn on(at: [f64; 3], part: &str) -> Mark {
        Mark { at, part: Some(part.to_string()), ..Mark::default() }
    }
    /// With its far end; two ends in one place, or one that is no point, are not a distance.
    pub fn reaching(mut self, to: [f64; 3]) -> Mark {
        let far = self.at.iter().zip(&to).any(|(a, b)| (a - b).abs() > 1e-9);
        self.to = (far && self.at.iter().chain(&to).all(|x| x.is_finite())).then_some(to);
        self
    }
    pub fn labelled(mut self, label: &str) -> Mark {
        self.label = Some(label.to_string());
        self
    }
}

#[derive(Clone, Debug)]
pub enum HostReply {
    Value(Value),
    /// A value, and the point in mm where it was measured (shown in check reports).
    ValueAt(Value, [f64; 3]),
    /// A value and the places it was measured at, each with an optional part name and label:
    /// for `gap` the closest point on each part, for `travel` the contact point and the
    /// part that blocks. The first mark is also reported as `CheckOutcome::at`.
    ValueMarks(Value, Vec<Mark>),
    /// An estimate: a value (a number, or a vector with one band per component), how far below and above the
    /// truth may lie from it, and the places it refers to. Reports show `1.6 ± 0.1`. The band
    /// does not change how a condition is evaluated: `Scene::prove_check` asks again, for `Within`.
    Estimate { value: Value, band: Vec<[f64; 2]>, marks: Vec<Mark> },
    /// The answer to a condition that is proved over whole bands: the ends for a number, or
    /// for each component of a vector.
    Within { low: Vec<f64>, high: Vec<f64> },
    /// The measurement could not be made; the reason is shown to the user.
    Unknown(String),
    /// The call itself is wrong (no such part, bad box). Stops the build.
    Error(String),
}

/// Supplies measurements. Implemented by the geometry stage.
pub trait Host: Sync {
    fn call(&self, call: &HostCall<'_>) -> HostReply;
}

/// A host that can measure nothing: every answer is unknown.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoHost;

impl Host for NoHost {
    fn call(&self, call: &HostCall<'_>) -> HostReply {
        HostReply::Unknown(format!("`{}` is not available here", call.name))
    }
}
