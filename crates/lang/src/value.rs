//! Runtime values.
//!
//! Lists of numbers are stored compactly: a flat list of numbers is `Nums`, and a list of
//! equal-length number rows (points, matrices) is `Mat`. [`Value::list`] picks the compact form,
//! so every list has exactly one representation and equality stays structural.

use crate::ast::{BinOp, FuncDef, ModuleDef};
use crate::scope::Scope;
use crate::sym::Sym;
use std::fmt::Write;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Value {
    Undef,
    Bool(bool),
    Num(f64),
    Str(Arc<str>),
    /// A list with at least one element that is not a number or an equal-length number row.
    List(Arc<Vec<Value>>),
    /// A list of numbers. The empty list is `Nums([])`.
    Nums(Arc<Vec<f64>>),
    /// A non-empty list of number rows of equal, non-zero length.
    Mat(Arc<Mat>),
    /// start, step, end
    Range(Arc<[f64; 3]>),
    Record(Arc<Record>),
    Func(Arc<FuncValue>),
    Module(Arc<ModuleValue>),
    Outline(Arc<Outline>),
    Frame(Arc<Frame>),
    Scan(Arc<Scan>),
    /// A measurement that could not be made. Carries the reason.
    Unknown(Arc<str>),
    /// A number known only to lie in `lo..=hi`: an estimate within its band. It exists only
    /// while a condition is proved over whole bands ([`crate::Scene::prove_check`]). What
    /// cannot carry a range through turns it into `Unknown`, never into a plain value.
    Between(f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mat {
    pub cols: usize,
    pub data: Vec<f64>,
}

impl Mat {
    pub fn rows(&self) -> usize {
        self.data.len() / self.cols
    }
    pub fn row(&self, i: usize) -> &[f64] {
        &self.data[i * self.cols..(i + 1) * self.cols]
    }
    pub fn iter_rows(&self) -> impl Iterator<Item = &[f64]> {
        self.data.chunks_exact(self.cols)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Record {
    pub fields: Vec<(Sym, Value)>,
    /// For the record a component returns: the call that made it, `screw(M3)`. Such a record
    /// prints compactly (see [`Value::repr`]); [`Value::repr_full`] prints every field.
    pub label: Option<Arc<str>>,
    /// How many leading fields are the component's parameters. The plain ones (numbers,
    /// strings, booleans) are in the label and are not repeated in the compact form.
    pub params: usize,
}

impl Record {
    pub fn get(&self, name: Sym) -> Option<&Value> {
        self.fields.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }
    pub fn get_str(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|(n, _)| n.as_str() == name).map(|(_, v)| v)
    }
    pub fn from_pairs(pairs: &[(&str, Value)]) -> Value {
        Value::Record(Arc::new(Record { fields: pairs.iter().map(|(n, v)| (Sym::new(n), v.clone())).collect(), label: None, params: 0 }))
    }
}

#[derive(Debug)]
pub enum FuncValue {
    User { def: Arc<FuncDef>, scope: Arc<Scope> },
    Builtin(Sym),
}

#[derive(Debug)]
pub struct ModuleValue {
    pub def: Arc<ModuleDef>,
    pub scope: Arc<Scope>,
}

/// What produced a run of outline points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineItemKind {
    Point,
    Round,
    Chamfer,
    Arc,
    Curve,
}

/// One item of the list given to `outline(...)` and the points it became.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineItem {
    pub kind: OutlineItemKind,
    /// Index of the first point of this item in `Outline::points`.
    pub start: u32,
    pub count: u32,
    /// The corner as written, before rounding. `loft` matches these.
    pub at: [f64; 2],
}

/// A resolved 2D outline. `items` keeps which points belong to which corner.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub items: Vec<OutlineItem>,
}

/// A position and an orientation: the columns are the X, Y, Z axes and the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub z: [f64; 3],
    pub origin: [f64; 3],
}

