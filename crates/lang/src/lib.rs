//! Language front-end of ReOpenSCAD: source text in, an evaluated scene description out.
//!
//! ```text
//! source ──lexer/parser──► syntax tree ──evaluator──► Scene { parts, joints, states, checks, ... }
//! ```
//!
//! The crate builds no meshes. A host turns each [`Node`] into geometry, and answers the
//! measurement functions (`gap`, `thickness`, `fit_circle`, ...) through the [`Host`] trait.
//!
//! # Use
//!
//! ```
//! use reopenscad_lang::*;
//! let loader = MemLoader::new().with("box.reopenscad", "part(\"Box\") cube([10, 20, 30]);\ncheck(volume(\"Box\") > 5000, \"big enough\");");
//! let scene = evaluate("box.reopenscad", &loader, &NoHost, &EvalOptions::default()).unwrap();
//! assert_eq!(scene.parts[0].name, "Box");
//! assert_eq!(scene.parts[0].node.op, "cube");
//! // Later, with the parts built, a host evaluates the checks:
//! let outcome = scene.eval_check(&scene.checks[0], &NoHost);
//! assert_eq!(outcome.status, CheckStatus::Unknown);   // NoHost can measure nothing
//! ```

pub mod ast;
mod color;
pub mod diag;
mod eval;
mod frames;
mod funcs;
pub mod host;
pub mod ir;
pub mod lexer;
pub mod materials;
mod nodeops;
mod outline;
pub mod parser;
mod run;
pub mod scope;
mod solve;
pub mod reference;
mod stdlib;
pub mod sym;
pub mod table;
pub mod value;

pub use diag::{Diagnostic, ErrorKind, Files, Note, Severity, Span};
pub use host::{host_fn, Avail, Host, HostCall, HostFn, HostReply, Mark, NoHost, HOST_FUNCTIONS};
pub use ir::{suggested, Assembly,
    Animation, Lighten, Flow, FlowProbe, Opening, OpeningKind, Patch, FAN_TYPES, Shot, Args, Check, CheckOutcome, CheckStatus, DefKind, Definition, Display, Echo, Joint, JointOp, JointOpKind, Lasting, Load, LoadKind, Loads, Node, Parameter, Part, Row, Scene, SourceId, Split, State, StateOp, Support, SupportKind, Where,
};
pub use parser::{FsLoader, Loader, MemLoader};
pub use eval::fmt_short;
pub use materials::{material_table, Material, PrintSettings, GRAVITY};
pub use nodeops::Fnv;
pub use reference::{help, reference_names, reference_text, setup_statement, signature};
pub use stdlib::{std_help, std_kind, std_names, std_signature, STD_HELP, STD_REFERENCE, STD_SOURCE};
pub use run::{fmt_banded, fmt_between, evaluate, evaluate_source, expand_override, measure_path_for, EvalOptions, Failure, Measurement};
pub use table::{builtin, Builtin, Class, Dim, BUILTINS};
pub use value::{fmt_num, Frame, Mat, Outline, OutlineItem, OutlineItemKind, Record, Scan, Value};

/// Names of every built-in function, for documentation and completion.
pub fn builtin_function_names() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = funcs::builtin_names().collect();
    v.sort_unstable();
    v
}
