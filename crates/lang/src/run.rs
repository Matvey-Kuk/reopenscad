//! Running a program: the design, its deferred checks, measurement files, command-line expressions.

use crate::ast::{Block, Expr, FuncBody, Stmt};
use crate::diag::{did_you_mean, Diagnostic, ErrorKind, Files, Result, Span};
use crate::eval::{fmt_short, Group, Interp, Mode};
use crate::host::Host;
use crate::ir::*;
use crate::parser::{join_relative, Loader, MemLoader, ParseSession};
use crate::scope::Scope;
use crate::sym::{Sym, SymMap, SymSet};
use crate::table::Dim;
use crate::value::{Value, UNDECIDED};
use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

/// Options for one evaluation.
#[derive(Clone, Debug, Default)]
pub struct EvalOptions {
    /// `-D name=value`: each value is an expression in the language. It replaces the
    /// top-level assignment of that name.
    pub overrides: Vec<(String, String)>,
    /// `--expr 'lid();'`: build these statements instead of the file's own top-level
    /// statements. The file's variables, modules and functions are available; its checks are skipped.
    pub expr: Option<String>,
    /// Set to true from another thread to stop the evaluation.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Deepest allowed nesting of calls. 0 means the default (10000).
    pub max_depth: usize,
}

/// An error together with the files needed to show it.
#[derive(Clone, Debug)]
pub struct Failure {
    pub diagnostic: Diagnostic,
    pub files: Files,
}

impl Failure {
    /// The short form used by the CLI.
    pub fn render(&self) -> String {
        self.diagnostic.render(&self.files)
    }
    /// The short form followed by the source line and a caret.
    pub fn render_with_source(&self) -> String {
        self.diagnostic.render_with_source(&self.files)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}
impl std::error::Error for Failure {}

/// What a measurement file produced.
#[derive(Clone, Debug)]
pub struct Measurement {
    pub rows: Vec<Row>,
    /// The `display(...)` lines: headline numbers for the person.
    pub displays: Vec<Display>,
    pub echoes: Vec<Echo>,
    pub files: Files,
}

/// `vat.reopenscad` -> `vat.measure.reopenscad`
pub fn measure_path_for(design: &str) -> String {
    match design.strip_suffix(".reopenscad") {
        Some(stem) => format!("{stem}.measure.reopenscad"),
        None => format!("{design}.measure.reopenscad"),
    }
}

/// Expand the value of `-D name=a:step:b` into the values to try. A plain value gives one entry.
/// The range form is recognised only when every piece is a plain number.
pub fn expand_override(value: &str) -> Vec<String> {
    let parts: Vec<&str> = value.split(':').collect();
    let nums: Option<Vec<f64>> = parts.iter().map(|p| p.trim().parse::<f64>().ok()).collect();
    match nums.as_deref() {
        Some([a, step, b]) if *step != 0.0 && (b - a) / step >= 0.0 => {
            let n = ((b - a) / step + 1e-9).floor() as usize;
            (0..=n).map(|i| crate::value::fmt_num(a + step * i as f64)).collect()
        }
        Some([a, b]) if b >= a => {
            let n = (b - a + 1e-9).floor() as usize;
            (0..=n).map(|i| crate::value::fmt_num(a + i as f64)).collect()
        }
        _ => vec![value.to_string()],
    }
}

/// Resolves asset paths textually and reads nothing.
struct TextLoader;
impl Loader for TextLoader {
    fn resolve(&self, path: &str, from: Option<&str>) -> String {
        join_relative(path, from)
    }
    fn load(&self, _: &str) -> std::result::Result<String, String> {
        Err("files cannot be read here".into())
    }
}

const STACK: usize = 1 << 30;
const DEFAULT_DEPTH: usize = 10_000;

/// Deep recursion in a design needs a deep native stack: run on a thread that has one.
fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("reopenscad-eval".into())
            .stack_size(STACK)
            .spawn_scoped(s, f)
            .expect("cannot start the evaluation thread")
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

/// Parse and evaluate a design file into a scene.
pub fn evaluate(path: &str, loader: &dyn Loader, host: &dyn Host, opts: &EvalOptions) -> std::result::Result<Scene, Failure> {
    on_big_stack(|| {
        let mut session = ParseSession::new(loader);
        let r = evaluate_inner(path, &mut session, host, opts);
        match r {
            Ok(mut scene) => {
                scene.files = session.files;
                Ok(scene)
            }
            Err(d) => Err(Failure { diagnostic: *d, files: session.files }),
        }
    })
}

/// Evaluate source text held in memory, for tests and tools.
pub fn evaluate_source(name: &str, text: &str, host: &dyn Host, opts: &EvalOptions) -> std::result::Result<Scene, Failure> {
    let loader = MemLoader::new().with(name, text);
    evaluate(name, &loader, host, opts)
}

struct Parsed {
    root: Block,
    overrides: Vec<(Sym, Expr, Span)>,
    snippet: Option<Block>,
}

fn parse_all(path: &str, session: &mut ParseSession, opts: &EvalOptions) -> Result<Parsed> {
    let canon = session.loader.resolve(path, None);
    let text = session.loader.load(&canon).map_err(|e| Diagnostic::new(ErrorKind::Io, Span::NONE, format!("cannot read `{path}`: {e}")))?;
    let root = session.parse_file(&canon, &text)?;
    let mut overrides = Vec::new();
    for (name, value) in &opts.overrides {
        let name = name.trim();
        let ok = !name.is_empty() && name.chars().enumerate().all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i == 0 && c == '$') || (i > 0 && c.is_ascii_digit()));
        if !ok {
            return Err(Diagnostic::new(ErrorKind::Syntax, Span::NONE, format!("-D {name}={value}: `{name}` is not a variable name")));
        }
        let e = session.parse_expr(&format!("-D {name}"), value)?;
        overrides.push((Sym::new(name), e, Span::NONE));
    }
    let snippet = match &opts.expr {
        Some(text) => Some(session.parse_snippet("--expr", text)?),
        None => None,
    };
    Ok(Parsed { root, overrides, snippet })
}

