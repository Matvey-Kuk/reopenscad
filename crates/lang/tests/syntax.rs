//! Lexer and parser on their own: tokens, spans, and the shape of the tree.

use reopenscad_lang::ast::{BinOp, Expr, Stmt};
use reopenscad_lang::lexer::{lex, Tok};
use reopenscad_lang::parser::ParseSession;
use reopenscad_lang::*;

fn toks(src: &str) -> Vec<Tok> {
    lex(src, 1).unwrap().into_iter().map(|t| t.tok).collect()
}

fn lex_err(src: &str) -> Diagnostic {
    *lex(src, 1).unwrap_err()
}

#[test]
fn tokens() {
    use Tok::*;
    let t = toks("a = b <= 3 && !c || d != e == f >= 1 ? x : y;");
    let kinds: Vec<String> = t.iter().map(|t| t.describe()).collect();
    assert_eq!(
        kinds.join(" "),
        "`a` `=` `b` `<=` number 3 `&&` `!` `c` `||` `d` `!=` `e` `==` `f` `>=` number 1 `?` `x` `:` `y` `;` the end of the file"
    );
    assert_eq!(toks("( ) [ ] { } , . + - * / % ^ # < >")[..17], [LParen, RParen, LBracket, RBracket, LBrace, RBrace, Comma, Dot, Plus, Minus, Star, Slash, Percent, Caret, Hash, Lt, Gt]);
    assert_eq!(*toks("").last().unwrap(), Eof);
}

#[test]
fn numbers() {
    let nums = |src: &str| -> Vec<f64> {
        toks(src)
            .into_iter()
            .filter_map(|t| match t {
                Tok::Num(n) => Some(n),
                _ => None,
            })
            .collect()
    };
    assert_eq!(nums("0 7 3.25 .5 5. 1e3 1.5E-2 2e+1 0x1F 0xff"), vec![0.0, 7.0, 3.25, 0.5, 5.0, 1000.0, 0.015, 20.0, 31.0, 255.0]);
    // a range is numbers and colons, not a malformed number
    assert_eq!(toks("[0:0.5:2]").len(), 8);
    // a digit run glued to a name is a mistake, not two tokens
    let e = lex_err("x = 2mm;");
    assert_eq!(e.kind, ErrorKind::Syntax);
    assert_eq!((e.span.line, e.span.col), (1, 5));
    assert!(e.message.contains("cannot start with a digit"), "{}", e.message);
    assert_eq!(lex_err("x = 0x;").kind, ErrorKind::Syntax);
    assert_eq!(lex_err("x = 1e;").kind, ErrorKind::Syntax);
}

