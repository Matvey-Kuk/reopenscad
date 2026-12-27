//! Built-in functions that need no geometry: maths, lists, text, statistics.
//! Outlines, frames and solving live in their own files and are registered here.

use crate::diag::{did_you_mean, Diagnostic, ErrorKind, Result, Span};
use crate::eval::{CArg, Interp};
use crate::nodeops::{cos_deg, sin_deg};
use crate::scope::Scope;
use crate::sym::{Sym, SymMap};
use crate::value::*;
use std::sync::{Arc, OnceLock};

/// Arguments of a built-in function call, bound to its declared parameters.
pub struct A<'s> {
    pub name: &'static str,
    /// One value per declared parameter (`Undef` when left out), or every argument for a
    /// function that takes any number of them.
    pub v: Vec<Value>,
    /// Which declared parameters were given.
    pub given: Vec<bool>,
    pub span: Span,
    /// `skip_unknown=` of a function that takes any number of values (min, max).
    pub skip_unknown: Option<Value>,
    /// The caller's scope, for builtins that call back into the program.
    #[allow(dead_code)]
    pub scope: &'s Arc<Scope>,
}

pub type F = fn(&mut Interp, &mut A) -> Result<Value>;

pub struct BFn {
    pub name: &'static str,
    /// Parameter names; a trailing `?` marks an optional one. `["*"]` takes any number.
    pub params: &'static [&'static str],
    pub f: F,
    /// Receives unknown values instead of passing them through.
    pub sees_unknown: bool,
    /// Shortcut for one plain number; `None` falls back to `f` (which reports the error).
    pub fast: Option<fn(f64) -> Option<f64>>,
}

const fn b(name: &'static str, params: &'static [&'static str], f: F) -> BFn {
    BFn { name, params, f, sees_unknown: false, fast: None }
}
const fn b1(name: &'static str, f: F, fast: fn(f64) -> Option<f64>) -> BFn {
    BFn { name, params: &["x"], f, sees_unknown: false, fast: Some(fast) }
}
const fn bu(name: &'static str, params: &'static [&'static str], f: F) -> BFn {
    BFn { name, params, f, sees_unknown: true, fast: None }
}

impl<'s> A<'s> {
    pub fn err(&self, kind: ErrorKind, msg: impl Into<String>) -> Box<Diagnostic> {
        Diagnostic::new(kind, self.span, format!("{}: {}", self.name, msg.into()))
    }
    pub fn ty(&self, msg: impl Into<String>) -> Box<Diagnostic> {
        self.err(ErrorKind::Type, msg)
    }
    fn pname(&self, i: usize) -> &'static str {
        builtin_fn(Sym::new(self.name)).and_then(|b| b.params.get(i)).map(|p| p.trim_end_matches('?')).unwrap_or("argument")
    }
    pub fn has(&self, i: usize) -> bool {
        self.given.get(i).copied().unwrap_or(false) && !matches!(self.v[i], Value::Undef)
    }
    pub fn num(&self, i: usize) -> Result<f64> {
        match &self.v[i] {
            Value::Num(n) => Ok(*n),
            v => Err(self.ty(format!("`{}` must be a number, got {}", self.pname(i), v.describe()))),
        }
    }
    pub fn num_or(&self, i: usize, d: f64) -> Result<f64> {
        if self.has(i) {
            self.num(i)
        } else {
            Ok(d)
        }
    }
    pub fn bool_or(&self, i: usize, d: bool) -> Result<bool> {
        if !self.has(i) {
            return Ok(d);
        }
        match &self.v[i] {
            Value::Bool(x) => Ok(*x),
            v => Err(self.ty(format!("`{}` must be true or false, got {}", self.pname(i), v.describe()))),
        }
    }
    pub fn str(&self, i: usize) -> Result<&str> {
        match &self.v[i] {
            Value::Str(s) => Ok(s),
            v => Err(self.ty(format!("`{}` must be a string, got {}", self.pname(i), v.describe()))),
        }
    }
    pub fn nums(&self, i: usize) -> Result<&[f64]> {
        match &self.v[i] {
            Value::Nums(n) => Ok(n),
            v => Err(self.ty(format!("`{}` must be a list of numbers, got {}", self.pname(i), v.describe()))),
        }
    }
    pub fn vec2(&self, i: usize) -> Result<[f64; 2]> {
        self.v[i].as_vec2().ok_or_else(|| self.ty(format!("`{}` must be a point [x, y], got {}", self.pname(i), self.v[i].describe())))
    }
    pub fn vec3(&self, i: usize) -> Result<[f64; 3]> {
        match &self.v[i] {
            Value::Nums(n) if n.len() == 3 => Ok([n[0], n[1], n[2]]),
            Value::Nums(n) if n.len() == 2 => Ok([n[0], n[1], 0.0]),
            v => Err(self.ty(format!("`{}` must be [x, y, z], got {}", self.pname(i), v.describe()))),
        }
    }
    /// A non-empty list of numbers, for statistics.
    pub fn sample(&self, i: usize) -> Result<&[f64]> {
        let n = self.nums(i)?;
        if n.is_empty() {
            return Err(self.ty("the list is empty"));
        }
        if let Some(bad) = n.iter().find(|x| !x.is_finite()) {
            return Err(self.ty(format!("the list contains {}", fmt_num(*bad))));
        }
        Ok(n)
    }
}

pub fn builtin_fn(name: Sym) -> Option<&'static BFn> {
    static MAP: OnceLock<SymMap<&'static BFn>> = OnceLock::new();
    MAP.get_or_init(|| all().iter().map(|f| (Sym::new(f.name), f)).collect()).get(&name).copied()
}