impl Frame {
    pub const IDENTITY: Frame = Frame { x: [1.0, 0.0, 0.0], y: [0.0, 1.0, 0.0], z: [0.0, 0.0, 1.0], origin: [0.0, 0.0, 0.0] };
    /// Row-major 4x4 matrix that maps local coordinates to assembly coordinates.
    pub fn matrix(&self) -> [[f64; 4]; 4] {
        [
            [self.x[0], self.y[0], self.z[0], self.origin[0]],
            [self.x[1], self.y[1], self.z[1], self.origin[1]],
            [self.x[2], self.y[2], self.z[2], self.origin[2]],
            [0.0, 0.0, 0.0, 1.0],
        ]
    }
    pub fn from_matrix(m: &[[f64; 4]; 4]) -> Frame {
        Frame { x: [m[0][0], m[1][0], m[2][0]], y: [m[0][1], m[1][1], m[2][1]], z: [m[0][2], m[1][2], m[2][2]], origin: [m[0][3], m[1][3], m[2][3]] }
    }
    pub fn apply(&self, p: [f64; 3]) -> [f64; 3] {
        let mut o = self.origin;
        for i in 0..3 {
            o[i] += self.x[i] * p[0] + self.y[i] * p[1] + self.z[i] * p[2];
        }
        o
    }
}

