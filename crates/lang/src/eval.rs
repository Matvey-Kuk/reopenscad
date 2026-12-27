//! The evaluator: expressions to values, statements to geometry nodes and scene items.

use crate::ast::*;
use crate::diag::{did_you_mean, Diagnostic, ErrorKind, Files, Result, Span};
use crate::funcs;
use crate::host::{Avail, Host, HostCall, HostFn, HostReply};
use crate::ir::*;
use crate::nodeops::{self, Finish};
use crate::parser::Loader;
use crate::scope::{find_func, find_module, visible_defs, Lookup, Scope};
use crate::sym::{Sym, SymMap, SymSet};
use crate::table::{self, alias_hint, coerce, Builtin, Class, Def, Dim, Kids, P};
use crate::value::*;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

const FLOW_USAGE: &str = "`flow(\"cooling\") { fan(\"fan\", at=frame([0, 0, 0], [0, 0, 0]), d=38, hub=16, free=13.6, pressure=32); gate(\"exit\", at=frame([0, 0, 60], [0, 0, 0]), size=[20, 10]); }`";
const LOADS_USAGE: &str = "`loads(\"shelf\", lasting=\"sustained\") { fix(\"Arm\", on=\"Wall\"); force(\"Arm\", [0, 0, -weight_of(kg=2)], in=[[90, -8, 9], [100, 8, 10]]); }`";

pub(crate) struct ChildCtx {
    call: Arc<ModuleCall>,
    scope: Arc<Scope>,
    outer: Option<Rc<ChildCtx>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Design,
    /// Evaluating a deferred check or a command-line expression.
    Check,
    /// Running a measurement file.
    Measure,
}

/// Symbols the evaluator compares against.
pub(crate) struct Syms {
    pub fn_: Sym,
    pub fe: Sym,
    pub children_count: Sym,
    pub children: Sym,
    pub echo: Sym,
    pub assert: Sym,
    pub condition: Sym,
    pub label: Sym,
    /// `$grid`, `$safety`, `$material`, `$overhang`, `$bridge`, `$hole`: one value for the whole design.
    pub settings: [Sym; 6],
    pub setup: Vec<Sym>,
    pub builtins: SymMap<&'static Builtin>,
    pub host: SymMap<&'static HostFn>,
}

pub(crate) fn syms() -> &'static Syms {
    static S: OnceLock<Syms> = OnceLock::new();
    S.get_or_init(|| Syms {
        fn_: Sym::new("$fn"),
        fe: Sym::new("$fe"),
        children_count: Sym::new("$children"),
        children: Sym::new("children"),
        echo: Sym::new("echo"),
        assert: Sym::new("assert"),
        condition: Sym::new("condition"),
        label: Sym::new("label"),
        settings: [Sym::new("$grid"), Sym::new("$safety"), Sym::new("$material"), Sym::new("$overhang"), Sym::new("$bridge"), Sym::new("$hole")],
        setup: table::LOADS_STATEMENTS.iter().chain(table::FLOW_STATEMENTS).chain(table::LIGHTEN_STATEMENTS).map(|n| Sym::new(n)).collect(),
        builtins: table::BUILTINS.iter().map(|b| (Sym::new(b.name), b)).collect(),
        host: crate::host::HOST_FUNCTIONS.iter().map(|b| (Sym::new(b.name), b)).collect(),
    })
}

/// A transform that encloses the statement being evaluated, outside any part.
struct Xf {
    b: &'static Builtin,
    args: Args,
    src: SourceId,
    fe: f64,
    fn_: u32,
    /// Places its children more than once.
    multi: bool,
}

#[derive(Default)]
pub(crate) struct SceneOut {
    pub parts: Vec<Part>,
    pub assemblies: Vec<Assembly>,
    pub joints: Vec<Joint>,
    pub states: Vec<State>,
    pub animations: Vec<Animation>,
    pub splits: Vec<Split>,
    pub lightens: Vec<crate::ir::Lighten>,
    pub loads: Vec<Loads>,
    pub flows: Vec<Flow>,
    pub checks: Vec<Check>,
    pub rows: Vec<Row>,
    pub displays: Vec<Display>,
    pub echoes: Vec<Echo>,
    pub background: Vec<Node>,
    pub warnings: Vec<Diagnostic>,
}

/// One evaluated call argument.
pub(crate) struct CArg {
    pub name: Option<Sym>,
    pub value: Value,
    pub span: Span,
}

pub(crate) struct Interp<'a> {
    pub host: &'a dyn Host,
    pub loader: &'a dyn Loader,
    pub files: &'a Files,
    pub sources: &'a [Span],
    pub var_names: Arc<SymSet>,
    pub specials: Vec<(Sym, Value)>,
    children: Option<Rc<ChildCtx>>,
    depth: usize,
    pub max_depth: usize,
    pub mode: Mode,
    pub check_state: String,
    /// Point reported by the last host measurement.
    pub last_at: Option<[f64; 3]>,
    /// The places of the latest measurement that reported any.
    pub last_marks: Vec<crate::host::Mark>,
    /// Estimates read so far (value, band), so that a report can show `1.6 ± 0.1`.
    pub bands: Vec<(f64, [f64; 2])>,
    /// Top-level assignments that `-D` replaces: file, line, name, value. A file that is
    /// included by the design and by a file it uses holds one variable, not two.
    pub fixed: Vec<(String, u32, Sym, Value)>,
    /// The condition is being proved over whole bands: the host answers with ranges.
    pub ranges: bool,
    /// Paths made by helix(), kept alive so that sweep() can recognise them: (points, [d, pitch, turns]).
    pub helices: Vec<(Arc<crate::value::Mat>, [f64; 3])>,
    /// Lists a host function returned while reading measurements (checks, measurement files,
    /// command-line expressions), with the function's name. An index past the end of one of
    /// these is an unknown value there, not an error: a ray that misses has no first hit.
    pub host_lists: Vec<(Value, &'static str)>,
    pub cancel: Option<Arc<AtomicBool>>,
    ticks: u32,
    pub out: SceneOut,
    xforms: Vec<Xf>,
    /// Every enclosing transform, also inside parts: `%` background shapes keep their place.
    all_xforms: Vec<Xf>,
    /// Enclosing operations that a part may not sit in.
    op_stack: Vec<&'static str>,
    in_part: Option<String>,
    /// The assembly being written, by name.
    assembly: Option<String>,
    joint: Option<Joint>,
    state: Option<State>,
    animation: Option<Animation>,
    /// The `loads()` block being read.
    loads: Option<Loads>,
    /// The `flow()` block being read.
    flow: Option<Flow>,
    /// The `lighten()` being read.
    lighten: Option<crate::ir::Lighten>,
    /// Set where geometry cannot be built, with the reason.
    pub no_geometry: Option<&'static str>,
    used: HashMap<usize, Arc<Scope>>,
    pub root: Arc<Scope>,
    k: &'static Syms,
}

fn err(kind: ErrorKind, span: Span, msg: impl Into<String>) -> Box<Diagnostic> {
    Diagnostic::new(kind, span, msg)
}

/// `in=` of a setup: a box, its corners put in order.
fn setup_box(name: &str, b: &Value, sp: Span) -> Result<([f64; 3], [f64; 3])> {
    match b {
        Value::Mat(m) if m.rows() == 2 && m.cols == 3 && m.data.iter().all(|x| x.is_finite()) => {
            let (a, b) = (m.row(0), m.row(1));
            Ok(([0, 1, 2].map(|i| a[i].min(b[i])), [0, 1, 2].map(|i| a[i].max(b[i]))))
        }
        b => Err(err(ErrorKind::Type, sp, format!("{name}(): `in` must be a box [[x0, y0, z0], [x1, y1, z1]], got {}", b.describe()))),
    }
}

fn geometry_stmt(s: &Stmt) -> bool {
    !matches!(s, Stmt::Assign(..) | Stmt::Def | Stmt::Use(..))
}

impl<'a> Interp<'a> {
    pub fn new(host: &'a dyn Host, loader: &'a dyn Loader, files: &'a Files, sources: &'a [Span], var_names: Arc<SymSet>) -> Self {
        Interp {
            host,
            loader,
            files,
            sources,
            var_names,
            specials: Vec::new(),
            children: None,
            depth: 0,
            max_depth: 4000,
            mode: Mode::Design,
            check_state: String::new(),
            last_at: None,
            last_marks: Vec::new(),
            bands: Vec::new(),
            fixed: Vec::new(),
            ranges: false,
            helices: Vec::new(),
            host_lists: Vec::new(),
            cancel: None,
            ticks: 0,
            out: SceneOut::default(),
            xforms: Vec::new(),
            all_xforms: Vec::new(),
            op_stack: Vec::new(),
            in_part: None,
            assembly: None,
            joint: None,
            state: None,
            animation: None,
            loads: None,
            flow: None,
            lighten: None,
            no_geometry: None,
            used: HashMap::new(),
            root: Arc::new(Scope::new(None, crate::scope::NameTable::new(Vec::new()), None, Vec::new())),
            k: syms(),
        }
    }

    fn enter(&mut self, span: Span) -> Result<()> {
        self.depth += 1;
        if self.depth > self.max_depth {
            return Err(err(ErrorKind::Recursion, span, format!("recursion is more than {} calls deep; it probably never stops", self.max_depth)));
        }
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks & 0x3ff == 0 {
            if let Some(c) = &self.cancel {
                if c.load(Ordering::Relaxed) {
                    return Err(err(ErrorKind::Cancelled, span, "cancelled"));
                }
            }
        }
        Ok(())
    }

    /// `$grid`, `$safety`, `$material` and `$overhang` hold for the whole design: only the top level sets them,
    /// so that `-D` always wins.
    fn no_setting(&self, name: Sym, sp: Span) -> Result<()> {
        if self.k.settings.contains(&name) {
            let example = match name.as_str() {
                "$grid" => "$grid = 0.5;",
                "$safety" => "$safety = 3;",
                "$overhang" => "$overhang = 50;",
                "$bridge" => "$bridge = 20;",
                "$hole" => "$hole = 8;",
                _ => "$material = material(\"PETG\", infill=40, walls=3);",
            };
            let own = if name.as_str() == "$material" { "; one part takes `part(..., material=)`" } else { "" };
            return Err(err(ErrorKind::Scene, sp, format!("`{name}` holds for the whole design; set it once at the top level of the design file, `{example}`, or with -D{own}")));
        }
        Ok(())
    }

    pub fn special(&self, name: Sym) -> Option<&Value> {
        self.specials.iter().rev().find(|(n, _)| *n == name).map(|(_, v)| v)
    }

    /// `$fe` and `$fn` in effect.
    pub fn resolution(&self, span: Span) -> Result<(f64, u32)> {
        let fe = match self.special(self.k.fe) {
            None => 0.02,
            Some(Value::Num(n)) if *n > 0.0 && n.is_finite() => *n,
            Some(v) => return Err(err(ErrorKind::Type, span, format!("`$fe` must be a number greater than 0 (mm of curve error), got {}", v.describe()))),
        };
        let fn_ = match self.special(self.k.fn_) {
            None => 0,
            Some(Value::Num(n)) if *n >= 0.0 && n.is_finite() => n.round() as u32,
            Some(v) => return Err(err(ErrorKind::Type, span, format!("`$fn` must be a number of segments, 0 or more, got {}", v.describe()))),
        };
        if fn_ != 0 && fn_ < 3 {
            return Err(err(ErrorKind::Type, span, format!("`$fn` must be 0 (follow `$fe`) or at least 3, got {fn_}")));
        }
        Ok((fe, fn_))
    }

    // =====================================================================
    // expressions
    // =====================================================================