pub fn builtin_names() -> impl Iterator<Item = &'static str> {
    all().iter().map(|f| f.name)
}

fn all() -> &'static [BFn] {
    static ALL: OnceLock<Vec<BFn>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut v: Vec<BFn> = Vec::new();
        v.extend(MATH.iter().map(|f| BFn { ..*f }));
        v.extend(crate::outline::FUNCS.iter().map(|f| BFn { ..*f }));
        v.extend(crate::frames::FUNCS.iter().map(|f| BFn { ..*f }));
        v.extend(crate::solve::FUNCS.iter().map(|f| BFn { ..*f }));
        v.extend(crate::materials::FUNCS.iter().map(|f| BFn { ..*f }));
        v
    })
}

impl Clone for BFn {
    fn clone(&self) -> Self {
        BFn { ..*self }
    }
}
impl Copy for BFn {}

pub(crate) fn call_builtin(it: &mut Interp, f: &'static BFn, cargs: Vec<CArg>, sp: Span, sc: &Arc<Scope>) -> Result<Value> {
    let variadic = f.params.len() == 1 && f.params[0] == "*";
    // over whole bands nothing may read a range, or a value that depends on one, as if it
    // were settled: what cannot carry it gives an unknown value
    if it.ranges {
        if let Some(r) = cargs.iter().find_map(|c| crate::eval::find_unknown(&c.value)) {
            return Ok(Value::Unknown(r));
        }
        if cargs.iter().any(|c| c.value.has_range()) {
            let plain = cargs.iter().all(|c| c.name.is_none());
            let args: Vec<Value> = cargs.into_iter().map(|c| c.value).collect();
            return Ok(plain.then(|| ranged_call(f.name, &args)).flatten().unwrap_or_else(|| Value::unknown(UNDECIDED)));
        }
    }
    if !f.sees_unknown {
        if let Some(u) = cargs.iter().find(|c| c.value.is_unknown()) {
            return Ok(u.value.clone());
        }
    }
    let mut a = A { name: f.name, v: Vec::new(), given: Vec::new(), span: sp, skip_unknown: None, scope: sc };
    if variadic {
        for c in cargs {
            if let Some(n) = c.name {
                if n.as_str() == "skip_unknown" && matches!(f.name, "min" | "max") {
                    a.skip_unknown = Some(c.value);
                    continue;
                }
                return Err(Diagnostic::new(ErrorKind::UnknownName, c.span, format!("{}() takes plain values, not named arguments like `{n}=`", f.name)));
            }
            a.v.push(c.value);
        }
    } else {
        a.v = vec![Value::Undef; f.params.len()];
        a.given = vec![false; f.params.len()];
        let clean = |p: &'static str| p.trim_end_matches('?');
        let list = || f.params.iter().map(|p| clean(p)).collect::<Vec<_>>().join(", ");
        let mut pos = 0;
        let mut named = false;
        let npos = cargs.iter().filter(|c| c.name.is_none()).count();
        for c in cargs {
            let idx = match c.name {
                None => {
                    if named {
                        return Err(Diagnostic::new(ErrorKind::Arguments, c.span, "a positional argument cannot follow a named one"));
                    }
                    if pos >= f.params.len() {
                        return Err(Diagnostic::new(
                            ErrorKind::Arguments,
                            c.span,
                            format!("{}() takes at most {} argument{} ({}), but {npos} were given", f.name, f.params.len(), if f.params.len() == 1 { "" } else { "s" }, list()),
                        ));
                    }
                    pos += 1;
                    pos - 1
                }
                Some(n) => {
                    named = true;
                    match f.params.iter().position(|p| clean(p) == n.as_str()) {
                        Some(i) => i,
                        None => {
                            return Err(Diagnostic::new(
                                ErrorKind::UnknownName,
                                c.span,
                                format!("{}() has no parameter `{n}`{}; its parameters are {}", f.name, did_you_mean(n.as_str(), f.params.iter().map(|p| clean(p))), list()),
                            ))
                        }
                    }
                }
            };
            if a.given[idx] {
                return Err(Diagnostic::new(ErrorKind::Arguments, c.span, format!("{}(): `{}` is given twice", f.name, clean(f.params[idx]))));
            }
            a.given[idx] = true;
            a.v[idx] = c.value;
        }
        for (i, p) in f.params.iter().enumerate() {
            if !p.ends_with('?') && !a.given[i] {
                return Err(Diagnostic::new(ErrorKind::Arguments, sp, format!("{}() needs `{}`; its parameters are {}", f.name, clean(p), list())));
            }
        }
    }
    (f.f)(it, &mut a)
}