fn evaluate_inner(path: &str, session: &mut ParseSession, host: &dyn Host, opts: &EvalOptions) -> Result<Scene> {
    let parsed = parse_all(path, session, opts)?;
    let var_names: Arc<SymSet> = Arc::new(session.var_names.clone());
    let files = &session.files;
    let sources = &session.sources[..];
    let mut it = Interp::new(host, session.loader, files, sources, var_names.clone());
    it.max_depth = if opts.max_depth == 0 { DEFAULT_DEPTH } else { opts.max_depth };
    it.cancel = opts.cancel.clone();
    let root = &parsed.root;

    // -D values are evaluated first, on their own.
    let mut over: SymMap<(Value, bool)> = SymMap::default();
    for (name, e, _) in &parsed.overrides {
        let base = it.root.clone();
        let v = it.eval(e, &base)?;
        if over.insert(*name, (v, false)).is_some() {
            return Err(Diagnostic::new(ErrorKind::Arguments, Span::NONE, format!("-D {name} is given twice")));
        }
    }

    for s in &root.stmts {
        if let Stmt::Assign(name, _, sp, false) = s {
            if let Some((v, _)) = over.get(name) {
                it.fixed.push((files.path(sp.file).to_string(), sp.line as u32, *name, v.clone()));
            }
        }
    }
    let uses = it.uses_of(root)?;
    let globals = Arc::new(Scope::new(Some(it.root.clone()), root.names.clone(), root.defs.clone(), uses));
    let mut parameters = Vec::new();
    let mut slot = 0;
    for s in &root.stmts {
        if let Stmt::Assign(name, e, sp, special) = s {
            let (v, overridden) = match over.get_mut(name) {
                Some(o) => {
                    o.1 = true;
                    (o.0.clone(), true)
                }
                None => (it.eval(e, &globals)?, false),
            };
            if *special {
                it.specials.push((*name, v.clone()));
            } else {
                globals.set(slot, v.clone());
                slot += 1;
            }
            let description = session.files.get(sp.file).and_then(|f| trailing_comment(&f.text, sp.line));
            parameters.push(Parameter { name: name.as_str().to_string(), value: v, span: *sp, overridden, description });
        }
    }
    for (name, (v, used)) in &over {
        if *used {
            continue;
        }
        if name.as_str().starts_with('$') {
            it.specials.insert(0, (*name, v.clone()));
            continue;
        }
        return Err(Diagnostic::new(
            ErrorKind::UnknownName,
            Span::NONE,
            format!("-D {name}: the design has no top-level variable `{name}`{}", did_you_mean(name.as_str(), root.names.iter().map(|n| n.as_str()))),
        ));
    }
    let specials = it.specials.clone();

    let mut nodes = Vec::new();
    match &parsed.snippet {
        Some(b) => it.exec_block(b, &globals, &mut nodes, Group::No)?,
        None => it.exec_stmts(root, &globals, &mut nodes, Group::No)?,
    }
    let out = std::mem::take(&mut it.out);
    drop(it);

    let mut scene = Scene {
        files: Files::default(),
        sources: session.sources.clone(),
        parts: out.parts,
        assemblies: out.assemblies,
        joints: out.joints,
        states: out.states,
        animations: out.animations,
        splits: out.splits,
        lightens: out.lightens,
        loads: out.loads,
        flows: out.flows,
        grid: None,
        overhang: None,
        bridge: None,
        hole: None,
        safety: 2.0,
        checks: out.checks,
        rows: out.rows,
        echoes: out.echoes,
        background: out.background,
        parameters,
        definitions: definitions(root),
        warnings: out.warnings,
        globals,
        var_names,
        specials,
        main_path: session.files.path(1).to_string(),
        header: session.files.get(1).map(|f| header_comment(&f.text)).unwrap_or_default(),
    };
    finalize(&mut scene, nodes, &session.sources)?;
    Ok(scene)
}

/// `$grid`, `$safety`, `$overhang` and `$material`, checked and applied.
fn settings(scene: &mut Scene) -> Result<()> {
    let find = |name: &str| scene.specials.iter().rev().find(|(n, _)| n.as_str() == name).map(|(_, v)| v.clone());
    let span = |name: &str| scene.parameters.iter().rev().find(|p| p.name == name).map_or(Span::NONE, |p| p.span);
    match find("$grid") {
        None | Some(Value::Undef) => {}
        Some(Value::Num(n)) if n > 0.0 && n.is_finite() => scene.grid = Some(n),
        Some(v) => return Err(Diagnostic::new(ErrorKind::Type, span("$grid"), format!("`$grid` is the edge of one solver cube in mm, a number greater than 0 such as 0.5 (leave it out to let the solver choose), got {}", v.describe()))),
    }
    match find("$safety") {
        None | Some(Value::Undef) => {}
        Some(Value::Num(n)) if n > 0.0 && n.is_finite() => scene.safety = n,
        Some(v) => return Err(Diagnostic::new(ErrorKind::Type, span("$safety"), format!("`$safety` is how many times stronger than its load a part must be, a number greater than 0 (default 2), got {}", v.describe()))),
    }
    match find("$overhang") {
        None | Some(Value::Undef) => {}
        Some(Value::Num(n)) if n > 0.0 && n < 90.0 => scene.overhang = Some(n),
        Some(v) => return Err(Diagnostic::new(ErrorKind::Type, span("$overhang"), format!("`$overhang` is how far a face may lean from vertical and still print without support, in degrees between 0 and 90 (default 45), got {}", v.describe()))),
    }
    match find("$bridge") {
        None | Some(Value::Undef) => {}
        Some(Value::Num(n)) if n >= 0.0 && n.is_finite() => scene.bridge = Some(n),
        Some(v) => return Err(Diagnostic::new(ErrorKind::Type, span("$bridge"), format!("`$bridge` is the longest level span, held at both ends, that prints without support, in mm (default 10; 0 counts every one), got {}", v.describe()))),
    }
    match find("$hole") {
        None | Some(Value::Undef) => {}
        Some(Value::Num(n)) if n >= 0.0 && n.is_finite() => scene.hole = Some(n),
        Some(v) => return Err(Diagnostic::new(ErrorKind::Type, span("$hole"), format!("`$hole` is the largest round hole with a level axis whose roof prints without support, in mm (default 5; 0 counts every one), got {}", v.describe()))),
    }
    match find("$material") {
        None | Some(Value::Undef) => {}
        Some(v) => match crate::materials::Material::from_value(&v) {
            Some(m) => {
                let m = Arc::new(m);
                for p in scene.parts.iter_mut().filter(|p| p.material.is_none() && !p.reference) {
                    p.material = Some(m.clone());
                    p.default_material = true;
                }
            }
            None => {
                let hint = v.as_str().map_or(String::new(), |s| format!("; write material(\"{s}\", infill=40, walls=3)"));
                return Err(Diagnostic::new(ErrorKind::Type, span("$material"), format!("`$material` must be a material, as `material(\"PETG\", infill=40, walls=3)` gives, got {}{hint}", v.describe())));
            }
        },
    }
    Ok(())
}

fn definitions(root: &Block) -> Vec<Definition> {
    let mut out = Vec::new();
    if let Some(d) = &root.defs {
        for (n, m) in &d.modules {
            out.push(Definition { kind: DefKind::Module, name: n.as_str().to_string(), params: m.params.iter().map(|p| p.name.as_str().to_string()).collect(), span: m.span });
        }
        for (n, f) in &d.funcs {
            let kind = match f.body {
                FuncBody::Component(_) => DefKind::Component,
                FuncBody::Expr(_) => DefKind::Function,
            };
            out.push(Definition { kind, name: n.as_str().to_string(), params: f.params.iter().map(|p| p.name.as_str().to_string()).collect(), span: f.span });
        }
    }
    out.sort_by_key(|d| (d.span.file, d.span.line, d.span.col));
    out
}

