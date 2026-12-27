//! Errors and diagnostics as data.

use std::fmt;
use std::sync::Arc;

/// A position in a source file. `file` indexes [`Files`]; 0 is "unknown".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: u32,
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

impl Span {
    pub const NONE: Span = Span { file: 0, line: 0, col: 0, len: 0 };
    pub fn is_known(&self) -> bool {
        self.line != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The text is not valid syntax.
    Syntax,
    /// A variable, function, module, field or argument name that does not exist.
    UnknownName,
    /// Wrong number of arguments, missing or duplicated argument.
    Arguments,
    /// A value of the wrong type or outside its allowed range.
    Type,
    /// A list index or child index outside the list.
    Index,
    /// A name assigned twice in one scope, or used before it is assigned.
    Assignment,
    /// `assert` failed.
    Assert,
    /// A rule about parts, joints, states, splits or checks was broken.
    Scene,
    /// A file could not be read.
    Io,
    /// Recursion too deep.
    Recursion,
    /// A value that is unknown (failed fit, missing scan) was used where a real one is needed.
    Unknown,
    /// 2D/3D mix or another shape rule that is checked before meshing.
    Geometry,
    /// The evaluation was cancelled.
    Cancelled,
}

impl ErrorKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorKind::Syntax => "syntax",
            ErrorKind::UnknownName => "unknown-name",
            ErrorKind::Arguments => "arguments",
            ErrorKind::Type => "type",
            ErrorKind::Index => "index",
            ErrorKind::Assignment => "assignment",
            ErrorKind::Assert => "assert",
            ErrorKind::Scene => "scene",
            ErrorKind::Io => "io",
            ErrorKind::Recursion => "recursion",
            ErrorKind::Unknown => "unknown-value",
            ErrorKind::Geometry => "geometry",
            ErrorKind::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub kind: ErrorKind,
    pub message: String,
    pub span: Span,
    /// Extra lines: related places ("first assigned here"), hints.
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub message: String,
    pub span: Span,
}

pub type Result<T> = std::result::Result<T, Box<Diagnostic>>;

impl Diagnostic {
    pub fn new(kind: ErrorKind, span: Span, message: impl Into<String>) -> Box<Diagnostic> {
        Box::new(Diagnostic { severity: Severity::Error, kind, message: message.into(), span, notes: Vec::new() })
    }
    pub fn note(mut self: Box<Self>, span: Span, message: impl Into<String>) -> Box<Self> {
        self.notes.push(Note { message: message.into(), span });
        self
    }
    /// Fill in the span if the error was raised without one.
    pub fn at(mut self: Box<Self>, span: Span) -> Box<Self> {
        if !self.span.is_known() {
            self.span = span;
        }
        self
    }
    /// The short human form used by the CLI:
    /// `  error  unknown name `sizee`; did you mean `size`?   case.reopenscad:23`
    pub fn render(&self, files: &Files) -> String {
        let sev = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warn ",
        };
        let mut s = format!("  {sev}  {}", self.message);
        let loc = files.location(self.span);
        if !loc.is_empty() {
            s.push_str("   ");
            s.push_str(&loc);
        }
        for n in &self.notes {
            s.push_str("\n         ");
            s.push_str(&n.message);
            let loc = files.location(n.span);
            if !loc.is_empty() {
                s.push_str("   ");
                s.push_str(&loc);
            }
        }
        s
    }
    /// The source line with a caret under the column, for a longer report.
    pub fn render_with_source(&self, files: &Files) -> String {
        let mut s = self.render(files);
        if let Some(line) = files.line_text(self.span) {
            let shown = line.trim_end();
            s.push_str(&format!("\n    | {shown}\n    | "));
            for (i, c) in shown.chars().enumerate() {
                if i + 1 >= self.span.col as usize {
                    break;
                }
                s.push(if c == '\t' { '\t' } else { ' ' });
            }
            s.push('^');
        }
        s
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)?;
        if self.span.is_known() {
            write!(f, " (line {})", self.span.line)?;
        }
        Ok(())
    }
}

impl std::error::Error for Diagnostic {}

#[derive(Clone, Debug)]
pub struct SourceFile {
    /// Path as shown to the user.
    pub path: String,
    pub text: Arc<str>,
}

/// Every file read during one evaluation. `Span::file` is an index here plus one.
#[derive(Clone, Debug, Default)]
pub struct Files {
    pub files: Vec<SourceFile>,
}

impl Files {
    pub fn add(&mut self, path: &str, text: Arc<str>) -> u32 {
        self.files.push(SourceFile { path: path.to_string(), text });
        self.files.len() as u32
    }
    pub fn get(&self, file: u32) -> Option<&SourceFile> {
        if file == 0 {
            None
        } else {
            self.files.get(file as usize - 1)
        }
    }
    pub fn path(&self, file: u32) -> &str {
        self.get(file).map(|f| f.path.as_str()).unwrap_or("")
    }
    /// `case.reopenscad:23`, or an empty string when unknown.
    pub fn location(&self, span: Span) -> String {
        if !span.is_known() {
            return String::new();
        }
        let p = self.path(span.file);
        let name = p.rsplit('/').next().unwrap_or(p);
        if name.is_empty() {
            format!("line {}", span.line)
        } else {
            format!("{}:{}", name, span.line)
        }
    }
    pub fn line_text(&self, span: Span) -> Option<&str> {
        let f = self.get(span.file)?;
        if span.line == 0 {
            return None;
        }
        f.text.lines().nth(span.line as usize - 1)
    }
}

/// Closest candidate by edit distance, for "did you mean".
pub fn suggest<'a, I: IntoIterator<Item = &'a str>>(name: &str, candidates: I) -> Option<&'a str> {
    let limit = match name.chars().count() {
        0..=2 => 1,
        3..=5 => 2,
        _ => 3,
    };
    let mut best: Option<(usize, &str)> = None;
    for c in candidates {
        if c == name {
            continue;
        }
        let d = edit_distance(name, c, limit);
        if d <= limit && best.map_or(true, |(bd, bc)| d < bd || (d == bd && c < bc)) {
            best = Some((d, c));
        }
    }
    best.map(|(_, c)| c)
}

fn edit_distance(a: &str, b: &str, limit: usize) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return limit + 1;
    }
    let mut prev2: Vec<usize> = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1].eq_ignore_ascii_case(&b[j - 1]) { 0 } else { 1 };
            let mut v = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// "; did you mean `x`?" or an empty string.
pub fn did_you_mean<'a, I: IntoIterator<Item = &'a str>>(name: &str, candidates: I) -> String {
    match suggest(name, candidates) {
        Some(s) => format!("; did you mean `{s}`?"),
        None => String::new(),
    }
}