// ---------- maths ----------

macro_rules! num1 {
    ($name:ident, |$x:ident, $a:ident| $body:expr) => {
        fn $name(_: &mut Interp, $a: &mut A) -> Result<Value> {
            let $x = $a.num(0)?;
            let r: Result<f64> = $body;
            Ok(Value::Num(r?))
        }
    };
}

num1!(f_abs, |x, _a| Ok(x.abs()));
num1!(f_sign, |x, _a| Ok(if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else { 0.0 }));
num1!(f_round, |x, _a| Ok(x.round()));
num1!(f_floor, |x, _a| Ok(x.floor()));
num1!(f_ceil, |x, _a| Ok(x.ceil()));
num1!(f_sqrt, |x, a| if x < 0.0 { Err(a.ty(format!("the square root of {} is not a real number", fmt_num(x)))) } else { Ok(x.sqrt()) });
num1!(f_exp, |x, _a| Ok(x.exp()));
num1!(f_ln, |x, a| if x <= 0.0 { Err(a.ty(format!("the logarithm of {} does not exist", fmt_num(x)))) } else { Ok(x.ln()) });
num1!(f_sin, |x, _a| Ok(sin_deg(x)));
num1!(f_cos, |x, _a| Ok(cos_deg(x)));
num1!(f_tan, |x, a| {
    let c = cos_deg(x);
    if c == 0.0 {
        Err(a.ty(format!("the tangent of {} degrees is infinite", fmt_num(x))))
    } else {
        Ok(sin_deg(x) / c)
    }
});
num1!(f_asin, |x, a| if !(-1.0..=1.0).contains(&x) { Err(a.ty(format!("`x` must be between -1 and 1, got {}", fmt_num(x)))) } else { Ok(x.asin().to_degrees()) });
num1!(f_acos, |x, a| if !(-1.0..=1.0).contains(&x) { Err(a.ty(format!("`x` must be between -1 and 1, got {}", fmt_num(x)))) } else { Ok(x.acos().to_degrees()) });
num1!(f_atan, |x, _a| Ok(x.atan().to_degrees()));

fn f_log(_: &mut Interp, a: &mut A) -> Result<Value> {
    let x = a.num(0)?;
    if x <= 0.0 {
        return Err(a.ty(format!("the logarithm of {} does not exist", fmt_num(x))));
    }
    if a.has(1) {
        let base = a.num(1)?;
        if base <= 0.0 || base == 1.0 {
            return Err(a.ty("`base` must be greater than 0 and not 1"));
        }
        return Ok(Value::Num(x.ln() / base.ln()));
    }
    Ok(Value::Num(x.log10()))
}

fn f_atan2(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Num(a.num(0)?.atan2(a.num(1)?).to_degrees()))
}

fn f_pow(_: &mut Interp, a: &mut A) -> Result<Value> {
    let r = a.num(0)?.powf(a.num(1)?);
    if r.is_nan() {
        return Err(a.ty(format!("{} to the power {} is not a real number", fmt_num(a.num(0)?), fmt_num(a.num(1)?))));
    }
    Ok(Value::Num(r))
}