/// Puts the parts of an assembly in the place of its name wherever a statement acts on several
/// parts: move(), hide() and show= of a state, hide= of a shot.
fn expand_assemblies(scene: &mut Scene) -> Result<()> {
    let Scene { assemblies, parts, states, animations, splits, .. } = scene;
    if assemblies.is_empty() {
        return Ok(());
    }
    for s in splits.iter() {
        for i in 1..=s.at.len() + 1 {
            let piece = format!("{} {i}", s.part);
            if let Some(a) = assemblies.iter().find(|a| a.name == piece) {
                return Err(Diagnostic::new(ErrorKind::Scene, a.span, format!("assembly \"{piece}\" has the name of a piece that split(\"{}\") makes; rename one of them", s.part)));
            }
        }
    }
    let hidden = |n: &String| parts.iter().any(|p| p.hidden && p.name == *n);
    for s in states.iter_mut() {
        let mut show = Vec::new();
        for n in &s.show {
            match members(assemblies, n) {
                None => show.push(n.clone()),
                Some(all) => {
                    let there: Vec<String> = all.into_iter().filter(|p| hidden(p)).collect();
                    if there.is_empty() {
                        return Err(Diagnostic::new(ErrorKind::Scene, s.span, format!("state \"{}\" shows assembly \"{n}\", which has no part with hidden=true: it is there anyway", s.name)));
                    }
                    show.extend(there);
                }
            }
        }
        s.show = show;
        // one transform in assembly coordinates for all of them: the group stays rigid
        s.ops = std::mem::take(&mut s.ops)
            .into_iter()
            .flat_map(|op| {
                let (StateOp::Move { part, .. } | StateOp::Hide { part, .. }) = &op;
                let Some(all) = members(assemblies, part) else { return vec![op] };
                all.into_iter()
                    .map(|p| {
                        let mut one = op.clone();
                        let (StateOp::Move { part, .. } | StateOp::Hide { part, .. }) = &mut one;
                        *part = p;
                        one
                    })
                    .collect()
            })
            .collect();
    }
    for shot in animations.iter_mut().flat_map(|a| a.shots.iter_mut()) {
        shot.hide = with_members(assemblies, &shot.hide);
    }
    Ok(())
}

/// `within()`: the solver's shape becomes a hidden part of its own, with its own copy of the
/// setups, so that the part as drawn and the shape it is drawn after are measured alike.
fn suggested_parts(scene: &mut Scene) -> Result<()> {
    for i in 0..scene.lightens.len() {
        let l = &scene.lightens[i];
        let Some(mut node) = l.within.clone() else { continue };
        // what stays clear is no part of the solid, so that a screw head has its face
        if !l.clear.is_empty() {
            let (src, fe, fn_) = (node.src, node.fe, node.fn_);
            let children = std::iter::once(node).chain(l.clear.iter().cloned()).collect();
            node = Node { op: "difference", args: Args::default(), children, src, dim: Dim::D3, fe, fn_, highlight: false };
        }
        let (over, span) = (l.part.clone(), l.span);
        let name = suggested(&over);
        let Some(part) = scene.parts.iter().find(|p| p.name == over) else { continue };
        if part.reference || part.node.dim != Dim::D3 {
            continue;
        }
        if let Some(p) = scene.parts.iter().find(|p| p.name == name) {
            return Err(Diagnostic::new(ErrorKind::Scene, p.span, format!("\"{name}\" is the name of the shape that lighten(\"{over}\") suggests; rename this part")).note(span, "the lighten() is here"));
        }
        let mut copies = Vec::new();
        for s in &l.setups {
            // a setup that is missing or on another part is reported with the others
            let Some(x) = scene.loads.iter().find(|x| x.name == *s && x.part == over) else { continue };
            let mut x = x.clone();
            (x.name, x.part) = (suggested(s), name.clone());
            if let Some(clash) = scene.loads.iter().find(|y| y.name == x.name) {
                return Err(Diagnostic::new(ErrorKind::Scene, clash.span, format!("\"{}\" is the name of loads \"{s}\" on the shape that lighten(\"{over}\") suggests; rename this setup", x.name)));
            }
            copies.push(x);
        }
        if copies.len() != l.setups.len() {
            continue;
        }
        let part = Part { name: name.clone(), node, hidden: true, implicit: false, span, ..part.clone() };
        scene.parts.push(part);
        // it stands where the drawn part stands, and joints cut both alike
        for s in scene.states.iter_mut() {
            let more: Vec<StateOp> = s
                .ops
                .iter()
                .filter_map(|o| match o {
                    StateOp::Move { part, .. } if *part == over => {
                        let mut o = o.clone();
                        if let StateOp::Move { part, .. } = &mut o {
                            part.clone_from(&name);
                        }
                        Some(o)
                    }
                    _ => None,
                })
                .collect();
            s.ops.extend(more);
        }
        for j in scene.joints.iter_mut() {
            let more: Vec<JointOp> = j.ops.iter().filter(|o| o.part == over).map(|o| JointOp { part: name.clone(), ..o.clone() }).collect();
            j.ops.extend(more);
        }
        let l = &mut scene.lightens[i];
        l.setups = copies.iter().map(|x| x.name.clone()).collect();
        (l.over, l.part) = (Some(over), name);
        scene.loads.extend(copies);
    }
    Ok(())
}