/// A scan file with its pose. The host loads and measures it.
#[derive(Clone, Debug, PartialEq)]
pub struct Scan {
    /// Path as written.
    pub file: String,
    /// Path resolved against the design file.
    pub path: String,
    pub rotate: [f64; 3],
    pub translate: [f64; 3],
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Arc::from(s))
    }
    pub fn nums(v: Vec<f64>) -> Value {
        Value::Nums(Arc::new(v))
    }
    pub fn empty_list() -> Value {
        Value::Nums(Arc::new(Vec::new()))
    }
    pub fn vec2(p: [f64; 2]) -> Value {
        Value::Nums(Arc::new(p.to_vec()))
    }
    pub fn vec3(p: [f64; 3]) -> Value {
        Value::Nums(Arc::new(p.to_vec()))
    }
    /// A list of rows of `cols` numbers. An empty `data` gives the empty list.
    pub fn mat(cols: usize, data: Vec<f64>) -> Value {
        if data.is_empty() || cols == 0 {
            return Value::empty_list();
        }
        debug_assert!(data.len() % cols == 0);
        Value::Mat(Arc::new(Mat { cols, data }))
    }
    pub fn points2(pts: &[[f64; 2]]) -> Value {
        let mut d = Vec::with_capacity(pts.len() * 2);
        for p in pts {
            d.extend_from_slice(p);
        }
        Value::mat(2, d)
    }
    pub fn points3(pts: &[[f64; 3]]) -> Value {
        let mut d = Vec::with_capacity(pts.len() * 3);
        for p in pts {
            d.extend_from_slice(p);
        }
        Value::mat(3, d)
    }
    pub fn frame(f: Frame) -> Value {
        Value::Frame(Arc::new(f))
    }
    pub fn unknown(reason: &str) -> Value {
        Value::Unknown(Arc::from(reason))
    }

    /// Build a list, choosing the compact representation when the elements allow it.
    pub fn list(items: Vec<Value>) -> Value {
        if items.is_empty() {
            return Value::empty_list();
        }
        match &items[0] {
            Value::Num(_) => {
                if items.iter().all(|v| matches!(v, Value::Num(_))) {
                    return Value::Nums(Arc::new(items.iter().map(|v| if let Value::Num(n) = v { *n } else { 0.0 }).collect()));
                }
            }
            Value::Nums(first) if !first.is_empty() => {
                let cols = first.len();
                if items.iter().all(|v| matches!(v, Value::Nums(r) if r.len() == cols)) {
                    let mut data = Vec::with_capacity(cols * items.len());
                    for v in &items {
                        if let Value::Nums(r) = v {
                            data.extend_from_slice(r);
                        }
                    }
                    return Value::Mat(Arc::new(Mat { cols, data }));
                }
            }
            _ => {}
        }
        Value::List(Arc::new(items))
    }

    pub fn is_list(&self) -> bool {
        matches!(self, Value::List(_) | Value::Nums(_) | Value::Mat(_))
    }
    pub fn is_unknown(&self) -> bool {
        matches!(self, Value::Unknown(_))
    }
    /// A range, or one number when both ends are the same. Ends that are not numbers
    /// (0 * infinity) say nothing.
    pub fn between(lo: f64, hi: f64) -> Value {
        if lo.is_nan() || hi.is_nan() || lo > hi {
            Value::unknown(UNDECIDED)
        } else if lo == hi {
            Value::Num(lo)
        } else {
            Value::Between(lo, hi)
        }
    }
    /// Both ends of a number or a range.
    pub fn ends(&self) -> Option<(f64, f64)> {
        match self {
            Value::Num(n) => Some((*n, *n)),
            Value::Between(lo, hi) => Some((*lo, *hi)),
            _ => None,
        }
    }
    /// Is there a range in it, at any depth?
    pub fn has_range(&self) -> bool {
        match self {
            Value::Between(..) => true,
            Value::List(l) => l.iter().any(Value::has_range),
            Value::Record(r) => r.fields.iter().any(|(_, v)| v.has_range()),
            _ => false,
        }
    }
    /// Number of elements of a list.
    pub fn len(&self) -> Option<usize> {
        match self {
            Value::List(l) => Some(l.len()),
            Value::Nums(l) => Some(l.len()),
            Value::Mat(m) => Some(m.rows()),
            _ => None,
        }
    }
    /// Element `i` of a list.
    pub fn get(&self, i: usize) -> Option<Value> {
        match self {
            Value::List(l) => l.get(i).cloned(),
            Value::Nums(l) => l.get(i).map(|n| Value::Num(*n)),
            Value::Mat(m) => {
                if i < m.rows() {
                    Some(Value::Nums(Arc::new(m.row(i).to_vec())))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
    /// The elements of a list, a range or (as one-character strings) a string.
    pub fn elements(&self) -> Option<Vec<Value>> {
        match self {
            Value::List(l) => Some(l.as_ref().clone()),
            Value::Nums(l) => Some(l.iter().map(|n| Value::Num(*n)).collect()),
            Value::Mat(m) => Some(m.iter_rows().map(|r| Value::Nums(Arc::new(r.to_vec()))).collect()),
            Value::Range(r) => Some(range_values(r).map(Value::Num).collect()),
            _ => None,
        }
    }
    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_nums(&self) -> Option<&[f64]> {
        match self {
            Value::Nums(v) => Some(v),
            _ => None,
        }
    }
    pub fn as_vec2(&self) -> Option<[f64; 2]> {
        match self {
            Value::Nums(v) if v.len() == 2 => Some([v[0], v[1]]),
            _ => None,
        }
    }
    pub fn as_vec3(&self) -> Option<[f64; 3]> {
        match self {
            Value::Nums(v) if v.len() == 3 => Some([v[0], v[1], v[2]]),
            _ => None,
        }
    }
    /// A 2D point list from a `Mat` with 2 columns or an outline.
    pub fn as_points2(&self) -> Option<Vec<[f64; 2]>> {
        match self {
            Value::Mat(m) if m.cols == 2 => Some(m.iter_rows().map(|r| [r[0], r[1]]).collect()),
            Value::Outline(o) => Some(o.points.clone()),
            Value::Nums(v) if v.is_empty() => Some(Vec::new()),
            _ => None,
        }
    }
    /// A 3D point list; 2D points get z = 0.
    pub fn as_points3(&self) -> Option<Vec<[f64; 3]>> {
        match self {
            Value::Mat(m) if m.cols == 3 => Some(m.iter_rows().map(|r| [r[0], r[1], r[2]]).collect()),
            Value::Mat(m) if m.cols == 2 => Some(m.iter_rows().map(|r| [r[0], r[1], 0.0]).collect()),
            Value::Outline(o) => Some(o.points.iter().map(|p| [p[0], p[1], 0.0]).collect()),
            Value::Nums(v) if v.is_empty() => Some(Vec::new()),
            _ => None,
        }
    }
    pub fn as_frame(&self) -> Option<&Frame> {
        match self {
            Value::Frame(f) => Some(f),
            _ => None,
        }
    }
    pub fn as_record(&self) -> Option<&Record> {
        match self {
            Value::Record(r) => Some(r),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Undef => "undef",
            Value::Bool(_) => "boolean",
            Value::Num(_) => "number",
            Value::Str(_) => "string",
            Value::List(_) | Value::Nums(_) | Value::Mat(_) => "list",
            Value::Range(_) => "range",
            Value::Record(_) => "record",
            Value::Func(_) => "function",
            Value::Module(_) => "module",
            Value::Outline(_) => "outline",
            Value::Frame(_) => "frame",
            Value::Scan(_) => "scan",
            Value::Unknown(_) => "unknown",
            Value::Between(..) => "number",
        }
    }

    /// Short description for error messages: `number 3`, `string "ab"`, `list [1, 2, 3]`.
    pub fn describe(&self) -> String {
        match self {
            Value::Undef => "undef".into(),
            Value::Unknown(r) => format!("an unknown value ({r})"),
            Value::Func(_) | Value::Module(_) | Value::Scan(_) => format!("a {}", self.type_name()),
            _ => {
                let mut s = self.repr();
                if s.chars().count() > 40 {
                    s = s.chars().take(37).collect::<String>() + "...";
                    if let Some(n) = self.len() {
                        let _ = write!(s, " ({n} elements)");
                    }
                }
                format!("{} {}", self.type_name(), s)
            }
        }
    }

    /// Text as `str()` and `echo` show it at top level: strings without quotes.
    pub fn to_text(&self) -> String {
        match self {
            Value::Str(s) => s.to_string(),
            _ => self.repr(),
        }
    }

    /// Text with strings quoted.
    pub fn repr(&self) -> String {
        let mut s = String::new();
        self.write_repr(&mut s);
        s
    }

    /// Like [`Value::repr`], but a component record prints every field instead of its
    /// compact form (`echo(record, full=true)`).
    pub fn repr_full(&self) -> String {
        match self {
            Value::Record(r) if r.label.is_some() => {
                let mut s = String::new();
                s.push_str(r.label.as_deref().unwrap());
                s.push(' ');
                write_fields(&mut s, r);
                s
            }
            _ => self.repr(),
        }
    }

    fn write_repr(&self, s: &mut String) {
        match self {
            Value::Undef => s.push_str("undef"),
            Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Value::Num(n) => s.push_str(&fmt_num(*n)),
            Value::Str(t) => {
                s.push('"');
                for c in t.chars() {
                    match c {
                        '"' => s.push_str("\\\""),
                        '\\' => s.push_str("\\\\"),
                        '\n' => s.push_str("\\n"),
                        '\t' => s.push_str("\\t"),
                        c => s.push(c),
                    }
                }
                s.push('"');
            }
            Value::List(l) => {
                s.push('[');
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        s.push_str(", ");
                    }
                    v.write_repr(s);
                }
                s.push(']');
            }
            Value::Nums(l) => write_nums(s, l),
            Value::Mat(m) => {
                s.push('[');
                for (i, r) in m.iter_rows().enumerate() {
                    if i > 0 {
                        s.push_str(", ");
                    }
                    write_nums(s, r);
                }
                s.push(']');
            }
            Value::Range(r) => {
                let _ = write!(s, "[{} : {} : {}]", fmt_num(r[0]), fmt_num(r[1]), fmt_num(r[2]));
            }
            Value::Record(r) => match &r.label {
                Some(label) => write_compact(s, label, r),
                None => write_fields(s, r),
            },
            Value::Func(f) => match f.as_ref() {
                FuncValue::User { def, .. } => {
                    s.push_str("function(");
                    for (i, p) in def.params.iter().enumerate() {
                        if i > 0 {
                            s.push_str(", ");
                        }
                        s.push_str(p.name.as_str());
                    }
                    s.push(')');
                }
                FuncValue::Builtin(n) => {
                    let _ = write!(s, "function {n}");
                }
            },
            Value::Module(m) => {
                let _ = write!(s, "module {}", m.def.name);
            }
            Value::Outline(o) => {
                let _ = write!(s, "outline({} points{})", o.points.len(), if o.closed { "" } else { ", open" });
            }
            Value::Frame(f) => {
                s.push_str("frame(origin = ");
                write_nums(s, &f.origin);
                s.push_str(", x = ");
                write_nums(s, &f.x);
                s.push_str(", y = ");
                write_nums(s, &f.y);
                s.push_str(", z = ");
                write_nums(s, &f.z);
                s.push(')');
            }
            Value::Scan(sc) => {
                let _ = write!(s, "scan(\"{}\")", sc.file);
            }
            Value::Unknown(_) => s.push_str("unknown"),
            Value::Between(lo, hi) => {
                let _ = write!(s, "{} to {}", fmt_num(*lo), fmt_num(*hi));
            }
        }
    }
}

fn write_nums(s: &mut String, l: &[f64]) {
    s.push('[');
    for (i, n) in l.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(&fmt_num(*n));
    }
    s.push(']');
}