    pub fn eval(&mut self, e: &Expr, sc: &Arc<Scope>) -> Result<Value> {
        match e {
            Expr::Num(n) => Ok(Value::Num(*n)),
            Expr::Str(s) => Ok(Value::Str(s.clone())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Undef => Ok(Value::Undef),
            Expr::Var(name, sp) => self.var(*name, *sp, sc),
            Expr::Special(name, sp) => match self.special(*name) {
                Some(v) => Ok(v.clone()),
                None if *name == self.k.fn_ => Ok(Value::Num(0.0)),
                None if *name == self.k.fe => Ok(Value::Num(0.02)),
                None if *name == self.k.children_count => Ok(Value::Num(0.0)),
                // chosen by the solver, 2, none, 45
                None if *name == self.k.settings[1] => Ok(Value::Num(2.0)),
                None if *name == self.k.settings[3] => Ok(Value::Num(45.0)),
                // the longest bridge and the largest hole that print without supports, mm
                None if *name == self.k.settings[4] => Ok(Value::Num(10.0)),
                None if *name == self.k.settings[5] => Ok(Value::Num(5.0)),
                None if self.k.settings.contains(name) => Ok(Value::Undef),
                None => Err(err(
                    ErrorKind::UnknownName,
                    *sp,
                    format!("unknown special variable `{name}`; the built-in ones are `$fe`, `$fn`, `$children`, `$grid`, `$safety`, `$material`, `$overhang`, `$bridge` and `$hole`"),
                )),
            },
            Expr::List(items, _) => self.list(items, sc),
            Expr::Range(a, step, b, sp) => {
                let num = |me: &mut Self, e: &Expr, what: &str| -> Result<f64> {
                    match me.eval(e, sc)? {
                        Value::Num(n) if n.is_finite() => Ok(n),
                        v => Err(err(ErrorKind::Type, *sp, format!("the {what} of a range must be a number, got {}", v.describe()))),
                    }
                };
                let start = num(self, a, "start")?;
                let step = match step {
                    Some(s) => num(self, s, "step")?,
                    None => 1.0,
                };
                let end = num(self, b, "end")?;
                if step == 0.0 {
                    return Err(err(ErrorKind::Type, *sp, "the step of a range cannot be 0"));
                }
                Ok(Value::Range(Arc::new([start, step, end])))
            }
            Expr::Unary(op, a, sp) => {
                let v = self.eval(a, sc)?;
                match op {
                    UnOp::Neg => negate(&v).map_err(|m| err(ErrorKind::Type, *sp, m)),
                    UnOp::Pos => match v {
                        Value::Num(_) | Value::Unknown(_) | Value::Between(..) => Ok(v),
                        v => Err(err(ErrorKind::Type, *sp, format!("cannot apply `+` to {}", v.describe()))),
                    },
                    UnOp::Not => match v {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        Value::Unknown(_) => Ok(v),
                        v => Err(err(ErrorKind::Type, *sp, format!("`!` needs true or false, got {}", v.describe()))),
                    },
                }
            }
            Expr::Binary(op, a, b, sp) => self.binary(*op, a, b, *sp, sc),
            Expr::Ternary(c, a, b, sp) => match self.eval(c, sc)? {
                Value::Bool(true) => self.eval(a, sc),
                Value::Bool(false) => self.eval(b, sc),
                v @ Value::Unknown(_) => Ok(v),
                v => Err(err(ErrorKind::Type, *sp, format!("the condition of `? :` must be true or false, got {}{}", v.describe(), truthy_hint(&v)))),
            },
            Expr::Index(a, i, sp) => {
                // m[i][j] on a compact matrix: no row is materialised.
                if let Expr::Index(a2, i2, sp2) = &**a {
                    let held;
                    let base: &Value = match &**a2 {
                        Expr::Var(name, _) => match sc.lookup(*name) {
                            Lookup::Found(v) => v,
                            _ => {
                                held = self.eval(a2, sc)?;
                                &held
                            }
                        },
                        _ => {
                            held = self.eval(a2, sc)?;
                            &held
                        }
                    };
                    let iv = self.eval(i2, sc)?;
                    let jv = self.eval(i, sc)?;
                    if let (Value::Mat(m), Value::Num(r), Value::Num(c)) = (base, &iv, &jv) {
                        if *r >= 0.0 && *c >= 0.0 && r.fract() == 0.0 && c.fract() == 0.0 && (*r as usize) < m.rows() && (*c as usize) < m.cols {
                            return Ok(Value::Num(m.data[*r as usize * m.cols + *c as usize]));
                        }
                    }
                    let row = self.index(base, &iv, *sp2)?;
                    return self.index(&row, &jv, *sp);
                }
                // a plain variable is indexed in place, without copying the list handle
                if let Expr::Var(name, _) = &**a {
                    if let Lookup::Found(v) = sc.lookup(*name) {
                        let iv = self.eval(i, sc)?;
                        if let (Value::Nums(l), Value::Num(k)) = (v, &iv) {
                            if *k >= 0.0 && k.fract() == 0.0 && (*k as usize) < l.len() {
                                return Ok(Value::Num(l[*k as usize]));
                            }
                        }
                        return self.index(v, &iv, *sp);
                    }
                }
                let base = self.eval(a, sc)?;
                let iv = self.eval(i, sc)?;
                self.index(&base, &iv, *sp)
            }
            Expr::Field(a, name, sp) => {
                let base = self.eval(a, sc)?;
                self.field(&base, *name, *sp)
            }
            Expr::Call(name, args, sp) => self.call_named(*name, args, *sp, sc),
            Expr::CallExpr(f, args, sp) => {
                let fv = self.eval(f, sc)?;
                self.call_value_ast(&fv, args, *sp, sc)
            }
            Expr::Let(b, body, _, m) => {
                let mark = self.specials.len();
                let s2 = self.bind_lets(b, m, sc)?;
                let r = self.eval(body, &s2);
                self.specials.truncate(mark);
                r
            }
            Expr::FuncLit(def) => Ok(Value::Func(Arc::new(FuncValue::User { def: def.clone(), scope: sc.clone() }))),
            Expr::Assert(args, rest, sp) => {
                self.do_assert(args, *sp, sc)?;
                match rest {
                    Some(r) => self.eval(r, sc),
                    None => Ok(Value::Undef),
                }
            }
            Expr::Echo(args, rest, sp) => {
                self.do_echo(args, *sp, sc)?;
                match rest {
                    Some(r) => self.eval(r, sc),
                    None => Ok(Value::Undef),
                }
            }
            Expr::LcFor(_, _, sp) | Expr::LcIf(_, _, _, sp) | Expr::LcEach(_, sp) | Expr::LcLet(_, _, sp, _) => {
                Err(err(ErrorKind::Syntax, *sp, "`for`, `if`, `each` and `let` elements belong inside a list: `[for (i = [0:3]) i]`"))
            }
        }
    }

    fn var(&mut self, name: Sym, sp: Span, sc: &Arc<Scope>) -> Result<Value> {
        match sc.lookup(name) {
            Lookup::Found(v) => Ok(v.clone()),
            Lookup::Unassigned => Err(err(ErrorKind::Assignment, sp, format!("`{name}` is used before it is assigned; move its assignment up"))),
            Lookup::Missing => {
                if let Some((def, s)) = find_func(sc, name) {
                    return Ok(Value::Func(Arc::new(FuncValue::User { def: def.clone(), scope: s.clone() })));
                }
                match name.as_str() {
                    "PI" => return Ok(Value::Num(std::f64::consts::PI)),
                    "INF" => return Ok(Value::Num(f64::INFINITY)),
                    _ => {}
                }
                if funcs::builtin_fn(name).is_some() {
                    return Ok(Value::Func(Arc::new(FuncValue::Builtin(name))));
                }
                let mut cands: Vec<&str> = sc.visible_names().iter().map(|s| s.as_str()).collect();
                cands.extend(visible_defs(sc, false).iter().map(|s| s.as_str()));
                let mut msg = format!("unknown name `{name}`{}", did_you_mean(name.as_str(), cands));
                if find_module(sc, name).is_some() || self.k.builtins.contains_key(&name) {
                    msg = format!("`{name}` is a module, not a value; modules build shapes and cannot be used in an expression");
                }
                Err(err(ErrorKind::UnknownName, sp, msg))
            }
        }
    }

    fn list(&mut self, items: &[Expr], sc: &Arc<Scope>) -> Result<Value> {
        let mut lb = ListBuilder::Empty;
        for it in items {
            self.lc(it, sc, &mut lb)?;
        }
        Ok(lb.finish())
    }

    /// Evaluate `[a, b, c]` as one row straight into the builder's flat storage when it fits.
    fn push_row(&mut self, items: &[Expr], sc: &Arc<Scope>, out: &mut ListBuilder) -> Result<()> {
        let fits = match out {
            ListBuilder::Empty => !items.is_empty(),
            ListBuilder::Mat { cols, .. } => *cols == items.len(),
            _ => false,
        };
        if !fits || items.iter().any(is_lc) {
            let v = self.list(items, sc)?;
            out.push(v);
            return Ok(());
        }
        if let ListBuilder::Empty = out {
            *out = ListBuilder::Mat { cols: items.len(), data: Vec::with_capacity(items.len() * 8) };
        }
        let start = match out {
            ListBuilder::Mat { data, .. } => data.len(),
            _ => unreachable!(),
        };
        for (i, it) in items.iter().enumerate() {
            let v = self.eval(it, sc);
            let ListBuilder::Mat { data, .. } = out else { unreachable!() };
            match v {
                Ok(Value::Num(n)) => data.push(n),
                other => {
                    // not a row of numbers after all: take it back out and build it the general way
                    let row: Vec<Value> = data.drain(start..).map(Value::Num).collect();
                    if data.is_empty() {
                        *out = ListBuilder::Empty;
                    }
                    let other = other?;
                    let mut rb = ListBuilder::Empty;
                    row.into_iter().for_each(|v| rb.push(v));
                    rb.push(other);
                    for rest in &items[i + 1..] {
                        self.lc(rest, sc, &mut rb)?;
                    }
                    out.push(rb.finish());
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Evaluate a list element (plain or comprehension), appending what it produces.
    fn lc(&mut self, e: &Expr, sc: &Arc<Scope>, out: &mut ListBuilder) -> Result<()> {
        match e {
            Expr::LcFor(b, body, sp) => self.lc_for(b, 0, body, *sp, sc, out),
            Expr::LcIf(c, a, b, sp) => match self.eval(c, sc)? {
                Value::Bool(true) => self.lc(a, sc, out),
                Value::Bool(false) => match b {
                    Some(b) => self.lc(b, sc, out),
                    None => Ok(()),
                },
                Value::Unknown(r) => Err(err(ErrorKind::Unknown, *sp, format!("the condition of `if` is unknown ({r})"))),
                v => Err(err(ErrorKind::Type, *sp, format!("the condition of `if` must be true or false, got {}{}", v.describe(), truthy_hint(&v)))),
            },
            Expr::LcEach(inner, sp) => {
                // `each [a, b]` with a literal list: its elements go straight in.
                if let Expr::List(items, _) = &**inner {
                    if !items.iter().any(is_lc) {
                        for it in items {
                            self.lc(it, sc, out)?;
                        }
                        return Ok(());
                    }
                }
                let mut tmp = ListBuilder::Empty;
                self.lc(inner, sc, &mut tmp)?;
                let each = |v: &Value, out: &mut ListBuilder| -> Result<()> {
                    match v {
                        Value::List(l) => l.iter().for_each(|x| out.push(x.clone())),
                        Value::Nums(l) => l.iter().for_each(|n| out.push(Value::Num(*n))),
                        Value::Mat(m) => out.extend_mat(m),
                        Value::Range(r) => range_values(r).for_each(|n| out.push(Value::Num(n))),
                        other => return Err(err(ErrorKind::Type, *sp, format!("`each` unpacks a list, got {}", other.describe()))),
                    }
                    Ok(())
                };
                match tmp {
                    // one row of numbers was produced by a single element: that element is the list to unpack
                    ListBuilder::General(vs) => {
                        for v in &vs {
                            each(v, out)?;
                        }
                    }
                    other => {
                        let v = other.finish();
                        // `tmp` holds the produced elements; each of them is unpacked
                        match &v {
                            Value::Mat(m) => {
                                for r in m.iter_rows() {
                                    r.iter().for_each(|n| out.push(Value::Num(*n)));
                                }
                            }
                            Value::Nums(l) if l.is_empty() => {}
                            Value::Nums(l) => return Err(err(ErrorKind::Type, *sp, format!("`each` unpacks a list, got number {}", fmt_num(l[0])))),
                            _ => unreachable!(),
                        }
                    }
                }
                Ok(())
            }
            Expr::LcLet(b, body, _, m) => {
                let mark = self.specials.len();
                let s2 = self.bind_lets(b, m, sc)?;
                let r = self.lc(body, &s2, out);
                self.specials.truncate(mark);
                r
            }
            Expr::List(items, _) => self.push_row(items, sc, out),
            _ => {
                let v = self.eval(e, sc)?;
                out.push(v);
                Ok(())
            }
        }
    }

    fn lc_for(&mut self, b: &[Binding], i: usize, body: &Expr, sp: Span, sc: &Arc<Scope>, out: &mut ListBuilder) -> Result<()> {
        let src = self.eval(&b[i].value, sc)?;
        let src = match src {
            Value::Outline(o) => Value::points2(&o.points), // an outline reads like its list of points
            v => v,
        };
        let n = iter_len(&src, b[i].span)?;
        for k in 0..n {
            let v = iter_get(&src, k);
            let s2 = Arc::new(Scope::one(sc.clone(), b[i].name, v));
            if i + 1 < b.len() {
                self.lc_for(b, i + 1, body, sp, &s2, out)?;
            } else {
                self.lc(body, &s2, out)?;
            }
        }
        Ok(())
    }

    fn bind_lets(&mut self, b: &[Binding], merged: &Option<Arc<crate::scope::NameTable>>, sc: &Arc<Scope>) -> Result<Arc<Scope>> {
        if let Some(names) = merged {
            let s2 = Arc::new(Scope::new(Some(sc.clone()), names.clone(), None, Vec::new()));
            for (i, x) in b.iter().enumerate() {
                let v = self.eval(&x.value, &s2)?;
                s2.set(i, v);
            }
            return Ok(s2);
        }
        let mut cur = sc.clone();
        for x in b {
            let v = self.eval(&x.value, &cur)?;
            if x.special {
                self.no_setting(x.name, x.span)?;
                self.specials.push((x.name, v));
            } else {
                cur = Arc::new(Scope::one(cur, x.name, v));
            }
        }
        Ok(cur)
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, sp: Span, sc: &Arc<Scope>) -> Result<Value> {
        match op {
            BinOp::And | BinOp::Or => {
                let va = self.eval(a, sc)?;
                let stop = op == BinOp::Or;
                match va {
                    Value::Bool(x) if x == stop => Ok(Value::Bool(x)),
                    Value::Bool(_) | Value::Unknown(_) => {
                        let vb = self.eval(b, sc)?;
                        match (&va, vb) {
                            (Value::Unknown(_), Value::Bool(y)) if y == stop => Ok(Value::Bool(y)),
                            (Value::Unknown(_), Value::Bool(_)) => Ok(va),
                            (_, vb @ (Value::Bool(_) | Value::Unknown(_))) => Ok(vb),
                            (_, vb) => Err(err(ErrorKind::Type, sp, format!("`{}` needs true or false on both sides, got {}{}", op.text(), vb.describe(), truthy_hint(&vb)))),
                        }
                    }
                    va => Err(err(ErrorKind::Type, sp, format!("`{}` needs true or false on both sides, got {}{}", op.text(), va.describe(), truthy_hint(&va)))),
                }
            }
            BinOp::Eq | BinOp::Ne => {
                let va = self.eval(a, sc)?;
                let vb = self.eval(b, sc)?;
                if va.is_unknown() {
                    return Ok(va);
                }
                if vb.is_unknown() {
                    return Ok(vb);
                }
                if self.ranges {
                    return Ok(match range_equal(&va, &vb, 0.0) {
                        Some(same) => Value::Bool(same == (op == BinOp::Eq)),
                        None => Value::unknown(UNDECIDED),
                    });
                }
                Ok(Value::Bool((va == vb) == (op == BinOp::Eq)))
            }
            _ => {
                let va = self.eval(a, sc)?;
                let vb = self.eval(b, sc)?;
                if let (Value::Num(x), Value::Num(y)) = (&va, &vb) {
                    match op {
                        BinOp::Add => return Ok(Value::Num(x + y)),
                        BinOp::Sub => return Ok(Value::Num(x - y)),
                        BinOp::Mul => return Ok(Value::Num(x * y)),
                        BinOp::Lt => return Ok(Value::Bool(x < y)),
                        BinOp::Gt => return Ok(Value::Bool(x > y)),
                        _ => {}
                    }
                }
                crate::value::binary(op, &va, &vb).map_err(|m| err(ErrorKind::Type, sp, m))
            }
        }
    }

    pub fn field(&mut self, base: &Value, name: Sym, sp: Span) -> Result<Value> {
        let n = name.as_str();
        let no = |fields: &[&str]| -> Box<Diagnostic> {
            err(
                ErrorKind::UnknownName,
                sp,
                format!("{} has no field `{n}`{}; it has {}", base.type_name(), did_you_mean(n, fields.iter().copied()), fields.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ")),
            )
        };
        match base {
            Value::Record(r) => match r.get(name) {
                Some(v) => Ok(v.clone()),
                None => {
                    let fields: Vec<&str> = r.fields.iter().map(|(f, _)| f.as_str()).collect();
                    Err(no(&fields))
                }
            },
            Value::Nums(v) => {
                let i = match n {
                    "x" => 0,
                    "y" => 1,
                    "z" => 2,
                    _ => return Err(err(ErrorKind::UnknownName, sp, format!("a list has no field `{n}`; a point has `.x`, `.y` and `.z`"))),
                };
                v.get(i).map(|x| Value::Num(*x)).ok_or_else(|| err(ErrorKind::Index, sp, format!("`.{n}` is outside this list, which has {} numbers", v.len())))
            }
            // a vector with a range in a component
            Value::List(v) if base.has_range() && matches!(n, "x" | "y" | "z") => {
                let i = (n.as_bytes()[0] - b'x') as usize;
                v.get(i).cloned().ok_or_else(|| err(ErrorKind::Index, sp, format!("`.{n}` is outside this list, which has {} elements", v.len())))
            }
            Value::Frame(f) => match n {
                "origin" => Ok(Value::vec3(f.origin)),
                "x" => Ok(Value::vec3(f.x)),
                "y" => Ok(Value::vec3(f.y)),
                "z" => Ok(Value::vec3(f.z)),
                "matrix" => {
                    let m = f.matrix();
                    Ok(Value::mat(4, m.iter().flatten().copied().collect()))
                }
                _ => Err(no(&["origin", "x", "y", "z", "matrix"])),
            },
            Value::Outline(o) => match n {
                "points" => Ok(Value::points2(&o.points)),
                "closed" => Ok(Value::Bool(o.closed)),
                "corners" => Ok(Value::points2(&o.items.iter().map(|i| i.at).collect::<Vec<_>>())),
                "length" => Ok(Value::Num(crate::outline::length(&o.points, o.closed))),
                "area" => Ok(Value::Num(crate::outline::signed_area(&o.points).abs())),
                _ => Err(no(&["points", "closed", "corners", "length", "area"])),
            },
            Value::Scan(s) => match n {
                "file" => Ok(Value::str(&s.file)),
                "rotate" => Ok(Value::vec3(s.rotate)),
                "move" => Ok(Value::vec3(s.translate)),
                _ => Err(no(&["file", "rotate", "move"])),
            },
            Value::Range(r) => match n {
                "start" => Ok(Value::Num(r[0])),
                "step" => Ok(Value::Num(r[1])),
                "end" => Ok(Value::Num(r[2])),
                _ => Err(no(&["start", "step", "end"])),
            },
            Value::Unknown(_) => Ok(base.clone()),
            Value::Undef => Err(err(ErrorKind::Type, sp, format!("cannot read `.{n}` of undef"))),
            other => Err(err(ErrorKind::Type, sp, format!("cannot read `.{n}` of {}; only records, points, frames and outlines have fields", other.describe()))),
        }
    }

    // ---------- calls ----------

    pub fn eval_args(&mut self, args: &[Arg], sc: &Arc<Scope>) -> Result<Vec<CArg>> {
        let mut out = Vec::with_capacity(args.len());
        let mut specials: Vec<(Sym, Value)> = Vec::new();
        for a in args {
            let v = self.eval(&a.value, sc)?;
            if a.special {
                self.no_setting(a.name.unwrap(), a.span)?;
                specials.push((a.name.unwrap(), v));
            } else {
                out.push(CArg { name: a.name, value: v, span: a.span });
            }
        }
        self.specials.extend(specials);
        Ok(out)
    }

    fn call_named(&mut self, name: Sym, args: &[Arg], sp: Span, sc: &Arc<Scope>) -> Result<Value> {
        if let Some((def, dsc)) = find_func(sc, name) {
            return self.call_user(def, dsc, args, sp, sc);
        }
        if self.var_names.contains(&name) {
            if let Lookup::Found(v @ Value::Func(_)) = sc.lookup(name) {
                return self.call_value_ast(v, args, sp, sc);
            }
        }
        if let Some(f) = funcs::builtin_fn(name) {
            if let (Some(fast), [only]) = (f.fast, args) {
                if only.name.is_none() {
                    let v = self.eval(&only.value, sc)?;
                    if let Value::Num(x) = v {
                        if let Some(r) = fast(x) {
                            return Ok(Value::Num(r));
                        }
                    }
                    return funcs::call_builtin(self, f, vec![CArg { name: None, value: v, span: only.span }], sp, sc);
                }
            }
            let mark = self.specials.len();
            let cargs = self.eval_args(args, sc)?;
            let r = funcs::call_builtin(self, f, cargs, sp, sc);
            self.specials.truncate(mark);
            return r;
        }
        if let Some(h) = self.k.host.get(&name).copied() {
            let mark = self.specials.len();
            let cargs = self.eval_args(args, sc)?;
            let r = self.call_host(h, cargs, sp);
            self.specials.truncate(mark);
            return r;
        }
        // not a function
        if let Lookup::Found(v) = sc.lookup(name) {
            return Err(err(ErrorKind::Type, sp, format!("`{name}` is {}, not a function, so it cannot be called", v.describe())));
        }
        if find_module(sc, name).is_some() || self.k.builtins.contains_key(&name) {
            return Err(err(
                ErrorKind::UnknownName,
                sp,
                format!("`{name}` is a module, not a function: it builds the shape itself and returns no value. Write it as a statement, `{name}(...);`, not inside another call"),
            ));
        }
        let mut cands: Vec<&str> = visible_defs(sc, false).iter().map(|s| s.as_str()).collect();
        cands.extend(funcs::builtin_names());
        cands.extend(crate::host::HOST_FUNCTIONS.iter().map(|h| h.name));
        let hint = match name.as_str() {
            "strain" => "; strain() comes in a later version. Now: safety() and stress() for strength, deflection(), displacement() and bend() for movement".to_string(),
            n => did_you_mean(n, cands),
        };
        Err(err(ErrorKind::UnknownName, sp, format!("unknown function `{name}`{hint}")))
    }

    fn call_value_ast(&mut self, f: &Value, args: &[Arg], sp: Span, sc: &Arc<Scope>) -> Result<Value> {
        match f {
            Value::Func(fv) => match fv.as_ref() {
                FuncValue::User { def, scope } => self.call_user(def, scope, args, sp, sc),
                FuncValue::Builtin(name) => {
                    let b = funcs::builtin_fn(*name).unwrap();
                    let mark = self.specials.len();
                    let cargs = self.eval_args(args, sc)?;
                    let r = funcs::call_builtin(self, b, cargs, sp, sc);
                    self.specials.truncate(mark);
                    r
                }
            },
            Value::Unknown(_) => Ok(f.clone()),
            Value::Module(_) => Err(err(ErrorKind::Type, sp, "this is a module: call it as a statement, as in `h.leaf();`, not inside an expression")),
            other => Err(err(ErrorKind::Type, sp, format!("{} is not a function, so it cannot be called", other.describe()))),
        }
    }

    /// Call a function value with already evaluated positional arguments.
    pub fn call_value(&mut self, f: &Value, args: Vec<Value>, sp: Span) -> Result<Value> {
        match f {
            Value::Func(fv) => match fv.as_ref() {
                FuncValue::User { def, scope } => {
                    self.enter(sp)?;
                    let s2 = Arc::new(self.call_scope(def, scope)?);
                    let n = args.len();
                    if n > def.params.len() {
                        self.depth -= 1;
                        return Err(too_many(def.name, &def.params, n, sp));
                    }
                    for (i, v) in args.into_iter().enumerate() {
                        s2.set(i, v);
                    }
                    let r = self.fill_defaults(def.name, &def.params, &s2, sp).and_then(|_| self.run_func(def, &s2, sp));
                    self.depth -= 1;
                    r
                }
                FuncValue::Builtin(name) => {
                    let b = funcs::builtin_fn(*name).unwrap();
                    let cargs = args.into_iter().map(|v| CArg { name: None, value: v, span: sp }).collect();
                    let root = self.root.clone();
                    funcs::call_builtin(self, b, cargs, sp, &root)
                }
            },
            other => Err(err(ErrorKind::Type, sp, format!("expected a function, got {}", other.describe()))),
        }
    }

    fn call_scope(&mut self, def: &FuncDef, dsc: &Arc<Scope>) -> Result<Scope> {
        let (defs, uses) = match &def.body {
            FuncBody::Component(b) => (b.defs.clone(), self.uses_of(b)?),
            FuncBody::Expr(_) => (None, Vec::new()),
        };
        Ok(Scope::new(Some(dsc.clone()), def.frame_names.clone(), defs, uses))
    }

    fn call_user(&mut self, def: &Arc<FuncDef>, dsc: &Arc<Scope>, args: &[Arg], sp: Span, caller: &Arc<Scope>) -> Result<Value> {
        self.enter(sp)?;
        let mark = self.specials.len();
        let r = (|| {
            let s2 = Arc::new(self.call_scope(def, dsc)?);
            self.bind_ast(def.name, &def.params, args, caller, &s2, sp)?;
            self.run_func(def, &s2, sp)
        })();
        self.specials.truncate(mark);
        self.depth -= 1;
        // an error inside another file (a library, `<std>`) also says where the caller's file used it
        r.map_err(|e| {
            if e.span.file != sp.file && sp.file != 0 && !e.notes.iter().any(|n| n.span.file == sp.file) {
                let name = def.name.map(|n| n.as_str().to_string()).unwrap_or_else(|| "function".into());
                e.note(sp, format!("in `{name}`, called here"))
            } else {
                e
            }
        })
    }

    fn run_func(&mut self, def: &Arc<FuncDef>, s2: &Arc<Scope>, sp: Span) -> Result<Value> {
        match &def.body {
            FuncBody::Expr(e) => self.eval(e, s2),
            FuncBody::Component(b) => self.component(def, b, s2, sp),
        }
    }

    /// Evaluate call arguments straight into the slots of a new scope.
    fn bind_ast(&mut self, name: Option<Sym>, params: &[Param], args: &[Arg], caller: &Arc<Scope>, s2: &Arc<Scope>, sp: Span) -> Result<()> {
        let mut pos = 0usize;
        let mut named = false;
        let mut specials: Vec<(Sym, Value)> = Vec::new();
        for a in args {
            let v = self.eval(&a.value, caller)?;
            if a.special {
                self.no_setting(a.name.unwrap(), a.span)?;
                specials.push((a.name.unwrap(), v));
                continue;
            }
            let idx = match a.name {
                None => {
                    if named {
                        return Err(err(ErrorKind::Arguments, a.span, "a positional argument cannot follow a named one"));
                    }
                    if pos >= params.len() {
                        let n = args.iter().filter(|x| x.name.is_none()).count();
                        return Err(too_many(name, params, n, a.span));
                    }
                    pos += 1;
                    pos - 1
                }
                Some(n) => {
                    named = true;
                    match params.iter().position(|p| p.name == n) {
                        Some(i) => i,
                        None => {
                            return Err(err(
                                ErrorKind::UnknownName,
                                a.span,
                                format!("{} has no parameter `{n}`{}{}", callee(name), did_you_mean(n.as_str(), params.iter().map(|p| p.name.as_str())), param_list(params)),
                            ))
                        }
                    }
                }
            };
            if s2.slot(idx).is_some() {
                return Err(err(ErrorKind::Arguments, a.span, format!("argument `{}` is given twice", params[idx].name)));
            }
            s2.set(idx, v);
        }
        self.specials.extend(specials);
        self.fill_defaults(name, params, s2, sp)
    }

    fn fill_defaults(&mut self, name: Option<Sym>, params: &[Param], s2: &Arc<Scope>, sp: Span) -> Result<()> {
        for (i, p) in params.iter().enumerate() {
            if s2.slot(i).is_none() {
                match &p.default {
                    Some(e) => {
                        let v = self.eval(e, s2)?;
                        s2.set(i, v);
                    }
                    None => {
                        return Err(err(ErrorKind::Arguments, sp, format!("{} needs argument `{}`{}", callee(name), p.name, param_list(params))));
                    }
                }
            }
        }
        Ok(())
    }

    /// Run a component body and return the record of everything it defines.
    fn component(&mut self, def: &Arc<FuncDef>, b: &Block, s2: &Arc<Scope>, sp: Span) -> Result<Value> {
        let saved_geo = self.no_geometry.replace("a component body; put shapes in a module inside the component");
        let saved_children = self.children.take();
        let mut out = Vec::new();
        let r = self.run_block(b, s2, def.params.len(), &mut out, Group::No);
        self.no_geometry = saved_geo;
        self.children = saved_children;
        r?;
        if let Some(n) = out.first() {
            return Err(err(ErrorKind::Scene, self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp), "a component body cannot build geometry directly; put shapes in a module inside the component"));
        }
        let mut fields: Vec<(Sym, Value)> = Vec::with_capacity(def.frame_names.len() + 4);
        for (i, n) in def.frame_names.iter().enumerate() {
            if let Some(v) = s2.slot(i) {
                fields.push((*n, v.clone()));
            }
        }
        if let Some(d) = &b.defs {
            let mut fs: Vec<_> = d.funcs.iter().collect();
            fs.sort_by_key(|(_, f)| (f.span.line, f.span.col));
            for (n, f) in fs {
                fields.push((*n, Value::Func(Arc::new(FuncValue::User { def: f.clone(), scope: s2.clone() }))));
            }
            let mut ms: Vec<_> = d.modules.iter().collect();
            ms.sort_by_key(|(_, m)| (m.span.line, m.span.col));
            for (n, m) in ms {
                fields.push((*n, Value::Module(Arc::new(ModuleValue { def: m.clone(), scope: s2.clone() }))));
            }
        }
        // the call that made it, for the compact printed form; parameters are not repeated
        // among the fields shown
        let np = def.params.len();
        let mut label = def.name.map(|n| n.as_str().to_string()).unwrap_or_else(|| "component".into());
        label.push('(');
        let mut shown = 0;
        for (i, p) in def.params.iter().enumerate() {
            let text = match s2.slot(i) {
                Some(Value::Num(n)) => fmt_num(*n),
                Some(Value::Str(t)) if t.chars().count() <= 24 => t.to_string(),
                Some(Value::Str(t)) => t.chars().take(21).collect::<String>() + "...",
                Some(Value::Bool(b)) => b.to_string(),
                _ => continue,
            };
            if shown == 4 {
                label.push_str(", ...");
                break;
            }
            if shown > 0 {
                label.push_str(", ");
            }
            if np > 1 {
                label.push_str(p.name.as_str());
                label.push('=');
            }
            label.push_str(&text);
            shown += 1;
        }
        label.push(')');
        Ok(Value::Record(Arc::new(Record { fields, label: Some(Arc::from(label)), params: np })))
    }

    /// Check arguments against declared parameters and return them by name.
    pub fn bind(&mut self, what: &str, params: &'static [P], cargs: Vec<CArg>, sp: Span) -> Result<Args> {
        let mut vals: Vec<Option<Value>> = vec![None; params.len()];
        let mut pos = 0usize;
        let mut named = false;
        let npos = cargs.iter().filter(|c| c.name.is_none()).count();
        for c in cargs {
            let idx = match c.name {
                None => {
                    if named {
                        return Err(err(ErrorKind::Arguments, c.span, "a positional argument cannot follow a named one"));
                    }
                    if pos >= params.len() {
                        return Err(err(
                            ErrorKind::Arguments,
                            c.span,
                            if params.is_empty() {
                                format!("{what}() takes no arguments, but {npos} {} given", if npos == 1 { "was" } else { "were" })
                            } else {
                                format!("{what}() takes at most {} arguments ({}), but {npos} were given", params.len(), params.iter().map(|p| p.name).collect::<Vec<_>>().join(", "))
                            },
                        ));
                    }
                    pos += 1;
                    pos - 1
                }
                Some(n) => {
                    named = true;
                    match params.iter().position(|p| p.name == n.as_str()) {
                        Some(i) => i,
                        None => {
                            let hint = match alias_hint(what, n.as_str()) {
                                Some("") => "; this language does not have it, leave it out".to_string(),
                                Some(h) if params.iter().any(|p| p.name == h) => format!("; it is called `{h}` here"),
                                _ => did_you_mean(n.as_str(), params.iter().map(|p| p.name)),
                            };
                            return Err(err(
                                ErrorKind::UnknownName,
                                c.span,
                                if params.is_empty() {
                                    format!("{what}() has no parameter `{n}`; it takes no arguments")
                                } else {
                                    format!("{what}() has no parameter `{n}`{hint}; its parameters are {}", params.iter().map(|p| p.name).collect::<Vec<_>>().join(", "))
                                },
                            ));
                        }
                    }
                }
            };
            if vals[idx].is_some() {
                return Err(err(ErrorKind::Arguments, c.span, format!("{what}(): `{}` is given twice", params[idx].name)));
            }
            let p = &params[idx];
            match &c.value {
                Value::Undef if p.def != Def::Req && p.ty != table::Ty::Any => continue, // undef means "left out"
                Value::Unknown(r) if p.ty != table::Ty::Any => {
                    return Err(err(ErrorKind::Unknown, c.span, format!("{what}: `{}` is unknown ({r}), so this cannot be built", p.name)));
                }
                _ => {}
            }
            match coerce(p.ty, &c.value) {
                Ok(v) => vals[idx] = Some(v),
                Err(extra) => {
                    if let Some(r) = find_unknown(&c.value) {
                        return Err(err(ErrorKind::Unknown, c.span, format!("{what}: `{}` depends on an unknown value ({r}), so this cannot be built", p.name)));
                    }
                    let mut m = format!("{what}: `{}` must be {}, got {}", p.name, p.ty.describe(), c.value.describe());
                    if let Some(x) = extra {
                        m.push_str("; ");
                        m.push_str(&x);
                    }
                    return Err(err(ErrorKind::Type, c.span, m));
                }
            }
        }
        let mut out = Vec::with_capacity(params.len());
        for (p, v) in params.iter().zip(vals) {
            match (v, p.def) {
                (Some(v), _) => out.push((p.name, v)),
                // the statement itself says why there is no default
                (None, Def::Req) if what == "loads" && p.name == "lasting" => {}
                (None, Def::Req) => {
                    return Err(err(
                        ErrorKind::Arguments,
                        sp,
                        format!("{what}() needs `{}` ({}); its parameters are {}", p.name, p.ty.describe(), params.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")),
                    ))
                }
                (None, Def::Opt) => {}
                (None, Def::N(n)) => out.push((p.name, coerce(p.ty, &Value::Num(n)).unwrap_or(Value::Num(n)))),
                (None, Def::B(b)) => out.push((p.name, Value::Bool(b))),
                (None, Def::S(s)) => out.push((p.name, Value::str(s))),
            }
        }
        Ok(Args(out))
    }

    /// `base[idx]`. Where measurements are read, an index outside a list that a host function
    /// returned gives an error of kind Unknown, which checks, row() cells and assignments turn
    /// into an unknown value with this reason.
    fn index(&self, base: &Value, idx: &Value, sp: Span) -> Result<Value> {
        match index_value(base, idx, sp) {
            Err(mut d) if d.kind == ErrorKind::Index && self.mode != Mode::Design => {
                if let Some((_, name)) = self.host_lists.iter().find(|(l, _)| same_list(l, base)) {
                    d.kind = ErrorKind::Unknown;
                    d.message = d.message.replacen("the list", &format!("the list {name}() returned"), 1);
                }
                Err(d)
            }
            r => r,
        }
    }

    fn remember_host_list(&mut self, v: &Value, name: &'static str) {
        if self.mode != Mode::Design && matches!(v, Value::List(_) | Value::Nums(_) | Value::Mat(_)) && self.host_lists.len() < 100_000 {
            self.host_lists.push((v.clone(), name));
        }
    }

    fn call_host(&mut self, h: &'static HostFn, cargs: Vec<CArg>, sp: Span) -> Result<Value> {
        if h.avail == Avail::CheckOnly && self.mode == Mode::Design {
            return Err(err(
                ErrorKind::Scene,
                sp,
                format!(
                    "`{}` measures finished parts, so it works only inside check(...), in a measurement file and on the command line; built geometry cannot feed back into the design",
                    h.name
                ),
            ));
        }
        // an unknown argument makes the answer unknown
        if let Some(u) = cargs.iter().find(|c| c.value.is_unknown()) {
            return Ok(u.value.clone());
        }
        if self.ranges {
            if let Some(r) = cargs.iter().find_map(|c| find_unknown(&c.value)) {
                return Ok(Value::Unknown(r));
            }
            if cargs.iter().any(|c| c.value.has_range()) {
                return Ok(Value::unknown(UNDECIDED));
            }
        }
        let target_span = cargs.first().map(|c| c.span).unwrap_or(sp);
        let args = self.bind(h.name, h.params, cargs, sp)?;
        if let Some(t) = h.target {
            let v = args.get(h.params[t].name);
            match v {
                Some(Value::Scan(_)) | Some(Value::Mat(_)) => {}
                Some(Value::Nums(n)) if n.is_empty() => {}
                Some(Value::Str(_)) if self.mode != Mode::Design => {}
                Some(Value::Str(s)) => {
                    return Err(err(
                        ErrorKind::Scene,
                        target_span,
                        format!("`{}(\"{s}\", ...)` measures a finished part; a part name works here only in checks and measurement files. In the design, give a scan", h.name),
                    ))
                }
                Some(other) => {
                    return Err(err(ErrorKind::Type, target_span, format!("{}: `{}` must be a scan, a list of points or a part name, got {}", h.name, h.params[t].name, other.describe())))
                }
                None => {}
            }
        }
        // a box is two opposite corners, 2D or 3D
        if let Some(b) = args.get("in") {
            if !matches!(b, Value::Mat(m) if m.rows() == 2 && (m.cols == 2 || m.cols == 3)) {
                return Err(err(ErrorKind::Type, sp, format!("{}: `in` must be a box [[x0, y0], [x1, y1]] or [[x0, y0, z0], [x1, y1, z1]], got {}", h.name, b.describe())));
            }
        }
        // fits of a point list: flat fits take 2D points, the others 3D
        if let (Some(t), true) = (h.target, h.name.starts_with("fit_")) {
            if let Some(Value::Mat(m)) = args.get(h.params[t].name) {
                let need = if matches!(h.name, "fit_plane" | "fit_cylinder" | "fit_patch") { 3 } else { 2 };
                if m.cols != need {
                    let (want, got) = if need == 3 { ("[x, y, z]", "2D") } else { ("[x, y]", "3D") };
                    let hint = if need == 2 { "; cut a scan with section(), or drop the third coordinate" } else { "" };
                    return Err(err(ErrorKind::Type, target_span, format!("{}: a point list must hold {want} points here, but these are {got}{hint}", h.name)));
                }
            }
        }
        match h.name {
            "fit_rrect" => {
                let side = args.str("side").unwrap_or("outer");
                if !matches!(side, "outer" | "inner" | "all") {
                    return Err(err(ErrorKind::Type, sp, format!("fit_rrect: `side` must be one of \"outer\", \"inner\", \"all\", got \"{side}\"{}", did_you_mean(side, ["outer", "inner", "all"].into_iter()))));
                }
                // which straight sides and which corners take part, named by where they lie
                for (k, names, example) in [("sides", &["+x", "-x", "+y", "-y"][..], "[\"+x\", \"-y\"]"), ("corners", &["+x+y", "-x+y", "-x-y", "+x-y"][..], "[\"+x+y\", \"-x-y\"]")] {
                    let Some(v) = args.get(k) else { continue };
                    let items = match v {
                        Value::List(l) if !l.is_empty() => l.clone(),
                        other => return Err(err(ErrorKind::Type, sp, format!("fit_rrect: `{k}` must be a list like {example}, got {}", other.describe()))),
                    };
                    for it in items.iter() {
                        match it {
                            Value::Str(s) if names.contains(&&**s) => {}
                            Value::Str(s) => {
                                return Err(err(ErrorKind::Type, sp, format!("fit_rrect: `{k}` holds \"{s}\"; the names are {}{}", names.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", "), did_you_mean(s, names.iter().copied()))))
                            }
                            other => return Err(err(ErrorKind::Type, sp, format!("fit_rrect: `{k}` must be a list like {example}, but it holds {}", other.describe()))),
                        }
                    }
                }
            }
            "features" => {
                if let Some(kind) = args.str("kind") {
                    let kinds = ["hole", "post", "plane", "round"];
                    if !kinds.contains(&kind) {
                        return Err(err(ErrorKind::Type, sp, format!("features: `kind` must be one of \"hole\", \"post\", \"plane\", \"round\", got \"{kind}\"{}", did_you_mean(kind, kinds.into_iter()))));
                    }
                }
            }
            "profile" => {
                let dim = |k: &str| match args.get(k) {
                    Some(Value::Nums(n)) if n.len() == 2 || n.len() == 3 => Ok(n.len()),
                    other => Err(err(ErrorKind::Type, sp, format!("profile: `{k}` must be a point [x, y] or [x, y, z], got {}", other.map_or("nothing".to_string(), |v| v.describe())))),
                };
                let (a, b) = (dim("from")?, dim("to")?);
                if a != b {
                    return Err(err(ErrorKind::Type, sp, format!("profile: `from` has {a} coordinates and `to` has {b}; give both as [x, y] or both as [x, y, z]")));
                }
                if args.get("from").map(|v| v.repr()) == args.get("to").map(|v| v.repr()) {
                    return Err(err(ErrorKind::Arguments, sp, "profile: `from` and `to` are the same point"));
                }
            }
            "fit_patch" => {
                if let Some(n) = args.get("n") {
                    let ok = |x: f64| x >= 2.0 && x.fract() == 0.0;
                    let good = match n {
                        Value::Num(x) => ok(*x),
                        Value::Nums(v) => v.len() == 2 && v.iter().all(|x| ok(*x)),
                        _ => false,
                    };
                    if !good {
                        return Err(err(ErrorKind::Type, sp, format!("fit_patch: `n` must be a whole number of 2 or more, or [nx, ny], got {}", n.describe())));
                    }
                }
            }
            "deviation" => {
                let ok = match args.get("parts") {
                    Some(Value::Str(_)) => true,
                    Some(Value::List(l)) => !l.is_empty() && l.iter().all(|x| matches!(x, Value::Str(_))),
                    _ => false,
                };
                if !ok {
                    return Err(err(ErrorKind::Type, sp, format!("deviation: `parts` must be a part name or a list of part names, got {}", args.get("parts").map_or("nothing".to_string(), |v| v.describe()))));
                }
                if !matches!(args.get("scan"), Some(Value::Scan(_))) {
                    return Err(err(ErrorKind::Type, sp, format!("deviation: `scan` must be a scan, got {}", args.get("scan").map_or("nothing".to_string(), |v| v.describe()))));
                }
                if let Some(b) = args.get("beyond") {
                    let ok = match b {
                        Value::Num(x) => *x > 0.0,
                        Value::Nums(v) => !v.is_empty() && v.iter().all(|x| *x > 0.0),
                        _ => false,
                    };
                    if !ok {
                        return Err(err(ErrorKind::Type, sp, format!("deviation: `beyond` must be a distance in mm greater than 0, or a list of them, got {}", b.describe())));
                    }
                }
            }
            _ => {}
        }
        if h.name == "textmetrics" {
            for k in ["language", "script"] {
                if args.has(k) {
                    return Err(err(ErrorKind::Arguments, sp, format!("textmetrics: `{k}=` is not supported yet; leave it out")));
                }
            }
        }
        if let Some(about) = args.get("about") {
            if about.as_frame().is_none() && !matches!(about, Value::Nums(n) if n.len() == 3) {
                return Err(err(ErrorKind::Type, sp, format!("{}: `about` must be a point [x, y, z] or a frame, got {}", h.name, about.describe())));
            }
            let used = match h.name {
                "gap" => args.has("rotate"),
                _ => args.has("turn"),
            };
            if !used {
                let with = if h.name == "gap" { "rotate" } else { "turn" };
                return Err(err(ErrorKind::Arguments, sp, format!("{}: `about=` is the pivot for `{with}=`, which is not given", h.name)));
            }
        }
        if h.name == "travel" {
            let hinge = args.has("around") || args.has("angle");
            if hinge && (args.has("path") || args.has("turn")) {
                return Err(err(ErrorKind::Arguments, sp, "travel: give a `path` (with an optional `turn=`), or a hinge with `around=` and `angle=`, not both"));
            }
            if hinge && !(args.has("around") && args.has("angle")) {
                return Err(err(ErrorKind::Arguments, sp, "travel: a hinge needs both `around=` (a frame) and `angle=` (degrees)"));
            }
            if !hinge {
                match args.get("path") {
                    None => return Err(err(ErrorKind::Arguments, sp, "travel needs a `path`: a vector like [0, 0, 20] or a list of points, or a hinge with `around=` and `angle=`")),
                    Some(Value::Nums(n)) if n.len() == 3 => {}
                    Some(Value::Mat(m)) if m.cols == 3 && m.rows() >= 2 => {
                        if args.has("turn") {
                            return Err(err(ErrorKind::Arguments, sp, "travel: `turn=` works with one straight move like [0, 0, 20], not with a list of points; check each leg in its own travel()"));
                        }
                    }
                    Some(other) => return Err(err(ErrorKind::Type, sp, format!("travel: `path` must be a vector [x, y, z] or a list of at least 2 [x, y, z] points, got {}", other.describe()))),
                }
            }
        }
        let (fe, fn_) = self.resolution(sp)?;
        let call = HostCall { name: h.name, args: &args, state: &self.check_state, in_check: self.mode != Mode::Design, fe, fn_, span: sp };
        match self.host.call(&call) {
            HostReply::Value(v) => {
                self.remember_host_list(&v, h.name);
                Ok(v)
            }
            HostReply::ValueAt(v, at) => {
                self.last_at = Some(at);
                self.last_marks = vec![crate::host::Mark::new(at)];
                self.remember_host_list(&v, h.name);
                Ok(v)
            }
            HostReply::ValueMarks(v, marks) => {
                if let Some(m) = marks.first() {
                    self.last_at = Some(m.at);
                    self.last_marks = marks;
                }
                self.remember_host_list(&v, h.name);
                Ok(v)
            }
            HostReply::Estimate { value, band, marks } => {
                match &value {
                    Value::Num(n) => self.bands.extend(band.first().map(|b| (*n, *b))),
                    Value::Nums(l) => self.bands.extend(l.iter().copied().zip(band.iter().copied())),
                    _ => {}
                }
                if let Some(m) = marks.first() {
                    self.last_at = Some(m.at);
                    self.last_marks = marks;
                }
                self.remember_host_list(&value, h.name);
                Ok(value)
            }
            HostReply::Within { low, high } => {
                let mut parts: Vec<Value> = low.iter().zip(&high).map(|(l, h)| Value::between(*l, *h)).collect();
                Ok(if parts.len() == 1 { parts.remove(0) } else { Value::list(parts) })
            }
            HostReply::Unknown(r) => Ok(Value::Unknown(Arc::from(r))),
            HostReply::Error(m) => Err(err(ErrorKind::Scene, sp, m)),
        }
    }

    pub fn do_assert(&mut self, args: &[Arg], sp: Span, sc: &Arc<Scope>) -> Result<()> {
        if args.is_empty() || args.len() > 2 {
            return Err(err(ErrorKind::Arguments, sp, "assert takes a condition and an optional message: `assert(x > 0, \"x must be positive\")`"));
        }
        match self.eval(&args[0].value, sc)? {
            Value::Bool(true) => Ok(()),
            Value::Bool(false) => {
                let msg = match args.get(1) {
                    Some(a) => self.eval(&a.value, sc)?.to_text(),
                    None => String::new(),
                };
                let mut m = if msg.is_empty() { "assertion failed".to_string() } else { format!("assertion failed: {msg}") };
                if let Some(detail) = self.explain_comparison(&args[0].value, sc) {
                    m.push_str(&format!(" ({detail})"));
                }
                Err(err(ErrorKind::Assert, sp, m))
            }
            Value::Unknown(r) => Err(err(ErrorKind::Unknown, sp, format!("assert cannot decide: the condition is unknown ({r}); use check(...) for conditions on measurements"))),
            v => Err(err(ErrorKind::Type, sp, format!("the condition of assert must be true or false, got {}{}", v.describe(), truthy_hint(&v)))),
        }
    }

    /// For `a < b` style conditions: "3.2 >= 3" with the values of both sides.
    pub fn explain_comparison(&mut self, e: &Expr, sc: &Arc<Scope>) -> Option<String> {
        if let Expr::Binary(op, a, b, _) = e {
            let neg = op.negated()?;
            let va = self.eval(a, sc).ok()?;
            let vb = self.eval(b, sc).ok()?;
            let label = match &**a {
                Expr::Call(n, _, _) => format!("{n} "),
                Expr::Var(n, _) => format!("{n} = "),
                _ => String::new(),
            };
            let vs = |v: &Value| match v {
                Value::Num(n) => fmt_short(*n),
                v => v.repr(),
            };
            if label.ends_with("= ") {
                return Some(format!("{label}{}, which is {neg} {}", vs(&va), vs(&vb)));
            }
            return Some(format!("{label}{} {neg} {}", vs(&va), vs(&vb)));
        }
        None
    }

    pub fn do_echo(&mut self, args: &[Arg], sp: Span, sc: &Arc<Scope>) -> Result<()> {
        let mut vals = Vec::with_capacity(args.len());
        for a in args {
            vals.push((a.name, self.eval(&a.value, sc)?));
        }
        // `full=true` next to a component record is an option, not a value to print: the
        // record then prints every field instead of its compact form
        let is_component = |v: &Value| matches!(v, Value::Record(r) if r.label.is_some());
        let mut full = false;
        if vals.iter().any(|(_, v)| is_component(v)) {
            if let Some(i) = vals.iter().position(|(n, v)| n.is_some_and(|n| n.as_str() == "full") && matches!(v, Value::Bool(_))) {
                full = matches!(vals[i].1, Value::Bool(true));
                vals.remove(i);
            }
        }
        let show = |v: &Value| if full { v.repr_full() } else { v.repr() };
        let mut s = String::new();
        let single = vals.len() == 1;
        for (i, (name, v)) in vals.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            if let Some(n) = name {
                s.push_str(n.as_str());
                s.push_str(" = ");
                s.push_str(&show(v));
            } else if single && matches!(v, Value::Str(_)) {
                s.push_str(&v.to_text());
            } else {
                s.push_str(&show(v));
            }
        }
        self.out.echoes.push(Echo { text: s, span: sp });
        Ok(())
    }

    // =====================================================================
    // statements
    // =====================================================================

    /// Scopes of the files a block brings in with `use`.
    pub(crate) fn uses_of(&mut self, b: &Block) -> Result<Vec<Arc<Scope>>> {
        if !b.has_use {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for s in &b.stmts {
            if let Stmt::Use(u, _) = s {
                let key = Arc::as_ptr(u) as usize;
                if let Some(sc) = self.used.get(&key) {
                    out.push(sc.clone());
                    continue;
                }
                // Only the file's definitions are wanted, but they may read its variables.
                let uses = self.uses_of(&u.block)?;
                let sc = Arc::new(Scope::new(Some(self.root.clone()), u.block.names.clone(), u.block.defs.clone(), uses));
                self.used.insert(key, sc.clone());
                let saved = (self.specials.len(), self.children.take());
                let r = self.assign_all(&u.block, &sc, 0);
                self.specials.truncate(saved.0);
                self.children = saved.1;
                r?;
                out.push(sc);
            }
        }
        Ok(out)
    }

    /// Phase one of a block: evaluate its assignments in order.
    fn assign_all(&mut self, b: &Block, sc: &Arc<Scope>, offset: usize) -> Result<()> {
        let mut slot = offset;
        for s in &b.stmts {
            if let Stmt::Assign(name, e, sp, special) = s {
                if *special {
                    self.no_setting(*name, *sp)?;
                }
                // a value that cannot be decided because a measurement is missing is itself unknown
                let fixed = self.fixed.iter().find(|f| f.2 == *name && f.1 == sp.line as u32 && f.0 == self.files.path(sp.file)).map(|f| f.3.clone());
                let v = match fixed.map_or_else(|| self.eval(e, sc), Ok) {
                    Err(d) if d.kind == ErrorKind::Unknown => Value::unknown(&d.message),
                    r => r?,
                };
                if *special {
                    self.specials.push((*name, v));
                } else {
                    sc.set(slot, v);
                    slot += 1;
                }
            }
        }
        Ok(())
    }

    pub fn exec_block(&mut self, b: &Block, parent: &Arc<Scope>, out: &mut Vec<Node>, group: Group) -> Result<()> {
        if b.transparent {
            return self.exec_stmts(b, parent, out, group);
        }
        let uses = self.uses_of(b)?;
        let sc = Arc::new(Scope::new(Some(parent.clone()), b.names.clone(), b.defs.clone(), uses));
        self.run_block(b, &sc, 0, out, group)
    }

    /// Run a block in a scope that already exists: assignments first, then the rest in order.
    pub fn run_block(&mut self, b: &Block, sc: &Arc<Scope>, offset: usize, out: &mut Vec<Node>, group: Group) -> Result<()> {
        let mark = self.specials.len();
        let r = self.assign_all(b, sc, offset).and_then(|_| self.exec_stmts(b, sc, out, group));
        self.specials.truncate(mark);
        r
    }

    pub(crate) fn exec_stmts(&mut self, b: &Block, sc: &Arc<Scope>, out: &mut Vec<Node>, group: Group) -> Result<()> {
        match group {
            Group::No => {
                for s in &b.stmts {
                    self.exec_stmt(s, sc, out)?;
                }
            }
            Group::Each { keep_empty } => {
                let mut tmp = Vec::new();
                for s in &b.stmts {
                    if !geometry_stmt(s) {
                        continue;
                    }
                    if matches!(s, Stmt::Call(c) if self.is_silent(c, sc)) {
                        self.exec_stmt(s, sc, &mut tmp)?;
                        continue;
                    }
                    tmp.clear();
                    self.exec_stmt(s, sc, &mut tmp)?;
                    match tmp.len() {
                        0 => {
                            if keep_empty {
                                out.push(self.group_node(Vec::new(), stmt_span(s))?);
                            }
                        }
                        1 => out.push(tmp.pop().unwrap()),
                        _ => {
                            let g = self.group_node(std::mem::take(&mut tmp), stmt_span(s))?;
                            out.push(g);
                        }
                    }
                }
            }
            Group::Select(i) => {
                let mut k = 0;
                for s in &b.stmts {
                    if !geometry_stmt(s) {
                        continue;
                    }
                    if matches!(s, Stmt::Call(c) if self.is_silent(c, sc)) {
                        continue;
                    }
                    if k == i {
                        self.exec_stmt(s, sc, out)?;
                    }
                    k += 1;
                }
            }
        }
        Ok(())
    }

    /// `echo` and `assert` statements without children are not children of anything.
    fn is_silent(&self, c: &ModuleCall, sc: &Arc<Scope>) -> bool {
        c.path.len() == 1 && (c.path[0] == self.k.echo || c.path[0] == self.k.assert) && c.children.stmts.is_empty() && find_module(sc, c.path[0]).is_none()
    }

    fn count_children(&self, b: &Block, sc: &Arc<Scope>) -> usize {
        b.stmts.iter().filter(|s| geometry_stmt(s) && !matches!(s, Stmt::Call(c) if self.is_silent(c, sc))).count()
    }

    pub fn group_node(&mut self, kids: Vec<Node>, span: Span) -> Result<Node> {
        let sources = self.sources;
        let line_of = move |id: SourceId| -> u32 { sources.get(id.wrapping_sub(1) as usize).map_or(0, |s| s.line) };
        let dim = nodeops::common_dim(&kids, "one group", span, &line_of)?.unwrap_or(Dim::D3);
        Ok(Node { op: "group", args: Args::default(), children: kids, src: 0, dim, fe: 0.02, fn_: 0, highlight: false })
    }

    fn exec_stmt(&mut self, s: &Stmt, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        match s {
            Stmt::Assign(..) | Stmt::Def | Stmt::Use(..) => Ok(()),
            Stmt::Call(mc) => self.exec_call(mc, sc, out),
            Stmt::If(c, t, e, sp) => match self.eval(c, sc)? {
                Value::Bool(true) => self.exec_block(t, sc, out, Group::No),
                Value::Bool(false) => match e {
                    Some(e) => self.exec_block(e, sc, out, Group::No),
                    None => Ok(()),
                },
                Value::Unknown(r) => Err(err(ErrorKind::Unknown, *sp, format!("the condition of `if` is unknown ({r}), so the design cannot be built"))),
                v => Err(err(ErrorKind::Type, *sp, format!("the condition of `if` must be true or false, got {}{}", v.describe(), truthy_hint(&v)))),
            },
            Stmt::For(b, body, _) => self.exec_for(b, 0, body, sc, out),
            Stmt::Let(b, body, _, m) => {
                let mark = self.specials.len();
                let r = self.bind_lets(b, m, sc).and_then(|s2| self.exec_block(body, &s2, out, Group::No));
                self.specials.truncate(mark);
                r
            }
            Stmt::Block(b) => self.exec_block(b, sc, out, Group::No),
        }
    }

    fn exec_for(&mut self, b: &[Binding], i: usize, body: &Block, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let src = self.eval(&b[i].value, sc)?;
        let src = match src {
            Value::Outline(o) => Value::points2(&o.points), // an outline reads like its list of points
            v => v,
        };
        let n = iter_len(&src, b[i].span)?;
        for k in 0..n {
            let v = iter_get(&src, k);
            let s2 = Arc::new(Scope::one(sc.clone(), b[i].name, v));
            if i + 1 < b.len() {
                self.exec_for(b, i + 1, body, &s2, out)?;
            } else {
                self.exec_block(body, &s2, out, Group::No)?;
            }
            self.ticks = self.ticks.wrapping_add(1);
            if self.ticks & 0x3ff == 0 {
                if let Some(c) = &self.cancel {
                    if c.load(Ordering::Relaxed) {
                        return Err(err(ErrorKind::Cancelled, b[i].span, "cancelled"));
                    }
                }
            }
        }
        Ok(())
    }

    fn exec_call(&mut self, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let m = mc.modifiers;
        if m.disable {
            return Ok(());
        }
        if m.root {
            return Err(err(ErrorKind::Syntax, mc.span, "the `!` modifier is not supported; to build one thing only, use `--expr` or `--part` on the command line"));
        }
        if m.background {
            let mut tmp = Vec::new();
            self.exec_call_inner(mc, sc, &mut tmp)?;
            for mut n in tmp {
                for x in self.all_xforms.iter().rev() {
                    n = Node { op: x.b.name, args: x.args.clone(), dim: n.dim, children: vec![n], src: x.src, fe: x.fe, fn_: x.fn_, highlight: false };
                }
                self.out.background.push(n);
            }
            return Ok(());
        }
        let start = out.len();
        self.exec_call_inner(mc, sc, out)?;
        if m.highlight {
            for n in &mut out[start..] {
                n.highlight = true;
            }
        }
        Ok(())
    }

    fn exec_call_inner(&mut self, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let name = mc.path[0];
        if mc.path.len() > 1 {
            let mut v = self.var(name, mc.span, sc)?;
            for seg in &mc.path[1..] {
                v = self.field(&v, *seg, mc.span)?;
            }
            let full = mc.path.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(".");
            return match v {
                Value::Module(m) => self.call_module(&m.def, &m.scope, mc, sc, out),
                Value::Func(_) => Err(err(ErrorKind::Type, mc.span, format!("`{full}` is a function: it returns a value and builds nothing; use it in an expression"))),
                other => Err(err(ErrorKind::Type, mc.span, format!("`{full}` is {}, not a module", other.describe()))),
            };
        }
        // inside loads() and flow() the setup statements are the built-in ones
        let setup_name = self.k.setup.contains(&name);
        let block = if self.loads.is_some() { Some(("loads", table::LOADS_STATEMENTS)) } else if self.lighten.is_some() { Some(("lighten", table::LIGHTEN_STATEMENTS)) } else { self.flow.as_ref().map(|_| ("flow", table::FLOW_STATEMENTS)) };
        if let Some((block, _)) = block.filter(|b| setup_name && b.1.contains(&name.as_str())) {
            if let Some((def, _)) = find_module(sc, name) {
                return Err(err(ErrorKind::Scene, mc.span, format!("inside {block}(), `{name}` is the built-in statement, but this design also has its own module `{name}`; rename the module"))
                    .note(def.span, format!("the design's module `{name}`")));
            }
            let b = self.k.builtins[&name];
            return self.exec_scene(b, mc, sc, out);
        }
        if let Some((def, dsc)) = find_module(sc, name) {
            return self.call_module(def, dsc, mc, sc, out);
        }
        if self.var_names.contains(&name) {
            if let Lookup::Found(Value::Module(m)) = sc.lookup(name) {
                let m = m.clone();
                return self.call_module(&m.def, &m.scope, mc, sc, out);
            }
        }
        let k = self.k;
        if name == k.children {
            return self.exec_children(mc, sc, out);
        }
        if name == k.echo {
            self.do_echo(&mc.args, mc.span, sc)?;
            return self.exec_block(&mc.children, sc, out, Group::No);
        }
        if name == k.assert {
            self.do_assert(&mc.args, mc.span, sc)?;
            return self.exec_block(&mc.children, sc, out, Group::No);
        }
        // outside a setup, `screw` is more likely the library's component
        let own = setup_name && find_func(sc, name).is_some();
        if let Some(b) = k.builtins.get(&name).copied().filter(|_| !own) {
            return if b.class == Class::Scene { self.exec_scene(b, mc, sc, out) } else { self.exec_geometry(b, mc, sc, out) };
        }
        // unknown module
        if let Some((def, _)) = find_func(sc, name) {
            return Err(match def.body {
                FuncBody::Component(_) => err(
                    ErrorKind::Type,
                    mc.span,
                    format!("`{name}` is a component: it returns a record. Write `h = {name}(...);` and call its modules, as in `h.leaf();`"),
                ),
                FuncBody::Expr(_) => err(ErrorKind::Type, mc.span, format!("`{name}` is a function: it returns a value and builds nothing; use it in an expression")),
            });
        }
        if funcs::builtin_fn(name).is_some() || k.host.contains_key(&name) {
            return Err(err(ErrorKind::Type, mc.span, format!("`{name}` is a function: it returns a value and builds nothing; use it in an expression or in check(...)")));
        }
        let mut cands: Vec<&str> = visible_defs(sc, true).iter().map(|s| s.as_str()).collect();
        cands.extend(table::BUILTINS.iter().map(|b| b.name));
        cands.extend(table::SPECIAL_MODULES.iter().copied());
        let hint = match name.as_str() {
            "resize" => "; there is no resize(), use scale()".to_string(),
            "render" => "; there is no render(), it is not needed".to_string(),
            "intersection_for" => "; there is no intersection_for(), use intersection() around a for loop of unions".to_string(),
            "surface" => "; there is no surface(), use patch() or import()".to_string(),
            "slide" | "push" | "shift" | "bond" if self.loads.is_some() => "; it comes in a later version. A setup now takes fix, rest, screw, force, pressure, torque and gravity".to_string(),
            "vent" | "opening" | "source" if self.flow.is_some() => format!("; a flow() takes {}", table::FLOW_STATEMENTS.join(", ")),
            "optimise" | "optimize" | "lightened" => "; did you mean `lighten`?".to_string(),
            "airflow" => "; did you mean `flow`?".to_string(),
            "load" => "; did you mean `loads`?".to_string(),
            "fillet" => "; there is no general fillet(): use `r=` on the shape, or `fillet=` on linear_extrude".to_string(),
            n => did_you_mean(n, cands),
        };
        Err(err(ErrorKind::UnknownName, mc.span, format!("unknown module `{name}`{hint}")))
    }

    fn call_module(&mut self, def: &Arc<ModuleDef>, dsc: &Arc<Scope>, mc: &Arc<ModuleCall>, caller: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        self.enter(mc.span)?;
        let mark = self.specials.len();
        let saved = self.children.clone();
        let r = (|| {
            let uses = self.uses_of(&def.body)?;
            let s2 = Arc::new(Scope::new(Some(dsc.clone()), def.frame_names.clone(), def.body.defs.clone(), uses));
            self.bind_ast(Some(def.name), &def.params, &mc.args, caller, &s2, mc.span)?;
            let n = self.count_children(&mc.children, caller);
            self.specials.push((self.k.children_count, Value::Num(n as f64)));
            self.children = Some(Rc::new(ChildCtx { call: mc.clone(), scope: caller.clone(), outer: saved.clone() }));
            self.run_block(&def.body, &s2, def.params.len(), out, Group::No)
        })();
        self.children = saved;
        self.specials.truncate(mark);
        self.depth -= 1;
        r.map_err(|e| {
            if e.notes.len() < 3 && e.span != mc.span {
                e.note(mc.span, format!("in `{}`, called here", def.name))
            } else {
                e
            }
        })
    }

    fn exec_children(&mut self, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let Some(ctx) = self.children.clone() else {
            return Err(err(ErrorKind::Scene, mc.span, "children() only has a meaning inside a module: it stands for the shapes the module is applied to"));
        };
        if !mc.children.stmts.is_empty() {
            return Err(err(ErrorKind::Arguments, mc.span, "children() takes no children of its own"));
        }
        let mark = self.specials.len();
        let cargs = self.eval_args(&mc.args, sc)?;
        self.specials.truncate(mark);
        if cargs.len() > 1 || cargs.first().map_or(false, |c| c.name.is_some() && c.name.unwrap().as_str() != "index") {
            return Err(err(ErrorKind::Arguments, mc.span, "children() takes nothing, or one index: `children(0)`"));
        }
        let total = self.count_children(&ctx.call.children, &ctx.scope);
        let picks: Option<Vec<usize>> = match cargs.first() {
            None => None,
            Some(c) => {
                let idxs: Vec<f64> = match &c.value {
                    Value::Num(n) => vec![*n],
                    Value::Nums(v) => v.to_vec(),
                    Value::Range(r) => range_values(r).collect(),
                    v => return Err(err(ErrorKind::Type, c.span, format!("children(): the index must be a number or a list of numbers, got {}", v.describe()))),
                };
                let mut p = Vec::new();
                for i in idxs {
                    if i.fract() != 0.0 || i < 0.0 || i as usize >= total {
                        return Err(err(
                            ErrorKind::Index,
                            c.span,
                            format!("children({}) is outside the {total} {} this module was given", fmt_num(i), if total == 1 { "child" } else { "children" }),
                        ));
                    }
                    p.push(i as usize);
                }
                Some(p)
            }
        };
        let saved = std::mem::replace(&mut self.children, ctx.outer.clone());
        let block = &ctx.call.children;
        let r = match picks {
            None => self.exec_block(block, &ctx.scope, out, Group::No),
            Some(p) => (|| {
                for i in p {
                    self.exec_block(block, &ctx.scope, out, Group::Select(i))?;
                }
                Ok(())
            })(),
        };
        self.children = saved;
        r
    }

    fn exec_geometry(&mut self, b: &'static Builtin, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        if let Some(why) = self.no_geometry {
            return Err(err(ErrorKind::Scene, mc.span, format!("`{}` builds geometry, which is not possible in {why}", b.name)));
        }
        let mark = self.specials.len();
        let r = self.exec_geometry_inner(b, mc, sc, out);
        self.specials.truncate(mark);
        r
    }

    fn exec_geometry_inner(&mut self, b: &'static Builtin, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let cargs = self.eval_args(&mc.args, sc)?;
        // sweep(helix(...)): the path is still the very list helix() made, so its parameters are known
        let helix = if b.name == "sweep" {
            cargs.iter().find(|c| c.name.map_or(true, |n| n.as_str() == "path")).and_then(|c| match &c.value {
                Value::Mat(m) => self.helices.iter().find(|(h, _)| Arc::ptr_eq(h, m)).map(|(_, p)| *p),
                _ => None,
            })
        } else {
            None
        };
        let mut args = self.bind(b.name, b.params, cargs, mc.span)?;
        if let Some(p) = helix {
            args.set("helix", Value::nums(p.to_vec()));
        }
        let (fe, fn_) = self.resolution(mc.span)?;
        let mut kids = Vec::new();
        if b.kids == Kids::No {
            if !mc.children.stmts.is_empty() {
                return Err(err(ErrorKind::Arguments, mc.span, format!("{}() is a shape and takes no children; end it with `;`", b.name)));
            }
        } else {
            if mc.children.stmts.is_empty() {
                return Err(err(ErrorKind::Arguments, mc.span, format!("{}() has nothing to work on; write `{}(...) shape();`", b.name, b.name)));
            }
            let is_xf = b.class == Class::Transform;
            let track = is_xf && self.in_part.is_none();
            if track {
                let multi = (b.name == "mirror" && args.bool("copy")) || (b.name == "place" && args.frames("f").len() != 1);
                self.xforms.push(Xf { b, args: args.clone(), src: mc.src, fe, fn_, multi });
            } else if !is_xf {
                self.op_stack.push(b.name);
            }
            if is_xf {
                self.all_xforms.push(Xf { b, args: args.clone(), src: mc.src, fe, fn_, multi: false });
            }
            let r = self.exec_block(&mc.children, sc, &mut kids, Group::Each { keep_empty: b.name == "difference" });
            if is_xf {
                self.all_xforms.pop();
            }
            if track {
                self.xforms.pop();
            } else if !is_xf {
                self.op_stack.pop();
            }
            r?;
        }
        let sources = self.sources;
        let line_of = move |id: SourceId| -> u32 { sources.get(id.wrapping_sub(1) as usize).map_or(0, |s| s.line) };
        let files = self.files;
        let loader = self.loader;
        let from = files.path(mc.span.file).to_string();
        let resolve = move |p: &str| loader.resolve(p, if from.is_empty() { None } else { Some(&from) });
        let f = Finish { span: mc.span, src: mc.src, fe, fn_, line_of: &line_of, resolve: &resolve };
        if let Some(n) = nodeops::finish(b, args, kids, &f)? {
            out.push(n);
        }
        Ok(())
    }

    /// Wrap a node in the transforms that enclose the current statement.
    fn wrap_xforms(&self, mut n: Node) -> Node {
        for x in self.xforms.iter().rev() {
            n = Node { op: x.b.name, args: x.args.clone(), dim: n.dim, children: vec![n], src: x.src, fe: x.fe, fn_: x.fn_, highlight: false };
        }
        n
    }

    // ---------- scene statements ----------

    fn exec_scene(&mut self, b: &'static Builtin, mc: &Arc<ModuleCall>, sc: &Arc<Scope>, out: &mut Vec<Node>) -> Result<()> {
        let sp = mc.span;
        let name = b.name;
        if b.kids == Kids::No && !mc.children.stmts.is_empty() {
            return Err(err(ErrorKind::Arguments, sp, format!("{name}() takes no children; end it with `;`")));
        }
        // an empty state is the assembled arrangement under another name
        if b.kids == Kids::Yes && mc.children.stmts.is_empty() && !matches!(name, "state" | "lighten") {
            if name == "loads" {
                return Err(err(ErrorKind::Arguments, sp, format!("loads() is empty; say how the part is held and what pushes on it: {LOADS_USAGE}")));
            }
            if name == "flow" {
                return Err(err(ErrorKind::Arguments, sp, format!("flow() is empty; say what moves the air: {FLOW_USAGE}")));
            }
            return Err(err(ErrorKind::Arguments, sp, format!("{name}() is empty; write `{name}(...) {{ ... }}`")));
        }
        if let Some(why) = self.no_geometry {
            if name != "check" && name != "row" && name != "display" {
                return Err(err(ErrorKind::Scene, sp, format!("`{name}` is not possible in {why}")));
            }
        }
        match name {
            "check" => return self.exec_check(b, mc, sc),
            "row" => return self.exec_row(mc, sc),
            "display" => return self.exec_display(mc, sc),
            _ => {}
        }
        let mark = self.specials.len();
        let cargs = self.eval_args(&mc.args, sc)?;
        let args = self.bind(name, b.params, cargs, sp);
        self.specials.truncate(mark);
        let args = args?;
        let top_level_only = |me: &Self, what: &str| -> Result<()> {
            if let Some(p) = &me.in_part {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside {p}; it must stand on its own")));
            }
            if let Some(op) = me.op_stack.last() {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside {op}(); it can sit in modules, loops and transforms, but not inside a boolean or another operation")));
            }
            if me.loads.is_some() {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside loads(); it must stand on its own")));
            }
            if me.flow.is_some() {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside flow(); it must stand on its own")));
            }
            if me.lighten.is_some() {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside lighten(); it must stand on its own")));
            }
            if me.joint.is_some() || me.state.is_some() {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside a {}; it must stand on its own", if me.joint.is_some() { "joint" } else { "state" })));
            }
            if let Some(x) = me.xforms.iter().find(|x| x.multi) {
                return Err(err(ErrorKind::Scene, sp, format!("{what} is inside {}(), which makes several copies; that would repeat its name. Use a loop and `str(\"Name \", i)`", x.b.name)));
            }
            Ok(())
        };
        match name {
            "part" => {
                let pname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("part(\"{pname}\")"))?;
                if pname.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, "a part needs a name"));
                }
                if let Some(prev) = self.out.parts.iter().find(|p| p.name == pname) {
                    return Err(err(ErrorKind::Scene, sp, format!("part \"{pname}\" already exists; names are unique. In a loop, use `str(\"{pname} \", i)`")).note(prev.span, "first defined here"));
                }
                if let Some(a) = self.out.assemblies.iter().find(|a| a.name == pname) {
                    return Err(err(ErrorKind::Scene, sp, format!("\"{pname}\" is already the name of an assembly; parts and assemblies share their names, so each needs its own")).note(a.span, "the assembly is defined here"));
                }
                self.in_part = Some(format!("part(\"{pname}\")"));
                let mut nodes = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut nodes, Group::No);
                self.in_part = None;
                r?;
                let node = self.root_node(nodes, sp, &format!("part \"{pname}\""))?;
                let node = self.wrap_xforms(node);
                if let Some(a) = self.assembly.as_ref().and_then(|n| self.out.assemblies.iter_mut().find(|a| a.name == *n)) {
                    a.parts.push(pname.clone());
                }
                self.out.parts.push(Part { name: pname, node, print: args.vec3("print"), reference: args.bool("ref"), hidden: args.bool("hidden"), material: args.get("material").and_then(crate::materials::Material::from_value).map(Arc::new), default_material: false, implicit: false, span: sp, src: mc.src });
            }
            "assembly" => {
                let aname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("assembly(\"{aname}\")"))?;
                if aname.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, "an assembly needs a name"));
                }
                if let Some(prev) = self.out.assemblies.iter().find(|a| a.name == aname) {
                    return Err(err(ErrorKind::Scene, sp, format!("assembly \"{aname}\" already exists; write all its parts in one place")).note(prev.span, "first defined here"));
                }
                if let Some(p) = self.out.parts.iter().find(|p| p.name == aname) {
                    return Err(err(ErrorKind::Scene, sp, format!("\"{aname}\" is already the name of a part; parts and assemblies share their names, so each needs its own")).note(p.span, "the part is defined here"));
                }
                self.out.assemblies.push(Assembly { name: aname.clone(), parent: self.assembly.clone(), parts: Vec::new(), span: sp });
                let outer = self.assembly.replace(aname.clone());
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                self.assembly = outer;
                r?;
                if let Some(n) = stray.first() {
                    let at = self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
                    return Err(err(ErrorKind::Scene, at, format!("this `{}` is in assembly \"{aname}\" but in no part; an assembly holds part(\"Name\") statements", n.op)));
                }
                if crate::ir::members(&self.out.assemblies, &aname).map_or(true, |m| m.is_empty()) {
                    return Err(err(ErrorKind::Scene, sp, format!("assembly \"{aname}\" has no part in it; write its part() statements between its braces")));
                }
            }
            "joint" => {
                let jname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("joint(\"{jname}\")"))?;
                if let Some(prev) = self.out.joints.iter().find(|j| j.name == jname) {
                    return Err(err(ErrorKind::Scene, sp, format!("joint \"{jname}\" already exists; names are unique")).note(prev.span, "first defined here"));
                }
                let at = if args.has("at") { args.frames("at") } else { vec![Frame::IDENTITY] };
                self.joint = Some(Joint { name: jname.clone(), at, ops: Vec::new(), span: sp });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let j = self.joint.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    let at = self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
                    return Err(err(ErrorKind::Scene, at, format!("this `{}` is in joint \"{jname}\" but not under add(\"Part\") or cut(\"Part\"), so it belongs to no part", n.op)));
                }
                if j.ops.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, format!("joint \"{jname}\" does nothing; give it add(\"Part\") or cut(\"Part\") statements")));
                }
                self.out.joints.push(j);
            }
            "add" | "cut" => {
                let pname = args.str("part").unwrap().to_string();
                if self.joint.is_none() || self.in_part.is_some() {
                    return Err(err(ErrorKind::Scene, sp, format!("{name}(\"{pname}\") belongs directly inside a joint: `joint(\"Name\") {{ {name}(\"{pname}\") ...; }}`")));
                }
                if let Some(op) = self.op_stack.last() {
                    return Err(err(ErrorKind::Scene, sp, format!("{name}(\"{pname}\") is inside {op}(); put the {op}() inside the {name}() instead")));
                }
                self.in_part = Some(format!("{name}(\"{pname}\") of joint \"{}\"", self.joint.as_ref().unwrap().name));
                let mut nodes = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut nodes, Group::No);
                self.in_part = None;
                r?;
                let node = self.root_node(nodes, sp, &format!("{name}(\"{pname}\")"))?;
                // Transforms inside the joint apply; those around the joint do too.
                let node = self.wrap_xforms(node);
                let kind = if name == "add" { JointOpKind::Add } else { JointOpKind::Cut };
                self.joint.as_mut().unwrap().ops.push(JointOp { kind, part: pname, node, span: sp });
            }
            "state" => {
                let sname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("state(\"{sname}\")"))?;
                if sname == "assembled" {
                    return Err(err(ErrorKind::Scene, sp, "\"assembled\" is the state parts are in without any state; pick another name. To leave a part out of it, write part(..., hidden=true) and state(\"other\", show=[\"that part\"])"));
                }
                if let Some(prev) = self.out.states.iter().find(|s| s.name == sname) {
                    return Err(err(ErrorKind::Scene, sp, format!("state \"{sname}\" already exists; names are unique")).note(prev.span, "first defined here"));
                }
                let show = match args.get("show") {
                    None => Vec::new(),
                    Some(v) => match v.elements().map(|l| l.iter().map(|x| x.as_str().map(|s| s.to_string())).collect::<Option<Vec<String>>>()) {
                        Some(Some(l)) => l,
                        _ => return Err(err(ErrorKind::Arguments, sp, "show= takes names of parts with hidden=true: `show=[\"Arm, old\"]`")),
                    },
                };
                self.state = Some(State { name: sname.clone(), show, ops: Vec::new(), span: sp });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let s = self.state.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    return Err(err(ErrorKind::Scene, sp, format!("state \"{sname}\" contains a `{}`; a state only holds move(...) and hide(...)", n.op)));
                }
                self.out.states.push(s);
            }
            "loads" => {
                let lname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("loads(\"{lname}\")"))?;
                self.no_moved_setup("loads", sp)?;
                if lname.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, "a loads() setup needs a name: checks refer to it as setup=\"name\""));
                }
                if let Some(prev) = self.out.loads.iter().find(|l| l.name == lname) {
                    return Err(err(ErrorKind::Scene, sp, format!("loads \"{lname}\" already exists; names are unique")).note(prev.span, "first defined here"));
                }
                if let Some(prev) = self.out.flows.iter().find(|l| l.name == lname) {
                    return Err(err(ErrorKind::Scene, sp, format!("\"{lname}\" is already the name of a flow(); checks and shots name a setup, so each needs its own")).note(prev.span, "first defined here"));
                }
                let kinds = "\"short\" (seconds to minutes, now and then), \"sustained\" (hours or more: a shelf, a hook) or \"cyclic\" (repeated many thousand times)";
                let lasting = match args.str("lasting") {
                    None => return Err(err(ErrorKind::Arguments, sp, format!("loads \"{lname}\" has no lasting=; plastic carries less the longer the load stays, so there is no default. Say {kinds}"))),
                    Some(t) => match Lasting::ALL.into_iter().find(|l| l.name() == t) {
                        Some(l) => l,
                        None => return Err(err(ErrorKind::Arguments, sp, format!("loads: `lasting` must be {kinds}, got \"{t}\"{}", did_you_mean(t, Lasting::ALL.into_iter().map(|l| l.name()))))),
                    },
                };
                self.loads = Some(Loads {
                    name: lname.clone(),
                    lasting,
                    state: args.str("state").unwrap_or("assembled").to_string(),
                    grid: args.num("grid"),
                    part: String::new(),
                    supports: Vec::new(),
                    loads: Vec::new(),
                    span: sp,
                    src: mc.src,
                });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let l = self.loads.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    let at = self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
                    return Err(err(ErrorKind::Scene, at, format!("loads \"{lname}\" contains a `{}`; a setup builds nothing and only holds fix, rest, screw, force, pressure, torque and gravity", n.op)));
                }
                if l.supports.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, format!("loads \"{lname}\" holds nothing in place; add fix(), rest() or screw(): {LOADS_USAGE}")));
                }
                if l.loads.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, format!("loads \"{lname}\" has supports but no load; add force(\"{}\", [0, 0, -10], in=...) in newtons, or gravity()", l.part)));
                }
                self.out.loads.push(l);
            }
            "flow" => {
                let fname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("flow(\"{fname}\")"))?;
                self.no_moved_setup("flow", sp)?;
                if fname.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, "a flow() setup needs a name: checks refer to it as setup=\"name\""));
                }
                if let Some(prev) = self.out.flows.iter().find(|l| l.name == fname) {
                    return Err(err(ErrorKind::Scene, sp, format!("flow \"{fname}\" already exists; names are unique")).note(prev.span, "first defined here"));
                }
                if let Some(prev) = self.out.loads.iter().find(|l| l.name == fname) {
                    return Err(err(ErrorKind::Scene, sp, format!("\"{fname}\" is already the name of a loads(); checks and shots name a setup, so each needs its own")).note(prev.span, "first defined here"));
                }
                let area = args.get("in").map(|b| setup_box("flow", b, sp)).transpose()?;
                if let Some((lo, hi)) = area {
                    if (0..3).any(|k| hi[k] - lo[k] <= 0.0) {
                        return Err(err(ErrorKind::Arguments, sp, "flow(): `in` is the box of air, and it has no volume"));
                    }
                }
                let ambient = args.num("ambient").unwrap();
                if !(-60.0..=300.0).contains(&ambient) {
                    return Err(err(ErrorKind::Arguments, sp, format!("flow(): `ambient` is the air temperature in degrees C, from -60 to 300, got {}", fmt_num(ambient))));
                }
                self.flow = Some(Flow {
                    name: fname.clone(),
                    state: args.str("state").unwrap_or("assembled").to_string(),
                    area,
                    ambient,
                    grid: args.num("grid"),
                    wind: None,
                    openings: Vec::new(),
                    probes: Vec::new(),
                    heat: Vec::new(),
                    gravity: false,
                    ignore: Vec::new(),
                    manual: args.bool("manual"),
                    span: sp,
                    src: mc.src,
                });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let f = self.flow.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    let at = self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
                    return Err(err(ErrorKind::Scene, at, format!("flow \"{fname}\" contains a `{}`; a setup builds nothing and only holds {}", n.op, table::FLOW_STATEMENTS.join(", "))));
                }
                let moved = f.wind.is_some() || f.openings.iter().any(|o| matches!(o.verb(), "fan" | "inlet"));
                if !moved && !(f.gravity && !f.heat.is_empty()) {
                    return Err(err(ErrorKind::Scene, sp, format!("nothing moves the air in flow \"{fname}\": add fan(), inlet() or wind(), or heat() with gravity() for warm air that rises by itself. {FLOW_USAGE}")));
                }
                if f.gravity && f.heat.is_empty() {
                    return Err(err(ErrorKind::Scene, sp, format!("flow \"{fname}\" has gravity() but no heat(): only warm air rises, so gravity changes nothing")));
                }
                self.out.flows.push(f);
            }
            _ if self.flow.is_some() && table::FLOW_STATEMENTS.contains(&name) => {
                self.no_moved_setup("flow", sp)?;
                self.exec_flow_statement(name, &args, sp)?;
            }
            "fan" | "inlet" | "outlet" | "gate" | "probe" | "wind" | "heat" | "ignore" => {
                return Err(err(ErrorKind::Scene, sp, format!("{name}() belongs inside a flow() block: {FLOW_USAGE}")));
            }
            "fix" | "rest" | "screw" | "force" | "pressure" | "torque" | "gravity" => {
                if self.loads.is_none() {
                    if name == "gravity" {
                        return Err(err(ErrorKind::Scene, sp, format!("gravity() belongs inside a loads() block (own weight) or a flow() block (warm air rises): {LOADS_USAGE}")));
                    }
                    return Err(err(ErrorKind::Scene, sp, format!("{name}() belongs inside a loads() block: {LOADS_USAGE}")));
                }
                self.no_moved_setup("loads", sp)?;
                self.exec_setup_statement(name, &args, sp, mc.src)?;
            }
            "animation" => {
                let aname = args.str("name").unwrap().to_string();
                top_level_only(self, &format!("animation(\"{aname}\")"))?;
                if let Some(prev) = self.out.animations.iter().find(|a| a.name == aname) {
                    return Err(err(ErrorKind::Scene, sp, format!("animation \"{aname}\" already exists; names are unique")).note(prev.span, "first defined here"));
                }
                self.animation = Some(Animation { name: aname.clone(), shots: Vec::new(), span: sp });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let a = self.animation.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    return Err(err(ErrorKind::Scene, sp, format!("animation \"{aname}\" contains a `{}`; an animation only holds shot(...)", n.op)));
                }
                if a.shots.len() < 2 {
                    return Err(err(ErrorKind::Scene, sp, format!("animation \"{aname}\" needs at least two shots: where it starts, and where it goes")));
                }
                let (first, last) = (&a.shots[0], a.shots.last().unwrap());
                if !last.same_picture(first) {
                    return Err(err(
                        ErrorKind::Scene,
                        last.span,
                        format!(
                            "animation \"{aname}\" does not end where it starts, so it would jump when it repeats; make the last shot the same picture as the first: {}",
                            // a default is still an empty word while the shots are read
                            shot_text(first).replace("show=\"\"", if self.out.flows.iter().any(|f| Some(f.name.as_str()) == first.sim.as_deref()) { "show=\"streamlines\"" } else if self.out.lightens.iter().any(|l| Some(l.name.as_str()) == first.sim.as_deref()) { "show=\"after\"" } else { "show=\"strength\"" })
                        ),
                    )
                    .note(first.span, "the first shot"));
                }
                self.out.animations.push(a);
            }
            "shot" => {
                let Some(an) = self.animation.as_mut() else {
                    return Err(err(ErrorKind::Scene, sp, "shot(...) belongs inside an animation: `animation(\"showcase\") { shot(view=[35, 25]); shot(6, view=[395, 25]); }`"));
                };
                let prev = an.shots.last().cloned();
                let seconds = args.num("seconds").unwrap_or(0.0);
                if prev.is_none() && seconds != 0.0 {
                    return Err(err(ErrorKind::Arguments, sp, "the first shot is where the animation starts; it takes no time. Give seconds from the second shot on"));
                }
                if prev.is_some() && seconds <= 0.0 {
                    return Err(err(ErrorKind::Arguments, sp, "a shot after the first needs the seconds it takes to get there: `shot(3, state=\"open\")`"));
                }
                let hide = match args.get("hide") {
                    None => prev.as_ref().map(|p| p.hide.clone()).unwrap_or_default(),
                    Some(v) => match (v.as_str(), v.elements()) {
                        (Some(one), _) => vec![one.to_string()],
                        (None, Some(list)) if list.iter().all(|x| x.as_str().is_some()) => list.iter().map(|x| x.as_str().unwrap().to_string()).collect(),
                        _ => return Err(err(ErrorKind::Arguments, sp, "hide= takes part names: `hide=[\"Lid\", \"Cover\"]`, or `hide=[]` to show every part again")),
                    },
                };
                let view = args.vec2("view").or(prev.as_ref().map(|p| p.view)).unwrap_or([35.0, 25.0]);
                if view[1].abs() > 90.0 {
                    return Err(err(ErrorKind::Arguments, sp, "view=[around, up]: `up` is degrees above the horizon, from -90 (from below) to 90 (from the top)"));
                }
                let sim = match args.str("sim") {
                    Some("") => None,
                    Some(s) => Some(s.to_string()),
                    None => prev.as_ref().and_then(|p| p.sim.clone()),
                };
                let before = prev.as_ref().filter(|p| p.sim.is_some());
                let show = match args.str("show") {
                    Some(w) if !Shot::SHOWS.contains(&w) && !Shot::FLOW_SHOWS.contains(&w) && !Shot::LIGHTEN_SHOWS.contains(&w) => {
                        return Err(err(ErrorKind::Arguments, sp, format!("show= is \"strength\", \"movement\" or \"stress\" of a loads(), \"streamlines\", \"speed\", \"pressure\" or \"temperature\" of a flow(), \"before\", \"after\" or \"growing\" of a lighten(), or \"off\"; got \"{w}\"")));
                    }
                    Some(w) if w != "off" && sim.is_none() => {
                        return Err(err(ErrorKind::Arguments, sp, format!("show=\"{w}\" needs the simulation to show: `shot(3, sim=\"shelf\", show=\"{w}\")`, with the name of a loads() or flow() setup, or \"lighten Arm\" for the lighten() of part \"Arm\"")));
                    }
                    Some(w) => w,
                    None => match before {
                        _ if sim.is_none() => "off",
                        // naming the simulation that is on already changes nothing
                        Some(p) if args.str("sim").is_none() || (p.sim == sim && p.show != "off") => &p.show,
                        // strength or streamlines: known once all setups are read
                        _ => "",
                    },
                }
                .to_string();
                if sim.is_none() && args.num("exaggerate").is_some() {
                    return Err(err(ErrorKind::Arguments, sp, "exaggerate= enlarges the movement of a simulation; name one: `shot(sim=\"shelf\", exaggerate=0)`"));
                }
                let exaggerate = args.num("exaggerate").or(before.filter(|_| sim.is_some()).map(|p| p.exaggerate)).unwrap_or(10.0);
                an.shots.push(Shot {
                    seconds,
                    state: args.str("state").map(|s| s.to_string()).or(prev.as_ref().map(|p| p.state.clone())).unwrap_or_else(|| "assembled".to_string()),
                    view,
                    zoom: args.num("zoom").or(prev.as_ref().map(|p| p.zoom)).unwrap_or(1.0),
                    at: match args.vec3("at") {
                        Some(p) => Some(p),
                        None => prev.as_ref().and_then(|p| p.at),
                    },
                    hide,
                    sim,
                    show,
                    exaggerate,
                    span: sp,
                });
            }
            "move" | "hide" => {
                let pname = args.str("part").unwrap().to_string();
                let Some(st) = self.state.as_mut() else {
                    return Err(err(ErrorKind::Scene, sp, format!("{name}(\"{pname}\") belongs inside a state: `state(\"open\") {name}(\"{pname}\", ...);`")));
                };
                if name == "hide" {
                    st.ops.push(StateOp::Hide { part: pname, span: sp });
                } else {
                    let by = args.vec3("by");
                    let around = args.frame("around");
                    let angle = args.num("angle");
                    if around.is_some() != angle.is_some() {
                        return Err(err(ErrorKind::Arguments, sp, "move(): a rotation needs both `around=` (a frame; its Z axis is the hinge) and `angle=` (degrees)"));
                    }
                    if by.is_none() && around.is_none() {
                        return Err(err(ErrorKind::Arguments, sp, "move() needs a distance `[x, y, z]`, or `around=` and `angle=`"));
                    }
                    st.ops.push(StateOp::Move { part: pname, by: by.unwrap_or([0.0; 3]), around, angle: angle.unwrap_or(0.0), span: sp });
                }
            }
            "split" => {
                let pname = args.str("part").unwrap().to_string();
                top_level_only(self, &format!("split(\"{pname}\")"))?;
                if let Some(prev) = self.out.splits.iter().find(|s| s.part == pname) {
                    return Err(err(ErrorKind::Scene, sp, format!("part \"{pname}\" is already split; give one split several frames in `at=`")).note(prev.span, "first split here"));
                }
                let at = args.frames("at");
                if at.is_empty() {
                    return Err(err(ErrorKind::Arguments, sp, "split(): `at=` needs at least one frame"));
                }
                let pins = args.num("pins").unwrap();
                if pins < 0.0 {
                    return Err(err(ErrorKind::Type, sp, "split: `pins` must be 0 or more"));
                }
                let mut print = Vec::new();
                if let Some(p) = args.get("print") {
                    let bad = || err(ErrorKind::Type, sp, format!("split: `print` must be a list of [x, y, z] rotations, one per piece, got {}", p.describe()));
                    match p {
                        Value::Mat(m) if m.cols == 3 => print.extend(m.iter_rows().map(|r| [r[0], r[1], r[2]])),
                        _ => return Err(bad()),
                    }
                    if print.len() != at.len() + 1 {
                        return Err(err(ErrorKind::Arguments, sp, format!("split: {} cut{} make {} pieces, but `print` has {} rotations", at.len(), if at.len() == 1 { "" } else { "s" }, at.len() + 1, print.len())));
                    }
                }
                for key in ["pin_d", "pin_len"] {
                    if let Some(v) = args.num(key) {
                        if !(v > 0.0 && v.is_finite()) {
                            return Err(err(ErrorKind::Type, sp, format!("split: `{key}` must be above 0 mm, got {}", fmt_num(v))));
                        }
                    }
                }
                self.out.splits.push(Split { part: pname, at, pins: pins as u32, fit: args.num("fit").unwrap(), print, pin_d: args.num("pin_d"), pin_len: args.num("pin_len"), span: sp });
            }
            "lighten" => {
                let part = args.str("part").unwrap().to_string();
                top_level_only(self, &format!("lighten(\"{part}\")"))?;
                self.no_moved_setup("lighten", sp)?;
                if let Some(prev) = self.out.lightens.iter().find(|l| l.part == part) {
                    return Err(err(ErrorKind::Scene, sp, format!("\"{part}\" is already lightened; give one lighten() every setup: setup=[\"a\", \"b\"]")).note(prev.span, "first here"));
                }
                let setup = args.get("setup").unwrap();
                let setups: Vec<String> = match (setup.as_str(), setup.elements()) {
                    (Some(one), _) => vec![one.to_string()],
                    (None, Some(l)) if !l.is_empty() && l.iter().all(|x| x.as_str().is_some()) => l.iter().map(|x| x.as_str().unwrap().to_string()).collect(),
                    _ => return Err(err(ErrorKind::Arguments, sp, "lighten(): `setup` is the name of a loads(), or a list of names: the loads the lighter part must carry")),
                };
                let to = args.num("to").unwrap();
                if to >= 1.0 {
                    return Err(err(ErrorKind::Arguments, sp, format!("lighten(): `to` is the share of the volume to keep, between 0 and 1 (0.5: half), got {}", fmt_num(to))));
                }
                if let Some(a) = args.num("overhang").filter(|a| *a >= 90.0) {
                    return Err(err(ErrorKind::Arguments, sp, format!("lighten(): `overhang` is the steepest overhang in degrees, under 90, got {}", fmt_num(a))));
                }
                if let (Some(least), Some(most)) = (args.num("min"), args.num("max")) {
                    if most < 2.0 * least {
                        return Err(err(ErrorKind::Arguments, sp, format!("lighten(): `max`, the thickest member, must be at least twice `min`: {} mm or more with min={}, got {}", fmt_num(2.0 * least), fmt_num(least), fmt_num(most))));
                    }
                }
                self.lighten = Some(crate::ir::Lighten {
                    name: format!("lighten {part}"),
                    part: part.clone(),
                    setups,
                    to,
                    min: args.num("min"),
                    max: args.num("max"),
                    symmetry: args.frames("symmetry"),
                    overhang: args.num("overhang"),
                    grid: args.num("grid"),
                    worst: args.bool("worst"),
                    suggest: args.bool("suggest"),
                    within: None,
                    over: None,
                    keep: Vec::new(),
                    clear: Vec::new(),
                    span: sp,
                });
                let mut stray = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut stray, Group::No);
                let l = self.lighten.take().unwrap();
                r?;
                if let Some(n) = stray.first() {
                    let at = self.sources.get(n.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
                    return Err(err(ErrorKind::Scene, at, format!("lighten(\"{part}\") contains a `{}` that is not under within(), keep() or clear()", n.op)));
                }
                self.out.lightens.push(l);
            }
            "within" | "keep" | "clear" => {
                if self.lighten.is_none() || self.in_part.is_some() {
                    return Err(err(ErrorKind::Scene, sp, format!("{name}() belongs directly inside a lighten(): `lighten(\"Arm\", setup=\"shelf\", to=0.5) {{ {name}() cylinder(h=8, d=12); }}`")));
                }
                if let Some(op) = self.op_stack.last() {
                    return Err(err(ErrorKind::Scene, sp, format!("{name}() is inside {op}(); put the {op}() inside the {name}() instead")));
                }
                self.in_part = Some(format!("{name}() of lighten()"));
                let mut nodes = Vec::new();
                let r = self.exec_block(&mc.children, sc, &mut nodes, Group::No);
                self.in_part = None;
                r?;
                let node = self.root_node(nodes, sp, &format!("{name}()"))?;
                if node.dim != Dim::D3 {
                    return Err(err(ErrorKind::Geometry, sp, format!("{name}() holds a 2D shape; it takes solids")));
                }
                let node = self.wrap_xforms(node);
                let l = self.lighten.as_mut().unwrap();
                match name {
                    "keep" => l.keep.push(node),
                    "clear" => l.clear.push(node),
                    _ if l.within.is_some() => return Err(err(ErrorKind::Scene, sp, format!("lighten(\"{}\") has two within(); put both shapes in one", l.part))),
                    _ if l.suggest => return Err(err(ErrorKind::Scene, sp, "with within() the part is never changed, so suggest=true says nothing more; take it out")),
                    _ => l.within = Some(node),
                }
            }
            _ => unreachable!(),
        }
        let _ = out;
        Ok(())
    }

    /// Positions in a setup are assembly coordinates; a transform around it would silently do nothing.
    fn no_moved_setup(&self, block: &str, sp: Span) -> Result<()> {
        match self.all_xforms.last() {
            Some(x) => Err(err(ErrorKind::Scene, sp, format!("{}() around a {block}() setup has no effect: boxes, points and frames in it are assembly coordinates. Take the setup out and write the positions where they are", x.b.name))),
            None => Ok(()),
        }
    }

    /// One statement of a `loads()` block, checked and stored.
    fn exec_setup_statement(&mut self, name: &'static str, args: &Args, sp: Span, src: SourceId) -> Result<()> {
        if let Some(p) = args.str("part") {
            let l = self.loads.as_mut().unwrap();
            if l.part.is_empty() {
                l.part = p.to_string();
            } else if l.part != p {
                return Err(err(
                    ErrorKind::Scene,
                    sp,
                    format!("loads \"{}\" is about part \"{}\", but this {name}() names \"{p}\"; one setup loads one part. Other parts are rigid: name them with on= or into=, and give \"{p}\" its own loads()", l.name, l.part),
                ));
            }
        }
        let lname = self.loads.as_ref().unwrap().name.clone();
        let own = self.loads.as_ref().unwrap().part.clone();
        let not_itself = |key: &str, other: &str| -> Result<()> {
            if other == own {
                return Err(err(ErrorKind::Scene, sp, format!("{name}(): `{key}` must name another part, not \"{own}\" itself")));
            }
            Ok(())
        };
        match name {
            "gravity" => {
                let l = self.loads.as_mut().unwrap();
                if l.loads.iter().any(|x| x.kind == LoadKind::Gravity) {
                    return Err(err(ErrorKind::Scene, sp, format!("loads \"{lname}\" has gravity() twice")));
                }
                l.loads.push(Load { kind: LoadKind::Gravity, span: sp, src });
            }
            "screw" => {
                let at = args.frames("at");
                if at.is_empty() {
                    return Err(err(ErrorKind::Arguments, sp, "screw(): `at=` needs at least one frame: on the face under the head, +Z pointing out of the part"));
                }
                let (head, d) = (args.num("head").unwrap(), args.num("d").unwrap());
                if head <= d {
                    return Err(err(ErrorKind::Arguments, sp, format!("screw(): the head ({} mm) must be wider than its hole ({} mm)", fmt_num(head), fmt_num(d))));
                }
                let into = args.str("into").map(|s| s.to_string());
                if let Some(o) = &into {
                    not_itself("into", o)?;
                }
                self.loads.as_mut().unwrap().supports.push(Support { kind: SupportKind::Screw { at, head, d, into }, span: sp, src });
            }
            _ => {
                let at = self.setup_where(name, args, sp)?;
                if let Where::On(o) = &at {
                    not_itself("on", o)?;
                }
                let l = self.loads.as_mut().unwrap();
                match name {
                    "fix" => l.supports.push(Support { kind: SupportKind::Fix(at), span: sp, src }),
                    "rest" => l.supports.push(Support { kind: SupportKind::Rest(at), span: sp, src }),
                    "pressure" => {
                        let mpa = args.num("pressure").unwrap();
                        if mpa == 0.0 {
                            return Err(err(ErrorKind::Arguments, sp, "pressure(): 0 pushes on nothing; give MPa: 1 bar is 0.1"));
                        }
                        l.loads.push(Load { kind: LoadKind::Pressure { mpa, at }, span: sp, src });
                    }
                    "torque" => {
                        let moment = args.vec3("torque").unwrap();
                        if moment == [0.0; 3] {
                            return Err(err(ErrorKind::Arguments, sp, "torque(): [0, 0, 0] turns nothing; give N mm about each axis, for example [0, 0, 500]"));
                        }
                        l.loads.push(Load { kind: LoadKind::Torque { moment, at }, span: sp, src });
                    }
                    _ => {
                        let force = args.vec3("force").unwrap();
                        if force == [0.0; 3] {
                            return Err(err(ErrorKind::Arguments, sp, "force(): [0, 0, 0] pushes on nothing; give newtons, for example [0, 0, -weight_of(kg=2)]"));
                        }
                        l.loads.push(Load { kind: LoadKind::Force { force, at }, span: sp, src });
                    }
                }
            }
        }
        Ok(())
    }

    /// One statement of a `flow()` block, checked and stored.
    fn exec_flow_statement(&mut self, name: &'static str, args: &Args, sp: Span) -> Result<()> {
        let f = self.flow.as_mut().unwrap();
        let fname = f.name.clone();
        let wrong = |m: String| Err(err(ErrorKind::Arguments, sp, format!("{name}(): {m}")));
        let twice = |what: &str| Err(err(ErrorKind::Scene, sp, format!("flow \"{fname}\" has {what} twice")));
        match name {
            "gravity" => {
                if f.gravity {
                    return twice("gravity()");
                }
                f.gravity = true;
            }
            "wind" => {
                let v = args.vec3("v").unwrap();
                if f.wind.is_some() {
                    return twice("wind()");
                }
                let speed = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                if speed == 0.0 {
                    return wrong("[0, 0, 0] blows nowhere; give m/s, for example [0, 10, 0]".into());
                }
                if speed > 100.0 {
                    return wrong(format!("{} m/s is too fast: above 100 m/s air is squeezed, which this solver does not do. The unit is m/s: 36 km/h is 10", fmt_num((speed * 10.0).round() / 10.0)));
                }
                f.wind = Some(v);
            }
            "heat" => {
                let part = args.str("part").unwrap();
                if f.heat.iter().any(|h| h.0 == part) {
                    return twice(&format!("heat(\"{part}\")"));
                }
                f.heat.push((part.to_string(), args.num("watts").unwrap(), sp));
            }
            "ignore" => {
                let part = args.str("part").unwrap();
                if f.ignore.iter().any(|h| h.0 == part) {
                    return twice(&format!("ignore(\"{part}\")"));
                }
                f.ignore.push((part.to_string(), sp));
            }
            _ => {
                let own = args.str("name").unwrap().to_string();
                if own.is_empty() {
                    return wrong(format!("it needs a name, which the functions use: {}", if name == "probe" { "speed(\"exit\", setup=...)" } else { "flow_rate(\"exit\", setup=...)" }));
                }
                if let Some(before) = f.openings.iter().map(|o| (&o.name, o.span)).chain(f.probes.iter().map(|p| (&p.name, p.span))).find(|x| *x.0 == own) {
                    return Err(err(ErrorKind::Scene, sp, format!("flow \"{fname}\" already has something named \"{own}\"; each opening and probe needs its own name")).note(before.1, "first defined here"));
                }
                if name == "probe" {
                    let v = args.get("at").unwrap();
                    let Some(at) = v.as_vec3().or_else(|| v.as_frame().map(|x| x.origin)).filter(|p| p.iter().all(|x| x.is_finite())) else {
                        return Err(err(ErrorKind::Type, sp, format!("probe(): `at` must be a point [x, y, z] or a frame, got {}", v.describe())));
                    };
                    f.probes.push(FlowProbe { name: own, at, span: sp });
                    return Ok(());
                }
                let (mut d, mut hub) = (args.num("d"), args.num("hub"));
                let kind = match name {
                    "outlet" => OpeningKind::Outlet,
                    "gate" => OpeningKind::Gate,
                    "inlet" => match (args.num("rate"), args.num("speed")) {
                        (Some(q), None) => OpeningKind::InletRate(q),
                        (None, Some(v)) => OpeningKind::InletSpeed(v),
                        _ => return wrong("say how much air it feeds: rate= in m3/h, or speed= in m/s".into()),
                    },
                    _ => {
                        const WAYS: &str = "curve=[[0, 32], [6, 24], [13.6, 0]] (m3/h and Pa from its data sheet), free=13.6, pressure=32 (the two ends of that curve), type=\"40x10\" (a typical fan of that size), or rate=6 (always that many m3/h)";
                        let ways = ["curve", "free", "type", "rate"].into_iter().filter(|k| args.has(k)).count();
                        if ways != 1 || args.has("pressure") != args.has("free") {
                            return wrong(format!("say what the fan can do, in one way: {WAYS}"));
                        }
                        if let Some(q) = args.num("rate") {
                            OpeningKind::FanRate(q)
                        } else if let (Some(q), Some(p)) = (args.num("free"), args.num("pressure")) {
                            OpeningKind::Fan { curve: vec![[0.0, p], [q, 0.0]], typical: None }
                        } else if let Some(t) = args.str("type") {
                            let Some(k) = FAN_TYPES.iter().find(|k| k.0 == t) else {
                                return wrong(format!("there is no typical fan \"{t}\"{}; there are {}. Or give curve= from the data sheet", did_you_mean(t, FAN_TYPES.iter().map(|k| k.0)), FAN_TYPES.iter().map(|k| k.0).collect::<Vec<_>>().join(", ")));
                            };
                            if args.has("size") {
                                return wrong("type= is a round fan and brings its own diameter; leave out size=".into());
                            }
                            d = d.or(Some(k.3));
                            hub = hub.or(Some(k.4));
                            OpeningKind::Fan { curve: vec![[0.0, k.2], [k.1, 0.0]], typical: Some(k.0) }
                        } else {
                            let v = args.get("curve").unwrap();
                            let curve: Vec<[f64; 2]> = match v {
                                Value::Mat(m) if m.cols == 2 && m.rows() >= 2 && m.data.iter().all(|x| x.is_finite()) => m.iter_rows().map(|r| [r[0], r[1]]).collect(),
                                v => return Err(err(ErrorKind::Type, sp, format!("fan(): `curve` must be at least two points [m3/h, Pa], got {}", v.describe()))),
                            };
                            if curve[0][0] != 0.0 || curve.windows(2).any(|w| w[1][0] <= w[0][0]) {
                                return wrong("`curve` starts at 0 m3/h and its flow rises from point to point".into());
                            }
                            if curve[0][1] <= 0.0 || curve.iter().any(|p| p[1] < 0.0) || curve.windows(2).any(|w| w[1][1] > w[0][1]) {
                                return wrong("the pressure of `curve` falls from point to point, down to 0 at free flow".into());
                            }
                            if curve[curve.len() - 1][1] >= curve[curve.len() - 2][1] {
                                return wrong("the last two points of `curve` have the same pressure; the curve must end falling, at best with 0 Pa at free flow".into());
                            }
                            OpeningKind::Fan { curve, typical: None }
                        }
                    }
                };
                let patch = match (d, args.vec2("size")) {
                    (Some(d), None) => Patch::Disc { d, hub: hub.unwrap_or(0.0) },
                    (None, Some(size)) if hub.is_none() => Patch::Rect { size },
                    (None, Some(_)) => return wrong("`hub` goes with `d`".into()),
                    _ => return wrong("say how large it is: d= for a round one, or size=[w, h] along the frame's X and Y".into()),
                };
                match patch {
                    Patch::Disc { d, hub } if hub >= d => return wrong(format!("the hub ({} mm) must be smaller than the fan ({} mm)", fmt_num(hub), fmt_num(d))),
                    Patch::Rect { size } if size[0] <= 0.0 || size[1] <= 0.0 => return wrong("`size` needs two lengths above 0".into()),
                    _ => {}
                }
                f.openings.push(Opening { name: own, at: args.frame("at").unwrap(), patch, kind, span: sp });
            }
        }
        Ok(())
    }

    /// Which surface `fix`, `rest` or a load means: exactly one of `in=`, `on=` and `at=` with `d=`.
    fn setup_where(&self, name: &str, args: &Args, sp: Span) -> Result<Where> {
        const WAYS: &str = "in=[[x0, y0, z0], [x1, y1, z1]] (the surface inside a box), on=\"Other part\" (where they touch), or at=[x, y, z], d=8 (within d/2 of a point or a frame's origin)";
        let given: Vec<&str> = ["in", "on", "at"].into_iter().filter(|k| args.has(k)).collect();
        match given[..] {
            [_] => {}
            [] => return Err(err(ErrorKind::Arguments, sp, format!("{name}(): say which surface: {WAYS}"))),
            _ => return Err(err(ErrorKind::Arguments, sp, format!("{name}(): `{}` are given together; pick one: {WAYS}", given.join("` and `")))),
        }
        if args.has("d") && !args.has("at") {
            return Err(err(ErrorKind::Arguments, sp, format!("{name}(): `d=` goes with `at=`: the surface within d/2 of that point")));
        }
        if let Some(b) = args.get("in") {
            return setup_box(name, b, sp).map(|(lo, hi)| Where::Box { lo, hi });
        }
        if let Some(o) = args.str("on") {
            return Ok(Where::On(o.to_string()));
        }
        let v = args.get("at").unwrap();
        let points: Vec<[f64; 3]> = match v {
            Value::Frame(f) => vec![f.apply([0.0; 3])],
            Value::Nums(n) if n.len() == 3 => vec![[n[0], n[1], n[2]]],
            Value::List(l) if !l.is_empty() && l.iter().all(|x| x.as_frame().is_some()) => l.iter().map(|x| x.as_frame().unwrap().apply([0.0; 3])).collect(),
            Value::Mat(m) if m.cols == 3 && m.rows() > 0 => m.iter_rows().map(|r| [r[0], r[1], r[2]]).collect(),
            v => return Err(err(ErrorKind::Type, sp, format!("{name}(): `at` must be a point [x, y, z], a frame, or a list of them, got {}", v.describe()))),
        };
        if points.iter().flatten().any(|x| !x.is_finite()) {
            return Err(err(ErrorKind::Type, sp, format!("{name}(): `at` must hold finite numbers")));
        }
        match args.num("d") {
            Some(d) => Ok(Where::Near { points, d }),
            None => Err(err(ErrorKind::Arguments, sp, format!("{name}(): `at=` also needs `d=`, the diameter around the point in mm: {name}(\"...\", ..., at=[0, 0, 10], d=8)"))),
        }
    }

    /// One node for the geometry of a part or joint operation.
    fn root_node(&mut self, nodes: Vec<Node>, sp: Span, what: &str) -> Result<Node> {
        if nodes.is_empty() {
            return Err(err(ErrorKind::Scene, sp, format!("{what} has no geometry")));
        }
        if let Some(h) = nodes.iter().find(|n| nodeops::contains_half(n)) {
            let at = self.sources.get(h.src.wrapping_sub(1) as usize).copied().unwrap_or(sp);
            return Err(err(ErrorKind::Geometry, at, "half() is everything below a plane, so it can only be cut away with difference() or intersected with a solid"));
        }
        let sources = self.sources;
        let line_of = move |id: SourceId| -> u32 { sources.get(id.wrapping_sub(1) as usize).map_or(0, |s| s.line) };
        let dim = nodeops::common_dim(&nodes, what, sp, &line_of)?.unwrap_or(Dim::D3);
        if nodes.len() == 1 {
            return Ok(nodes.into_iter().next().unwrap());
        }
        Ok(Node { op: "group", args: Args::default(), children: nodes, src: 0, dim, fe: 0.02, fn_: 0, highlight: false })
    }

    fn exec_check(&mut self, b: &'static Builtin, mc: &Arc<ModuleCall>, sc: &Arc<Scope>) -> Result<()> {
        let sp = mc.span;
        // The condition is not evaluated now: find it, evaluate the rest.
        let cond_idx = mc
            .args
            .iter()
            .position(|a| a.name == Some(self.k.condition))
            .or_else(|| mc.args.iter().position(|a| a.name.is_none()))
            .ok_or_else(|| err(ErrorKind::Arguments, sp, "check() needs a condition: `check(gap(\"A\", \"B\") >= 0.2, \"message\")`"))?;
        let mark = self.specials.len();
        let mut cargs = Vec::new();
        for (i, a) in mc.args.iter().enumerate() {
            if a.special {
                self.no_setting(a.name.unwrap(), a.span)?;
                let v = self.eval(&a.value, sc)?;
                self.specials.push((a.name.unwrap(), v));
                continue;
            }
            let value = if i == cond_idx { Value::Bool(true) } else { self.eval(&a.value, sc)? };
            cargs.push(CArg { name: a.name, value, span: a.span });
        }
        let specials = self.specials.clone();
        self.specials.truncate(mark);
        let args = self.bind("check", b.params, cargs, sp)?;
        let text = mc.arg_text.get(cond_idx).cloned().unwrap_or_default();
        let message = args.str("message").map(|s| s.to_string()).unwrap_or_else(|| text.clone());
        let state = args.str("state").unwrap_or("assembled").to_string();
        let state_given = args.str("state").is_some();
        self.out.checks.push(Check { message, state, state_given, text, span: sp, src: mc.src, deferred: Deferred { call: mc.clone(), arg: cond_idx, scope: sc.clone(), specials } });
        Ok(())
    }

    fn exec_row(&mut self, mc: &Arc<ModuleCall>, sc: &Arc<Scope>) -> Result<()> {
        let sp = mc.span;
        if self.mode != Mode::Measure {
            return Err(err(ErrorKind::Scene, sp, "row() belongs in a measurement file (name.measure.reopenscad); it prints a line of the measurement table"));
        }
        // each cell on its own: one that cannot be measured is unknown, the others still print
        let mut cargs = Vec::with_capacity(mc.args.len());
        for a in &mc.args {
            if a.special {
                return Err(err(ErrorKind::Arguments, a.span, "row() takes a label and named values, not `$` variables"));
            }
            let value = match self.eval(&a.value, sc) {
                Err(d) if d.kind == ErrorKind::Unknown => Value::unknown(&d.message),
                r => r?,
            };
            cargs.push(CArg { name: a.name, value, span: a.span });
        }
        let mut label: Option<String> = None;
        let mut cells = Vec::new();
        for c in cargs {
            match c.name {
                None if label.is_none() => match c.value {
                    Value::Str(s) => label = Some(s.to_string()),
                    v => return Err(err(ErrorKind::Type, c.span, format!("row: the label must be a string, got {}", v.describe()))),
                },
                None => return Err(err(ErrorKind::Arguments, c.span, "row(): after the label, give named values: `row(\"width\", scan=a, model=b)`")),
                Some(n) if n == self.k.label && label.is_none() => label = Some(c.value.to_text()),
                Some(n) => {
                    if cells.iter().any(|(k, _): &(String, Value)| k == n.as_str()) {
                        return Err(err(ErrorKind::Arguments, c.span, format!("row(): `{n}` is given twice")));
                    }
                    cells.push((n.as_str().to_string(), c.value))
                }
            }
        }
        let Some(label) = label else {
            return Err(err(ErrorKind::Arguments, sp, "row() needs a label first: `row(\"width\", scan=a, model=b)`"));
        };
        if cells.is_empty() {
            return Err(err(ErrorKind::Arguments, sp, "row() needs at least one named value: `row(\"width\", scan=a, model=b)`"));
        }
        self.out.rows.push(Row { label, cells, span: sp });
        Ok(())
    }

    /// `display(label, value, unit=)`: a headline number for the person, shown in the viewer.
    fn exec_display(&mut self, mc: &Arc<ModuleCall>, sc: &Arc<Scope>) -> Result<()> {
        const USAGE: &str = "`display(\"Reduction\", ratio, unit=\":1\")`";
        let sp = mc.span;
        if self.mode != Mode::Measure {
            return Err(err(ErrorKind::Scene, sp, "display() belongs in a measurement file (name.measure.reopenscad); it puts a headline number in the viewer"));
        }
        let (mut label, mut value, mut unit): (Option<String>, Option<Value>, String) = (None, None, String::new());
        let mut positional = 0;
        for a in &mc.args {
            if a.special {
                return Err(err(ErrorKind::Arguments, a.span, "display() takes a label, a value and a unit, not `$` variables"));
            }
            // a value that cannot be measured shows as unknown
            let v = match self.eval(&a.value, sc) {
                Err(d) if d.kind == ErrorKind::Unknown => Value::unknown(&d.message),
                r => r?,
            };
            let slot = match a.name {
                None => {
                    positional += 1;
                    match positional {
                        1 => "label",
                        2 => "value",
                        3 => "unit",
                        _ => return Err(err(ErrorKind::Arguments, a.span, format!("display() takes a label, a value and a unit: {USAGE}"))),
                    }
                }
                Some(n) => match n.as_str() {
                    "label" => "label",
                    "value" => "value",
                    "unit" => "unit",
                    other => return Err(err(ErrorKind::Arguments, a.span, format!("display() has no parameter `{other}`; its parameters are label, value, unit"))),
                },
            };
            match (slot, v) {
                ("label", Value::Str(s)) => label = Some(s.to_string()),
                ("label", v) => return Err(err(ErrorKind::Type, a.span, format!("display: the label must be a string, got {}", v.describe()))),
                ("unit", Value::Str(s)) => unit = s.to_string(),
                ("unit", v) => return Err(err(ErrorKind::Type, a.span, format!("display: the unit must be a string such as \"mm\", got {}", v.describe()))),
                (_, v) => value = Some(v),
            }
        }
        let (Some(label), Some(value)) = (label, value) else {
            return Err(err(ErrorKind::Arguments, sp, format!("display() needs a label and a value: {USAGE}")));
        };
        if self.out.displays.iter().any(|d| d.label == label) {
            return Err(err(ErrorKind::Arguments, sp, format!("display(): \"{label}\" is shown twice")));
        }
        self.out.displays.push(Display { label, value, unit, span: sp });
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    /// Append whatever the statements produce.
    No,
    /// One node per statement (several become a group).
    Each { keep_empty: bool },
    /// Run only the i-th child statement.
    Select(usize),
}