/// The rules that need the whole file: stray geometry, the implicit part, names that must exist.
fn finalize(scene: &mut Scene, nodes: Vec<Node>, sources: &[Span]) -> Result<()> {
    let span_of = |id: SourceId| sources.get(id.wrapping_sub(1) as usize).copied().unwrap_or(Span::NONE);
    if !scene.parts.is_empty() {
        if let Some(n) = nodes.first() {
            let mut leaf = n;
            while leaf.src == 0 && !leaf.children.is_empty() {
                leaf = &leaf.children[0];
            }
            return Err(Diagnostic::new(
                ErrorKind::Scene,
                span_of(leaf.src),
                format!("this `{}` is outside any part; once a file uses part(), every shape must be inside one", leaf.op),
            ));
        }
    } else if !nodes.is_empty() {
        if let Some(h) = nodes.iter().find(|n| crate::nodeops::contains_half(n)) {
            return Err(Diagnostic::new(ErrorKind::Geometry, span_of(h.src), "half() is everything below a plane, so it can only be cut away with difference() or intersected with a solid"));
        }
        let line_of = |id: SourceId| span_of(id).line;
        // the error points at the first shape whose kind differs from the ones before it
        let first_dim = nodes.iter().find(|n| !(n.op == "group" && n.children.is_empty())).map(|n| n.dim);
        let odd = nodes.iter().find(|n| !(n.op == "group" && n.children.is_empty()) && Some(n.dim) != first_dim);
        let at = odd.map_or(Span::NONE, |n| span_of(n.src));
        let dim = crate::nodeops::common_dim(&nodes, "the top level of a file", at, &line_of)?.unwrap_or(Dim::D3);
        let stem = scene.main_path.rsplit('/').next().unwrap_or("").trim_end_matches(".reopenscad").to_string();
        let name = if stem.is_empty() { "Part".to_string() } else { stem };
        let node = if nodes.len() == 1 {
            nodes.into_iter().next().unwrap()
        } else {
            Node { op: "group", args: Args::default(), children: nodes, src: 0, dim, fe: 0.02, fn_: 0, highlight: false }
        };
        scene.parts.push(Part { name, node, print: None, reference: false, hidden: false, material: None, default_material: false, implicit: true, span: Span::NONE, src: 0 });
    }
    settings(scene)?;
    expand_assemblies(scene)?;
    suggested_parts(scene)?;
    let names: Vec<&str> = scene.parts.iter().map(|p| p.name.as_str()).collect();
    let missing = |part: &str, what: &str, span: Span| -> Box<Diagnostic> {
        if let Some(all) = members(&scene.assemblies, part) {
            return Diagnostic::new(ErrorKind::Scene, span, format!("{what} names \"{part}\", which is an assembly; name one of its parts: {}", all.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(", ")));
        }
        Diagnostic::new(ErrorKind::Scene, span, format!("{what} names part \"{part}\", which does not exist{}", did_you_mean(part, names.iter().copied().chain(scene.assemblies.iter().map(|a| a.name.as_str())))))
    };
    for j in &scene.joints {
        for op in &j.ops {
            let verb = if op.kind == JointOpKind::Add { "add" } else { "cut" };
            match scene.parts.iter().find(|p| p.name == op.part) {
                None => return Err(missing(&op.part, &format!("{verb}() in joint \"{}\"", j.name), op.span)),
                Some(p) if p.reference => {
                    return Err(Diagnostic::new(
                        ErrorKind::Scene,
                        op.span,
                        format!("{verb}() in joint \"{}\" names \"{}\", which is a `ref` part; reference parts are checked against, never changed", j.name, op.part),
                    )
                    .note(p.span, "the part is defined here"))
                }
                Some(p) if p.node.dim != op.node.dim => {
                    return Err(Diagnostic::new(ErrorKind::Geometry, op.span, format!("{verb}() in joint \"{}\": the shape and part \"{}\" are not both 2D or both 3D", j.name, op.part)))
                }
                _ => {}
            }
        }
    }
    for s in &scene.states {
        for part in &s.show {
            match scene.parts.iter().find(|p| p.name == *part) {
                None => return Err(missing(part, &format!("show= of state \"{}\"", s.name), s.span)),
                Some(p) if !p.hidden => return Err(Diagnostic::new(ErrorKind::Scene, s.span, format!("state \"{}\" shows \"{part}\", which is there anyway; show= is for parts with hidden=true", s.name)).note(p.span, "the part is defined here")),
                _ => {}
            }
        }
        for op in &s.ops {
            let (part, span, verb) = match op {
                StateOp::Move { part, span, .. } => (part, *span, "move"),
                StateOp::Hide { part, span } => (part, *span, "hide"),
            };
            if !names.contains(&part.as_str()) {
                return Err(missing(part, &format!("{verb}() in state \"{}\"", s.name), span));
            }
        }
    }
    for s in &scene.splits {
        match scene.parts.iter().find(|p| p.name == s.part) {
            None => return Err(missing(&s.part, "split()", s.span)),
            Some(p) if p.reference => return Err(Diagnostic::new(ErrorKind::Scene, s.span, format!("split() names \"{}\", which is a `ref` part; reference parts are never exported", s.part))),
            _ => {}
        }
        for i in 1..=s.at.len() + 1 {
            let piece = format!("{} {i}", s.part);
            if let Some(p) = scene.parts.iter().find(|p| p.name == piece) {
                return Err(Diagnostic::new(ErrorKind::Scene, p.span, format!("part \"{piece}\" has the name of a piece that split(\"{}\") makes; rename one of them", s.part)));
            }
        }
    }
    for l in &scene.lightens {
        let here = format!("lighten(\"{}\")", l.part);
        match scene.parts.iter().find(|p| p.name == l.part) {
            None => return Err(missing(&l.part, "lighten()", l.span)),
            Some(p) if p.node.dim != Dim::D3 => return Err(Diagnostic::new(ErrorKind::Geometry, l.span, format!("{here}: the part is 2D; only a solid can be lightened"))),
            Some(p) if p.reference => return Err(Diagnostic::new(ErrorKind::Scene, l.span, format!("{here}: a `ref` part is not made here, so there is nothing to lighten"))),
            _ => {}
        }
        for s in &l.setups {
            match scene.loads.iter().find(|x| x.name == *s) {
                None => return Err(Diagnostic::new(ErrorKind::Scene, l.span, format!("{here} names loads \"{s}\", which does not exist{}", did_you_mean(s, scene.loads.iter().map(|x| x.name.as_str()))))),
                Some(x) if x.part != l.part => return Err(Diagnostic::new(ErrorKind::Scene, l.span, format!("{here} names loads \"{s}\", which loads \"{}\"; it needs loads on \"{}\"", x.part, l.part)).note(x.span, "the setup is defined here")),
                _ => {}
            }
        }
        if let Some(span) = scene.loads.iter().map(|x| (&x.name, x.span)).chain(scene.flows.iter().map(|x| (&x.name, x.span))).find(|x| *x.0 == l.name).map(|x| x.1) {
            return Err(Diagnostic::new(ErrorKind::Scene, span, format!("\"{}\" is the name of the lightening of part \"{}\"; rename this setup", l.name, l.part)));
        }
    }
    let states: Vec<&str> = scene.states.iter().map(|s| s.name.as_str()).collect();
    for l in &scene.loads {
        let what = |verb: &str| format!("{verb}() in loads \"{}\"", l.name);
        if l.state != "assembled" && !states.contains(&l.state.as_str()) {
            return Err(Diagnostic::new(
                ErrorKind::Scene,
                l.span,
                format!("loads \"{}\" names state \"{}\", which does not exist{}", l.name, l.state, did_you_mean(&l.state, states.iter().copied().chain(["assembled"]))),
            ));
        }
        let first = l.supports.first().map_or(("loads", l.span), |s| (s.verb(), s.span));
        match scene.parts.iter().find(|p| p.name == l.part) {
            None => return Err(missing(&l.part, &what(first.0), first.1)),
            Some(p) if p.node.dim != Dim::D3 => return Err(Diagnostic::new(ErrorKind::Geometry, first.1, format!("{} names \"{}\", which is 2D; only a solid part can carry a load", what(first.0), l.part))),
            _ => {}
        }
        let mut others: Vec<(&str, &str, Span)> = Vec::new();
        for s in &l.supports {
            match &s.kind {
                SupportKind::Fix(Where::On(p)) | SupportKind::Rest(Where::On(p)) => others.push((s.verb(), p, s.span)),
                SupportKind::Screw { into: Some(p), .. } => others.push(("screw", p, s.span)),
                _ => {}
            }
        }
        for f in &l.loads {
            if let Some(Where::On(p)) = f.kind.at() {
                others.push((f.kind.verb(), p, f.span));
            }
        }
        for (verb, p, span) in others {
            match scene.parts.iter().find(|x| x.name == p) {
                None => return Err(missing(p, &what(verb), span)),
                Some(x) if x.node.dim != Dim::D3 => return Err(Diagnostic::new(ErrorKind::Geometry, span, format!("{} names \"{p}\", which is 2D; it needs a solid to touch", what(verb)))),
                _ => {}
            }
        }
    }
    for f in &scene.flows {
        let what = |verb: &str| format!("{verb}() in flow \"{}\"", f.name);
        if f.state != "assembled" && !states.contains(&f.state.as_str()) {
            return Err(Diagnostic::new(
                ErrorKind::Scene,
                f.span,
                format!("flow \"{}\" names state \"{}\", which does not exist{}", f.name, f.state, did_you_mean(&f.state, states.iter().copied().chain(["assembled"]))),
            ));
        }
        for (verb, p, span) in f.heat.iter().map(|h| ("heat", &h.0, h.2)).chain(f.ignore.iter().map(|i| ("ignore", &i.0, i.1))) {
            match scene.parts.iter().find(|x| x.name == *p) {
                None => return Err(missing(p, &what(verb), span)),
                Some(x) if x.node.dim != Dim::D3 => return Err(Diagnostic::new(ErrorKind::Geometry, span, format!("{} names \"{p}\", which is 2D and is no wall for the air anyway", what(verb)))),
                _ => {}
            }
        }
        for (name, span) in f.probes.iter().map(|p| (&p.name, p.span)) {
            if scene.parts.iter().any(|x| x.name == *name) {
                return Err(Diagnostic::new(ErrorKind::Scene, span, format!("probe \"{name}\" in flow \"{}\" has the name of a part; temperature(\"{name}\") could then mean either: rename the probe", f.name)));
            }
        }
    }
    for a in &mut scene.animations {
        for s in &mut a.shots {
            if s.state != "assembled" && !states.contains(&s.state.as_str()) {
                return Err(Diagnostic::new(
                    ErrorKind::Scene,
                    s.span,
                    format!("a shot of animation \"{}\" names state \"{}\", which does not exist{}", a.name, s.state, did_you_mean(&s.state, states.iter().copied().chain(["assembled"]))),
                ));
            }
            if let Some(sim) = s.sim.as_deref() {
                let flow = scene.flows.iter().any(|f| f.name == sim);
                let lighten = scene.lightens.iter().any(|l| l.name == sim);
                if !flow && !lighten && !scene.loads.iter().any(|l| l.name == sim) {
                    let have: Vec<String> = scene.loads.iter().map(|l| &l.name).chain(scene.flows.iter().map(|f| &f.name)).chain(scene.lightens.iter().map(|l| &l.name)).map(|n| format!("\"{n}\"")).collect();
                    let have = if have.is_empty() { "the design has no loads(), flow() or lighten()".to_string() } else { format!("the setups are {}", have.join(", ")) };
                    return Err(Diagnostic::new(ErrorKind::Scene, s.span, format!("a shot of animation \"{}\" shows simulation \"{sim}\", which does not exist; {have}", a.name)));
                }
                // which words fit is known only now that the setup is
                let shows: &[&str] = if lighten { &Shot::LIGHTEN_SHOWS } else if flow { &Shot::FLOW_SHOWS } else { &Shot::SHOWS };
                if s.show.is_empty() {
                    s.show = shows[0].to_string();
                } else if !shows.contains(&s.show.as_str()) {
                    let list: Vec<String> = shows.iter().map(|w| format!("\"{w}\"")).collect();
                    return Err(Diagnostic::new(ErrorKind::Arguments, s.span, format!("a shot of animation \"{}\" shows \"{}\" of {} \"{sim}\"; of that it can show {}", a.name, s.show, if lighten { "lightening" } else if flow { "flow" } else { "loads" }, list.join(", "))));
                }
                if s.show == "temperature" && scene.flows.iter().any(|f| f.name == sim && f.heat.is_empty()) {
                    return Err(Diagnostic::new(ErrorKind::Arguments, s.span, format!("a shot of animation \"{}\" shows the temperature of flow \"{sim}\", which has no heat()", a.name)));
                }
            }
            for part in &s.hide {
                if !names.contains(&part.as_str()) {
                    return Err(missing(part, &format!("hide= in animation \"{}\"", a.name), s.span));
                }
            }
        }
        if states.contains(&a.name.as_str()) || a.name == "assembled" {
            return Err(Diagnostic::new(ErrorKind::Scene, a.span, format!("animation \"{}\" has the name of a state; the viewer lists both side by side, so pick another name", a.name)));
        }
    }
    for c in &scene.checks {
        if c.state != "assembled" && !states.contains(&c.state.as_str()) {
            return Err(Diagnostic::new(
                ErrorKind::Scene,
                c.span,
                format!("check \"{}\" names state \"{}\", which does not exist{}", c.message, c.state, did_you_mean(&c.state, states.iter().copied().chain(["assembled"]))),
            ));
        }
    }
    Ok(())
}