/// Numbers print without noise: `3`, `0.1`, `2.5e-7`. Twelve significant digits.
pub fn fmt_num(n: f64) -> String {
    if n.is_nan() {
        return "nan".into();
    }
    if n.is_infinite() {
        return if n > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if n == 0.0 {
        return "0".into();
    }
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{}", n as i64);
    }
    let r: f64 = format!("{:.11e}", n).parse().unwrap_or(n);
    let a = r.abs();
    if !(1e-6..1e15).contains(&a) {
        return format!("{:e}", r);
    }
    format!("{}", r)
}

pub fn range_len(r: &[f64; 3]) -> usize {
    let (start, step, end) = (r[0], r[1], r[2]);
    if step == 0.0 || !step.is_finite() || !start.is_finite() || !end.is_finite() {
        return 0;
    }
    let n = (end - start) / step;
    if n < 0.0 {
        return 0;
    }
    (n + 1e-9).floor() as usize + 1
}

pub fn range_values(r: &[f64; 3]) -> impl Iterator<Item = f64> {
    let (start, step) = (r[0], r[1]);
    (0..range_len(r)).map(move |i| start + step * i as f64)
}

// ---------- equality ----------

impl PartialEq for Value {
    fn eq(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Undef, Value::Undef) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::List(a), Value::List(b)) => a == b,
            (Value::Nums(a), Value::Nums(b)) => a == b,
            (Value::Mat(a), Value::Mat(b)) => a == b,
            (Value::Range(a), Value::Range(b)) => a == b,
            (Value::Record(a), Value::Record(b)) => {
                a.fields.len() == b.fields.len() && a.fields.iter().all(|(n, v)| b.get(*n).map_or(false, |w| v == w))
            }
            (Value::Func(a), Value::Func(b)) => Arc::ptr_eq(a, b),
            (Value::Module(a), Value::Module(b)) => Arc::ptr_eq(a, b),
            (Value::Outline(a), Value::Outline(b)) => a == b,
            (Value::Frame(a), Value::Frame(b)) => a == b,
            (Value::Scan(a), Value::Scan(b)) => a == b,
            _ => false,
        }
    }
}