fn minmax(a: &mut A, max: bool) -> Result<Value> {
    let single;
    let xs: &[Value] = if a.v.len() == 1 && a.v[0].is_list() {
        single = a.v[0].elements().unwrap();
        &single
    } else {
        &a.v
    };
    if xs.is_empty() {
        return Err(a.ty("needs at least one number"));
    }
    let skip = match &a.skip_unknown {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(v) => return Err(a.ty(format!("`skip_unknown` must be true or false, got {}", v.describe()))),
    };
    // With skip_unknown=true unknown values are left out and a grid (heights()) is read as
    // one flat sample; otherwise one unknown value makes the result unknown.
    fn walk(v: &Value, skip: bool, max: bool, best: &mut f64, unknown: &mut Option<Arc<str>>) -> bool {
        let mut take = |n: f64| {
            if best.is_nan() || (max && n > *best) || (!max && n < *best) {
                *best = n;
            }
        };
        match v {
            Value::Num(n) => take(*n),
            Value::Unknown(r) => {
                if unknown.is_none() {
                    *unknown = Some(r.clone());
                }
            }
            Value::Nums(l) if skip => l.iter().for_each(|n| take(*n)),
            Value::Mat(m) if skip => m.data.iter().for_each(|n| take(*n)),
            Value::List(l) if skip => return l.iter().all(|x| walk(x, skip, max, best, unknown)),
            _ => return false,
        }
        true
    }
    let mut best = f64::NAN;
    let mut unknown = None;
    for x in xs {
        if !walk(x, skip, max, &mut best, &mut unknown) {
            // an unknown cell anywhere (a grid of heights) decides the answer before the
            // complaint about rows
            fn deep(v: &Value) -> Option<Arc<str>> {
                match v {
                    Value::Unknown(r) => Some(r.clone()),
                    Value::List(l) => l.iter().find_map(deep),
                    _ => None,
                }
            }
            if let (false, Some(r)) = (skip, xs.iter().find_map(deep)) {
                unknown = Some(r);
                break;
            }
            return Err(a.ty(format!("takes numbers, or one list of numbers, got {}", x.describe())));
        }
    }
    if skip {
        if best.is_nan() {
            return Ok(Value::unknown(&format!("{}: every value is unknown", a.name)));
        }
        return Ok(Value::Num(best));
    }
    if let Some(r) = unknown {
        return Ok(Value::unknown(&format!("{}: one of the values is unknown ({r}); pass skip_unknown=true to leave such values out", a.name)));
    }
    Ok(Value::Num(best))
}
fn f_min(_: &mut Interp, a: &mut A) -> Result<Value> {
    minmax(a, false)
}
fn f_max(_: &mut Interp, a: &mut A) -> Result<Value> {
    minmax(a, true)
}

fn f_norm(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Num(a.nums(0)?.iter().map(|x| x * x).sum::<f64>().sqrt()))
}

fn f_cross(_: &mut Interp, a: &mut A) -> Result<Value> {
    let (x, y) = (a.nums(0)?, a.nums(1)?);
    match (x.len(), y.len()) {
        (3, 3) => Ok(Value::vec3([x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]])),
        (2, 2) => Ok(Value::Num(x[0] * y[1] - x[1] * y[0])),
        _ => Err(a.ty(format!("takes two 3D vectors (or two 2D ones), got lengths {} and {}", x.len(), y.len()))),
    }
}

fn f_dot(_: &mut Interp, a: &mut A) -> Result<Value> {
    let (x, y) = (a.nums(0)?, a.nums(1)?);
    if x.len() != y.len() {
        return Err(a.ty(format!("the vectors have different lengths ({} and {})", x.len(), y.len())));
    }
    Ok(Value::Num(x.iter().zip(y).map(|(p, q)| p * q).sum()))
}

fn f_transpose(_: &mut Interp, a: &mut A) -> Result<Value> {
    match &a.v[0] {
        Value::Mat(m) => {
            let (r, c) = (m.rows(), m.cols);
            let mut d = Vec::with_capacity(r * c);
            for j in 0..c {
                for i in 0..r {
                    d.push(m.data[i * c + j]);
                }
            }
            Ok(Value::mat(r, d))
        }
        v => Err(a.ty(format!("`m` must be a matrix (a list of equal-length number rows), got {}", v.describe()))),
    }
}