impl Scene {
    /// What `-D` replaced, for files that are first used by a check or a measurement.
    fn fixed(&self) -> Vec<(String, u32, Sym, Value)> {
        self.parameters.iter().filter(|p| p.overridden).map(|p| (self.files.path(p.span.file).to_string(), p.span.line as u32, Sym::new(&p.name), p.value.clone())).collect()
    }

    fn interp<'a>(&self, host: &'a dyn Host, loader: &'a dyn Loader, files: &'a Files, sources: &'a [Span], state: &str) -> Interp<'a> {
        let mut it = Interp::new(host, loader, files, sources, self.var_names.clone());
        it.mode = Mode::Check;
        it.check_state = state.to_string();
        it.specials = self.specials.clone();
        it.fixed = self.fixed();
        it.max_depth = DEFAULT_DEPTH;
        it
    }

    /// Evaluate a check's condition, now that the host can measure the finished parts.
    pub fn eval_check(&self, check: &Check, host: &dyn Host) -> CheckOutcome {
        self.eval_check_in(check, host, &check.state)
    }

    fn check_interp<'a>(&'a self, check: &Check, host: &'a dyn Host, state: &str) -> Interp<'a> {
        let mut it = self.interp(host, &TextLoader, &self.files, &self.sources, state);
        it.specials = check.deferred.specials.clone();
        it.no_geometry = Some("a check");
        it
    }

