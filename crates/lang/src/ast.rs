//! Syntax tree.

use crate::diag::Span;
use crate::scope::NameTable;
use crate::sym::{Sym, SymMap};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Pos,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    And,
    Or,
}

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Mod => "%",
            BinOp::Pow => "^",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }
    /// The comparison that holds when this one fails.
    pub fn negated(self) -> Option<&'static str> {
        Some(match self {
            BinOp::Lt => ">=",
            BinOp::Le => ">",
            BinOp::Gt => "<=",
            BinOp::Ge => "<",
            BinOp::Eq => "!=",
            BinOp::Ne => "==",
            _ => return None,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Arg {
    pub name: Option<Sym>,
    pub value: Expr,
    pub span: Span,
    /// The name starts with `$`.
    pub special: bool,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub name: Sym,
    pub value: Expr,
    pub span: Span,
    /// The name starts with `$`.
    pub special: bool,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Num(f64),
    Str(Arc<str>),
    Bool(bool),
    Undef,
    Var(Sym, Span),
    /// `$fn`, `$fe`, `$children`
    Special(Sym, Span),
    /// List literal; elements may be comprehension forms.
    List(Vec<Expr>, Span),
    Range(Box<Expr>, Option<Box<Expr>>, Box<Expr>, Span),
    Unary(UnOp, Box<Expr>, Span),
    Binary(BinOp, Box<Expr>, Box<Expr>, Span),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>, Span),
    Index(Box<Expr>, Box<Expr>, Span),
    Field(Box<Expr>, Sym, Span),
    /// `name(args)`
    Call(Sym, Vec<Arg>, Span),
    /// `expr(args)` where the callee is not a plain name: `h.f(1)`, `fs[0](1)`.
    CallExpr(Box<Expr>, Vec<Arg>, Span),
    /// The name table is set when all bindings can share one scope.
    Let(Vec<Binding>, Box<Expr>, Span, Option<Arc<NameTable>>),
    /// `function(x) expr`
    FuncLit(Arc<FuncDef>),
    /// `assert(cond, msg) expr` / `echo(...) expr`
    Assert(Vec<Arg>, Option<Box<Expr>>, Span),
    Echo(Vec<Arg>, Option<Box<Expr>>, Span),
    // Only inside list literals:
    LcFor(Vec<Binding>, Box<Expr>, Span),
    LcIf(Box<Expr>, Box<Expr>, Option<Box<Expr>>, Span),
    LcEach(Box<Expr>, Span),
    LcLet(Vec<Binding>, Box<Expr>, Span, Option<Arc<NameTable>>),
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Undef => Span::NONE,
            Expr::Var(_, s)
            | Expr::Special(_, s)
            | Expr::List(_, s)
            | Expr::Range(_, _, _, s)
            | Expr::Unary(_, _, s)
            | Expr::Binary(_, _, _, s)
            | Expr::Ternary(_, _, _, s)
            | Expr::Index(_, _, s)
            | Expr::Field(_, _, s)
            | Expr::Call(_, _, s)
            | Expr::CallExpr(_, _, s)
            | Expr::Let(_, _, s, _)
            | Expr::Assert(_, _, s)
            | Expr::Echo(_, _, s)
            | Expr::LcFor(_, _, s)
            | Expr::LcIf(_, _, _, s)
            | Expr::LcEach(_, s)
            | Expr::LcLet(_, _, s, _) => *s,
            Expr::FuncLit(f) => f.span,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: Sym,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug)]
pub enum FuncBody {
    Expr(Expr),
    /// `component c(...) { ... }`: the call returns a record of everything defined inside.
    Component(Block),
}

#[derive(Debug)]
pub struct FuncDef {
    pub name: Option<Sym>,
    pub params: Vec<Param>,
    /// Slot names of the call frame: parameters, then (for components) the body's assignments.
    pub frame_names: Arc<NameTable>,
    pub body: FuncBody,
    pub span: Span,
}

