//! Hand-written recursive descent parser.

use crate::ast::*;
use crate::diag::{Diagnostic, ErrorKind, Files, Result, Span};
use crate::lexer::{lex, Tok, Token};
use crate::scope::NameTable;
use crate::sym::{Sym, SymMap, SymSet};
use std::collections::HashMap;
use std::sync::Arc;

/// Reads `include`, `use` and asset files. Tests use [`MemLoader`].
pub trait Loader: Sync {
    /// Resolve `path` as written in the file `from` (None for the main file) to a canonical path.
    fn resolve(&self, path: &str, from: Option<&str>) -> String;
    /// Read a source file by canonical path.
    fn load(&self, canonical: &str) -> std::result::Result<String, String>;
}

/// In-memory files, for tests.
#[derive(Default, Clone)]
pub struct MemLoader {
    pub files: HashMap<String, String>,
}
impl MemLoader {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with(mut self, path: &str, text: &str) -> Self {
        self.files.insert(path.to_string(), text.to_string());
        self
    }
}
impl Loader for MemLoader {
    fn resolve(&self, path: &str, from: Option<&str>) -> String {
        join_relative(path, from)
    }
    fn load(&self, canonical: &str) -> std::result::Result<String, String> {
        self.files.get(canonical).cloned().ok_or_else(|| "no such file".to_string())
    }
}

/// The real file system.
#[derive(Default, Clone, Copy)]
pub struct FsLoader;
impl Loader for FsLoader {
    fn resolve(&self, path: &str, from: Option<&str>) -> String {
        join_relative(path, from)
    }
    fn load(&self, canonical: &str) -> std::result::Result<String, String> {
        std::fs::read_to_string(canonical).map_err(|e| e.to_string())
    }
}