    /// Does the condition hold for every number within the bands of the estimates it reads?
    /// `Some(true)`: for all of them; `Some(false)`: for none; `None`: it depends, or that
    /// could not be shown. The host answers estimates with [`HostReply::Within`].
    pub fn prove_check(&self, check: &Check, host: &dyn Host, state: &str) -> Option<bool> {
        on_big_stack(|| {
            let mut it = self.check_interp(check, host, state);
            it.ranges = true;
            match eval_condition(&mut it, &check.deferred.call.args[check.deferred.arg].value, &check.deferred.scope) {
                Ok((Value::Bool(b), _)) => Some(b),
                _ => None,
            }
        })
    }

    /// Asks the host everything the condition could ask it, on both sides of every `&&`, `||`
    /// and `? :` it is written with, and forgets the answers: what a check reads must not
    /// depend on the order of its sides.
    pub fn touch_check(&self, check: &Check, host: &dyn Host, state: &str) {
        on_big_stack(|| {
            let mut it = self.check_interp(check, host, state);
            touch(&mut it, &check.deferred.call.args[check.deferred.arg].value, &check.deferred.scope);
        })
    }

    /// The same for an expression of the command line.
    pub fn touch_expr(&self, text: &str, host: &dyn Host, state: &str) {
        let _ = self.expr_with(text, host, state, |it, e, sc| {
            touch(it, e, sc);
            Ok(Value::Undef)
        });
    }

    /// Everything the value of an expression can be within the bands of the estimates it
    /// reads: a number, [`Value::Between`], a list of them, or unknown.
    pub fn eval_expr_ranges(&self, text: &str, host: &dyn Host, state: &str) -> Value {
        self.expr_with(text, host, state, |it, e, sc| {
            it.ranges = true;
            it.eval(e, sc)
        })
        .unwrap_or_else(|_| Value::unknown(UNDECIDED))
    }

    /// Evaluate a check's condition with the parts arranged as in `state`.
    pub fn eval_check_in(&self, check: &Check, host: &dyn Host, state: &str) -> CheckOutcome {
        on_big_stack(|| {
            let mut it = self.check_interp(check, host, state);
            let e = &check.deferred.call.args[check.deferred.arg].value;
            let sc = &check.deferred.scope;
            let r = eval_condition(&mut it, e, sc);
            let at = it.last_at;
            let marks = std::mem::take(&mut it.last_marks);
            match r {
                Ok((Value::Bool(true), detail)) => CheckOutcome { status: CheckStatus::Pass, detail, at, marks, error: None },
                Ok((Value::Bool(false), detail)) => CheckOutcome { status: CheckStatus::Fail, detail, at, marks, error: None },
                Ok((Value::Unknown(r), _)) => CheckOutcome { status: CheckStatus::Unknown, detail: r.to_string(), at: None, marks: Vec::new(), error: None },
                Ok((v, _)) => {
                    let d = Diagnostic::new(ErrorKind::Type, check.span, format!("the condition of check must be true or false, got {}", v.describe()));
                    CheckOutcome { status: CheckStatus::Unknown, detail: d.message.clone(), at: None, marks: Vec::new(), error: Some(*d) }
                }
                // undecidable because a measurement is missing: unknown, but not a mistake in the file
                Err(d) if d.kind == ErrorKind::Unknown => CheckOutcome { status: CheckStatus::Unknown, detail: d.message.clone(), at: None, marks: Vec::new(), error: None },
                Err(d) => CheckOutcome { status: CheckStatus::Unknown, detail: d.message.clone(), at: None, marks: Vec::new(), error: Some(*d.at(check.span)) },
            }
        })
    }

    /// Evaluate an expression given on the command line (`measure FILE EXPR`), in the design's
    /// top-level scope and in the given state. Measurement functions are allowed.
    pub fn eval_expr(&self, text: &str, host: &dyn Host, state: &str) -> std::result::Result<Value, Failure> {
        self.expr_with(text, host, state, |it, e, sc| it.eval(e, sc))
    }

    fn expr_with(&self, text: &str, host: &dyn Host, state: &str, f: impl FnOnce(&mut Interp, &Expr, &Arc<Scope>) -> Result<Value> + Send) -> std::result::Result<Value, Failure> {
        on_big_stack(|| {
            let loader = TextLoader;
            let mut session = ParseSession::new(&loader);
            session.files = self.files.clone();
            session.sources = self.sources.clone();
            let r: Result<Value> = (|| {
                let e = session.parse_expr("expression", text)?;
                let mut var_names = (*self.var_names).clone();
                var_names.extend(session.var_names.iter().copied());
                let mut it = Interp::new(host, &loader, &session.files, &session.sources, Arc::new(var_names));
                it.mode = Mode::Check;
                it.check_state = if state.is_empty() { "assembled".to_string() } else { state.to_string() };
                it.specials = self.specials.clone();
                it.fixed = self.fixed();
                it.max_depth = DEFAULT_DEPTH;
                it.no_geometry = Some("an expression");
                match f(&mut it, &e, &self.globals) {
                    Err(d) if d.kind == ErrorKind::Unknown => Ok(Value::unknown(&d.message)),
                    r => r,
                }
            })();
            r.map_err(|d| Failure { diagnostic: *d, files: session.files })
        })
    }

    /// Run a measurement file against this design. It sees the design's variables, modules and
    /// functions, and may query scans and finished parts.
    pub fn measure(&self, path: &str, loader: &dyn Loader, host: &dyn Host) -> std::result::Result<Measurement, Failure> {
        self.measure_in(path, loader, host, "assembled")
    }

    /// The same, with the parts arranged as in the given state.
    pub fn measure_in(&self, path: &str, loader: &dyn Loader, host: &dyn Host, state: &str) -> std::result::Result<Measurement, Failure> {
        self.measure_with(path, loader, host, state, false)
    }

    /// The same file with every estimate as the range of its band: the cells hold
    /// [`Value::Between`] where a value depends on one. `None` when the file cannot be
    /// followed that way (a loop or a condition that depends on where the estimate lies).
    pub fn measure_ranges(&self, path: &str, loader: &dyn Loader, host: &dyn Host, state: &str) -> Option<Measurement> {
        self.measure_with(path, loader, host, state, true).ok()
    }