// ---------- arithmetic ----------

fn type_err(op: &str, a: &Value, b: &Value) -> String {
    format!("cannot apply `{op}` to {} and {}", a.describe(), b.describe())
}

fn zip_nums(op: &str, a: &Value, b: &Value, x: &[f64], y: &[f64], f: impl Fn(f64, f64) -> f64) -> Result<Vec<f64>, String> {
    if x.len() != y.len() {
        return Err(format!("cannot apply `{op}` to lists of different length: {} has {} elements, {} has {}", a.describe(), x.len(), b.describe(), y.len()));
    }
    Ok(x.iter().zip(y).map(|(p, q)| f(*p, *q)).collect())
}

fn elementwise(op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
    let (ea, eb) = (a.elements().unwrap(), b.elements().unwrap());
    if ea.len() != eb.len() {
        return Err(format!("cannot apply `{}` to lists of different length ({} and {})", op.text(), ea.len(), eb.len()));
    }
    let mut out = Vec::with_capacity(ea.len());
    for (x, y) in ea.iter().zip(&eb) {
        out.push(binary(op, x, y)?);
    }
    Ok(Value::list(out))
}

fn scale_list(a: &Value, k: f64, div: bool) -> Result<Value, String> {
    let f = |x: f64| if div { x / k } else { x * k };
    match a {
        Value::Nums(v) => Ok(Value::Nums(Arc::new(v.iter().map(|x| f(*x)).collect()))),
        Value::Mat(m) => Ok(Value::Mat(Arc::new(Mat { cols: m.cols, data: m.data.iter().map(|x| f(*x)).collect() }))),
        Value::List(l) => {
            let mut out = Vec::with_capacity(l.len());
            for v in l.iter() {
                out.push(match v {
                    Value::Num(n) => Value::Num(f(*n)),
                    v if v.is_list() => scale_list(v, k, div)?,
                    v => return Err(format!("cannot multiply {} by a number", v.describe())),
                });
            }
            Ok(Value::list(out))
        }
        _ => unreachable!(),
    }
}

// ---------- ranges ----------

/// Two finite numbers closer than `slack` times the larger one (near zero: than 1e-12).
pub(crate) fn nearly(x: f64, y: f64, slack: f64) -> bool {
    slack > 0.0 && x.is_finite() && y.is_finite() && (x - y).abs() <= (slack * x.abs().max(y.abs())).max(1e-12)
}

/// Why a condition over bands has no answer.
pub const UNDECIDED: &str = "the answer depends on where in its band the estimate lies";

/// A product of two ends: 0 times an infinite end is 0, because the end itself is never reached.
fn times(x: f64, y: f64) -> f64 {
    if x == 0.0 || y == 0.0 {
        0.0
    } else {
        x * y
    }
}

fn hull(v: impl IntoIterator<Item = f64>) -> Value {
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for x in v {
        if x.is_nan() {
            return Value::unknown(UNDECIDED);
        }
        (lo, hi) = (lo.min(x), hi.max(x));
    }
    Value::between(lo, hi)
}