// ---------- lists and text ----------

fn f_len(_: &mut Interp, a: &mut A) -> Result<Value> {
    match &a.v[0] {
        Value::Str(s) => Ok(Value::Num(s.chars().count() as f64)),
        Value::Outline(o) => Ok(Value::Num(o.points.len() as f64)),
        Value::Range(r) => Ok(Value::Num(range_len(r) as f64)),
        v => match v.len() {
            Some(n) => Ok(Value::Num(n as f64)),
            None => Err(a.ty(format!("takes a list or a string, got {}", v.describe()))),
        },
    }
}

fn f_concat(_: &mut Interp, a: &mut A) -> Result<Value> {
    // compact fast paths
    if a.v.iter().all(|v| matches!(v, Value::Nums(_))) {
        let mut out = Vec::with_capacity(a.v.iter().map(|v| v.len().unwrap()).sum());
        for v in &a.v {
            out.extend_from_slice(v.as_nums().unwrap());
        }
        return Ok(Value::nums(out));
    }
    let cols = a.v.iter().find_map(|v| if let Value::Mat(m) = v { Some(m.cols) } else { None });
    if let Some(cols) = cols {
        if a.v.iter().all(|v| matches!(v, Value::Mat(m) if m.cols == cols) || matches!(v, Value::Nums(n) if n.is_empty())) {
            let mut out = Vec::new();
            for v in &a.v {
                if let Value::Mat(m) = v {
                    out.extend_from_slice(&m.data);
                }
            }
            return Ok(Value::mat(cols, out));
        }
    }
    let mut out = Vec::new();
    for v in &a.v {
        match v {
            v if v.is_list() => out.extend(v.elements().unwrap()),
            Value::Range(_) => out.extend(v.elements().unwrap()),
            v => out.push(v.clone()),
        }
    }
    Ok(Value::list(out))
}

fn cmp_values(x: &Value, y: &Value) -> Option<std::cmp::Ordering> {
    match (x, y) {
        (Value::Num(p), Value::Num(q)) => p.partial_cmp(q),
        (Value::Str(p), Value::Str(q)) => Some(p.cmp(q)),
        (Value::Bool(p), Value::Bool(q)) => Some(p.cmp(q)),
        (p, q) if p.is_list() && q.is_list() => {
            let (ep, eq) = (p.elements()?, q.elements()?);
            for (u, w) in ep.iter().zip(&eq) {
                match cmp_values(u, w)? {
                    std::cmp::Ordering::Equal => {}
                    o => return Some(o),
                }
            }
            Some(ep.len().cmp(&eq.len()))
        }
        _ => None,
    }
}

fn f_sort(_: &mut Interp, a: &mut A) -> Result<Value> {
    match &a.v[0] {
        Value::Nums(n) => {
            if n.iter().any(|x| x.is_nan()) {
                return Err(a.ty("the list contains nan"));
            }
            let mut v = n.to_vec();
            v.sort_by(|p, q| p.partial_cmp(q).unwrap());
            Ok(Value::nums(v))
        }
        v if v.is_list() => {
            let mut e = v.elements().unwrap();
            let mut bad = false;
            e.sort_by(|p, q| {
                cmp_values(p, q).unwrap_or_else(|| {
                    bad = true;
                    std::cmp::Ordering::Equal
                })
            });
            if bad {
                return Err(a.ty("the elements cannot be compared with each other; sort numbers, strings, or lists of them"));
            }
            Ok(Value::list(e))
        }
        v => Err(a.ty(format!("takes a list, got {}", v.describe()))),
    }
}

fn f_reverse(_: &mut Interp, a: &mut A) -> Result<Value> {
    match &a.v[0] {
        Value::Str(s) => Ok(Value::Str(Arc::from(s.chars().rev().collect::<String>()))),
        v if v.is_list() => {
            let mut e = v.elements().unwrap();
            e.reverse();
            Ok(Value::list(e))
        }
        v => Err(a.ty(format!("takes a list or a string, got {}", v.describe()))),
    }
}

fn f_sum(_: &mut Interp, a: &mut A) -> Result<Value> {
    match &a.v[0] {
        Value::Nums(n) => Ok(Value::Num(n.iter().sum())),
        Value::Mat(m) => {
            let mut s = vec![0.0; m.cols];
            for r in m.iter_rows() {
                for (x, y) in s.iter_mut().zip(r) {
                    *x += y;
                }
            }
            Ok(Value::nums(s))
        }
        v if v.is_list() => {
            let e = v.elements().unwrap();
            let mut acc = e[0].clone();
            for x in &e[1..] {
                acc = binary(crate::ast::BinOp::Add, &acc, x).map_err(|m| a.ty(m))?;
            }
            Ok(acc)
        }
        v => Err(a.ty(format!("takes a list of numbers or of vectors, got {}", v.describe()))),
    }
}