    fn measure_with(&self, path: &str, loader: &dyn Loader, host: &dyn Host, state: &str, ranges: bool) -> std::result::Result<Measurement, Failure> {
        on_big_stack(|| {
            let mut session = ParseSession::new(loader);
            session.files = self.files.clone();
            session.sources = self.sources.clone();
            let r: Result<(Vec<Row>, Vec<Display>, Vec<Echo>)> = (|| {
                let canon = loader.resolve(path, None);
                let text = loader.load(&canon).map_err(|e| Diagnostic::new(ErrorKind::Io, Span::NONE, format!("cannot read `{path}`: {e}")))?;
                let block = session.parse_file(&canon, &text)?;
                let mut var_names = (*self.var_names).clone();
                var_names.extend(session.var_names.iter().copied());
                let mut it = Interp::new(host, loader, &session.files, &session.sources, Arc::new(var_names));
                it.mode = Mode::Measure;
                it.ranges = ranges;
                it.check_state = if state.is_empty() { "assembled".to_string() } else { state.to_string() };
                it.specials = self.specials.clone();
                it.fixed = self.fixed();
                it.max_depth = DEFAULT_DEPTH;
                it.no_geometry = Some("a measurement file, which prints a table with row(...) instead of building geometry");
                let mut nodes = Vec::new();
                it.exec_block(&block, &self.globals, &mut nodes, Group::No)?;
                Ok((std::mem::take(&mut it.out.rows), std::mem::take(&mut it.out.displays), std::mem::take(&mut it.out.echoes)))
            })();
            match r {
                Ok((rows, displays, echoes)) => Ok(Measurement { rows, displays, echoes, files: session.files }),
                Err(d) => Err(Failure { diagnostic: *d, files: session.files }),
            }
        })
    }
}

/// `1.6 ± 0.1`: an estimate and how far the truth may lie from it. The band keeps one digit
/// (two when it starts with 1), and the value the same decimals.
pub fn fmt_banded(value: f64, band: f64) -> String {
    if !value.is_finite() || band == 0.0 {
        return fmt_measured(value);
    }
    if !band.is_finite() {
        return format!("{} ± inf", fmt_measured(value));
    }
    let mut p = band.abs().log10().floor() as i32;
    if band.abs() / 10f64.powi(p) < 1.95 {
        p -= 1;
    }
    let digits = (-p).clamp(0, 12) as usize;
    let zero = |t: String| if t.trim_start_matches('-').chars().all(|c| c == '0' || c == '.') { t.trim_start_matches('-').to_string() } else { t };
    format!("{} ± {}", zero(format!("{value:.digits$}")), format!("{:.digits$}", band.abs()))
}

/// As [`fmt_banded`], and `39 -35/+16` when the truth may lie much further off on one side.
pub fn fmt_between(value: f64, [below, above]: [f64; 2]) -> String {
    let most = below.abs().max(above.abs());
    if !value.is_finite() || !most.is_finite() || (below.abs() - above.abs()).abs() <= 0.1 * most {
        return fmt_banded(value, most);
    }
    let t = fmt_banded(value, most);
    let (shown, wide) = t.split_once(" ± ").unwrap_or((&t, ""));
    let digits = wide.split_once('.').map_or(0, |(_, d)| d.len());
    format!("{shown} -{:.digits$}/+{:.digits$}", below.abs(), above.abs())
}

/// Evaluate a check condition. For a comparison, also describe both sides: `thickness 1.2 < 1.6`.
/// A number in a check's report: 4 decimals, or 3 significant digits for a value under 0.01
/// (`0.00123`, `3e-15`), so that only zero reads as 0.
fn fmt_measured(n: f64) -> String {
    if n.is_finite() && n != 0.0 && n.abs() < 0.01 {
        let t = format!("{n:.2e}");
        if n.abs() >= 1e-4 {
            return crate::fmt_num(t.parse().unwrap_or(n));
        }
        let (mantissa, exponent) = t.split_once('e').unwrap_or((&t, "0"));
        return format!("{}e{exponent}", mantissa.trim_end_matches('0').trim_end_matches('.'));
    }
    fmt_short(n)
}

/// Numbers this close (relative) are the same in a check's comparison.
const NEAR: f64 = 1e-9;

/// The comparison of [`eval_condition`] for ranges: decided only when every pair of numbers
/// inside them gives the same answer.
fn compare_ranges(op: crate::ast::BinOp, a: &Value, b: &Value) -> Value {
    use crate::ast::BinOp::*;
    let undecided = || Value::unknown(UNDECIDED);
    if matches!(op, Eq | Ne) {
        return crate::eval::range_equal(a, b, NEAR).map_or_else(undecided, |same| Value::Bool(same == (op == Eq)));
    }
    let (Some((al, ah)), Some((bl, bh))) = (a.ends(), b.ends()) else {
        return crate::value::binary(op, a, b).unwrap_or_else(|_| undecided());
    };
    let near = |x: f64, y: f64| crate::value::nearly(x, y, NEAR);
    // a is never above b; a is always below b; and the other way round
    let (not_above, below) = (ah <= bl || near(ah, bl), ah < bl && !near(ah, bl));
    let (not_below, above) = (al >= bh || near(al, bh), al > bh && !near(al, bh));
    let (yes, no) = match op {
        Le => (not_above, above),
        Ge => (not_below, below),
        Lt => (below, not_below),
        _ => (above, not_above),
    };
    if yes {
        Value::Bool(true)
    } else if no {
        Value::Bool(false)
    } else {
        undecided()
    }
}

/// See [`Scene::touch_check`]. Function bodies run as they are written: following both sides
/// inside them would never end where a function calls itself.
fn touch(it: &mut Interp, e: &Expr, sc: &Arc<Scope>) {
    match e {
        Expr::Binary(_, a, b, _) => {
            touch(it, a, sc);
            touch(it, b, sc);
        }
        Expr::Unary(_, a, _) => touch(it, a, sc),
        Expr::Ternary(c, a, b, _) => {
            touch(it, c, sc);
            touch(it, a, sc);
            touch(it, b, sc);
        }
        _ => {
            match e {
                Expr::Field(a, ..) => touch(it, a, sc),
                Expr::Index(a, b, _) => {
                    touch(it, a, sc);
                    touch(it, b, sc);
                }
                Expr::Call(_, args, _) => args.iter().for_each(|a| touch(it, &a.value, sc)),
                _ => {}
            }
            let _ = it.eval(e, sc);
        }
    }
}

