//! The scene description: what the evaluator hands to the geometry stage.

use crate::ast::ModuleCall;
use crate::diag::{Diagnostic, Files, Span};
use crate::scope::Scope;
use crate::sym::{Sym, SymSet};
use crate::table::Dim;
use crate::materials::Material;
use crate::value::{Frame, Value};
use std::sync::Arc;

/// Identifies a source statement. 0 means unknown. `Scene::source` maps it to file and line.
pub type SourceId = u32;

/// Evaluated arguments of a node, by declared parameter name, in declared order.
/// Parameters that were left out and have no default are absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args(pub Vec<(&'static str, Value)>);

impl Args {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.iter().find(|(n, _)| *n == name).map(|(_, v)| v)
    }
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    pub fn num(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(|v| v.as_num())
    }
    pub fn bool(&self, name: &str) -> bool {
        self.get(name).and_then(|v| v.as_bool()).unwrap_or(false)
    }
    pub fn str(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(|v| v.as_str())
    }
    pub fn vec2(&self, name: &str) -> Option<[f64; 2]> {
        self.get(name).and_then(|v| v.as_vec2())
    }
    pub fn vec3(&self, name: &str) -> Option<[f64; 3]> {
        self.get(name).and_then(|v| v.as_vec3())
    }
    pub fn nums(&self, name: &str) -> Option<&[f64]> {
        self.get(name).and_then(|v| v.as_nums())
    }
    pub fn frame(&self, name: &str) -> Option<Frame> {
        self.get(name).and_then(|v| v.as_frame()).copied()
    }
    /// A `Frames` parameter as plain frames.
    pub fn frames(&self, name: &str) -> Vec<Frame> {
        match self.get(name) {
            Some(Value::List(l)) => l.iter().filter_map(|v| v.as_frame().copied()).collect(),
            Some(Value::Frame(f)) => vec![**f],
            _ => Vec::new(),
        }
    }
    pub fn set(&mut self, name: &'static str, v: Value) {
        match self.0.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = v,
            None => self.0.push((name, v)),
        }
    }
    pub fn remove(&mut self, name: &str) -> Option<Value> {
        let i = self.0.iter().position(|(n, _)| *n == name)?;
        Some(self.0.remove(i).1)
    }
}

/// One node of the geometry tree: a primitive, transform, boolean or extrusion.
/// `op` is a name from [`crate::table::BUILTINS`], or `"group"` (an implicit union).
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub op: &'static str,
    pub args: Args,
    pub children: Vec<Node>,
    pub src: SourceId,
    pub dim: Dim,
    /// Largest allowed curve error in mm (`$fe`) where this node was made.
    pub fe: f64,
    /// Exact segment count (`$fn`), or 0 to follow `fe`.
    pub fn_: u32,
    /// Marked with `#`.
    pub highlight: bool,
}

impl Node {
    /// Number of nodes in this tree.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(|c| c.count()).sum::<usize>()
    }
    /// Visit every node, parents first.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Node)) {
        f(self);
        for c in &self.children {
            c.walk(f);
        }
    }
    /// For `translate`, `rotate`, `scale`, `mirror`, `multmatrix` and `attach`: the row-major
    /// 4x4 matrix applied to the children. `place` has one matrix per frame, see [`Node::matrices`].
    pub fn matrix(&self) -> Option<[[f64; 4]; 4]> {
        crate::nodeops::node_matrix(self)
    }
    /// Every placement of the children: one matrix for plain transforms, one per frame for
    /// `place`, and identity plus the mirror for `mirror(copy=true)`. Empty for other nodes.
    pub fn matrices(&self) -> Vec<[[f64; 4]; 4]> {
        crate::nodeops::node_matrices(self)
    }
    /// A hash of the evaluated geometry, for caching finished parts.
    /// Source ids are left out unless `with_src` is set, so moving code does not change the key.
    pub fn fingerprint(&self, with_src: bool) -> u128 {
        let mut h = crate::nodeops::Fnv::new();
        crate::nodeops::hash_node(self, with_src, &mut h);
        h.finish()
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: String,
    /// The part's own geometry in assembly coordinates, before joints.
    pub node: Node,
    /// `print=`: rotation for printing, in degrees.
    pub print: Option<[f64; 3]>,
    /// `ref=true`: checked against, never exported.
    pub reference: bool,
    /// `hidden=true`: an alternative that is only there in states with `show=` naming it.
    pub hidden: bool,
    /// `material=`, or the design's `$material` when the part does not name one.
    pub material: Option<Arc<Material>>,
    /// True when `material` came from `$material`.
    pub default_material: bool,
    /// True for the single part of a file that has no `part` statements.
    pub implicit: bool,
    pub span: Span,
    pub src: SourceId,
}

