//! The table of built-in modules: every shape and operation with its declared parameters.
//! Calls are checked against this table, so a wrong name or type is an error with a source line.

use crate::value::{Mat, Value};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// What a parameter accepts. `coerce` turns the given value into the stored form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// Finite number.
    Num,
    /// Number > 0.
    Pos,
    /// Number >= 0.
    NonNeg,
    Int,
    /// Integer >= 1.
    PosInt,
    Bool,
    Str,
    /// `[x, y]`
    Vec2,
    /// `[x, y, z]`; `[x, y]` gets z = 0.
    Vec3,
    /// Number or `[x, y]`; stored as `[x, y]`.
    Size2,
    /// Number or `[x, y, z]`; stored as `[x, y, z]`.
    Size3,
    /// Number, `[x, y]` or `[x, y, z]`; stored as `[x, y, z]` with missing factors 1.
    Scale3,
    /// Number (degrees about Z, or about `v`) or `[x, y, z]` degrees.
    Rot,
    /// List of 2D points, or an outline (kept as an outline).
    Points2,
    /// List of 3D points.
    Points3,
    /// List of 2D or 3D points, or an outline.
    Path,
    /// List of lists of point indexes.
    Faces,
    Frame,
    /// One frame or a list of frames; stored as a list.
    Frames,
    /// Colour name, `"#rrggbb"`, or `[r, g, b]` / `[r, g, b, a]` in 0..1; stored as `[r, g, b, a]`.
    Color,
    /// 4x4 or 3x4 matrix; stored 4x4.
    Matrix,
    /// Number >= 0, or a list of them (one per corner).
    Corners,
    /// Number or `[a, b]`, each >= 0; stored as `[a, b]`.
    Pair,
    Scan,
    /// What `material(...)` returns.
    Material,
    Any,
}

