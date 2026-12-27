#![allow(dead_code)]
use reopenscad_lang::*;

pub fn ev(src: &str) -> Scene {
    match evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions::default()) {
        Ok(s) => s,
        Err(f) => panic!("unexpected error:\n{}", f.render_with_source()),
    }
}

pub fn fails(src: &str) -> Failure {
    match evaluate_source("t.reopenscad", src, &NoHost, &EvalOptions::default()) {
        Ok(_) => panic!("expected an error for:\n{src}"),
        Err(f) => f,
    }
}

/// The error for `src` must be of `kind`, on `line`, and mention every `needles` text.
pub fn expect_err(src: &str, kind: ErrorKind, line: u32, needles: &[&str]) -> Failure {
    let f = fails(src);
    let shown = f.render();
    assert_eq!(f.diagnostic.kind, kind, "{shown}");
    assert_eq!(f.diagnostic.span.line, line, "{shown}");
    for n in needles {
        assert!(shown.contains(n), "message should contain `{n}`:\n{shown}");
    }
    f
}

/// Value of an expression.
pub fn val(expr: &str) -> Value {
    let s = ev(&format!("result__ = {expr};"));
    s.global("result__").unwrap()
}

pub fn num(expr: &str) -> f64 {
    match val(expr) {
        Value::Num(n) => n,
        v => panic!("{expr} gave {}", v.describe()),
    }
}

pub fn text(expr: &str) -> String {
    val(expr).repr()
}

pub fn echoes(src: &str) -> Vec<String> {
    ev(src).echoes.into_iter().map(|e| e.text).collect()
}

pub fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
}

/// The single node of a file that has one top-level shape.
pub fn node(src: &str) -> Node {
    let s = ev(src);
    assert_eq!(s.parts.len(), 1, "expected one part");
    s.parts[0].node.clone()
}