#[test]
fn strings_and_comments() {
    let strs = |src: &str| -> Vec<String> {
        toks(src)
            .into_iter()
            .filter_map(|t| match t {
                Tok::Str(s) => Some(s.to_string()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(strs(r#""" "a b" "q\"q" "t\tn\nr\\" "\x41\u00e9\U01F600""#), vec!["", "a b", "q\"q", "t\tn\nr\\", "Aé😀"]);
    assert_eq!(strs("\"// not a comment\" // a comment \"x\"\n/* \"y\"\n */ \"z\""), vec!["// not a comment", "z"]);
    assert_eq!(toks("a /* b */ c // d\n/* multi\nline */ e").len(), 4);
    let e = lex_err("x = \"abc\n;");
    assert!(e.message.contains("string is never closed"), "{}", e.message);
    assert_eq!((e.span.line, e.span.col), (1, 5));
    let e = lex_err("a;\n  /* open");
    assert!(e.message.contains("comment is never closed"));
    assert_eq!((e.span.line, e.span.col), (2, 3));
    let e = lex_err(r#"x = "a\qb";"#);
    assert!(e.message.contains("\\q"), "{}", e.message);
    assert_eq!(e.span.col, 7);
}

#[test]
fn spans_count_lines_and_characters() {
    let t = lex("ab = 12;\n\n  \"héé\" + cd", 3).unwrap();
    let at = |i: usize| (t[i].span.file, t[i].span.line, t[i].span.col, t[i].span.len);
    assert_eq!(at(0), (3, 1, 1, 2)); // ab
    assert_eq!(at(1), (3, 1, 4, 1)); // =
    assert_eq!(at(2), (3, 1, 6, 2)); // 12
    assert_eq!(at(4), (3, 3, 3, 5)); // the string: columns and length count characters, not bytes
    assert_eq!(at(5), (3, 3, 9, 1)); // +
    assert_eq!(at(6), (3, 3, 11, 2)); // cd
    // byte offsets point into the source
    let src = "ab = 12;\n\n  \"héé\" + cd";
    assert_eq!(&src[t[4].start as usize..t[4].end as usize], "\"héé\"");
    // tabs are one column; CRLF is one line break
    let t = lex("\tx;\r\ny;", 1).unwrap();
    assert_eq!((t[0].span.line, t[0].span.col), (1, 2));
    assert_eq!((t[2].span.line, t[2].span.col), (2, 1));
}

#[test]
fn include_paths_are_one_token() {
    assert!(matches!(&toks("include <lib/dims.reopenscad>\nuse <std>")[..], [Tok::Ident(_), Tok::Path(a), Tok::Ident(_), Tok::Path(b), Tok::Eof] if a == "lib/dims.reopenscad" && b == "std"));
    // elsewhere `<` and `>` are comparisons
    assert!(matches!(&toks("a <b> c")[..], [Tok::Ident(_), Tok::Lt, Tok::Ident(_), Tok::Gt, Tok::Ident(_), Tok::Eof]));
    assert!(lex_err("include <never closed\nx = 1;").message.contains("`>`"));
}

fn expr(src: &str) -> Expr {
    let loader = MemLoader::new();
    let mut s = ParseSession::new(&loader);
    match s.parse_expr("expr", src) {
        Ok(e) => e,
        Err(d) => panic!("{}", d.message),
    }
}

/// The tree written with every binary operation in brackets.
fn shape(e: &Expr) -> String {
    match e {
        Expr::Num(n) => fmt_num(*n),
        Expr::Bool(b) => b.to_string(),
        Expr::Undef => "undef".into(),
        Expr::Str(s) => format!("{s:?}"),
        Expr::Var(n, _) => n.as_str().to_string(),
        Expr::Special(n, _) => n.as_str().to_string(),
        Expr::Binary(op, a, b, _) => format!("({} {} {})", shape(a), op.text(), shape(b)),
        Expr::Unary(op, a, _) => format!("({}{})", if format!("{op:?}").contains("Neg") { "-" } else { "!" }, shape(a)),
        Expr::Ternary(c, a, b, _) => format!("({} ? {} : {})", shape(c), shape(a), shape(b)),
        Expr::Index(a, i, _) => format!("{}[{}]", shape(a), shape(i)),
        Expr::Field(a, f, _) => format!("{}.{}", shape(a), f.as_str()),
        Expr::Call(n, args, _) => format!("{}({})", n.as_str(), args.iter().map(|a| shape(&a.value)).collect::<Vec<_>>().join(", ")),
        Expr::List(items, _) => format!("[{}]", items.iter().map(shape).collect::<Vec<_>>().join(", ")),
        Expr::Range(a, s, b, _) => match s {
            Some(s) => format!("[{} : {} : {}]", shape(a), shape(s), shape(b)),
            None => format!("[{} : {}]", shape(a), shape(b)),
        },
        other => format!("<{}>", format!("{other:?}").split('(').next().unwrap()),
    }
}

#[test]
fn precedence_and_associativity() {
    let s = |src: &str| shape(&expr(src));
    assert_eq!(s("a + b * c"), "(a + (b * c))");
    assert_eq!(s("a * b + c"), "((a * b) + c)");
    assert_eq!(s("a - b - c"), "((a - b) - c)");
    assert_eq!(s("a / b * c % d"), "(((a / b) * c) % d)");
    assert_eq!(s("a ^ b ^ c"), "(a ^ (b ^ c))");
    assert_eq!(s("-a ^ b"), "(-(a ^ b))");
    assert_eq!(s("a ^ -b"), "(a ^ (-b))");
    assert_eq!(s("-a * b"), "((-a) * b)");
    assert_eq!(s("!a && b"), "((!a) && b)");
    assert_eq!(s("a || b && c"), "(a || (b && c))");
    assert_eq!(s("a < b == c > d"), "((a < b) == (c > d))");
    assert_eq!(s("a + b < c * d"), "((a + b) < (c * d))");
    assert_eq!(s("a == b && c != d"), "((a == b) && (c != d))");
    assert_eq!(s("a ? b : c ? d : e"), "(a ? b : (c ? d : e))");
    assert_eq!(s("a || b ? c + 1 : d"), "((a || b) ? (c + 1) : d)");
    assert_eq!(s("(a + b) * c"), "((a + b) * c)");
    assert_eq!(s("f(x)[1].y + g.h(2)[0]"), "(f(x)[1].y + <CallExpr>[0])");
    assert_eq!(s("a[i][j].x"), "a[i][j].x");
    assert_eq!(s("[a : b + 1]"), "[a : (b + 1)]");
    assert_eq!(s("[0 : 2 : n - 1]"), "[0 : 2 : (n - 1)]");
    assert_eq!(s("[a, [b, c], -d]"), "[a, [b, c], (-d)]");
    assert_eq!(s("$fn > 0 ? $fn : 12"), "(($fn > 0) ? $fn : 12)");
}

#[test]
fn constants_are_folded() {
    assert!(matches!(expr("2 * 3 + 1"), Expr::Num(n) if n == 7.0));
    assert!(matches!(expr("-(4)"), Expr::Num(n) if n == -4.0));
    // not folded when it would hide an error
    assert!(matches!(expr("1 / 0"), Expr::Binary(BinOp::Div, ..)));
    assert!(matches!(expr("x * 1"), Expr::Binary(BinOp::Mul, ..)));
}

#[test]
fn expression_spans() {
    let e = expr("alpha +  beta * 2");
    let Expr::Binary(_, a, b, sp) = &e else { panic!() };
    assert_eq!((sp.line, sp.col), (1, 7), "a binary operation points at its operator");
    assert_eq!((a.span().col, a.span().len), (1, 5));
    assert_eq!(b.span().col, 15);
    let e = expr("list[idx]");
    assert_eq!(e.span().col, 5, "an index points at its bracket");
    let e = expr("foo(1,\n  bar(2))");
    let Expr::Call(_, args, sp) = &e else { panic!() };
    assert_eq!((sp.line, sp.col, sp.len), (1, 1, 3));
    assert_eq!((args[1].span.line, args[1].span.col), (2, 3));
}

fn file(src: &str) -> reopenscad_lang::ast::Block {
    let loader = MemLoader::new();
    let mut s = ParseSession::new(&loader);
    match s.parse_file("t.reopenscad", src) {
        Ok(b) => b,
        Err(d) => panic!("{}", d.message),
    }
}

fn parse_err(src: &str) -> Diagnostic {
    let loader = MemLoader::new();
    let mut s = ParseSession::new(&loader);
    *s.parse_file("t.reopenscad", src).unwrap_err()
}

#[test]
fn statements() {
    let b = file("w = 2;\nmodule m(a, b = 1) cube(a);\nfunction f(x) = x;\ncomponent c(k) { v = k; }\nif (w > 1) m(1); else { m(2); }\nfor (i = [0:2]) translate([i, 0, 0]) m(i);\nlet (q = 3) m(q);\n#m(4) { cube(1); }\n;");
    let kinds: Vec<&str> = b
        .stmts
        .iter()
        .map(|s| match s {
            Stmt::Assign(..) => "assign",
            Stmt::Call(..) => "call",
            Stmt::If(..) => "if",
            Stmt::For(..) => "for",
            Stmt::Let(..) => "let",
            Stmt::Block(..) => "block",
            Stmt::Def => "def",
            Stmt::Use(..) => "use",
        })
        .collect();
    assert_eq!(kinds.iter().filter(|k| **k == "assign").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "if").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "for").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "let").count(), 1);
    assert_eq!(kinds.iter().filter(|k| **k == "call").count(), 1);
    // the top-level names are known statically
    assert_eq!(b.names.iter().map(|n| n.as_str()).collect::<Vec<_>>(), vec!["w"]);
    // a module call records where it is, its modifiers and the text of its arguments
    let call = b
        .stmts
        .iter()
        .find_map(|s| match s {
            Stmt::Call(c) => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!((call.span.line, call.span.col), (8, 2));
    assert!(call.modifiers.highlight);
    assert_eq!(call.arg_text, vec!["4"]);
    assert_eq!(call.children.stmts.len(), 1);
    assert!(call.src > 0, "every module call has a source id");
}

#[test]
fn parser_errors_point_at_the_problem() {
    let at = |src: &str| {
        let e = parse_err(src);
        assert_eq!(e.kind, ErrorKind::Syntax, "{}", e.message);
        (e.span.line, e.span.col, e.message)
    };
    let (l, c, m) = at("a = 1;\nb = 2\nc = 3;");
    assert_eq!((l, c), (2, 6));
    assert!(m.contains("expected `;`"), "{m}");
    let (l, c, m) = at("cube([1, 2, 3);");
    assert_eq!((l, c), (1, 14));
    assert!(m.contains("`]`"), "{m}");
    let (l, _, m) = at("module m( { }");
    assert_eq!(l, 1);
    assert!(m.contains("parameter"), "{m}");
    let (l, c, m) = at("x = ;");
    assert_eq!((l, c), (1, 5));
    assert!(m.contains("expected a value"), "{m}");
    let (_, _, m) = at("function f(x) x;");
    assert!(m.contains("`=`"), "{m}");
    let (_, _, m) = at("for (i [0:3]) cube(1);");
    assert!(m.contains("`=`"), "{m}");
    let (l, _, m) = at("translate([1, 0, 0])\n");
    assert_eq!(l, 1, "{m}");
    let (_, _, m) = at("x = a ? b;");
    assert!(m.contains("`:`"), "{m}");
    let (_, _, m) = at("module 3d() cube(1);");
    assert!(m.contains("digit") || m.contains("name"), "{m}");
    let (_, _, m) = at("cube(1); }");
    assert!(m.contains("no matching `{`"), "{m}");
    let (_, _, m) = at("x = [for (i = [0:2]) ];");
    assert!(m.contains("expected a value"), "{m}");
    let (_, _, m) = at("include lib.reopenscad;");
    assert!(m.contains("<"), "{m}");
    // deep nesting is an error, not a crash
    let deep = format!("x = {}1{};", "(".repeat(5000), ")".repeat(5000));
    let e = parse_err(&deep);
    assert!(e.message.contains("nested"), "{}", e.message);
}