fn stmt_span(s: &Stmt) -> Span {
    match s {
        Stmt::Assign(_, _, sp, _) | Stmt::If(_, _, _, sp) | Stmt::For(_, _, sp) | Stmt::Let(_, _, sp, _) | Stmt::Use(_, sp) => *sp,
        Stmt::Call(c) => c.span,
        _ => Span::NONE,
    }
}

fn callee(name: Option<Sym>) -> String {
    match name {
        Some(n) => format!("`{n}`"),
        None => "this function".to_string(),
    }
}

fn param_list(params: &[Param]) -> String {
    if params.is_empty() {
        "; it takes no arguments".to_string()
    } else {
        format!("; its parameters are {}", params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", "))
    }
}

fn too_many(name: Option<Sym>, params: &[Param], given: usize, sp: Span) -> Box<Diagnostic> {
    err(ErrorKind::Arguments, sp, format!("{} takes at most {} argument{}, but {given} were given{}", callee(name), params.len(), if params.len() == 1 { "" } else { "s" }, param_list(params)))
}

fn truthy_hint(v: &Value) -> &'static str {
    match v {
        Value::Num(_) => "; compare it, as in `x != 0`",
        Value::Undef => "; test it with `is_undef(x)`",
        v if v.is_list() => "; compare its length, as in `len(x) > 0`",
        Value::Str(_) => "; compare it, as in `s != \"\"`",
        _ => "",
    }
}