/// `lookup(key, table)`: linear interpolation in a table of `[key, value]` rows.
/// Outside the table the nearest end value is used.
fn f_lookup(_: &mut Interp, a: &mut A) -> Result<Value> {
    let x = a.num(0)?;
    let m = match &a.v[1] {
        Value::Mat(m) if m.cols == 2 => m.clone(),
        v => return Err(a.ty(format!("`table` must be a list of [key, value] pairs, got {}", v.describe()))),
    };
    let (mut lo, mut hi): (Option<(f64, f64)>, Option<(f64, f64)>) = (None, None);
    for r in m.iter_rows() {
        let (k, v) = (r[0], r[1]);
        if k <= x && lo.map_or(true, |l| k > l.0) {
            lo = Some((k, v));
        }
        if k >= x && hi.map_or(true, |h| k < h.0) {
            hi = Some((k, v));
        }
    }
    Ok(Value::Num(match (lo, hi) {
        (Some(l), Some(h)) => {
            if h.0 == l.0 {
                l.1
            } else {
                l.1 + (h.1 - l.1) * (x - l.0) / (h.0 - l.0)
            }
        }
        (Some(l), None) => l.1,
        (None, Some(h)) => h.1,
        (None, None) => return Err(a.ty("the table is empty")),
    }))
}

/// `search(value, list, col=)`: indexes of every element equal to `value`
/// (or whose column `col` is). In a string, the positions of a substring.
fn f_search(_: &mut Interp, a: &mut A) -> Result<Value> {
    let col = if a.has(2) { Some(a.num(2)?) } else { None };
    match (&a.v[0], &a.v[1]) {
        (Value::Str(needle), Value::Str(hay)) if col.is_none() => {
            if needle.is_empty() {
                return Err(a.ty("cannot search for an empty string"));
            }
            let hc: Vec<char> = hay.chars().collect();
            let nc: Vec<char> = needle.chars().collect();
            let mut out = Vec::new();
            if nc.len() <= hc.len() {
                for i in 0..=hc.len() - nc.len() {
                    if hc[i..i + nc.len()] == nc[..] {
                        out.push(i as f64);
                    }
                }
            }
            Ok(Value::nums(out))
        }
        (needle, hay) if hay.is_list() => {
            let mut out = Vec::new();
            for (i, e) in hay.elements().unwrap().iter().enumerate() {
                let hit = match col {
                    None => e == needle,
                    Some(c) => {
                        if c < 0.0 || c.fract() != 0.0 {
                            return Err(a.ty("`col` must be a whole number, 0 or more"));
                        }
                        match e.get(c as usize) {
                            Some(x) => &x == needle,
                            None => return Err(a.err(ErrorKind::Index, format!("element {i} has no column {}", fmt_num(c)))),
                        }
                    }
                };
                if hit {
                    out.push(i as f64);
                }
            }
            Ok(Value::nums(out))
        }
        (_, v) => Err(a.ty(format!("`list` must be a list (or a string, when searching for text), got {}", v.describe()))),
    }
}

fn f_str(_: &mut Interp, a: &mut A) -> Result<Value> {
    let mut s = String::new();
    for v in &a.v {
        s.push_str(&v.to_text());
    }
    Ok(Value::Str(Arc::from(s)))
}

fn f_chr(_: &mut Interp, a: &mut A) -> Result<Value> {
    let mut s = String::new();
    let mut push = |n: f64| -> Result<()> {
        match char::from_u32(n as u32) {
            Some(c) if n >= 0.0 && n.fract() == 0.0 => {
                s.push(c);
                Ok(())
            }
            _ => Err(Diagnostic::new(ErrorKind::Type, a.span, format!("chr: {} is not a character code", fmt_num(n)))),
        }
    };
    for v in &a.v {
        match v {
            Value::Num(n) => push(*n)?,
            Value::Nums(l) => {
                for n in l.iter() {
                    push(*n)?
                }
            }
            v => return Err(a.ty(format!("takes character codes, got {}", v.describe()))),
        }
    }
    Ok(Value::Str(Arc::from(s)))
}

