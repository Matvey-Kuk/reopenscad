//! Errors. A shape function either returns a valid closed mesh or one of
//! these; it never returns a broken mesh.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// A parameter is out of range, non-finite or inconsistent with another.
    Parameter,
    /// The input outline or point set is not a valid shape
    /// (self-intersecting, zero area, touching contours ...).
    Geometry,
    /// A polyhedron is not closed. The message names the open edges.
    OpenEdges,
    /// The operation hit a documented limit of the mesher (for example a rim
    /// chamfer that would collapse part of the outline).
    Limit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShapeError {
    pub kind: ErrorKind,
    pub message: String,
}

impl ShapeError {
    pub fn param(message: impl Into<String>) -> Self {
        ShapeError { kind: ErrorKind::Parameter, message: message.into() }
    }
    pub fn geometry(message: impl Into<String>) -> Self {
        ShapeError { kind: ErrorKind::Geometry, message: message.into() }
    }
    pub fn limit(message: impl Into<String>) -> Self {
        ShapeError { kind: ErrorKind::Limit, message: message.into() }
    }
    pub fn open_edges(message: impl Into<String>) -> Self {
        ShapeError { kind: ErrorKind::OpenEdges, message: message.into() }
    }
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ShapeError {}

pub type Result<T> = std::result::Result<T, ShapeError>;

pub(crate) fn finite(name: &str, v: f64) -> Result<()> {
    if v.is_finite() {
        Ok(())
    } else {
        Err(ShapeError::param(format!("{name} must be a finite number, got {v}")))
    }
}

pub(crate) fn positive(name: &str, v: f64) -> Result<()> {
    finite(name, v)?;
    if v > 0.0 {
        Ok(())
    } else {
        Err(ShapeError::param(format!("{name} must be greater than 0, got {v}")))
    }
}

pub(crate) fn non_negative(name: &str, v: f64) -> Result<()> {
    finite(name, v)?;
    if v >= 0.0 {
        Ok(())
    } else {
        Err(ShapeError::param(format!("{name} must not be negative, got {v}")))
    }
}