/// Join a relative path to the directory of `from`, resolving `.` and `..` textually.
pub fn join_relative(path: &str, from: Option<&str>) -> String {
    if path.starts_with('/') || from.is_none() {
        return path.to_string();
    }
    let from = from.unwrap();
    let mut parts: Vec<&str> = match from.rfind('/') {
        Some(i) => from[..i].split('/').collect(),
        None => Vec::new(),
    };
    for p in path.split('/') {
        match p {
            "." | "" => {}
            ".." => {
                if parts.last().map_or(false, |l| *l != ".." && !l.is_empty()) {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// The path that `use <std>` resolves to.
pub const STD_PATH: &str = "<std>";

/// State shared by every file parsed for one program.
pub struct ParseSession<'l> {
    pub loader: &'l dyn Loader,
    pub files: Files,
    /// Span of each source id; id = index + 1.
    pub sources: Vec<Span>,
    /// Every name bound as a variable anywhere (assignment, parameter, loop, let).
    pub var_names: SymSet,
    used: HashMap<String, Arc<UsedFile>>,
    stack: Vec<String>,
}

impl<'l> ParseSession<'l> {
    pub fn new(loader: &'l dyn Loader) -> Self {
        ParseSession { loader, files: Files::default(), sources: Vec::new(), var_names: SymSet::default(), used: HashMap::new(), stack: Vec::new() }
    }

    /// Parse a whole file into a scope.
    pub fn parse_file(&mut self, canonical: &str, text: &str) -> Result<Block> {
        let (stmts, defs) = self.parse_file_stmts(canonical, text)?;
        make_block(stmts, defs, &[])
    }

    fn parse_file_stmts(&mut self, canonical: &str, text: &str) -> Result<(Vec<Stmt>, Vec<DefItem>)> {
        let text: Arc<str> = Arc::from(text);
        let file = self.files.add(canonical, text.clone());
        let toks = lex(&text, file)?;
        self.stack.push(canonical.to_string());
        let mut p = Parser { s: self, toks, pos: 0, text, path: canonical.to_string(), pending_defs: vec![Vec::new()], depth: 0 };
        let r = p.stmts_until_eof();
        let defs = p.pending_defs.pop().unwrap_or_default();
        self.stack.pop();
        r.map(|st| (st, defs))
    }

    /// Parse statements given on the command line (`--expr`).
    pub fn parse_snippet(&mut self, label: &str, text: &str) -> Result<Block> {
        self.parse_file(label, text)
    }

    /// Parse one expression (`-D name=value`, `measure FILE EXPR`).
    pub fn parse_expr(&mut self, label: &str, text: &str) -> Result<Expr> {
        let text: Arc<str> = Arc::from(text);
        let file = self.files.add(label, text.clone());
        let toks = lex(&text, file)?;
        let mut p = Parser { s: self, toks, pos: 0, text, path: label.to_string(), pending_defs: Vec::new(), depth: 0 };
        let e = p.expr()?;
        if p.peek() == &Tok::Semi {
            p.pos += 1;
        }
        if p.peek() != &Tok::Eof {
            return Err(p.unexpected("the end of the expression"));
        }
        Ok(e)
    }
}

enum DefItem {
    Func(Arc<FuncDef>),
    Module(Arc<ModuleDef>),
}

/// Brackets, blocks and operators may nest this deep; more is a mistake or an attack on the stack.
const MAX_NESTING: usize = 200;

struct Parser<'a, 'l> {
    s: &'a mut ParseSession<'l>,
    toks: Vec<Token>,
    pos: usize,
    text: Arc<str>,
    path: String,
    /// Definitions seen in the statement list being parsed; a stack frame per list.
    pending_defs: Vec<Vec<DefItem>>,
    /// How deeply expressions and statements are nested right now.
    depth: usize,
}

fn kw(s: &str) -> Sym {
    Sym::new(s)
}

struct Kw {
    module: Sym,
    function: Sym,
    component: Sym,
    include: Sym,
    use_: Sym,
    if_: Sym,
    else_: Sym,
    for_: Sym,
    let_: Sym,
    each: Sym,
    true_: Sym,
    false_: Sym,
    undef: Sym,
    assert: Sym,
    echo: Sym,
}

fn kws() -> &'static Kw {
    static K: std::sync::OnceLock<Kw> = std::sync::OnceLock::new();
    K.get_or_init(|| Kw {
        module: kw("module"),
        function: kw("function"),
        component: kw("component"),
        include: kw("include"),
        use_: kw("use"),
        if_: kw("if"),
        else_: kw("else"),
        for_: kw("for"),
        let_: kw("let"),
        each: kw("each"),
        true_: kw("true"),
        false_: kw("false"),
        undef: kw("undef"),
        assert: kw("assert"),
        echo: kw("echo"),
    })
}

fn is_reserved(s: Sym) -> bool {
    let k = kws();
    s == k.module
        || s == k.function
        || s == k.component
        || s == k.include
        || s == k.use_
        || s == k.if_
        || s == k.else_
        || s == k.for_
        || s == k.let_
        || s == k.each
        || s == k.true_
        || s == k.false_
        || s == k.undef
}

impl<'a, 'l> Parser<'a, 'l> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }
    fn span(&self) -> Span {
        self.toks[self.pos].span
    }
    fn prev_end(&self) -> u32 {
        if self.pos == 0 {
            0
        } else {
            self.toks[self.pos - 1].end
        }
    }
    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == t {
            self.bump();
            true
        } else {
            false
        }
    }
    fn unexpected(&self, wanted: &str) -> Box<Diagnostic> {
        Diagnostic::new(ErrorKind::Syntax, self.span(), format!("expected {wanted}, found {}", self.peek().describe()))
    }
    fn expect(&mut self, t: Tok, wanted: &str) -> Result<Token> {
        if self.peek() == &t {
            Ok(self.bump())
        } else {
            // A missing `;` is reported at the end of the previous token: that is where to add it.
            if t == Tok::Semi && self.pos > 0 {
                let prev = &self.toks[self.pos - 1];
                let sp = Span { col: prev.span.col + prev.span.len.max(1), len: 1, ..prev.span };
                return Err(Diagnostic::new(ErrorKind::Syntax, sp, format!("expected `;` here, before {}", self.peek().describe())));
            }
            Err(self.unexpected(wanted))
        }
    }
    fn is_kw(&self, k: Sym) -> bool {
        matches!(self.peek(), Tok::Ident(s) if *s == k)
    }
    fn ident(&mut self, wanted: &str) -> Result<(Sym, Span)> {
        match self.peek() {
            Tok::Ident(s) => {
                let s = *s;
                let sp = self.span();
                self.bump();
                Ok((s, sp))
            }
            _ => Err(self.unexpected(wanted)),
        }
    }
    fn binding_name(&mut self, wanted: &str) -> Result<(Sym, Span)> {
        let (s, sp) = self.ident(wanted)?;
        if is_reserved(s) {
            return Err(Diagnostic::new(ErrorKind::Syntax, sp, format!("`{s}` is a keyword and cannot be used as a name")));
        }
        Ok((s, sp))
    }

    // ---------- statements ----------

    fn stmts_until_eof(&mut self) -> Result<Vec<Stmt>> {
        let mut out = Vec::new();
        while self.peek() != &Tok::Eof {
            if self.peek() == &Tok::RBrace {
                return Err(Diagnostic::new(ErrorKind::Syntax, self.span(), "this `}` has no matching `{`"));
            }
            self.stmt(&mut out)?;
        }
        Ok(out)
    }

    /// Parse `{ ... }` or one statement into a scope.
    fn body(&mut self, params: &[Sym]) -> Result<Block> {
        self.pending_defs.push(Vec::new());
        let mut stmts = Vec::new();
        if self.peek() == &Tok::LBrace {
            let open = self.span();
            self.bump();
            while self.peek() != &Tok::RBrace {
                if self.peek() == &Tok::Eof {
                    return Err(Diagnostic::new(ErrorKind::Syntax, open, "this `{` is never closed"));
                }
                self.stmt(&mut stmts)?;
            }
            self.bump();
        } else {
            self.stmt(&mut stmts)?;
        }
        let defs = self.pending_defs.pop().unwrap_or_default();
        make_block(stmts, defs, params)
    }

    fn params(&mut self) -> Result<Vec<Param>> {
        self.expect(Tok::LParen, "`(`")?;
        let mut out: Vec<Param> = Vec::new();
        while self.peek() != &Tok::RParen {
            let (name, span) = self.binding_name("a parameter name")?;
            if out.iter().any(|p| p.name == name) {
                return Err(Diagnostic::new(ErrorKind::Assignment, span, format!("parameter `{name}` is listed twice")));
            }
            let default = if self.eat(&Tok::Assign) { Some(self.expr()?) } else { None };
            self.s.var_names.insert(name);
            out.push(Param { name, default, span });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`,` or `)`")?;
        Ok(out)
    }

    fn add_def(&mut self, d: DefItem) {
        if self.pending_defs.is_empty() {
            self.pending_defs.push(Vec::new());
        }
        self.pending_defs.last_mut().unwrap().push(d);
    }

    fn stmt(&mut self, out: &mut Vec<Stmt>) -> Result<()> {
        self.nest()?;
        let r = self.stmt_inner(out);
        self.depth -= 1;
        r
    }

    fn stmt_inner(&mut self, out: &mut Vec<Stmt>) -> Result<()> {
        if self.pending_defs.is_empty() {
            self.pending_defs.push(Vec::new());
        }
        let k = kws();
        let sp = self.span();
        match self.peek().clone() {
            Tok::Semi => {
                self.bump();
            }
            Tok::LBrace => {
                let b = self.body(&[])?;
                out.push(Stmt::Block(b));
            }
            Tok::Ident(s) if s == k.module && matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.bump();
                let (name, nsp) = self.binding_name("a module name")?;
                let params = self.params()?;
                let pnames: Vec<Sym> = params.iter().map(|p| p.name).collect();
                let body = self.body(&pnames)?;
                let mut fnames = pnames;
                fnames.extend(body.names.iter().copied());
                self.add_def(DefItem::Module(Arc::new(ModuleDef { name, params, frame_names: NameTable::new(fnames), body, span: nsp })));
                out.push(Stmt::Def);
            }
            Tok::Ident(s) if s == k.function && matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.bump();
                let (name, nsp) = self.binding_name("a function name")?;
                let params = self.params()?;
                self.expect(Tok::Assign, "`=` after the function's parameters")?;
                let body = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                let fnames: Vec<Sym> = params.iter().map(|p| p.name).collect();
                self.add_def(DefItem::Func(Arc::new(FuncDef { name: Some(name), params, frame_names: NameTable::new(fnames), body: FuncBody::Expr(body), span: nsp })));
                out.push(Stmt::Def);
            }
            Tok::Ident(s) if s == k.component && matches!(self.peek_at(1), Tok::Ident(_)) => {
                self.bump();
                let (name, nsp) = self.binding_name("a component name")?;
                let params = self.params()?;
                if self.peek() != &Tok::LBrace {
                    return Err(self.unexpected("`{` to open the component's body"));
                }
                let pnames: Vec<Sym> = params.iter().map(|p| p.name).collect();
                let body = self.body(&pnames)?;
                let mut fnames = pnames;
                fnames.extend(body.names.iter().copied());
                self.add_def(DefItem::Func(Arc::new(FuncDef { name: Some(name), params, frame_names: NameTable::new(fnames), body: FuncBody::Component(body), span: nsp })));
                out.push(Stmt::Def);
            }
            // `include name;` and `use "name"`: the path goes in angle brackets
            Tok::Ident(s) if (s == k.include || s == k.use_) && matches!(self.peek_at(1), Tok::Ident(_) | Tok::Str(_)) => {
                let sp = self.toks[(self.pos + 1).min(self.toks.len() - 1)].span;
                return Err(Diagnostic::new(ErrorKind::Syntax, sp, format!("`{s}` takes a path in angle brackets: `{s} <file.reopenscad>`")));
            }
            Tok::Ident(s) if (s == k.include || s == k.use_) && matches!(self.peek_at(1), Tok::Path(_)) => {
                self.bump();
                let Tok::Path(p) = self.bump().tok else { unreachable!() };
                self.eat(&Tok::Semi);
                if s == k.include {
                    let canon = self.s.loader.resolve(&p, Some(&self.path));
                    if self.s.stack.contains(&canon) {
                        return Err(Diagnostic::new(ErrorKind::Io, sp, format!("`{p}` includes itself")));
                    }
                    let text = self.s.loader.load(&canon).map_err(|e| Diagnostic::new(ErrorKind::Io, sp, format!("cannot read `{p}`: {e}")))?;
                    // An included file's definitions land in the including scope.
                    let (stmts, defs) = self.s.parse_file_stmts(&canon, &text)?;
                    for d in defs {
                        self.add_def(d);
                    }
                    out.extend(stmts);
                } else {
                    let canon = if p == "std" { STD_PATH.to_string() } else { self.s.loader.resolve(&p, Some(&self.path)) };
                    let used = match self.s.used.get(&canon) {
                        Some(u) => u.clone(),
                        None => {
                            if self.s.stack.contains(&canon) {
                                return Err(Diagnostic::new(ErrorKind::Io, sp, format!("`{p}` uses itself")));
                            }
                            let text = if canon == STD_PATH {
                                crate::stdlib::STD_SOURCE.to_string()
                            } else {
                                self.s.loader.load(&canon).map_err(|e| Diagnostic::new(ErrorKind::Io, sp, format!("cannot read `{p}`: {e}")))?
                            };
                            let block = self.s.parse_file(&canon, &text)?;
                            let u = Arc::new(UsedFile { path: canon.clone(), block });
                            self.s.used.insert(canon, u.clone());
                            u
                        }
                    };
                    out.push(Stmt::Use(used, sp));
                }
            }
            Tok::Ident(s) if s == k.if_ => {
                self.bump();
                self.expect(Tok::LParen, "`(` after `if`")?;
                let cond = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                let then = self.body(&[])?;
                let els = if self.is_kw(k.else_) {
                    self.bump();
                    Some(self.body(&[])?)
                } else {
                    None
                };
                out.push(Stmt::If(cond, then, els, sp));
            }
            Tok::Ident(s) if s == k.else_ => {
                return Err(Diagnostic::new(ErrorKind::Syntax, sp, "`else` without an `if` before it"));
            }
            Tok::Ident(s) if s == k.for_ => {
                self.bump();
                let b = self.bindings("`(` after `for`")?;
                if b.is_empty() {
                    return Err(Diagnostic::new(ErrorKind::Syntax, sp, "`for` needs a variable, as in `for (i = [0:3])`"));
                }
                let names: Vec<Sym> = b.iter().map(|x| x.name).collect();
                let body = self.body(&names)?;
                out.push(Stmt::For(b, body, sp));
            }
            Tok::Ident(s) if s == k.let_ => {
                self.bump();
                let b = self.bindings("`(` after `let`")?;
                let names: Vec<Sym> = b.iter().map(|x| x.name).collect();
                let body = self.body(&names)?;
                let m = mergeable_lets(&b);
                out.push(Stmt::Let(b, body, sp, m));
            }
            Tok::Ident(s) if self.peek_at(1) == &Tok::Assign => {
                if is_reserved(s) {
                    return Err(Diagnostic::new(ErrorKind::Syntax, sp, format!("`{s}` is a keyword and cannot be assigned")));
                }
                self.bump();
                self.bump();
                let e = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                if !s.is_special() {
                    self.s.var_names.insert(s);
                }
                out.push(Stmt::Assign(s, e, sp, s.is_special()));
            }
            // `screw("M3").insert();`: a module of the value a call returns. Read as
            // `let (it = screw("M3")) it.insert();`
            Tok::Ident(s) if !is_reserved(s) && self.call_then_dot() => {
                self.bump();
                let args = self.args()?;
                let hidden = Sym::new("call result");
                let binding = Binding { name: hidden, value: Expr::Call(s, args, sp), span: sp, special: false };
                self.s.var_names.insert(hidden);
                let mut path = vec![hidden];
                while self.eat(&Tok::Dot) {
                    path.push(self.ident("a name after `.`")?.0);
                }
                self.pending_defs.push(Vec::new());
                let call = self.module_call_tail(path, sp, Modifiers::default());
                let defs = self.pending_defs.pop().unwrap_or_default();
                let body = make_block(vec![Stmt::Call(Arc::new(call?))], defs, &[hidden])?;
                let b = vec![binding];
                let m = mergeable_lets(&b);
                out.push(Stmt::Let(b, body, sp, m));
            }
            Tok::Ident(_) | Tok::Bang | Tok::Hash | Tok::Percent | Tok::Star => {
                let c = self.module_call()?;
                out.push(Stmt::Call(Arc::new(c)));
            }
            _ => return Err(self.unexpected("a statement")),
        }
        Ok(())
    }

    fn bindings(&mut self, wanted: &str) -> Result<Vec<Binding>> {
        self.expect(Tok::LParen, wanted)?;
        let mut out: Vec<Binding> = Vec::new();
        while self.peek() != &Tok::RParen {
            let (name, span) = self.binding_name("a variable name")?;
            self.expect(Tok::Assign, &format!("`=` after `{name}`"))?;
            let value = self.expr()?;
            if !name.is_special() {
                self.s.var_names.insert(name);
            }
            let special = name.is_special();
            out.push(Binding { name, value, span, special });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`,` or `)`")?;
        Ok(out)
    }

    fn module_call(&mut self) -> Result<ModuleCall> {
        let mut modifiers = Modifiers::default();
        loop {
            match self.peek() {
                Tok::Bang => modifiers.root = true,
                Tok::Hash => modifiers.highlight = true,
                Tok::Percent => modifiers.background = true,
                Tok::Star => modifiers.disable = true,
                _ => break,
            }
            self.bump();
        }
        let (name, span) = self.ident("a module name")?;
        let mut path = vec![name];
        while self.eat(&Tok::Dot) {
            path.push(self.ident("a name after `.`")?.0);
        }
        if self.peek() != &Tok::LParen && is_reserved(name) {
            return Err(self.unexpected("a statement"));
        }
        self.module_call_tail(path, span, modifiers)
    }

    /// True at `name ( ... ) .`: a call whose result is used with a `.`.
    fn call_then_dot(&self) -> bool {
        if self.peek_at(1) != &Tok::LParen {
            return false;
        }
        let mut depth = 0usize;
        for n in 1.. {
            match self.peek_at(n) {
                Tok::LParen => depth += 1,
                Tok::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return self.peek_at(n + 1) == &Tok::Dot;
                    }
                }
                Tok::Eof => return false,
                _ => {}
            }
        }
        false
    }

    /// The rest of a module call after its name: arguments, then `;` or children.
    fn module_call_tail(&mut self, path: Vec<Sym>, span: Span, modifiers: Modifiers) -> Result<ModuleCall> {
        if self.peek() != &Tok::LParen {
            return Err(Diagnostic::new(
                ErrorKind::Syntax,
                self.span(),
                format!("expected `(` or `=` after `{}`, found {}", path.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("."), self.peek().describe()),
            ));
        }
        let (args, arg_text) = self.args_with_text()?;
        self.s.sources.push(span);
        let src = self.s.sources.len() as u32;
        let children = if self.eat(&Tok::Semi) {
            Block { transparent: true, ..Block::default() }
        } else if self.peek() == &Tok::Eof || self.peek() == &Tok::RBrace {
            return Err(self.expect(Tok::Semi, "`;`").unwrap_err());
        } else {
            self.body(&[])?
        };
        Ok(ModuleCall { path, args, children, modifiers, span, src, arg_text })
    }

    fn args_with_text(&mut self) -> Result<(Vec<Arg>, Vec<String>)> {
        self.expect(Tok::LParen, "`(`")?;
        let mut out = Vec::new();
        let mut texts = Vec::new();
        while self.peek() != &Tok::RParen {
            let span = self.span();
            let name = match (self.peek(), self.peek_at(1)) {
                (Tok::Ident(s), Tok::Assign) => {
                    let s = *s;
                    self.bump();
                    self.bump();
                    Some(s)
                }
                _ => None,
            };
            let start = self.toks[self.pos].start;
            let value = self.expr()?;
            let end = self.prev_end();
            texts.push(self.text.get(start as usize..end as usize).unwrap_or("").to_string());
            let special = name.map_or(false, |n| n.is_special());
            out.push(Arg { name, value, span, special });
            if !self.eat(&Tok::Comma) {
                break;
            }
        }
        self.expect(Tok::RParen, "`,` or `)`")?;
        Ok((out, texts))
    }

    fn args(&mut self) -> Result<Vec<Arg>> {
        Ok(self.args_with_text()?.0)
    }

    // ---------- expressions ----------

    fn expr(&mut self) -> Result<Expr> {
        let k = kws();
        match self.peek() {
            Tok::Ident(s) if *s == k.let_ && self.peek_at(1) == &Tok::LParen => {
                let sp = self.span();
                self.bump();
                let b = self.bindings("`(`")?;
                let body = self.expr()?;
                let m = mergeable_lets(&b);
                return Ok(Expr::Let(b, Box::new(body), sp, m));
            }
            Tok::Ident(s) if *s == k.function && self.peek_at(1) == &Tok::LParen => {
                let sp = self.span();
                self.bump();
                let params = self.params()?;
                let body = self.expr()?;
                let fnames: Vec<Sym> = params.iter().map(|p| p.name).collect();
                return Ok(Expr::FuncLit(Arc::new(FuncDef { name: None, params, frame_names: NameTable::new(fnames), body: FuncBody::Expr(body), span: sp })));
            }
            Tok::Ident(s) if (*s == k.assert || *s == k.echo) && self.peek_at(1) == &Tok::LParen => {
                let is_assert = *s == k.assert;
                let sp = self.span();
                self.bump();
                let args = self.args()?;
                let rest = if matches!(self.peek(), Tok::Semi | Tok::RParen | Tok::Comma | Tok::RBracket | Tok::Colon | Tok::Eof) { None } else { Some(Box::new(self.expr()?)) };
                return Ok(if is_assert { Expr::Assert(args, rest, sp) } else { Expr::Echo(args, rest, sp) });
            }
            _ => {}
        }
        let cond = self.binary(0)?;
        if self.peek() == &Tok::Question {
            let sp = self.span();
            self.bump();
            let a = self.expr()?;
            self.expect(Tok::Colon, "`:` of the `? :` expression")?;
            let b = self.expr()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(a), Box::new(b), sp));
        }
        Ok(cond)
    }

    fn binop(&self) -> Option<(BinOp, u8)> {
        Some(match self.peek() {
            Tok::Or => (BinOp::Or, 1),
            Tok::And => (BinOp::And, 2),
            Tok::Eq => (BinOp::Eq, 3),
            Tok::Ne => (BinOp::Ne, 3),
            Tok::Lt => (BinOp::Lt, 4),
            Tok::Le => (BinOp::Le, 4),
            Tok::Gt => (BinOp::Gt, 4),
            Tok::Ge => (BinOp::Ge, 4),
            Tok::Plus => (BinOp::Add, 5),
            Tok::Minus => (BinOp::Sub, 5),
            Tok::Star => (BinOp::Mul, 6),
            Tok::Slash => (BinOp::Div, 6),
            Tok::Percent => (BinOp::Mod, 6),
            _ => return None,
        })
    }

    fn binary(&mut self, min: u8) -> Result<Expr> {
        let mut lhs = self.unary()?;
        while let Some((op, prec)) = self.binop() {
            if prec < min {
                break;
            }
            let sp = self.span();
            self.bump();
            let rhs = self.binary(prec + 1)?;
            lhs = fold(op, lhs, rhs, sp);
        }
        if self.peek() == &Tok::Assign && min == 0 {
            return Err(Diagnostic::new(ErrorKind::Syntax, self.span(), "`=` assigns; to compare, write `==`"));
        }
        Ok(lhs)
    }

    fn nest(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(Diagnostic::new(ErrorKind::Syntax, self.span(), format!("this is nested more than {MAX_NESTING} levels deep; split it into named variables or modules")));
        }
        Ok(())
    }

    fn unary(&mut self) -> Result<Expr> {
        self.nest()?;
        let r = self.unary_inner();
        self.depth -= 1;
        r
    }

    fn unary_inner(&mut self) -> Result<Expr> {
        let sp = self.span();
        match self.peek() {
            Tok::Minus => {
                self.bump();
                let e = self.unary()?;
                Ok(match e {
                    Expr::Num(n) => Expr::Num(-n),
                    e => Expr::Unary(UnOp::Neg, Box::new(e), sp),
                })
            }
            Tok::Plus => {
                self.bump();
                let e = self.unary()?;
                Ok(Expr::Unary(UnOp::Pos, Box::new(e), sp))
            }
            Tok::Bang => {
                self.bump();
                let e = self.unary()?;
                Ok(Expr::Unary(UnOp::Not, Box::new(e), sp))
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<Expr> {
        let base = self.postfix()?;
        if self.peek() == &Tok::Caret {
            let sp = self.span();
            self.bump();
            let exp = self.unary()?; // right associative, allows 2^-1
            return Ok(Expr::Binary(BinOp::Pow, Box::new(base), Box::new(exp), sp));
        }
        Ok(base)
    }

    fn postfix(&mut self) -> Result<Expr> {
        let mut e = self.primary()?;
        loop {
            let sp = self.span();
            match self.peek() {
                Tok::LBracket => {
                    self.bump();
                    let i = self.expr()?;
                    self.expect(Tok::RBracket, "`]`")?;
                    e = Expr::Index(Box::new(e), Box::new(i), sp);
                }
                Tok::Dot => {
                    self.bump();
                    let (name, nsp) = self.ident("a field name after `.`")?;
                    e = Expr::Field(Box::new(e), name, nsp);
                }
                Tok::LParen => {
                    let args = self.args()?;
                    e = match e {
                        Expr::Var(name, vsp) => Expr::Call(name, args, vsp),
                        other => Expr::CallExpr(Box::new(other), args, sp),
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<Expr> {
        let k = kws();
        let sp = self.span();
        match self.peek().clone() {
            Tok::Num(n) => {
                self.bump();
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                self.bump();
                Ok(Expr::Str(s))
            }
            Tok::Ident(s) => {
                if s == k.true_ {
                    self.bump();
                    return Ok(Expr::Bool(true));
                }
                if s == k.false_ {
                    self.bump();
                    return Ok(Expr::Bool(false));
                }
                if s == k.undef {
                    self.bump();
                    return Ok(Expr::Undef);
                }
                if is_reserved(s) && !(s == k.let_ || s == k.function) {
                    return Err(self.unexpected("a value"));
                }
                if (s == k.let_ || s == k.function) && self.peek_at(1) == &Tok::LParen {
                    return self.expr();
                }
                self.bump();
                if s.is_special() {
                    return Ok(Expr::Special(s, sp));
                }
                Ok(Expr::Var(s, sp))
            }
            Tok::LParen => {
                self.bump();
                let e = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                Ok(e)
            }
            Tok::LBracket => {
                self.bump();
                self.list(sp)
            }
            _ => Err(self.unexpected("a value")),
        }
    }

    fn list(&mut self, sp: Span) -> Result<Expr> {
        let mut items = Vec::new();
        if self.eat(&Tok::RBracket) {
            return Ok(Expr::List(items, sp));
        }
        let first = self.list_elem()?;
        if self.peek() == &Tok::Colon && !is_lc(&first) {
            self.bump();
            let second = self.expr()?;
            let r = if self.eat(&Tok::Colon) {
                let third = self.expr()?;
                Expr::Range(Box::new(first), Some(Box::new(second)), Box::new(third), sp)
            } else {
                Expr::Range(Box::new(first), None, Box::new(second), sp)
            };
            self.expect(Tok::RBracket, "`]` to close the range")?;
            return Ok(r);
        }
        items.push(first);
        while self.eat(&Tok::Comma) {
            if self.peek() == &Tok::RBracket {
                break;
            }
            items.push(self.list_elem()?);
        }
        if self.peek() != &Tok::RBracket {
            return Err(self.unexpected("`,` or `]`"));
        }
        self.bump();
        Ok(Expr::List(items, sp))
    }

    fn list_elem(&mut self) -> Result<Expr> {
        let k = kws();
        let sp = self.span();
        match self.peek() {
            Tok::Ident(s) if *s == k.for_ => {
                self.bump();
                let b = self.bindings("`(` after `for`")?;
                if b.is_empty() {
                    return Err(Diagnostic::new(ErrorKind::Syntax, sp, "`for` needs a variable, as in `for (i = [0:3])`"));
                }
                let body = self.list_elem()?;
                Ok(Expr::LcFor(b, Box::new(body), sp))
            }
            Tok::Ident(s) if *s == k.if_ => {
                self.bump();
                self.expect(Tok::LParen, "`(` after `if`")?;
                let c = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                let a = self.list_elem()?;
                let b = if self.is_kw(k.else_) {
                    self.bump();
                    Some(Box::new(self.list_elem()?))
                } else {
                    None
                };
                Ok(Expr::LcIf(Box::new(c), Box::new(a), b, sp))
            }
            Tok::Ident(s) if *s == k.each => {
                self.bump();
                let e = self.list_elem()?;
                Ok(Expr::LcEach(Box::new(e), sp))
            }
            Tok::Ident(s) if *s == k.let_ && self.peek_at(1) == &Tok::LParen => {
                self.bump();
                let b = self.bindings("`(`")?;
                let e = self.list_elem()?;
                let m = mergeable_lets(&b);
                Ok(Expr::LcLet(b, Box::new(e), sp, m))
            }
            Tok::LParen => {
                // Parenthesised comprehension element: `(for ...)`, `(if ...)`.
                if matches!(self.peek_at(1), Tok::Ident(s) if *s == k.for_ || *s == k.if_ || *s == k.each) {
                    self.bump();
                    let e = self.list_elem()?;
                    self.expect(Tok::RParen, "`)`")?;
                    Ok(e)
                } else {
                    self.expr()
                }
            }
            _ => self.expr(),
        }
    }
}

fn is_lc(e: &Expr) -> bool {
    matches!(e, Expr::LcFor(..) | Expr::LcIf(..) | Expr::LcEach(..) | Expr::LcLet(..))
}

/// Constant folding of number arithmetic, which keeps literal tables cheap.
fn fold(op: BinOp, a: Expr, b: Expr, sp: Span) -> Expr {
    if let (Expr::Num(x), Expr::Num(y)) = (&a, &b) {
        let v = match op {
            BinOp::Add => Some(x + y),
            BinOp::Sub => Some(x - y),
            BinOp::Mul => Some(x * y),
            BinOp::Div if *y != 0.0 => Some(x / y),
            _ => None,
        };
        if let Some(v) = v {
            return Expr::Num(v);
        }
    }
    Expr::Binary(op, Box::new(a), Box::new(b), sp)
}

/// Build a scope from statements: slot names, duplicate checks, hoisted definitions.
fn make_block(stmts: Vec<Stmt>, defs: Vec<DefItem>, params: &[Sym]) -> Result<Block> {
    let mut names: Vec<Sym> = Vec::new();
    let mut first: SymMap<Span> = SymMap::default();
    let mut has_special = false;
    for s in &stmts {
        if let Stmt::Assign(name, _, sp, special) = s {
            if *special {
                has_special = true;
                continue;
            }
            if params.contains(name) {
                return Err(Diagnostic::new(
                    ErrorKind::Assignment,
                    *sp,
                    format!("`{name}` is already a parameter or loop variable here and cannot be assigned again; use another name"),
                ));
            }
            if let Some(prev) = first.get(name) {
                return Err(Diagnostic::new(ErrorKind::Assignment, *sp, format!("`{name}` is already assigned in this scope; a name is assigned once"))
                    .note(*prev, "first assigned here"));
            }
            first.insert(*name, *sp);
            names.push(*name);
        }
    }
    let mut d = Defs::default();
    let any = !defs.is_empty();
    for item in defs {
        match item {
            DefItem::Func(f) => {
                let name = f.name.unwrap();
                if let Some(prev) = d.funcs.get(&name) {
                    return Err(Diagnostic::new(ErrorKind::Assignment, f.span, format!("`{name}` is already defined as a function or component in this scope"))
                        .note(prev.span, "first defined here"));
                }
                d.funcs.insert(name, f);
            }
            DefItem::Module(m) => {
                if let Some(prev) = d.modules.get(&m.name) {
                    return Err(Diagnostic::new(ErrorKind::Assignment, m.span, format!("module `{}` is already defined in this scope", m.name))
                        .note(prev.span, "first defined here"));
                }
                d.modules.insert(m.name, m);
            }
        }
    }
    let has_use = stmts.iter().any(|s| matches!(s, Stmt::Use(..)));
    let transparent = names.is_empty() && !any && !has_use && !has_special;
    Ok(Block { stmts, names: NameTable::new(names), defs: if any { Some(Arc::new(d)) } else { None }, transparent, has_special, has_use })
}