impl Ty {
    pub fn describe(self) -> &'static str {
        match self {
            Ty::Num => "a number",
            Ty::Pos => "a number greater than 0",
            Ty::NonNeg => "a number that is 0 or more",
            Ty::Int => "a whole number",
            Ty::PosInt => "a whole number of 1 or more",
            Ty::Bool => "true or false",
            Ty::Str => "a string",
            Ty::Vec2 => "[x, y]",
            Ty::Vec3 => "[x, y, z]",
            Ty::Size2 => "a number or [x, y]",
            Ty::Size3 => "a number or [x, y, z]",
            Ty::Scale3 => "a number or [x, y, z]",
            Ty::Rot => "an angle or [x, y, z] angles",
            Ty::Points2 => "a list of [x, y] points or an outline",
            Ty::Points3 => "a list of [x, y, z] points",
            Ty::Path => "a list of points or an outline",
            Ty::Faces => "a list of lists of point indexes",
            Ty::Frame => "a frame",
            Ty::Frames => "a frame or a list of frames",
            Ty::Color => "a colour name, \"#rrggbb\" or [r, g, b]",
            Ty::Matrix => "a 4x4 matrix",
            Ty::Corners => "a number or a list of numbers, 0 or more",
            Ty::Pair => "a number or [a, b], 0 or more",
            Ty::Scan => "a scan",
            Ty::Material => "a material, as `material(\"PETG\", infill=40, walls=3)` gives",
            Ty::Any => "a value",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Def {
    /// Must be given.
    Req,
    /// May be left out; then the argument is absent from the node.
    Opt,
    N(f64),
    B(bool),
    S(&'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct P {
    pub name: &'static str,
    pub ty: Ty,
    pub def: Def,
}

const fn p(name: &'static str, ty: Ty, def: Def) -> P {
    P { name, ty, def }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    D2,
    D3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    D2,
    D3,
    /// Same as the children.
    Same,
    /// Not geometry.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kids {
    /// Takes no children.
    No,
    /// Works on its children.
    Yes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Shape,
    /// Moves or colours its children; a part may sit inside.
    Transform,
    /// Combines or converts its children; a part may not sit inside.
    Operation,
    /// part, joint, state, check and friends.
    Scene,
}

#[derive(Clone, Copy, Debug)]
pub struct Builtin {
    pub name: &'static str,
    pub params: &'static [P],
    pub class: Class,
    pub kids: Kids,
    pub out: Out,
    /// Dimension the children must have.
    pub need: Option<Dim>,
}

use Def::*;
use Ty::*;

const fn shape(name: &'static str, out: Out, params: &'static [P]) -> Builtin {
    Builtin { name, params, class: Class::Shape, kids: Kids::No, out, need: None }
}
const fn op(name: &'static str, out: Out, need: Option<Dim>, params: &'static [P]) -> Builtin {
    Builtin { name, params, class: Class::Operation, kids: Kids::Yes, out, need }
}
const fn xf(name: &'static str, params: &'static [P]) -> Builtin {
    Builtin { name, params, class: Class::Transform, kids: Kids::Yes, out: Out::Same, need: None }
}
const fn scene(name: &'static str, kids: Kids, params: &'static [P]) -> Builtin {
    Builtin { name, params, class: Class::Scene, kids, out: Out::None, need: None }
}

pub static BUILTINS: &[Builtin] = &[
    // ---- 2D ----
    shape("square", Out::D2, &[p("size", Size2, N(1.0)), p("center", Bool, B(false)), p("r", Corners, Opt), p("chamfer", Corners, Opt)]),
    shape("circle", Out::D2, &[p("r", Pos, Opt), p("d", Pos, Opt)]),
    shape("ellipse", Out::D2, &[p("d", Vec2, Opt), p("r", Vec2, Opt)]),
    shape("sector", Out::D2, &[p("d", Pos, Opt), p("angle", Num, Req), p("r", Pos, Opt), p("start", Num, N(0.0))]),
    shape("ngon", Out::D2, &[p("n", PosInt, Req), p("d", Pos, Opt), p("flats", Pos, Opt), p("r", NonNeg, Opt)]),
    shape("slot", Out::D2, &[p("from", Vec2, Req), p("to", Vec2, Req), p("d", Pos, Req)]),
    shape("band", Out::D2, &[p("outline", Points2, Req), p("a", Num, Req), p("b", Num, Req)]),
    shape("polygon", Out::D2, &[p("points", Points2, Req), p("paths", Faces, Opt)]),
    shape(
        "text",
        Out::D2,
        &[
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
    ),
    op("offset", Out::D2, Some(Dim::D2), &[p("r", Num, Opt), p("delta", Num, Opt), p("chamfer", Bool, B(false))]),
    op("projection", Out::D2, Some(Dim::D3), &[p("cut", Bool, B(false))]),
    // ---- 3D ----
    shape("cube", Out::D3, &[p("size", Size3, N(1.0)), p("center", Bool, B(false)), p("r", NonNeg, Opt), p("chamfer", NonNeg, Opt)]),
    shape("sphere", Out::D3, &[p("r", Pos, Opt), p("d", Pos, Opt)]),
    shape("torus", Out::D3, &[p("d", Pos, Req), p("tube", Pos, Req)]),
    shape(
        "cylinder",
        Out::D3,
        &[
            p("h", Pos, Opt),
            p("d", Pos, Opt),
            p("r", NonNeg, Opt),
            p("chamfer", NonNeg, Opt),
            p("d1", NonNeg, Opt),
            p("d2", NonNeg, Opt),
            p("r1", NonNeg, Opt),
            p("r2", NonNeg, Opt),
            p("center", Bool, B(false)),
            p("from", Vec3, Opt),
            p("to", Vec3, Opt),
        ],
    ),
    shape("tube", Out::D3, &[p("h", Pos, Req), p("d", Pos, Req), p("wall", Pos, Req), p("center", Bool, B(false))]),
    shape("capsule", Out::D3, &[p("from", Vec3, Req), p("to", Vec3, Req), p("d", Pos, Req)]),
    shape("wedge", Out::D3, &[p("size", Size3, Req), p("center", Bool, B(false))]),
    shape("thread", Out::D3, &[p("d", Pos, Req), p("pitch", Pos, Req), p("h", Pos, Req), p("fit", Num, Opt), p("internal", Bool, B(false)), p("starts", PosInt, N(1.0)), p("left", Bool, B(false)), p("lead_in", Size2, Opt)]),
    shape("pipe", Out::D3, &[p("points", Path, Req), p("d", Pos, Req), p("wall", Pos, Opt), p("bend", NonNeg, Opt)]),
    shape("strut", Out::D3, &[p("points", Path, Req), p("d", Any, Req), p("wide", Any, Opt), p("across", Vec3, Opt), p("edge", NonNeg, Opt)]),
    shape("patch", Out::D3, &[p("grid", Any, Req), p("thickness", Pos, Req)]),
    shape("half", Out::D3, &[p("frame", Frame, Opt)]),
    shape("polyhedron", Out::D3, &[p("points", Points3, Req), p("faces", Faces, Req)]),
    shape("import", Out::D3, &[p("file", Str, Req)]),
    shape("show", Out::D3, &[p("scan", Scan, Req)]),
    // ---- 2D to 3D ----
    op(
        "linear_extrude",
        Out::D3,
        Some(Dim::D2),
        &[
            p("h", Pos, Req),
            p("center", Bool, B(false)),
            p("twist", Num, N(0.0)),
            p("slices", PosInt, Opt),
            p("scale", Size2, N(1.0)),
            p("chamfer", Pair, Opt),
            p("fillet", Pair, Opt),
        ],
    ),
    op("rotate_extrude", Out::D3, Some(Dim::D2), &[p("angle", Num, N(360.0))]),
    shape("loft", Out::D3, &[p("sections", Any, Req), p("smooth", Bool, B(false))]),
    op("sweep", Out::D3, Some(Dim::D2), &[p("path", Path, Req)]),
    op("wrap", Out::Same, None, &[p("d", Pos, Req)]),
    // ---- combine and move ----
    op("union", Out::Same, None, &[]),
    op("difference", Out::Same, None, &[]),
    op("intersection", Out::Same, None, &[]),
    op("hull", Out::Same, None, &[]),
    op("blend", Out::D3, Some(Dim::D3), &[p("r", Pos, Req)]),
    op("minkowski", Out::Same, None, &[]),
    xf("translate", &[p("v", Vec3, Req)]),
    xf("rotate", &[p("a", Rot, Req), p("v", Vec3, Opt)]),
    xf("scale", &[p("v", Scale3, Req)]),
    xf("multmatrix", &[p("m", Matrix, Req)]),
    xf("mirror", &[p("v", Vec3, Req), p("copy", Bool, B(false))]),
    op("shell", Out::D3, Some(Dim::D3), &[p("wall", Pos, Req), p("open", Str, S("top"))]),
    xf("color", &[p("c", Color, Req), p("alpha", Num, Opt)]),
    xf("place", &[p("f", Frames, Req)]),
    xf("attach", &[p("a", Frame, Req), p("to", Frame, Req)]),
    // ---- scene ----
    scene("part", Kids::Yes, &[p("name", Str, Req), p("print", Vec3, Opt), p("ref", Bool, B(false)), p("material", Material, Opt), p("hidden", Bool, B(false))]),
    scene("assembly", Kids::Yes, &[p("name", Str, Req)]),
    scene("joint", Kids::Yes, &[p("name", Str, Req), p("at", Frames, Opt)]),
    scene("add", Kids::Yes, &[p("part", Str, Req)]),
    scene("cut", Kids::Yes, &[p("part", Str, Req)]),
    scene("state", Kids::Yes, &[p("name", Str, Req), p("show", Any, Opt)]),
    scene("move", Kids::No, &[p("part", Str, Req), p("by", Vec3, Opt), p("around", Frame, Opt), p("angle", Num, Opt)]),
    scene("hide", Kids::No, &[p("part", Str, Req)]),
    scene("split", Kids::No, &[p("part", Str, Req), p("at", Frames, Req), p("pins", Int, N(2.0)), p("fit", NonNeg, N(0.2)), p("print", Any, Opt), p("pin_d", Num, Opt), p("pin_len", Num, Opt)]),
    scene("lighten", Kids::Yes, &[p("part", Str, Req), p("setup", Any, Req), p("to", Pos, Req), p("min", Pos, Opt), p("symmetry", Frames, Opt), p("overhang", Pos, Opt), p("grid", Pos, Opt), p("worst", Bool, B(false)), p("suggest", Bool, B(false)), p("max", Pos, Opt)]),
    scene("within", Kids::Yes, &[]),
    scene("keep", Kids::Yes, &[]),
    scene("clear", Kids::Yes, &[]),
    scene("loads", Kids::Yes, &[p("name", Str, Req), p("lasting", Str, Req), p("state", Str, Opt), p("grid", Pos, Opt)]),
    scene("fix", Kids::No, &[p("part", Str, Req), p("in", Any, Opt), p("on", Str, Opt), p("at", Any, Opt), p("d", Pos, Opt)]),
    scene("rest", Kids::No, &[p("part", Str, Req), p("in", Any, Opt), p("on", Str, Opt), p("at", Any, Opt), p("d", Pos, Opt)]),
    scene("screw", Kids::No, &[p("part", Str, Req), p("at", Frames, Req), p("head", Pos, Req), p("d", NonNeg, Req), p("into", Str, Opt)]),
    scene("force", Kids::No, &[p("part", Str, Req), p("force", Vec3, Req), p("in", Any, Opt), p("on", Str, Opt), p("at", Any, Opt), p("d", Pos, Opt)]),
    scene("pressure", Kids::No, &[p("part", Str, Req), p("pressure", Num, Req), p("in", Any, Opt), p("on", Str, Opt), p("at", Any, Opt), p("d", Pos, Opt)]),
    scene("torque", Kids::No, &[p("part", Str, Req), p("torque", Vec3, Req), p("in", Any, Opt), p("on", Str, Opt), p("at", Any, Opt), p("d", Pos, Opt)]),
    scene("gravity", Kids::No, &[]),
    scene("flow", Kids::Yes, &[p("name", Str, Req), p("in", Any, Opt), p("state", Str, Opt), p("ambient", Num, N(20.0)), p("grid", Pos, Opt), p("manual", Bool, B(false))]),
    scene("wind", Kids::No, &[p("v", Vec3, Req)]),
    scene("fan", Kids::No, &[p("name", Str, Req), p("at", Frame, Req), p("d", Pos, Opt), p("hub", NonNeg, Opt), p("size", Vec2, Opt), p("type", Str, Opt), p("curve", Any, Opt), p("free", Pos, Opt), p("pressure", Pos, Opt), p("rate", Pos, Opt)]),
    scene("inlet", Kids::No, &[p("name", Str, Req), p("at", Frame, Req), p("d", Pos, Opt), p("size", Vec2, Opt), p("rate", Pos, Opt), p("speed", Pos, Opt)]),
    scene("outlet", Kids::No, &[p("name", Str, Req), p("at", Frame, Req), p("d", Pos, Opt), p("size", Vec2, Opt)]),
    scene("gate", Kids::No, &[p("name", Str, Req), p("at", Frame, Req), p("d", Pos, Opt), p("size", Vec2, Opt)]),
    scene("probe", Kids::No, &[p("name", Str, Req), p("at", Any, Req)]),
    scene("heat", Kids::No, &[p("part", Str, Req), p("watts", Pos, Req)]),
    scene("ignore", Kids::No, &[p("part", Str, Req)]),
    scene("check", Kids::No, &[p("condition", Any, Req), p("message", Str, Opt), p("state", Str, Opt)]),
    scene("row", Kids::No, &[p("label", Str, Req)]),
    scene("animation", Kids::Yes, &[p("name", Str, Req)]),
    scene("shot", Kids::No, &[p("seconds", NonNeg, Opt), p("state", Str, Opt), p("view", Vec2, Opt), p("zoom", Pos, Opt), p("at", Vec3, Opt), p("hide", Any, Opt), p("sim", Str, Opt), p("show", Str, Opt), p("exaggerate", NonNeg, Opt)]),
    scene("display", Kids::No, &[p("label", Str, Req), p("value", Any, Req), p("unit", Str, Opt)]),
];

/// Statements of a `loads()` block. Inside one these names win over the design's own modules;
/// outside, a design may use them for its own things.
pub const LOADS_STATEMENTS: &[&str] = &["fix", "rest", "screw", "force", "pressure", "torque", "gravity"];
/// The same for a `flow()` block.
pub const FLOW_STATEMENTS: &[&str] = &["fan", "inlet", "outlet", "gate", "probe", "wind", "heat", "gravity", "ignore"];

/// The same for a `lighten()` block.
pub const LIGHTEN_STATEMENTS: &[&str] = &["within", "keep", "clear"];

/// True for a statement of a setup block of any kind.
pub fn is_setup_statement(name: &str) -> bool {
    LOADS_STATEMENTS.contains(&name) || FLOW_STATEMENTS.contains(&name) || LIGHTEN_STATEMENTS.contains(&name)
}

/// Modules that are part of the language itself and take free-form arguments.
pub const SPECIAL_MODULES: &[&str] = &["children", "echo", "assert"];

pub fn builtin(name: &str) -> Option<&'static Builtin> {
    static MAP: OnceLock<HashMap<&'static str, &'static Builtin>> = OnceLock::new();
    MAP.get_or_init(|| BUILTINS.iter().map(|b| (b.name, b)).collect()).get(name).copied()
}

/// Parameter names people reach for from other tools, and what this language calls them.
pub fn alias_hint(builtin: &str, given: &str) -> Option<&'static str> {
    Some(match (builtin, given) {
        (_, "height") => "h",
        (_, "diameter") => "d",
        (_, "radius") => "r",
        ("translate" | "scale" | "mirror", "vector") => "v",
        ("rotate", "angle") => "a",
        ("text", "t" | "string") => "text",
        ("linear_extrude", "convexity") | ("polygon", "convexity") | ("polyhedron", "convexity") | ("rotate_extrude", "convexity") => "",
        _ => return None,
    })
}

fn finite(v: &Value) -> Option<f64> {
    match v {
        Value::Num(n) if n.is_finite() => Some(*n),
        _ => None,
    }
}

fn all_finite(v: &[f64]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// Check a value against a parameter type and return its stored form.
/// `Err(())` means the type does not match; the caller builds the message.
pub fn coerce(ty: Ty, v: &Value) -> Result<Value, Option<String>> {
    let bad = Err(None);
    match ty {
        Ty::Any => Ok(v.clone()),
        Ty::Num => finite(v).map(Value::Num).ok_or(None),
        Ty::Pos => match finite(v) {
            Some(n) if n > 0.0 => Ok(Value::Num(n)),
            _ => bad,
        },
        Ty::NonNeg => match finite(v) {
            Some(n) if n >= 0.0 => Ok(Value::Num(n)),
            _ => bad,
        },
        Ty::Int => match finite(v) {
            Some(n) if n.fract() == 0.0 => Ok(Value::Num(n)),
            _ => bad,
        },
        Ty::PosInt => match finite(v) {
            Some(n) if n.fract() == 0.0 && n >= 1.0 => Ok(Value::Num(n)),
            _ => bad,
        },
        Ty::Bool => match v {
            Value::Bool(_) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Str => match v {
            Value::Str(_) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Vec2 => match v {
            Value::Nums(n) if n.len() == 2 && all_finite(n) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Vec3 => match v {
            Value::Nums(n) if n.len() == 3 && all_finite(n) => Ok(v.clone()),
            Value::Nums(n) if n.len() == 2 && all_finite(n) => Ok(Value::vec3([n[0], n[1], 0.0])),
            _ => bad,
        },
        Ty::Size2 => match v {
            Value::Num(n) if n.is_finite() => Ok(Value::vec2([*n, *n])),
            Value::Nums(n) if n.len() == 2 && all_finite(n) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Size3 => match v {
            Value::Num(n) if n.is_finite() => Ok(Value::vec3([*n, *n, *n])),
            Value::Nums(n) if n.len() == 3 && all_finite(n) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Scale3 => match v {
            Value::Num(n) if n.is_finite() => Ok(Value::vec3([*n, *n, *n])),
            Value::Nums(n) if n.len() == 3 && all_finite(n) => Ok(v.clone()),
            Value::Nums(n) if n.len() == 2 && all_finite(n) => Ok(Value::vec3([n[0], n[1], 1.0])),
            _ => bad,
        },
        Ty::Rot => match v {
            Value::Num(n) if n.is_finite() => Ok(v.clone()),
            Value::Nums(n) if n.len() == 3 && all_finite(n) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Points2 => match v {
            Value::Mat(m) if m.cols == 2 && all_finite(&m.data) => Ok(v.clone()),
            Value::Outline(_) => Ok(v.clone()),
            Value::Mat(m) if m.cols == 3 => Err(Some("these points are 3D; 2D points are [x, y]".into())),
            _ => bad,
        },
        Ty::Points3 => match v {
            Value::Mat(m) if m.cols == 3 && all_finite(&m.data) => Ok(v.clone()),
            Value::Mat(m) if m.cols == 2 => Err(Some("these points are 2D; 3D points are [x, y, z]".into())),
            _ => bad,
        },
        Ty::Path => match v {
            Value::Mat(m) if (m.cols == 2 || m.cols == 3) && all_finite(&m.data) => Ok(v.clone()),
            Value::Outline(_) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Faces => {
            let ok_idx = |n: &[f64]| n.iter().all(|x| x.is_finite() && x.fract() == 0.0 && *x >= 0.0);
            match v {
                Value::Mat(m) if ok_idx(&m.data) => Ok(v.clone()),
                Value::List(l) if l.iter().all(|f| matches!(f, Value::Nums(n) if ok_idx(n))) => Ok(v.clone()),
                Value::Nums(n) if n.is_empty() => Ok(v.clone()),
                _ => bad,
            }
        }
        Ty::Frame => match v {
            Value::Frame(_) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Frames => match v {
            Value::Frame(_) => Ok(Value::List(Arc::new(vec![v.clone()]))),
            Value::List(l) if l.iter().all(|f| matches!(f, Value::Frame(_))) => Ok(v.clone()),
            Value::Nums(n) if n.is_empty() => Ok(v.clone()),
            _ => bad,
        },
        Ty::Color => match v {
            Value::Str(s) => match crate::color::parse_color(s) {
                Some(c) => Ok(Value::nums(c.to_vec())),
                None => Err(Some(format!("\"{s}\" is not a colour name{}", crate::diag::did_you_mean(s, crate::color::names())))),
            },
            Value::Nums(n) if (n.len() == 3 || n.len() == 4) && n.iter().all(|x| (0.0..=1.0).contains(x)) => {
                Ok(Value::nums(vec![n[0], n[1], n[2], if n.len() == 4 { n[3] } else { 1.0 }]))
            }
            Value::Nums(n) if n.len() == 3 || n.len() == 4 => Err(Some("colour components go from 0 to 1".into())),
            _ => bad,
        },
        Ty::Matrix => match v {
            Value::Mat(m) if m.cols == 4 && (m.rows() == 4 || m.rows() == 3) && all_finite(&m.data) => {
                let mut d = m.data.clone();
                if m.rows() == 3 {
                    d.extend_from_slice(&[0.0, 0.0, 0.0, 1.0]);
                }
                Ok(Value::Mat(Arc::new(Mat { cols: 4, data: d })))
            }
            _ => bad,
        },
        Ty::Corners => match v {
            Value::Num(n) if n.is_finite() && *n >= 0.0 => Ok(v.clone()),
            Value::Nums(n) if !n.is_empty() && n.iter().all(|x| x.is_finite() && *x >= 0.0) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Pair => match v {
            Value::Num(n) if n.is_finite() && *n >= 0.0 => Ok(Value::vec2([*n, *n])),
            Value::Nums(n) if n.len() == 2 && n.iter().all(|x| x.is_finite() && *x >= 0.0) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Scan => match v {
            Value::Scan(_) => Ok(v.clone()),
            _ => bad,
        },
        Ty::Material => match v {
            _ if crate::materials::Material::from_value(v).is_some() => Ok(v.clone()),
            Value::Str(s) => Err(Some(format!("write material(\"{s}\", infill=40, walls=3)"))),
            _ => bad,
        },
    }
}