/// A named group of parts. It changes nothing about them: names of groups are replaced by the
/// names of their parts before anything is built.
#[derive(Clone, Debug)]
pub struct Assembly {
    pub name: String,
    /// The assembly this one is written in.
    pub parent: Option<String>,
    /// The parts written directly in it.
    pub parts: Vec<String>,
    pub span: Span,
}

/// Every part of an assembly, those of the assemblies in it included; `None` if there is no
/// assembly of that name.
pub fn members(assemblies: &[Assembly], name: &str) -> Option<Vec<String>> {
    let a = assemblies.iter().find(|a| a.name == name)?;
    let mut all = a.parts.clone();
    for inner in assemblies.iter().filter(|x| x.parent.as_deref() == Some(name)) {
        all.extend(members(assemblies, &inner.name).unwrap_or_default());
    }
    Some(all)
}

/// The list with every assembly replaced by its parts; other names stay.
pub fn with_members(assemblies: &[Assembly], names: &[String]) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for n in names {
        for p in members(assemblies, n).unwrap_or_else(|| vec![n.clone()]) {
            if !all.contains(&p) {
                all.push(p);
            }
        }
    }
    all
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointOpKind {
    Add,
    Cut,
}

#[derive(Clone, Debug)]
pub struct JointOp {
    pub kind: JointOpKind,
    pub part: String,
    /// Geometry in the joint's local coordinates; repeat it at every frame of `Joint::at`.
    pub node: Node,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Joint {
    pub name: String,
    /// Where the joint applies. One identity frame if `at=` was left out.
    pub at: Vec<Frame>,
    pub ops: Vec<JointOp>,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateOp {
    Move {
        part: String,
        /// Translation in mm.
        by: [f64; 3],
        /// Rotate about the Z axis of this frame, through its origin.
        around: Option<Frame>,
        /// Degrees.
        angle: f64,
        span: Span,
    },
    Hide {
        part: String,
        span: Span,
    },
}

#[derive(Clone, Debug)]
pub struct State {
    pub name: String,
    /// `show=`: parts with `hidden=true` that are there in this state.
    pub show: Vec<String>,
    pub ops: Vec<StateOp>,
    pub span: Span,
}

/// One `lighten()`: take away the plastic of a part that its loads do not need.
/// The hidden part that holds the solver's shape for a part drawn over it (`within()`), and its
/// setups, are named after the ones they copy.
pub fn suggested(name: &str) -> String {
    format!("{name}, suggested")
}

#[derive(Clone, Debug)]
pub struct Lighten {
    /// `lighten Arm`: what checks, shots and the viewer call this simulation.
    pub name: String,
    pub part: String,
    /// The `loads()` setups it must carry.
    pub setups: Vec<String>,
    /// Share of the volume to keep, 0 to 1.
    pub to: f64,
    /// Thinnest member, mm.
    pub min: Option<f64>,
    /// Thickest member, mm: struts instead of plates.
    pub max: Option<f64>,
    /// Mirror planes: the XY plane of each frame.
    pub symmetry: Vec<Frame>,
    /// Steepest allowed overhang, degrees.
    pub overhang: Option<f64>,
    pub grid: Option<f64>,
    /// Stiffest under the worst setup instead of under all together.
    pub worst: bool,
    /// The part stays as it is; the lighter shape is only shown.
    pub suggest: bool,
    /// `within()`: the solid the solver starts from, when the part is drawn by hand over its
    /// result. The rule that a file is read by turns it into a hidden part; see `over`.
    pub within: Option<Node>,
    /// The part this result is the pattern for: `part` is then the hidden part with the result.
    pub over: Option<String>,
    pub keep: Vec<Node>,
    pub clear: Vec<Node>,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Split {
    pub part: String,
    /// The part is cut along the XY plane of each frame.
    pub at: Vec<Frame>,
    pub pins: u32,
    pub fit: f64,
    /// Print rotation for each piece, if given.
    pub print: Vec<[f64; 3]>,
    /// Pin diameter and how far a peg stands out, when given; else the split's own rule.
    pub pin_d: Option<f64>,
    pub pin_len: Option<f64>,
    pub span: Span,
}

/// How long a load acts: `lasting=` of `loads()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lasting {
    /// Seconds to minutes, now and then.
    Short,
    /// Hours or more: plastics creep.
    Sustained,
    /// Repeated many thousand times.
    Cyclic,
}

impl Lasting {
    pub const ALL: [Lasting; 3] = [Lasting::Short, Lasting::Sustained, Lasting::Cyclic];
    pub fn name(self) -> &'static str {
        match self {
            Lasting::Short => "short",
            Lasting::Sustained => "sustained",
            Lasting::Cyclic => "cyclic",
        }
    }
}

/// Which surface of the loaded part a support or a force takes, in assembly coordinates of the
/// setup's state.
#[derive(Clone, Debug, PartialEq)]
pub enum Where {
    /// `in=`: the surface inside a box.
    Box { lo: [f64; 3], hi: [f64; 3] },
    /// `on=`: the surface touching another part.
    On(String),
    /// `at=, d=`: the surface within `d/2` of each point.
    Near { points: Vec<[f64; 3]>, d: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SupportKind {
    /// Cannot move at all.
    Fix(Where),
    /// Can push, cannot pull.
    Rest(Where),
    /// Held under screw heads. Each seat frame sits under a head, +Z out of the part.
    Screw { at: Vec<Frame>, head: f64, d: f64, into: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Support {
    pub kind: SupportKind,
    pub span: Span,
    pub src: SourceId,
}

impl Support {
    /// The statement's name: `fix`, `rest` or `screw`.
    pub fn verb(&self) -> &'static str {
        match self.kind {
            SupportKind::Fix(_) => "fix",
            SupportKind::Rest(_) => "rest",
            SupportKind::Screw { .. } => "screw",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LoadKind {
    /// Newtons in total, spread evenly over the surface.
    Force { force: [f64; 3], at: Where },
    /// MPa pushing on the surface, square to it; negative pulls.
    Pressure { mpa: f64, at: Where },
    /// A pure moment in N mm, right-handed about the vector, spread over the surface.
    Torque { moment: [f64; 3], at: Where },
    /// The part's own weight, along -Z.
    Gravity,
}

impl LoadKind {
    /// The statement's name.
    pub fn verb(&self) -> &'static str {
        match self {
            LoadKind::Force { .. } => "force",
            LoadKind::Pressure { .. } => "pressure",
            LoadKind::Torque { .. } => "torque",
            LoadKind::Gravity => "gravity",
        }
    }
    /// The surface it acts on; none for the own weight.
    pub fn at(&self) -> Option<&Where> {
        match self {
            LoadKind::Force { at, .. } | LoadKind::Pressure { at, .. } | LoadKind::Torque { at, .. } => Some(at),
            LoadKind::Gravity => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Load {
    pub kind: LoadKind,
    pub span: Span,
    pub src: SourceId,
}

/// A `loads(...)` setup: one part, how it is held and what pushes on it. Nothing here depends
/// on the engine that solves it.
#[derive(Clone, Debug)]
pub struct Loads {
    pub name: String,
    pub lasting: Lasting,
    /// The state whose arrangement the positions refer to.
    pub state: String,
    /// The loaded part. The other parts named in the setup are rigid.
    /// Edge of one cube of the solver in mm, instead of `$grid`.
    pub grid: Option<f64>,
    pub part: String,
    pub supports: Vec<Support>,
    pub loads: Vec<Load>,
    pub span: Span,
    pub src: SourceId,
}

impl Loads {
    /// Every other part the setup names, each once: they count as rigid.
    pub fn others(&self) -> Vec<&str> {
        let mut v: Vec<&str> = Vec::new();
        for w in self.supports.iter().filter_map(|s| match &s.kind {
            SupportKind::Fix(Where::On(p)) | SupportKind::Rest(Where::On(p)) => Some(p),
            SupportKind::Screw { into, .. } => into.as_ref(),
            _ => None,
        }) {
            if !v.contains(&w.as_str()) {
                v.push(w);
            }
        }
        for l in &self.loads {
            if let Some(Where::On(p)) = l.kind.at() {
                if !v.contains(&p.as_str()) {
                    v.push(p);
                }
            }
        }
        v
    }
}

/// The flat patch an opening covers, normal to its frame's Z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Patch {
    /// Diameter, and the diameter of a closed middle (a fan's hub; 0 for none).
    Disc { d: f64, hub: f64 },
    /// Along the frame's X and Y.
    Rect { size: [f64; 2] },
}

#[derive(Clone, Debug, PartialEq)]
pub enum OpeningKind {
    /// Follows its curve: points of (m3/h, Pa), flow rising. `typical`: the curve is that of a
    /// common fan of this size, not of the one that will be fitted.
    Fan { curve: Vec<[f64; 2]>, typical: Option<&'static str> },
    /// A fan that always delivers this much, m3/h.
    FanRate(f64),
    /// m3/h fed in.
    InletRate(f64),
    /// m/s fed in.
    InletSpeed(f64),
    /// Open to still air outside.
    Outlet,
    /// Only measures.
    Gate,
}

/// A named place of a [`Flow`] that air passes. Air along the frame's +Z counts as positive.
#[derive(Clone, Debug)]
pub struct Opening {
    pub name: String,
    pub at: Frame,
    pub patch: Patch,
    pub kind: OpeningKind,
    pub span: Span,
}

impl Opening {
    /// The statement's name.
    pub fn verb(&self) -> &'static str {
        match self.kind {
            OpeningKind::Fan { .. } | OpeningKind::FanRate(_) => "fan",
            OpeningKind::InletRate(_) | OpeningKind::InletSpeed(_) => "inlet",
            OpeningKind::Outlet => "outlet",
            OpeningKind::Gate => "gate",
        }
    }
}

/// A named point where the air is measured.
#[derive(Clone, Debug)]
pub struct FlowProbe {
    pub name: String,
    pub at: [f64; 3],
    pub span: Span,
}

/// A `flow(...)` setup: a box of air, what moves it, and what heats it. Every solid part shown
/// in its state is a wall. Nothing here depends on the engine that solves it.
#[derive(Clone, Debug)]
pub struct Flow {
    pub name: String,
    /// The state whose arrangement the positions refer to.
    pub state: String,
    /// The box of air; `None`: around the parts.
    pub area: Option<([f64; 3], [f64; 3])>,
    /// Air temperature outside, C.
    pub ambient: f64,
    /// Cell size, mm, in place of `$grid`.
    pub grid: Option<f64>,
    /// The box stands in a stream of this velocity, m/s.
    pub wind: Option<[f64; 3]>,
    pub openings: Vec<Opening>,
    pub probes: Vec<FlowProbe>,
    /// Watts released inside a part.
    pub heat: Vec<(String, f64, Span)>,
    /// Warm air rises.
    pub gravity: bool,
    /// Parts that are not there for the air.
    pub ignore: Vec<(String, Span)>,
    /// Too slow for every check: solved only when it is asked for by name. Says nothing about
    /// the air, so it is no part of what a stored result is known by.
    pub manual: bool,
    pub span: Span,
    pub src: SourceId,
}

/// Common axial fans for `fan(type=)`: name, free flow m3/h, largest pressure Pa, blade circle
/// and hub mm. Typical of quiet ones of that size (est.); the one that is fitted has its own
/// data sheet.
pub const FAN_TYPES: &[(&str, f64, f64, f64, f64)] = &[
    ("30x10", 5.0, 20.0, 28.0, 14.0),
    ("40x10", 8.5, 18.0, 38.0, 20.0),
    ("40x20", 10.0, 23.0, 38.0, 20.0),
    ("50x10", 17.0, 20.0, 48.0, 25.0),
    ("60x25", 30.0, 22.0, 57.0, 30.0),
    ("80x25", 55.0, 23.0, 77.0, 35.0),
    ("92x25", 78.0, 22.0, 89.0, 38.0),
    ("120x25", 100.0, 22.0, 116.0, 40.0),
    ("140x25", 140.0, 20.0, 135.0, 42.0),
];

/// A `check(...)`: the condition is evaluated later, by [`Scene::eval_check`].
#[derive(Clone, Debug)]
pub struct Check {
    pub message: String,
    /// The state it runs in; `"assembled"` unless `state=` names another.
    pub state: String,
    /// True when the check has a `state=`. Without one, a check that reads a setup runs in
    /// the setup's state.
    pub state_given: bool,
    /// Source text of the condition.
    pub text: String,
    pub span: Span,
    pub src: SourceId,
    pub(crate) deferred: Deferred,
}

/// An unevaluated expression with the scope it was written in.
#[derive(Clone, Debug)]
pub(crate) struct Deferred {
    pub call: Arc<ModuleCall>,
    pub arg: usize,
    pub scope: Arc<Scope>,
    pub specials: Vec<(Sym, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Pass,
    Fail,
    /// The measurement could not be made. Never counts as a pass.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct CheckOutcome {
    pub status: CheckStatus,
    /// `thickness 1.2 < 1.6` for a failed comparison, or the reason a value is unknown.
    pub detail: String,
    /// A point in mm the host reported for the measurement, if any.
    pub at: Option<[f64; 3]>,
    /// Every place the host reported for that measurement, with part names and labels where
    /// it gave them (both sides of a gap, the contact of a travel). Empty if none; otherwise
    /// the first one is `at`.
    pub marks: Vec<crate::host::Mark>,
    /// Set when evaluating the condition raised an error (status is then `Unknown`).
    pub error: Option<Diagnostic>,
}

/// One `row(...)` of a measurement file.
#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    /// Named columns in the order written, e.g. `scan`, `model`.
    pub cells: Vec<(String, Value)>,
    pub span: Span,
}

/// An animated view: the camera and the parts move through its shots, and it ends where it
/// starts, so the viewer can play it in a loop.
#[derive(Clone, Debug)]
pub struct Animation {
    pub name: String,
    pub shots: Vec<Shot>,
    pub span: Span,
}

/// One moment of an animation, complete: what a shot leaves out it takes from the one before.
#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    /// Time to get here from the shot before; 0 in the first.
    pub seconds: f64,
    pub state: String,
    /// Where the camera stands: degrees around Z from the front, and degrees above the horizon.
    pub view: [f64; 2],
    /// 1 shows the whole model; 2 is twice as close.
    pub zoom: f64,
    /// The point looked at; none is the middle of the model.
    pub at: Option<[f64; 3]>,
    pub hide: Vec<String>,
    /// The simulation whose stored result is drawn on the parts: the name of a setup.
    pub sim: Option<String>,
    /// What of it: one of [`Shot::SHOWS`], [`Shot::FLOW_SHOWS`] for a flow() setup or
    /// [`Shot::LIGHTEN_SHOWS`] for a lighten().
    /// `off` without a simulation.
    pub show: String,
    /// How many times larger than calculated the movement is drawn.
    pub exaggerate: f64,
    pub span: Span,
}

impl Shot {
    /// What can be drawn of a loads() setup; the first is the default.
    pub const SHOWS: [&'static str; 4] = ["strength", "movement", "stress", "off"];
    /// What can be drawn of a flow() setup; the first is the default.
    pub const FLOW_SHOWS: [&'static str; 5] = ["streamlines", "speed", "pressure", "temperature", "off"];

    /// What can be drawn of a lighten(); the first is the default. `growing` goes from the
    /// original to the lightened shape during the shot.
    pub const LIGHTEN_SHOWS: [&'static str; 4] = ["after", "before", "growing", "off"];

    /// The simulation in the picture, as (name, map, exaggeration); none when it is off.
    pub fn shown(&self) -> Option<(&str, &str, f64)> {
        self.sim.as_deref().filter(|_| self.show != "off").map(|s| (s, self.show.as_str(), self.exaggerate))
    }

    /// True if both show the same picture; a whole turn of the camera does not count.
    pub fn same_picture(&self, o: &Shot) -> bool {
        let turn = (self.view[0] - o.view[0]).rem_euclid(360.0);
        // while the shots are read, a default is still empty: it becomes the first word that
        // fits the setup
        let plain = |s: &Shot| s.shown().map(|(sim, w, x)| (sim.to_string(), if matches!(w, "strength" | "streamlines") { String::new() } else { w.to_string() }, x));
        let (mut a, mut b) = (self.hide.clone(), o.hide.clone());
        a.sort();
        b.sort();
        self.state == o.state && (turn < 1e-9 || turn > 360.0 - 1e-9) && (self.view[1] - o.view[1]).abs() < 1e-9 && (self.zoom - o.zoom).abs() < 1e-9 && self.at == o.at && a == b && plain(self) == plain(o)
    }
}

/// One `display(...)` of a measurement file: a headline number for the person, shown in the viewer.
#[derive(Clone, Debug)]
pub struct Display {
    pub label: String,
    pub value: Value,
    pub unit: String,
    pub span: Span,
}

#[derive(Clone, Debug)]
pub struct Echo {
    pub text: String,
    pub span: Span,
}

/// A top-level variable, for `info` and `-D`.
#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: String,
    pub value: Value,
    pub span: Span,
    /// True if `-D` replaced the file's value.
    pub overridden: bool,
    /// The `// comment` after the assignment, on the line of its `;`.
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefKind {
    Module,
    Function,
    Component,
}

#[derive(Clone, Debug)]
pub struct Definition {
    pub kind: DefKind,
    pub name: String,
    pub params: Vec<String>,
    pub span: Span,
}

/// Everything a design evaluates to. No meshes.
#[derive(Clone, Debug)]
pub struct Scene {
    pub files: Files,
    /// Span of each source id; id = index + 1.
    pub sources: Vec<Span>,
    pub parts: Vec<Part>,
    /// `assembly()` groups in the order they open: a group comes before the ones in it.
    pub assemblies: Vec<Assembly>,
    pub joints: Vec<Joint>,
    pub states: Vec<State>,
    pub animations: Vec<Animation>,
    pub splits: Vec<Split>,
    pub lightens: Vec<Lighten>,
    /// Setups for the structural checks.
    pub loads: Vec<Loads>,
    /// Setups for the airflow checks. No name is both in here and in `loads`.
    pub flows: Vec<Flow>,
    /// `$grid`: edge of one cube of the solver in mm; `None` lets the solver choose.
    pub grid: Option<f64>,
    /// `$safety`: strength over stress every loaded part must reach (default 2).
    pub safety: f64,
    /// `$overhang`: how far a face may lean from vertical, in degrees, and still print without
    /// support; `None` stands for 45.
    pub overhang: Option<f64>,
    /// `$bridge`: the longest level span, held at both ends, that prints without support, in
    /// mm; `None` stands for 10. `$hole`: the largest round hole with a level axis whose roof
    /// prints without support, in mm; `None` stands for 5. 0 counts every one.
    pub bridge: Option<f64>,
    pub hole: Option<f64>,
    pub checks: Vec<Check>,
    pub rows: Vec<Row>,
    pub echoes: Vec<Echo>,
    /// Geometry marked with `%`: shown, but not part of any solid.
    pub background: Vec<Node>,
    pub parameters: Vec<Parameter>,
    pub definitions: Vec<Definition>,
    pub warnings: Vec<Diagnostic>,
    pub(crate) globals: Arc<Scope>,
    pub(crate) var_names: Arc<SymSet>,
    pub(crate) specials: Vec<(Sym, Value)>,
    pub(crate) main_path: String,
    /// The comment block at the top of the main file (Requirements, Decisions), without the
    /// comment marks. Empty if the file does not start with a comment.
    pub header: String,
}

impl Scene {
    /// File and line of a source id.
    pub fn source(&self, id: SourceId) -> Span {
        if id == 0 {
            Span::NONE
        } else {
            self.sources.get(id as usize - 1).copied().unwrap_or(Span::NONE)
        }
    }
    /// `case.reopenscad:23` for a source id.
    pub fn source_location(&self, id: SourceId) -> String {
        self.files.location(self.source(id))
    }
    pub fn setup(&self, name: &str) -> Option<&Loads> {
        self.loads.iter().find(|l| l.name == name)
    }
    pub fn flow(&self, name: &str) -> Option<&Flow> {
        self.flows.iter().find(|f| f.name == name)
    }
    /// The assemblies a part is in, outermost first.
    pub fn assembly_path(&self, part: &str) -> Vec<&str> {
        let mut path = Vec::new();
        let mut at = self.assemblies.iter().find(|a| a.parts.iter().any(|p| p == part));
        while let Some(a) = at {
            path.insert(0, a.name.as_str());
            at = a.parent.as_ref().and_then(|p| self.assemblies.iter().find(|x| x.name == *p));
        }
        path
    }
    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|p| p.name == name)
    }
    /// Names of all states, `assembled` first.
    pub fn state_names(&self) -> Vec<&str> {
        let mut v = vec!["assembled"];
        v.extend(self.states.iter().map(|s| s.name.as_str()));
        v
    }
    /// Value of a top-level variable of the design.
    pub fn global(&self, name: &str) -> Option<Value> {
        self.globals.local(Sym::new(name)).cloned()
    }
    /// How many nodes of each kind the scene holds, sorted by name.
    pub fn node_counts(&self) -> Vec<(&'static str, usize)> {
        let mut m: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
        let mut add = |n: &Node| n.walk(&mut |x| *m.entry(x.op).or_insert(0) += 1);
        for p in &self.parts {
            add(&p.node);
        }
        for j in &self.joints {
            for o in &j.ops {
                add(&o.node);
            }
        }
        m.into_iter().collect()
    }
}