/// The value of a check's condition and what it measured. Comparisons are reported with both
/// sides (`gap 1.2 < 2`); `&&` and `||` report the comparisons that decided them.
///
/// In a comparison of two numbers here, numbers closer than a billionth of the larger one
/// (near zero: closer than 1e-12) are equal: `>=`, `<=` and `==` hold, `>`, `<` and `!=` do not.
fn eval_condition(it: &mut Interp, e: &Expr, sc: &Arc<Scope>) -> Result<(Value, String)> {
    if let Expr::Binary(op @ (crate::ast::BinOp::And | crate::ast::BinOp::Or), a, b, _) = e {
        let stop = *op == crate::ast::BinOp::Or;
        let join = |x: String, y: String| if x.is_empty() || y.is_empty() { x + &y } else { format!("{x}; {y}") };
        let (va, da) = eval_condition(it, a, sc)?;
        return match va {
            // decided by the left side. A failed `&&` also says what else fails, when the
            // right side can be worked out
            Value::Bool(x) if x == stop => {
                let mut detail = da;
                if !stop {
                    let (at, marks) = (it.last_at, it.last_marks.clone());
                    if let Ok((Value::Bool(false), db)) = eval_condition(it, b, sc) {
                        detail = join(detail, db);
                    }
                    (it.last_at, it.last_marks) = (at, marks);
                }
                Ok((Value::Bool(x), detail))
            }
            Value::Bool(_) | Value::Unknown(_) => {
                let (vb, db) = eval_condition(it, b, sc)?;
                match (&va, vb) {
                    (Value::Unknown(_), Value::Bool(y)) if y == stop => Ok((Value::Bool(y), db)),
                    (Value::Unknown(_), Value::Bool(_)) => Ok((va, String::new())),
                    // the right side decided; a result that needed both sides shows both
                    (_, Value::Bool(y)) => Ok((Value::Bool(y), if y == stop { db } else { join(da, db) })),
                    (_, vb @ Value::Unknown(_)) => Ok((vb, String::new())),
                    // not true or false: the plain evaluation words the mistake
                    _ => Ok((it.eval(e, sc)?, String::new())),
                }
            }
            _ => Ok((it.eval(e, sc)?, String::new())),
        };
    }
    if let Expr::Binary(op, a, b, sp) = e {
        if let Some(neg) = op.negated() {
            let va = it.eval(a, sc)?;
            let vb = it.eval(b, sc)?;
            if va.is_unknown() {
                return Ok((va, String::new()));
            }
            if vb.is_unknown() {
                return Ok((vb, String::new()));
            }
            if it.ranges {
                return Ok((compare_ranges(*op, &va, &vb), String::new()));
            }
            // 0.8 + 18.4 is not exactly 19.2, and a wall of exactly the limit must pass
            let same = match (&va, &vb) {
                (Value::Num(x), Value::Num(y)) => x != y && crate::value::nearly(*x, *y, NEAR),
                _ => false,
            };
            let r = match op {
                _ if same => Value::Bool(matches!(op, crate::ast::BinOp::Eq | crate::ast::BinOp::Le | crate::ast::BinOp::Ge)),
                crate::ast::BinOp::Eq => Value::Bool(va == vb),
                crate::ast::BinOp::Ne => Value::Bool(va != vb),
                _ => crate::value::binary(*op, &va, &vb).map_err(|m| Diagnostic::new(ErrorKind::Type, *sp, m))?,
            };
            let label = match &**a {
                Expr::Call(n, _, _) => format!("{n} "),
                Expr::Var(n, _) => format!("{n} "),
                _ => String::new(),
            };
            // an estimate is shown with its band
            let bands = std::mem::take(&mut it.bands);
            let vs = |v: &Value| match v {
                Value::Num(n) => match bands.iter().rev().find(|(x, _)| x.to_bits() == n.to_bits()) {
                    Some((_, band)) => fmt_between(*n, *band),
                    None => fmt_measured(*n),
                },
                v => v.repr(),
            };
            let shown = if r == Value::Bool(false) { neg } else { op.text() };
            let (mut ta, mut tb) = (vs(&va), vs(&vb));
            // "0.8 < 0.8" explains nothing: two different numbers get digits until they differ
            if let (Value::Num(x), Value::Num(y), true, false) = (&va, &vb, ta == tb, same) {
                if x != y && x.is_finite() && y.is_finite() {
                    for digits in 2..=16 {
                        (ta, tb) = (format!("{x:.digits$e}"), format!("{y:.digits$e}"));
                        if ta != tb {
                            // plain decimals where they read well
                            let plain = |n: f64, t: &str| if (1e-4..1e9).contains(&n.abs()) { crate::fmt_num(t.parse().unwrap_or(n)) } else { t.to_string() };
                            let (pa, pb) = (plain(*x, &ta), plain(*y, &tb));
                            if pa != pb {
                                (ta, tb) = (pa, pb);
                            }
                            break;
                        }
                    }
                }
            }
            return Ok((r, format!("{label}{ta} {shown} {tb}")));
        }
    }
    Ok((it.eval(e, sc)?, String::new()))
}

/// The `// comment` that follows the statement starting on `line` (1-based), on the line
/// where its `;` is. Quotes are respected: `//` inside a string is not a comment.
pub(crate) fn trailing_comment(text: &str, line: u32) -> Option<String> {
    let mut in_str = false;
    for l in text.lines().skip(line.saturating_sub(1) as usize).take(200) {
        let b = l.as_bytes();
        let mut i = 0;
        let mut ended = false;
        while i < b.len() {
            match b[i] {
                b'\\' if in_str => i += 1,
                b'"' => in_str = !in_str,
                b';' if !in_str => ended = true,
                b'/' if !in_str && b.get(i + 1) == Some(&b'/') => {
                    let c = l[i + 2..].trim_start_matches('/').trim();
                    return if ended && !c.is_empty() { Some(c.to_string()) } else if ended { None } else { break };
                }
                _ => {}
            }
            i += 1;
        }
        if ended {
            return None;
        }
    }
    None
}

/// The comment block at the very top of a file, without the comment marks: the design's
/// Requirements and Decisions header. Ends at the first line that is not a comment; blank
/// lines inside the block are kept only between comment lines.
pub(crate) fn header_comment(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut lines = text.lines().peekable();
    while lines.peek().map_or(false, |l| l.trim().is_empty()) {
        lines.next();
    }
    let mut in_block = false;
    for l in lines {
        let t = l.trim();
        if in_block {
            match t.find("*/") {
                Some(end) => {
                    out.push(t[..end].trim().trim_start_matches('*').trim().to_string());
                    in_block = false;
                    if !t[end + 2..].trim().is_empty() {
                        break;
                    }
                }
                None => out.push(t.trim_start_matches('*').trim().to_string()),
            }
        } else if let Some(c) = t.strip_prefix("//") {
            out.push(c.trim_start_matches('/').strip_prefix(' ').unwrap_or(c.trim_start_matches('/')).trim_end().to_string());
        } else if let Some(c) = t.strip_prefix("/*") {
            match c.find("*/") {
                Some(end) => {
                    out.push(c[..end].trim().to_string());
                    if !c[end + 2..].trim().is_empty() {
                        break;
                    }
                }
                None => {
                    out.push(c.trim_start_matches('*').trim().to_string());
                    in_block = true;
                }
            }
        } else if t.is_empty() {
            out.push(String::new());
        } else {
            break;
        }
    }
    while out.last().map_or(false, |l| l.is_empty()) {
        out.pop();
    }
    while out.first().map_or(false, |l| l.is_empty()) {
        out.remove(0);
    }
    out.join("\n")
}