/// Numbers in check and assert reports: at most 4 decimals.
pub fn fmt_short(n: f64) -> String {
    if !n.is_finite() {
        return fmt_num(n);
    }
    let r = (n * 1e4).round() / 1e4;
    fmt_num(r)
}

fn iter_len(src: &Value, sp: Span) -> Result<usize> {
    match src {
        Value::Range(r) => Ok(range_len(r)),
        Value::List(l) => Ok(l.len()),
        Value::Nums(l) => Ok(l.len()),
        Value::Mat(m) => Ok(m.rows()),
        Value::Str(s) => Ok(s.chars().count()),
        Value::Unknown(r) => Err(err(ErrorKind::Unknown, sp, format!("cannot loop over an unknown value ({r})"))),
        Value::Num(n) => Err(err(ErrorKind::Type, sp, format!("cannot loop over number {}; for a count, write `[0:{}]`", fmt_num(*n), fmt_num(*n - 1.0)))),
        v => Err(err(ErrorKind::Type, sp, format!("cannot loop over {}; `for` needs a list or a range", v.describe()))),
    }
}

fn iter_get(src: &Value, k: usize) -> Value {
    match src {
        Value::Range(r) => Value::Num(r[0] + r[1] * k as f64),
        Value::Str(s) => Value::Str(Arc::from(s.chars().nth(k).map(|c| c.to_string()).unwrap_or_default())),
        v => v.get(k).unwrap_or(Value::Undef),
    }
}