/// `a op b` when at least one of them holds a range. Every result contains each value the
/// operator can give for numbers inside; a comparison is true or false only when it is so for
/// all of them. `None`: this combination cannot be followed.
fn ranged(op: BinOp, a: &Value, b: &Value) -> Option<Value> {
    let undecided = || Value::unknown(UNDECIDED);
    if let (Some((al, ah)), Some((bl, bh))) = (a.ends(), b.ends()) {
        return Some(match op {
            BinOp::Add => Value::between(al + bl, ah + bh),
            BinOp::Sub => Value::between(al - bh, ah - bl),
            BinOp::Mul => hull([times(al, bl), times(al, bh), times(ah, bl), times(ah, bh)]),
            BinOp::Div if bl > 0.0 || bh < 0.0 => hull([al / bl, al / bh, ah / bl, ah / bh]),
            BinOp::Pow => {
                let ends = [al.powf(bl), al.powf(bh), ah.powf(bl), ah.powf(bh)];
                let whole = bl == bh && bl.fract() == 0.0 && bl.abs() < 1e6;
                if al > 0.0 || (al == 0.0 && bl > 0.0) {
                    // one direction in each of the two
                    hull(ends)
                } else if whole && bl > 0.0 {
                    // odd powers rise everywhere, even ones turn at 0
                    hull(ends.into_iter().chain((al < 0.0 && ah > 0.0).then_some(0.0)))
                } else {
                    undecided()
                }
            }
            BinOp::Lt | BinOp::Ge if ah < bl => Value::Bool(op == BinOp::Lt),
            BinOp::Lt | BinOp::Ge if al >= bh => Value::Bool(op == BinOp::Ge),
            BinOp::Le | BinOp::Gt if ah <= bl => Value::Bool(op == BinOp::Le),
            BinOp::Le | BinOp::Gt if al > bh => Value::Bool(op == BinOp::Gt),
            _ => undecided(),
        });
    }
    let each = |x: &[Value], f: &dyn Fn(&Value) -> Option<Value>| Some(Value::list(x.iter().map(f).collect::<Option<Vec<_>>>()?));
    match (op, a.elements(), b.elements()) {
        (BinOp::Add | BinOp::Sub, Some(x), Some(y)) if x.len() == y.len() => Some(Value::list(x.iter().zip(&y).map(|(p, q)| binary(op, p, q).ok()).collect::<Option<Vec<_>>>()?)),
        // the scalar product of two flat vectors
        (BinOp::Mul, Some(x), Some(y)) if x.len() == y.len() && x.iter().chain(&y).all(|v| v.ends().is_some()) => {
            let mut sum = Value::Num(0.0);
            for (p, q) in x.iter().zip(&y) {
                sum = binary(BinOp::Add, &sum, &binary(BinOp::Mul, p, q).ok()?).ok()?;
            }
            Some(sum)
        }
        (BinOp::Mul | BinOp::Div, Some(x), None) if b.ends().is_some() => each(&x, &|v| binary(op, v, b).ok()),
        (BinOp::Mul, None, Some(y)) if a.ends().is_some() => each(&y, &|v| binary(op, a, v).ok()),
        _ => None,
    }
}

/// Built-in functions that carry ranges. `None`: this one cannot be followed.
pub(crate) fn ranged_call(name: &str, args: &[Value]) -> Option<Value> {
    let one = || if let [x] = args { x.ends() } else { None };
    let flat = |v: &Value| -> Option<Vec<(f64, f64)>> { v.elements()?.iter().map(|x| x.ends()).collect() };
    let square = |(lo, hi): (f64, f64)| binary(BinOp::Pow, &Value::between(lo, hi), &Value::Num(2.0)).ok()?.ends();
    match name {
        "abs" => one().map(|(lo, hi)| if lo >= 0.0 { Value::between(lo, hi) } else if hi <= 0.0 { Value::between(-hi, -lo) } else { Value::between(0.0, hi.max(-lo)) }),
        "sqrt" => one().filter(|x| x.0 >= 0.0).map(|(lo, hi)| Value::between(lo.sqrt(), hi.sqrt())),
        "round" => one().map(|(lo, hi)| Value::between(lo.round(), hi.round())),
        "floor" => one().map(|(lo, hi)| Value::between(lo.floor(), hi.floor())),
        "ceil" => one().map(|(lo, hi)| Value::between(lo.ceil(), hi.ceil())),
        "pow" => match args {
            [x, y] => binary(BinOp::Pow, x, y).ok(),
            _ => None,
        },
        "min" | "max" => {
            let list = match args {
                [x] if x.is_list() => flat(x)?,
                _ => args.iter().map(|x| x.ends()).collect::<Option<Vec<_>>>()?,
            };
            let first = *list.first()?;
            let pick = if name == "min" { f64::min } else { f64::max };
            let (lo, hi) = list.iter().fold(first, |m, x| (pick(m.0, x.0), pick(m.1, x.1)));
            Some(Value::between(lo, hi))
        }
        "sum" | "norm" => {
            let [x] = args else { return None };
            let (mut lo, mut hi) = (0.0, 0.0);
            for r in flat(x)? {
                let r = if name == "norm" { square(r)? } else { r };
                (lo, hi) = (lo + r.0, hi + r.1);
            }
            Some(if name == "norm" { Value::between(lo.sqrt(), hi.sqrt()) } else { Value::between(lo, hi) })
        }
        "dot" => match args {
            [x, y] => ranged(BinOp::Mul, x, y),
            _ => None,
        },
        "len" => match args {
            [x] => x.len().map(|n| Value::Num(n as f64)),
            _ => None,
        },
        "reverse" => match args {
            [x] => x.elements().map(|v| Value::list(v.into_iter().rev().collect())),
            _ => None,
        },
        "concat" => {
            let mut all = Vec::new();
            for x in args {
                match x.elements() {
                    Some(v) if x.is_list() => all.extend(v),
                    _ => return None,
                }
            }
            Some(Value::list(all))
        }
        _ => None,
    }
}

