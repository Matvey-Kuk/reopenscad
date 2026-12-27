//! Hand-written lexer. Every token carries line and column.

use crate::diag::{Diagnostic, ErrorKind, Result, Span};
use crate::sym::Sym;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(Arc<str>),
    Ident(Sym),
    /// `<path>` after `include` or `use`.
    Path(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semi,
    Colon,
    Dot,
    Assign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    And,
    Or,
    Question,
    Hash,
    Eof,
}

impl Tok {
    pub fn describe(&self) -> String {
        match self {
            Tok::Num(n) => format!("number {}", crate::value::fmt_num(*n)),
            Tok::Str(_) => "a string".into(),
            Tok::Ident(s) => format!("`{}`", s.as_str()),
            Tok::Path(p) => format!("<{p}>"),
            Tok::Eof => "the end of the file".into(),
            t => format!("`{}`", t.text()),
        }
    }
    fn text(&self) -> &'static str {
        match self {
            Tok::LParen => "(",
            Tok::RParen => ")",
            Tok::LBracket => "[",
            Tok::RBracket => "]",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::Comma => ",",
            Tok::Semi => ";",
            Tok::Colon => ":",
            Tok::Dot => ".",
            Tok::Assign => "=",
            Tok::Eq => "==",
            Tok::Ne => "!=",
            Tok::Lt => "<",
            Tok::Le => "<=",
            Tok::Gt => ">",
            Tok::Ge => ">=",
            Tok::Plus => "+",
            Tok::Minus => "-",
            Tok::Star => "*",
            Tok::Slash => "/",
            Tok::Percent => "%",
            Tok::Caret => "^",
            Tok::Bang => "!",
            Tok::And => "&&",
            Tok::Or => "||",
            Tok::Question => "?",
            Tok::Hash => "#",
            _ => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
    /// Byte range in the source, for recovering the text of an expression.
    pub start: u32,
    pub end: u32,
}

pub fn lex(src: &str, file: u32) -> Result<Vec<Token>> {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(src.len() / 3 + 8);
    let mut i = 0usize;
    let mut line = 1u32;
    let mut line_start = 0usize;
    let mut want_path = false;
    macro_rules! span {
        ($at:expr, $len:expr) => {
            Span { file, line, col: col_of(src, line_start, $at), len: $len as u32 }
        };
    }
    while i < b.len() {
        let c = b[i];
        match c {
            b'\n' => {
                i += 1;
                line += 1;
                line_start = i;
            }
            b' ' | b'\t' | b'\r' => i += 1,
            0xEF if b[i..].starts_with(&[0xEF, 0xBB, 0xBF]) => i += 3,
            b'/' if i + 1 < b.len() && b[i + 1] == b'/' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < b.len() && b[i + 1] == b'*' => {
                let sp = span!(i, 2);
                i += 2;
                loop {
                    if i + 1 >= b.len() {
                        return Err(Diagnostic::new(ErrorKind::Syntax, sp, "this comment is never closed with `*/`"));
                    }
                    if b[i] == b'*' && b[i + 1] == b'/' {
                        i += 2;
                        break;
                    }
                    if b[i] == b'\n' {
                        line += 1;
                        line_start = i + 1;
                    }
                    i += 1;
                }
            }
            b'<' if want_path => {
                let start = i;
                let mut j = i + 1;
                while j < b.len() && b[j] != b'>' && b[j] != b'\n' {
                    j += 1;
                }
                if j >= b.len() || b[j] != b'>' {
                    return Err(Diagnostic::new(ErrorKind::Syntax, span!(i, 1), "expected `<file>` closed with `>`"));
                }
                let p = src[i + 1..j].trim().to_string();
                out.push(Token { tok: Tok::Path(p), span: span!(start, j + 1 - start), start: start as u32, end: (j + 1) as u32 });
                i = j + 1;
                want_path = false;
            }
            b'0'..=b'9' | b'.' if c != b'.' || (i + 1 < b.len() && b[i + 1].is_ascii_digit()) => {
                let start = i;
                let v;
                if c == b'0' && i + 1 < b.len() && (b[i + 1] == b'x' || b[i + 1] == b'X') {
                    i += 2;
                    let hs = i;
                    while i < b.len() && b[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                    v = u64::from_str_radix(&src[hs..i], 16)
                        .map_err(|_| Diagnostic::new(ErrorKind::Syntax, span!(start, i - start), "bad hexadecimal number"))?
                        as f64;
                } else {
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i < b.len() && b[i] == b'.' && i + 1 < b.len() && b[i + 1].is_ascii_digit() {
                        i += 1;
                        while i < b.len() && b[i].is_ascii_digit() {
                            i += 1;
                        }
                    } else if i < b.len() && b[i] == b'.' && !(i + 1 < b.len() && (b[i + 1].is_ascii_alphabetic() || b[i + 1] == b'_')) {
                        i += 1; // "1."
                    }
                    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                        let mut j = i + 1;
                        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                            j += 1;
                        }
                        if j < b.len() && b[j].is_ascii_digit() {
                            while j < b.len() && b[j].is_ascii_digit() {
                                j += 1;
                            }
                            i = j;
                        }
                    }
                    v = src[start..i]
                        .parse::<f64>()
                        .map_err(|_| Diagnostic::new(ErrorKind::Syntax, span!(start, i - start), format!("bad number `{}`", &src[start..i])))?;
                }
                if i < b.len() && (b[i].is_ascii_alphabetic() || b[i] == b'_') {
                    return Err(Diagnostic::new(
                        ErrorKind::Syntax,
                        span!(start, i + 1 - start),
                        format!("a name cannot start with a digit: `{}...`", &src[start..=i]),
                    ));
                }
                out.push(Token { tok: Tok::Num(v), span: span!(start, i - start), start: start as u32, end: i as u32 });
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                let start = i;
                i += 1;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                let word = &src[start..i];
                if word == "$" {
                    return Err(Diagnostic::new(ErrorKind::Syntax, span!(start, 1), "`$` must be followed by a name, as in `$fn`"));
                }
                // `include`/`use` are followed by a <path>; but only at statement level, not `use = 1`.
                want_path = (word == "include" || word == "use")
                    && matches!(out.last().map(|t: &Token| &t.tok), None | Some(Tok::Semi) | Some(Tok::RBrace) | Some(Tok::LBrace) | Some(Tok::Path(_)) | Some(Tok::RParen));
                out.push(Token { tok: Tok::Ident(Sym::new(word)), span: span!(start, i - start), start: start as u32, end: i as u32 });
                continue;
            }
            b'"' => {
                let start = i;
                let sp = span!(i, 1);
                i += 1;
                let mut s = String::new();
                loop {
                    if i >= b.len() {
                        return Err(Diagnostic::new(ErrorKind::Syntax, sp, "this string is never closed with `\"`"));
                    }
                    match b[i] {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' => {
                            i += 1;
                            if i >= b.len() {
                                return Err(Diagnostic::new(ErrorKind::Syntax, sp, "this string is never closed with `\"`"));
                            }
                            let e = b[i];
                            i += 1;
                            let hex = |n: usize, i: &mut usize| -> Result<char> {
                                let h = src.get(*i..*i + n).unwrap_or("");
                                let v = u32::from_str_radix(h, 16).ok().and_then(char::from_u32);
                                *i += n;
                                v.ok_or_else(|| Diagnostic::new(ErrorKind::Syntax, sp, "bad escape in string: expected hexadecimal digits"))
                            };
                            match e {
                                b'n' => s.push('\n'),
                                b't' => s.push('\t'),
                                b'r' => s.push('\r'),
                                b'"' => s.push('"'),
                                b'\\' => s.push('\\'),
                                b'x' => s.push(hex(2, &mut i)?),
                                b'u' => s.push(hex(4, &mut i)?),
                                b'U' => s.push(hex(6, &mut i)?),
                                _ => {
                                    return Err(Diagnostic::new(
                                        ErrorKind::Syntax,
                                        span!(i - 2, 2),
                                        format!("unknown escape `\\{}` in string; use `\\\\` for a backslash", e as char),
                                    ))
                                }
                            }
                        }
                        b'\n' => {
                            s.push('\n');
                            i += 1;
                            line += 1;
                            line_start = i;
                        }
                        _ => {
                            let ch_len = utf8_len(b[i]);
                            s.push_str(&src[i..i + ch_len]);
                            i += ch_len;
                        }
                    }
                }
                // a string on one line is underlined whole
                let text = &src[start..i];
                let sp = if text.contains('\n') { sp } else { Span { len: text.chars().count() as u32, ..sp } };
                out.push(Token { tok: Tok::Str(Arc::from(s)), span: sp, start: start as u32, end: i as u32 });
            }
            _ => {
                let two = if i + 1 < b.len() { b[i + 1] } else { 0 };
                let (tok, n) = match (c, two) {
                    (b'=', b'=') => (Tok::Eq, 2),
                    (b'!', b'=') => (Tok::Ne, 2),
                    (b'<', b'=') => (Tok::Le, 2),
                    (b'>', b'=') => (Tok::Ge, 2),
                    (b'&', b'&') => (Tok::And, 2),
                    (b'|', b'|') => (Tok::Or, 2),
                    (b'(', _) => (Tok::LParen, 1),
                    (b')', _) => (Tok::RParen, 1),
                    (b'[', _) => (Tok::LBracket, 1),
                    (b']', _) => (Tok::RBracket, 1),
                    (b'{', _) => (Tok::LBrace, 1),
                    (b'}', _) => (Tok::RBrace, 1),
                    (b',', _) => (Tok::Comma, 1),
                    (b';', _) => (Tok::Semi, 1),
                    (b':', _) => (Tok::Colon, 1),
                    (b'.', _) => (Tok::Dot, 1),
                    (b'=', _) => (Tok::Assign, 1),
                    (b'<', _) => (Tok::Lt, 1),
                    (b'>', _) => (Tok::Gt, 1),
                    (b'+', _) => (Tok::Plus, 1),
                    (b'-', _) => (Tok::Minus, 1),
                    (b'*', _) => (Tok::Star, 1),
                    (b'/', _) => (Tok::Slash, 1),
                    (b'%', _) => (Tok::Percent, 1),
                    (b'^', _) => (Tok::Caret, 1),
                    (b'!', _) => (Tok::Bang, 1),
                    (b'?', _) => (Tok::Question, 1),
                    (b'#', _) => (Tok::Hash, 1),
                    _ => {
                        let ch = src[i..].chars().next().unwrap();
                        return Err(Diagnostic::new(ErrorKind::Syntax, span!(i, 1), format!("unexpected character `{ch}`")));
                    }
                };
                out.push(Token { tok, span: span!(i, n), start: i as u32, end: (i + n) as u32 });
                i += n;
            }
        }
        if !matches!(out.last().map(|t| &t.tok), Some(Tok::Ident(_))) {
            // want_path survives only directly after the keyword
        }
        if let Some(t) = out.last() {
            if !matches!(t.tok, Tok::Ident(_)) {
                want_path = false;
            }
        }
    }
    out.push(Token { tok: Tok::Eof, span: Span { file, line, col: col_of(src, line_start, b.len()), len: 0 }, start: b.len() as u32, end: b.len() as u32 });
    Ok(out)
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

fn col_of(src: &str, line_start: usize, at: usize) -> u32 {
    let s = &src.as_bytes()[line_start..at.min(src.len())];
    // count characters, not bytes
    (s.iter().filter(|&&c| (c & 0xC0) != 0x80).count() + 1) as u32
}