/// The very same list (one allocation), not an equal one.
fn same_list(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::List(x), Value::List(y)) => Arc::ptr_eq(x, y),
        (Value::Nums(x), Value::Nums(y)) => Arc::ptr_eq(x, y),
        (Value::Mat(x), Value::Mat(y)) => Arc::ptr_eq(x, y),
        _ => false,
    }
}

pub(crate) fn index_value(base: &Value, idx: &Value, sp: Span) -> Result<Value> {
    if let Value::Unknown(_) = base {
        return Ok(base.clone());
    }
    if let Value::Outline(o) = base {
        // an outline reads like its list of points
        return index_value(&Value::points2(&o.points), idx, sp);
    }
    let i = match idx {
        Value::Num(n) => *n,
        Value::Unknown(_) => return Ok(idx.clone()),
        v => return Err(err(ErrorKind::Type, sp, format!("an index must be a whole number, got {}", v.describe()))),
    };
    let len = match base {
        Value::Str(s) => s.chars().count(),
        v => match v.len() {
            Some(n) => n,
            None => {
                let hint = if matches!(base, Value::Record(_)) { "; read a record's field with `.name`" } else { "" };
                return Err(err(ErrorKind::Type, sp, format!("cannot index {}; only lists and strings have elements{hint}", base.describe())));
            }
        },
    };
    if i.fract() != 0.0 || !i.is_finite() {
        return Err(err(ErrorKind::Index, sp, format!("an index must be a whole number, got {}", fmt_num(i))));
    }
    if i < 0.0 || i as usize >= len {
        let range = if len == 0 { "which is empty".to_string() } else { format!("which has {len} element{} (0..{})", if len == 1 { "" } else { "s" }, len - 1) };
        let hint = if i < 0.0 { "; for the last element write `x[len(x)-1]`" } else { "" };
        return Err(err(ErrorKind::Index, sp, format!("index {} is outside the {}, {range}{hint}", fmt_num(i), if matches!(base, Value::Str(_)) { "string" } else { "list" })));
    }
    Ok(match base {
        Value::Str(s) => Value::Str(Arc::from(s.chars().nth(i as usize).unwrap().to_string())),
        v => v.get(i as usize).unwrap(),
    })
}

