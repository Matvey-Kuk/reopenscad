//! Build errors as data. Source ids are turned into `file:line` when the error is reported.

use reopenscad_lang::SourceId;

#[derive(Clone, Debug, PartialEq)]
pub struct BuildError {
    pub message: String,
    /// The statement the error is reported at. 0 if unknown.
    pub src: SourceId,
    /// A point in mm, where one is known.
    pub at: Option<[f64; 3]>,
    /// Related statements: the operands of a failed boolean, with a label each.
    pub related: Vec<(String, Vec<SourceId>)>,
    /// The joint a failed boolean belongs to.
    pub joint: Option<String>,
    /// The part being built.
    pub part: Option<String>,
    /// True for operations the engine does not have yet.
    pub unimplemented: bool,
    /// Where to report the error when no source id is known.
    pub span: Option<reopenscad_lang::Span>,
}

impl BuildError {
    pub fn new(src: SourceId, message: impl Into<String>) -> BuildError {
        BuildError { message: message.into(), src, at: None, related: Vec::new(), joint: None, part: None, unimplemented: false, span: None }
    }
    pub fn unimplemented(src: SourceId, what: &str) -> BuildError {
        let mut e = BuildError::new(src, format!("not implemented yet: {what}"));
        e.unimplemented = true;
        e
    }
    pub fn at(mut self, p: [f64; 3]) -> BuildError {
        self.at = Some(p);
        self
    }
    pub fn at_span(mut self, span: reopenscad_lang::Span) -> BuildError {
        self.span = Some(span);
        self
    }
    pub fn in_part(mut self, name: &str) -> BuildError {
        if self.part.is_none() {
            self.part = Some(name.to_string());
        }
        self
    }
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for BuildError {}