#[derive(Debug)]
pub struct ModuleDef {
    pub name: Sym,
    pub params: Vec<Param>,
    pub frame_names: Arc<NameTable>,
    pub body: Block,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Modifiers {
    /// `*`: left out.
    pub disable: bool,
    /// `%`: shown, but not part of the geometry.
    pub background: bool,
    /// `#`: highlighted.
    pub highlight: bool,
    /// `!`: show only this.
    pub root: bool,
}

/// `name(args) children` in statement position.
#[derive(Debug)]
pub struct ModuleCall {
    /// `cube`, or `h.leaf` as [h, leaf].
    pub path: Vec<Sym>,
    pub args: Vec<Arg>,
    pub children: Block,
    pub modifiers: Modifiers,
    pub span: Span,
    /// Source id of this statement, see `Scene::sources`.
    pub src: u32,
    /// Source text of each argument, for check reports.
    pub arg_text: Vec<String>,
}

#[derive(Debug)]
pub enum Stmt {
    /// The flag is set for `$` variables.
    Assign(Sym, Expr, Span, bool),
    Call(Arc<ModuleCall>),
    If(Expr, Block, Option<Block>, Span),
    For(Vec<Binding>, Block, Span),
    Let(Vec<Binding>, Block, Span, Option<Arc<NameTable>>),
    Block(Block),
    /// Definitions are hoisted into `Block::defs`; nothing to run.
    Def,
    Use(Arc<UsedFile>, Span),
}

#[derive(Debug)]
pub struct UsedFile {
    pub path: String,
    pub block: Block,
}

#[derive(Debug, Default)]
pub struct Defs {
    pub funcs: SymMap<Arc<FuncDef>>,
    pub modules: SymMap<Arc<ModuleDef>>,
}

/// A list of statements that forms a scope.
#[derive(Debug, Default)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    /// Names assigned directly in this scope, in order. Slot i of the frame.
    pub names: Arc<NameTable>,
    pub defs: Option<Arc<Defs>>,
    /// True if the block needs no frame of its own.
    pub transparent: bool,
    /// True if any statement assigns a `$` variable.
    pub has_special: bool,
    /// True if the block has `use <file>` statements.
    pub has_use: bool,
}

impl Expr {
    /// True if `f` holds for any name read or called anywhere inside the expression.
    pub fn any_name(&self, f: &mut dyn FnMut(Sym) -> bool) -> bool {
        let args = |a: &[Arg], f: &mut dyn FnMut(Sym) -> bool| a.iter().any(|x| x.value.any_name(f));
        let binds = |b: &[Binding], f: &mut dyn FnMut(Sym) -> bool| b.iter().any(|x| x.value.any_name(f));
        match self {
            Expr::Num(_) | Expr::Str(_) | Expr::Bool(_) | Expr::Undef | Expr::Special(..) => false,
            Expr::Var(n, _) => f(*n),
            Expr::List(items, _) => items.iter().any(|x| x.any_name(f)),
            Expr::Range(a, s, b, _) => a.any_name(f) || s.as_ref().map_or(false, |s| s.any_name(f)) || b.any_name(f),
            Expr::Unary(_, a, _) | Expr::LcEach(a, _) => a.any_name(f),
            Expr::Binary(_, a, b, _) | Expr::Index(a, b, _) => a.any_name(f) || b.any_name(f),
            Expr::Ternary(a, b, c, _) => a.any_name(f) || b.any_name(f) || c.any_name(f),
            Expr::Field(a, _, _) => a.any_name(f),
            Expr::Call(n, a, _) => f(*n) || args(a, f),
            Expr::CallExpr(c, a, _) => c.any_name(f) || args(a, f),
            Expr::Let(b, body, _, _) | Expr::LcLet(b, body, _, _) | Expr::LcFor(b, body, _) => binds(b, f) || body.any_name(f),
            Expr::FuncLit(d) => {
                d.params.iter().any(|p| p.default.as_ref().map_or(false, |e| e.any_name(f)))
                    || match &d.body {
                        FuncBody::Expr(e) => e.any_name(f),
                        FuncBody::Component(_) => true,
                    }
            }
            Expr::Assert(a, rest, _) | Expr::Echo(a, rest, _) => args(a, f) || rest.as_ref().map_or(false, |r| r.any_name(f)),
            Expr::LcIf(c, a, b, _) => c.any_name(f) || a.any_name(f) || b.as_ref().map_or(false, |b| b.any_name(f)),
        }
    }
}

/// One shared scope works for `let (a = .., b = ..)` when no value reads a name that the same
/// `let` binds at that position or later (as `let (x = x + 1)` does).
pub fn mergeable_lets(b: &[Binding]) -> Option<Arc<NameTable>> {
    if b.len() < 2 || b.iter().any(|x| x.special) {
        return None;
    }
    for (i, x) in b.iter().enumerate() {
        if b[..i].iter().any(|p| p.name == x.name) {
            return None;
        }
        let later: Vec<Sym> = b[i..].iter().map(|y| y.name).collect();
        if x.value.any_name(&mut |n| later.contains(&n)) {
            return None;
        }
    }
    Some(NameTable::new(b.iter().map(|x| x.name).collect()))
}