fn is_lc(e: &Expr) -> bool {
    matches!(e, Expr::LcFor(..) | Expr::LcIf(..) | Expr::LcEach(..) | Expr::LcLet(..))
}

/// Builds a list while keeping numbers and equal-length number rows in flat storage.
enum ListBuilder {
    Empty,
    Nums(Vec<f64>),
    Mat { cols: usize, data: Vec<f64> },
    General(Vec<Value>),
}

impl ListBuilder {
    fn generalize(&mut self) -> &mut Vec<Value> {
        let vals: Vec<Value> = match std::mem::replace(self, ListBuilder::Empty) {
            ListBuilder::Empty => Vec::new(),
            ListBuilder::Nums(d) => d.into_iter().map(Value::Num).collect(),
            ListBuilder::Mat { cols, data } => data.chunks_exact(cols).map(|r| Value::Nums(Arc::new(r.to_vec()))).collect(),
            ListBuilder::General(v) => v,
        };
        *self = ListBuilder::General(vals);
        match self {
            ListBuilder::General(v) => v,
            _ => unreachable!(),
        }
    }
    fn push(&mut self, v: Value) {
        match (&mut *self, &v) {
            (ListBuilder::Empty, Value::Num(n)) => *self = ListBuilder::Nums(vec![*n]),
            (ListBuilder::Empty, Value::Nums(r)) if !r.is_empty() => *self = ListBuilder::Mat { cols: r.len(), data: r.to_vec() },
            (ListBuilder::Nums(d), Value::Num(n)) => d.push(*n),
            (ListBuilder::Mat { cols, data }, Value::Nums(r)) if r.len() == *cols => data.extend_from_slice(r),
            (ListBuilder::General(vs), _) => vs.push(v),
            _ => self.generalize().push(v),
        }
    }
    fn extend_mat(&mut self, m: &Mat) {
        match self {
            ListBuilder::Empty => *self = ListBuilder::Mat { cols: m.cols, data: m.data.clone() },
            ListBuilder::Mat { cols, data } if *cols == m.cols => data.extend_from_slice(&m.data),
            _ => {
                let vs = self.generalize();
                vs.extend(m.iter_rows().map(|r| Value::Nums(Arc::new(r.to_vec()))));
            }
        }
    }
    fn finish(self) -> Value {
        match self {
            ListBuilder::Empty => Value::empty_list(),
            ListBuilder::Nums(d) => Value::Nums(Arc::new(d)),
            ListBuilder::Mat { cols, data } => Value::mat(cols, data),
            ListBuilder::General(v) => Value::List(Arc::new(v)),
        }
    }
}