/// Apply a binary operator other than `&&`, `||`, `==`, `!=`.
pub fn binary(op: BinOp, a: &Value, b: &Value) -> Result<Value, String> {
    use Value::*;
    if let (Num(x), Num(y)) = (a, b) {
        let (x, y) = (*x, *y);
        return Ok(match op {
            BinOp::Add => Num(x + y),
            BinOp::Sub => Num(x - y),
            BinOp::Mul => Num(x * y),
            BinOp::Div => {
                if y == 0.0 {
                    return Err("division by zero".into());
                }
                Num(x / y)
            }
            BinOp::Mod => {
                if y == 0.0 {
                    return Err("`%` by zero".into());
                }
                Num(x % y)
            }
            BinOp::Pow => Num(x.powf(y)),
            BinOp::Lt => Bool(x < y),
            BinOp::Le => Bool(x <= y),
            BinOp::Gt => Bool(x > y),
            BinOp::Ge => Bool(x >= y),
            _ => unreachable!(),
        });
    }
    if let Unknown(_) = a {
        return Ok(a.clone());
    }
    if let Unknown(_) = b {
        return Ok(b.clone());
    }
    if a.has_range() || b.has_range() {
        return Ok(ranged(op, a, b).unwrap_or_else(|| Value::unknown(UNDECIDED)));
    }
    match op {
        BinOp::Add | BinOp::Sub => {
            let f = |x: f64, y: f64| if op == BinOp::Add { x + y } else { x - y };
            match (a, b) {
                (Nums(x), Nums(y)) => Ok(Value::Nums(Arc::new(zip_nums(op.text(), a, b, x, y, f)?))),
                (Mat(x), Mat(y)) if x.cols == y.cols => Ok(Value::Mat(Arc::new(crate::value::Mat { cols: x.cols, data: zip_nums(op.text(), a, b, &x.data, &y.data, f)? }))),
                (Str(_), _) | (_, Str(_)) if op == BinOp::Add => Err(format!("{}; to join text, use `str(a, b)`", type_err("+", a, b))),
                _ if a.is_list() && b.is_list() => elementwise(op, a, b),
                _ => Err(type_err(op.text(), a, b)),
            }
        }
        BinOp::Mul => match (a, b) {
            (Num(k), l) if l.is_list() => scale_list(l, *k, false),
            (l, Num(k)) if l.is_list() => scale_list(l, *k, false),
            (Nums(x), Nums(y)) => {
                if x.len() != y.len() {
                    return Err(format!("cannot multiply vectors of different length ({} and {})", x.len(), y.len()));
                }
                Ok(Num(x.iter().zip(y.iter()).map(|(p, q)| p * q).sum()))
            }
            (Mat(m), Nums(v)) => {
                if m.cols != v.len() {
                    return Err(format!("cannot multiply a matrix with {} columns by a vector of {} numbers", m.cols, v.len()));
                }
                Ok(Value::Nums(Arc::new(m.iter_rows().map(|r| r.iter().zip(v.iter()).map(|(p, q)| p * q).sum()).collect())))
            }
            (Nums(v), Mat(m)) => {
                if m.rows() != v.len() {
                    return Err(format!("cannot multiply a vector of {} numbers by a matrix with {} rows", v.len(), m.rows()));
                }
                Ok(Value::Nums(Arc::new((0..m.cols).map(|c| (0..v.len()).map(|r| v[r] * m.data[r * m.cols + c]).sum()).collect())))
            }
            (Mat(x), Mat(y)) => {
                if x.cols != y.rows() {
                    return Err(format!("cannot multiply a matrix with {} columns by a matrix with {} rows", x.cols, y.rows()));
                }
                let (n, k, c) = (x.rows(), x.cols, y.cols);
                let mut data = vec![0.0; n * c];
                for i in 0..n {
                    for j in 0..k {
                        let xv = x.data[i * k + j];
                        if xv != 0.0 {
                            for t in 0..c {
                                data[i * c + t] += xv * y.data[j * c + t];
                            }
                        }
                    }
                }
                Ok(Value::mat(c, data))
            }
            _ => Err(type_err("*", a, b)),
        },
        BinOp::Div => match (a, b) {
            (l, Num(k)) if l.is_list() => {
                if *k == 0.0 {
                    return Err("division by zero".into());
                }
                scale_list(l, *k, true)
            }
            _ => Err(type_err("/", a, b)),
        },
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => match (a, b) {
            (Str(x), Str(y)) => Ok(Bool(match op {
                BinOp::Lt => x < y,
                BinOp::Le => x <= y,
                BinOp::Gt => x > y,
                _ => x >= y,
            })),
            _ => Err(format!("cannot compare {} with {} using `{}`", a.describe(), b.describe(), op.text())),
        },
        _ => Err(type_err(op.text(), a, b)),
    }
}