fn f_ord(_: &mut Interp, a: &mut A) -> Result<Value> {
    let s = a.str(0)?;
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) => Ok(Value::Num(c as u32 as f64)),
        _ => Err(a.ty(format!("takes one character, got a string of {}", s.chars().count()))),
    }
}

fn f_is_undef(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(matches!(a.v[0], Value::Undef)))
}
fn f_is_num(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(matches!(a.v[0], Value::Num(n) if !n.is_nan())))
}
fn f_is_bool(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(matches!(a.v[0], Value::Bool(_))))
}
fn f_is_string(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(matches!(a.v[0], Value::Str(_))))
}
fn f_is_list(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(a.v[0].is_list()))
}
fn f_is_function(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(matches!(a.v[0], Value::Func(_))))
}
fn f_is_unknown(_: &mut Interp, a: &mut A) -> Result<Value> {
    Ok(Value::Bool(a.v[0].is_unknown()))
}

// ---------- statistics ----------

fn sorted(n: &[f64]) -> Vec<f64> {
    let mut v = n.to_vec();
    v.sort_by(|p, q| p.partial_cmp(q).unwrap());
    v
}

fn percentile_sorted(v: &[f64], p: f64) -> f64 {
    let pos = p / 100.0 * (v.len() - 1) as f64;
    let i = pos.floor() as usize;
    let f = pos - i as f64;
    if i + 1 < v.len() {
        v[i] + (v[i + 1] - v[i]) * f
    } else {
        v[v.len() - 1]
    }
}

/// Statistics over measurements. An unknown value in the list (a missing cell of heights())
/// makes the result unknown, unless `skip_unknown=true`: then unknown values are left out
/// and a grid is read as one flat sample. Returns the value to answer with, if decided here.
fn known_sample(a: &mut A, skip_idx: usize) -> Result<Option<Value>> {
    fn first_unknown(v: &Value) -> Option<Arc<str>> {
        match v {
            Value::Unknown(r) => Some(r.clone()),
            Value::List(l) => l.iter().find_map(first_unknown),
            _ => None,
        }
    }
    fn flatten(v: &Value, out: &mut Vec<f64>) -> bool {
        match v {
            Value::Num(n) => out.push(*n),
            Value::Nums(l) => out.extend_from_slice(l),
            Value::Mat(m) => out.extend_from_slice(&m.data),
            Value::List(l) => return l.iter().all(|x| flatten(x, out)),
            Value::Unknown(_) => {}
            _ => return false,
        }
        true
    }
    let skip = match (a.has(skip_idx), &a.v[skip_idx]) {
        (false, _) => false,
        (true, Value::Bool(b)) => *b,
        (true, v) => return Err(a.ty(format!("`skip_unknown` must be true or false, got {}", v.describe()))),
    };
    if !skip {
        return Ok(first_unknown(&a.v[0]).map(|r| Value::unknown(&format!("{}: the list holds an unknown value ({r}); pass skip_unknown=true to leave such values out", a.name))));
    }
    let mut flat = Vec::new();
    if !flatten(&a.v[0], &mut flat) {
        return Ok(None); // not numbers: the function reports it
    }
    if flat.is_empty() {
        return Ok(Some(Value::unknown(&format!("{}: every value is unknown", a.name))));
    }
    a.v[0] = Value::nums(flat);
    Ok(None)
}

fn f_median(_: &mut Interp, a: &mut A) -> Result<Value> {
    if let Some(v) = known_sample(a, 1)? {
        return Ok(v);
    }
    Ok(Value::Num(percentile_sorted(&sorted(a.sample(0)?), 50.0)))
}

fn f_mean(_: &mut Interp, a: &mut A) -> Result<Value> {
    if let Some(v) = known_sample(a, 1)? {
        return Ok(v);
    }
    match &a.v[0] {
        Value::Mat(m) => {
            let mut s = vec![0.0; m.cols];
            for r in m.iter_rows() {
                for (x, y) in s.iter_mut().zip(r) {
                    *x += y;
                }
            }
            let n = m.rows() as f64;
            Ok(Value::nums(s.into_iter().map(|x| x / n).collect()))
        }
        _ => {
            let n = a.sample(0)?;
            Ok(Value::Num(n.iter().sum::<f64>() / n.len() as f64))
        }
    }
}