/// Are two values equal, wherever in their ranges the numbers lie? `None` when that depends.
/// Numbers closer than `slack` times their size count as equal (0: exactly equal).
pub(crate) fn range_equal(a: &Value, b: &Value, slack: f64) -> Option<bool> {
    if find_unknown(a).is_some() || find_unknown(b).is_some() {
        return None;
    }
    if !a.has_range() && !b.has_range() {
        return Some(match (a, b) {
            (Value::Num(x), Value::Num(y)) => x == y || crate::value::nearly(*x, *y, slack),
            _ => a == b,
        });
    }
    if let (Some((al, ah)), Some((bl, bh))) = (a.ends(), b.ends()) {
        let apart = (ah < bl && !crate::value::nearly(ah, bl, slack)) || (al > bh && !crate::value::nearly(al, bh, slack));
        return if apart { Some(false) } else { None };
    }
    match (a.elements(), b.elements()) {
        (Some(x), Some(y)) if x.len() == y.len() => {
            let each: Vec<Option<bool>> = x.iter().zip(&y).map(|(p, q)| range_equal(p, q, 0.0)).collect();
            // one certain difference is enough; a range is never certainly the same
            if each.contains(&Some(false)) { Some(false) } else { None }
        }
        (Some(_), Some(_)) => Some(false),
        (None, None) if a.as_record().is_some() && b.as_record().is_some() => None,
        // a number is never a list, a text or a record
        _ => Some(false),
    }
}

/// The reason of the first unknown value inside `v`, if any.
pub(crate) fn find_unknown(v: &Value) -> Option<Arc<str>> {
    match v {
        Value::Unknown(r) => Some(r.clone()),
        Value::List(l) => l.iter().find_map(find_unknown),
        Value::Record(r) => r.fields.iter().find_map(|(_, x)| find_unknown(x)),
        _ => None,
    }
}

/// A shot as it would be written, complete.
fn shot_text(s: &Shot) -> String {
    let mut t = format!("state=\"{}\", view=[{}, {}], zoom={}", s.state, fmt_short(s.view[0]), fmt_short(s.view[1]), fmt_short(s.zoom));
    if let Some(p) = s.at {
        t.push_str(&format!(", at=[{}, {}, {}]", fmt_short(p[0]), fmt_short(p[1]), fmt_short(p[2])));
    }
    t.push_str(&format!(", hide=[{}]", s.hide.iter().map(|h| format!("\"{h}\"")).collect::<Vec<_>>().join(", ")));
    match s.shown() {
        Some((sim, show, x)) => t.push_str(&format!(", sim=\"{sim}\", show=\"{show}\", exaggerate={}", fmt_short(x))),
        None => t.push_str(", show=\"off\""),
    }
    t
}