pub fn negate(a: &Value) -> Result<Value, String> {
    match a {
        Value::Num(n) => Ok(Value::Num(-n)),
        Value::Unknown(_) => Ok(a.clone()),
        Value::Between(lo, hi) => Ok(Value::between(-hi, -lo)),
        v if v.has_range() => Ok(ranged(BinOp::Mul, v, &Value::Num(-1.0)).unwrap_or_else(|| Value::unknown(UNDECIDED))),
        v if v.is_list() => scale_list(v, -1.0, false),
        v => Err(format!("cannot negate {}", v.describe())),
    }
}

fn write_fields(s: &mut String, r: &Record) {
    s.push('{');
    for (i, (n, v)) in r.fields.iter().enumerate() {
        if i > 0 {
            s.push_str(", ");
        }
        s.push_str(n.as_str());
        s.push_str(" = ");
        v.write_repr(s);
    }
    s.push('}');
}

/// A component record in one short line: `screw(M3) {d: 3, pitch: 0.5, ... +9 fields, 9 modules}`.
/// The first few plain fields are shown; the rest are counted. Parameters are in the label.
fn write_compact(s: &mut String, label: &str, r: &Record) {
    use std::fmt::Write;
    const SHOWN: usize = 3;
    let (mut fields, mut funcs, mut modules) = (0, 0, 0);
    s.push_str(label);
    s.push_str(" {");
    let mut first = true;
    for (i, (n, v)) in r.fields.iter().enumerate() {
        match v {
            _ if n.as_str().starts_with('_') => {}
            Value::Func(_) => funcs += 1,
            Value::Module(_) => modules += 1,
            Value::Num(_) | Value::Str(_) | Value::Bool(_) if i < r.params => {}
            _ => {
                fields += 1;
                if fields > SHOWN {
                    continue;
                }
                if !first {
                    s.push_str(", ");
                }
                first = false;
                s.push_str(n.as_str());
                s.push_str(": ");
                let mut t = String::new();
                v.write_repr(&mut t);
                if t.chars().count() > 28 {
                    t = t.chars().take(25).collect::<String>() + "...";
                }
                s.push_str(&t);
            }
        }
    }
    let mut tail = Vec::new();
    if fields > SHOWN {
        tail.push(format!("+{} field{}", fields - SHOWN, if fields - SHOWN == 1 { "" } else { "s" }));
    }
    if funcs > 0 {
        tail.push(format!("{funcs} function{}", if funcs == 1 { "" } else { "s" }));
    }
    if modules > 0 {
        tail.push(format!("{modules} module{}", if modules == 1 { "" } else { "s" }));
    }
    if !tail.is_empty() {
        if !first {
            s.push_str(", ");
        }
        if fields > SHOWN {
            s.push_str("... ");
        }
        let _ = write!(s, "{}", tail.join(", "));
    }
    s.push('}');
}