fn f_percentile(_: &mut Interp, a: &mut A) -> Result<Value> {
    if let Some(v) = known_sample(a, 2)? {
        return Ok(v);
    }
    let p = a.num(1)?;
    if !(0.0..=100.0).contains(&p) {
        return Err(a.ty(format!("`p` goes from 0 to 100, got {}", fmt_num(p))));
    }
    Ok(Value::Num(percentile_sorted(&sorted(a.sample(0)?), p)))
}

/// Sample standard deviation (divides by n - 1); 0 for a single value.
fn f_stddev(_: &mut Interp, a: &mut A) -> Result<Value> {
    if let Some(v) = known_sample(a, 1)? {
        return Ok(v);
    }
    let n = a.sample(0)?;
    if n.len() < 2 {
        return Ok(Value::Num(0.0));
    }
    let mean = n.iter().sum::<f64>() / n.len() as f64;
    let var = n.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / (n.len() - 1) as f64;
    Ok(Value::Num(var.sqrt()))
}

/// `histogram(values, bins=10)`: rows of `[from, to, count]` over the range of the values.
fn f_histogram(_: &mut Interp, a: &mut A) -> Result<Value> {
    let n = a.sample(0)?;
    let bins = a.num_or(1, 10.0)?;
    if bins < 1.0 || bins.fract() != 0.0 || bins > 1e6 {
        return Err(a.ty("`bins` must be a whole number of 1 or more"));
    }
    let bins = bins as usize;
    let (lo, hi) = n.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(*x), h.max(*x)));
    let w = if hi > lo { (hi - lo) / bins as f64 } else { 1.0 };
    let mut counts = vec![0.0; bins];
    for x in n {
        let i = (((x - lo) / w) as usize).min(bins - 1);
        counts[i] += 1.0;
    }
    let mut d = Vec::with_capacity(bins * 3);
    for (i, c) in counts.iter().enumerate() {
        d.extend_from_slice(&[lo + w * i as f64, lo + w * (i + 1) as f64, *c]);
    }
    Ok(Value::mat(3, d))
}

static MATH: &[BFn] = &[
    b1("abs", f_abs, |x| Some(x.abs())),
    b("sign", &["x"], f_sign),
    bu("min", &["*"], f_min),
    bu("max", &["*"], f_max),
    b1("round", f_round, |x| Some(x.round())),
    b1("floor", f_floor, |x| Some(x.floor())),
    b1("ceil", f_ceil, |x| Some(x.ceil())),
    b1("sqrt", f_sqrt, |x| if x >= 0.0 { Some(x.sqrt()) } else { None }),
    b("pow", &["x", "y"], f_pow),
    b1("exp", f_exp, |x| Some(x.exp())),
    b("ln", &["x"], f_ln),
    b("log", &["x", "base?"], f_log),
    b1("sin", f_sin, |x| Some(sin_deg(x))),
    b1("cos", f_cos, |x| Some(cos_deg(x))),
    b("tan", &["x"], f_tan),
    b("asin", &["x"], f_asin),
    b("acos", &["x"], f_acos),
    b("atan", &["x"], f_atan),
    b("atan2", &["y", "x"], f_atan2),
    b("norm", &["v"], f_norm),
    b("cross", &["a", "b"], f_cross),
    b("dot", &["a", "b"], f_dot),
    b("transpose", &["m"], f_transpose),
    b("len", &["x"], f_len),
    b("concat", &["*"], f_concat),
    b("sort", &["list"], f_sort),
    b("reverse", &["list"], f_reverse),
    b("sum", &["list"], f_sum),
    b("lookup", &["key", "table"], f_lookup),
    b("search", &["value", "list", "col?"], f_search),
    bu("str", &["*"], f_str),
    b("chr", &["*"], f_chr),
    b("ord", &["c"], f_ord),
    bu("is_undef", &["x"], f_is_undef),
    bu("is_num", &["x"], f_is_num),
    bu("is_bool", &["x"], f_is_bool),
    bu("is_string", &["x"], f_is_string),
    bu("is_list", &["x"], f_is_list),
    bu("is_function", &["x"], f_is_function),
    bu("is_unknown", &["x"], f_is_unknown),
    b("median", &["list", "skip_unknown?"], f_median),
    b("mean", &["list", "skip_unknown?"], f_mean),
    b("percentile", &["list", "p", "skip_unknown?"], f_percentile),
    b("stddev", &["list", "skip_unknown?"], f_stddev),
    b("histogram", &["list", "bins?"], f_histogram),
];
