//! Building and checking geometry nodes: the rules that can be decided before meshing.

use crate::diag::{Diagnostic, ErrorKind, Result, Span};
use crate::ir::{Args, Node, SourceId};
use crate::table::{Builtin, Class, Dim, Out};
use crate::value::{fmt_num, Frame, Value};

pub fn sin_deg(x: f64) -> f64 {
    let r = x.rem_euclid(360.0);
    if r == 0.0 || r == 180.0 {
        0.0
    } else if r == 90.0 {
        1.0
    } else if r == 270.0 {
        -1.0
    } else if r == 30.0 || r == 150.0 {
        0.5
    } else if r == 210.0 || r == 330.0 {
        -0.5
    } else {
        x.to_radians().sin()
    }
}

pub fn cos_deg(x: f64) -> f64 {
    let r = x.rem_euclid(360.0);
    if r == 90.0 || r == 270.0 {
        0.0
    } else if r == 0.0 {
        1.0
    } else if r == 180.0 {
        -1.0
    } else if r == 60.0 || r == 300.0 {
        0.5
    } else if r == 120.0 || r == 240.0 {
        -0.5
    } else {
        x.to_radians().cos()
    }
}

pub type M4 = [[f64; 4]; 4];

pub const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut m = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    m
}

pub fn translation(v: [f64; 3]) -> M4 {
    let mut m = IDENTITY;
    m[0][3] = v[0];
    m[1][3] = v[1];
    m[2][3] = v[2];
    m
}

pub fn rot_axis(axis: usize, deg: f64) -> M4 {
    let (s, c) = (sin_deg(deg), cos_deg(deg));
    let mut m = IDENTITY;
    let (i, j) = match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    };
    m[i][i] = c;
    m[i][j] = -s;
    m[j][i] = s;
    m[j][j] = c;
    m
}

/// Rotation by `[x, y, z]` degrees: about X first, then Y, then Z.
pub fn rot_euler(a: [f64; 3]) -> M4 {
    mul(&rot_axis(2, a[2]), &mul(&rot_axis(1, a[1]), &rot_axis(0, a[0])))
}

pub fn rot_about(axis: [f64; 3], deg: f64) -> M4 {
    let n = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if n == 0.0 {
        return IDENTITY;
    }
    let (x, y, z) = (axis[0] / n, axis[1] / n, axis[2] / n);
    let (s, c) = (sin_deg(deg), cos_deg(deg));
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.0],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.0],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// Inverse of a rigid frame (rotation and translation).
pub fn frame_inverse(f: &Frame) -> M4 {
    let r = [f.x, f.y, f.z];
    let mut m = IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = r[i][j];
        }
        m[i][3] = -(r[i][0] * f.origin[0] + r[i][1] * f.origin[1] + r[i][2] * f.origin[2]);
    }
    m
}

pub fn node_matrix(n: &Node) -> Option<M4> {
    let a = &n.args;
    Some(match n.op {
        "translate" => translation(a.vec3("v")?),
        "rotate" => match (a.get("a")?, a.vec3("v")) {
            (Value::Num(deg), Some(v)) => rot_about(v, *deg),
            (Value::Num(deg), None) => rot_axis(2, *deg),
            (v, _) => rot_euler(v.as_vec3()?),
        },
        "scale" => {
            let v = a.vec3("v")?;
            let mut m = IDENTITY;
            m[0][0] = v[0];
            m[1][1] = v[1];
            m[2][2] = v[2];
            m
        }
        "mirror" => mirror_matrix(a.vec3("v")?),
        "multmatrix" => match a.get("m")? {
            Value::Mat(m) if m.cols == 4 && m.rows() == 4 => {
                let mut o = IDENTITY;
                for i in 0..4 {
                    o[i].copy_from_slice(m.row(i));
                }
                o
            }
            _ => return None,
        },
        "attach" => mul(&a.frame("to")?.matrix(), &frame_inverse(&a.frame("a")?)),
        "place" => match a.frames("f").as_slice() {
            [one] => one.matrix(),
            _ => return None,
        },
        "color" | "group" => IDENTITY,
        _ => return None,
    })
}

fn mirror_matrix(v: [f64; 3]) -> M4 {
    let n2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let mut m = IDENTITY;
    if n2 == 0.0 {
        return m;
    }
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] -= 2.0 * v[i] * v[j] / n2;
        }
    }
    m
}

pub fn node_matrices(n: &Node) -> Vec<M4> {
    match n.op {
        "place" => n.args.frames("f").iter().map(|f| f.matrix()).collect(),
        "mirror" if n.args.bool("copy") => vec![IDENTITY, node_matrix(n).unwrap_or(IDENTITY)],
        _ => node_matrix(n).into_iter().collect(),
    }
}

// ---------- fingerprint ----------

/// The 128-bit hash behind [`Node::fingerprint`]; public so hosts can extend a fingerprint
/// with their own inputs.
pub struct Fnv(u64, u64);
impl Fnv {
    pub fn new() -> Fnv {
        Fnv(0xcbf29ce484222325, 0x6c62272e07bb0142)
    }
    pub fn byte(&mut self, b: u8) {
        self.0 = (self.0 ^ b as u64).wrapping_mul(0x100000001b3);
        self.1 = (self.1 ^ b as u64).wrapping_mul(0x9E3779B97F4A7C15).rotate_left(23);
    }
    pub fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.byte(*x);
        }
    }
    pub fn num(&mut self, n: f64) {
        let n = if n == 0.0 { 0.0 } else { n };
        self.bytes(&n.to_bits().to_le_bytes());
    }
    pub fn str(&mut self, s: &str) {
        self.bytes(&(s.len() as u32).to_le_bytes());
        self.bytes(s.as_bytes());
    }
    pub fn finish(&self) -> u128 {
        ((self.0 as u128) << 64) | self.1 as u128
    }
}

fn hash_value(v: &Value, h: &mut Fnv) {
    match v {
        Value::Undef => h.byte(0),
        Value::Bool(b) => {
            h.byte(1);
            h.byte(*b as u8)
        }
        Value::Num(n) => {
            h.byte(2);
            h.num(*n)
        }
        Value::Str(s) => {
            h.byte(3);
            h.str(s)
        }
        Value::List(l) => {
            h.byte(4);
            h.bytes(&(l.len() as u32).to_le_bytes());
            for x in l.iter() {
                hash_value(x, h);
            }
        }
        Value::Nums(l) => {
            h.byte(5);
            h.bytes(&(l.len() as u32).to_le_bytes());
            for x in l.iter() {
                h.num(*x);
            }
        }
        Value::Mat(m) => {
            h.byte(6);
            h.bytes(&(m.cols as u32).to_le_bytes());
            h.bytes(&(m.data.len() as u32).to_le_bytes());
            for x in &m.data {
                h.num(*x);
            }
        }
        Value::Range(r) => {
            h.byte(7);
            for x in r.iter() {
                h.num(*x);
            }
        }
        Value::Record(r) => {
            h.byte(8);
            for (n, x) in &r.fields {
                h.str(n.as_str());
                hash_value(x, h);
            }
        }
        Value::Func(_) => h.byte(9),
        Value::Module(_) => h.byte(10),
        Value::Outline(o) => {
            h.byte(11);
            h.byte(o.closed as u8);
            for p in &o.points {
                h.num(p[0]);
                h.num(p[1]);
            }
            for it in &o.items {
                h.bytes(&it.start.to_le_bytes());
            }
        }
        Value::Frame(f) => {
            h.byte(12);
            for a in [f.x, f.y, f.z, f.origin] {
                for x in a {
                    h.num(x);
                }
            }
        }
        Value::Scan(s) => {
            h.byte(13);
            h.str(&s.path);
            for x in s.rotate.iter().chain(&s.translate) {
                h.num(*x);
            }
        }
        Value::Unknown(_) => h.byte(14),
        Value::Between(lo, hi) => {
            h.byte(15);
            h.num(*lo);
            h.num(*hi);
        }
    }
}

pub fn hash_node(n: &Node, with_src: bool, h: &mut Fnv) {
    h.str(n.op);
    h.byte(n.args.0.len() as u8);
    for (name, v) in &n.args.0 {
        h.str(name);
        hash_value(v, h);
    }
    h.num(n.fe);
    h.bytes(&n.fn_.to_le_bytes());
    if with_src {
        h.bytes(&n.src.to_le_bytes());
    }
    h.bytes(&(n.children.len() as u32).to_le_bytes());
    for c in &n.children {
        hash_node(c, with_src, h);
    }
}

// ---------- finishing a node ----------

pub fn is_empty_group(n: &Node) -> bool {
    n.op == "group" && n.children.is_empty()
}

fn is_passthrough(op: &str) -> bool {
    matches!(op, "group" | "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "color" | "place" | "attach")
}

/// True if the node is a `half(...)`, possibly moved.
pub fn contains_op(n: &Node, op: &str) -> bool {
    n.op == op || n.children.iter().any(|k| contains_op(k, op))
}

/// The solids a module or a loop puts out, one by one, each moved as the whole was.
fn one_by_one(n: Node) -> Vec<Node> {
    if !matches!(n.op, "group" | "translate" | "rotate" | "scale" | "mirror" | "multmatrix" | "color") {
        return vec![n];
    }
    let kids: Vec<Node> = n.children.iter().cloned().flat_map(one_by_one).collect();
    if n.op == "group" {
        return kids;
    }
    kids.into_iter().map(|k| Node { children: vec![k], ..n.clone() }).collect()
}

pub fn contains_half(n: &Node) -> bool {
    n.op == "half" || (is_passthrough(n.op) && n.children.iter().any(contains_half))
}

fn dim_name(d: Dim) -> &'static str {
    match d {
        Dim::D2 => "2D",
        Dim::D3 => "3D",
    }
}

fn geo(span: Span, msg: String) -> Box<Diagnostic> {
    Diagnostic::new(ErrorKind::Geometry, span, msg)
}
fn ty(span: Span, msg: String) -> Box<Diagnostic> {
    Diagnostic::new(ErrorKind::Type, span, msg)
}
fn argerr(span: Span, msg: String) -> Box<Diagnostic> {
    Diagnostic::new(ErrorKind::Arguments, span, msg)
}

/// The common dimension of some nodes, or an error naming the two that differ.
pub fn common_dim(kids: &[Node], what: &str, span: Span, line_of: &dyn Fn(SourceId) -> u32) -> Result<Option<Dim>> {
    let mut first: Option<&Node> = None;
    for k in kids {
        if is_empty_group(k) {
            continue;
        }
        match first {
            None => first = Some(k),
            Some(f) if f.dim != k.dim => {
                return Err(geo(
                    span,
                    format!(
                        "2D and 3D shapes can't be mixed in {what}: `{}` (line {}) is {}, `{}` (line {}) is {}",
                        f.op,
                        line_of(f.src),
                        dim_name(f.dim),
                        k.op,
                        line_of(k.src),
                        dim_name(k.dim)
                    ),
                ))
            }
            _ => {}
        }
    }
    Ok(first.map(|f| f.dim))
}

pub struct Finish<'a> {
    pub span: Span,
    pub src: SourceId,
    pub fe: f64,
    pub fn_: u32,
    pub line_of: &'a dyn Fn(SourceId) -> u32,
    /// Resolves an asset path against the file that names it.
    pub resolve: &'a dyn Fn(&str) -> String,
}

fn one_of(args: &Args, names: &[&str]) -> Vec<&'static str> {
    args.0.iter().filter(|(n, _)| names.contains(n)).map(|(n, _)| *n).collect()
}

fn check_enum(b: &str, name: &str, args: &Args, allowed: &[&str], span: Span) -> Result<()> {
    if let Some(v) = args.str(name) {
        if !allowed.contains(&v) {
            return Err(ty(
                span,
                format!("{b}: `{name}` must be one of {}, got \"{v}\"{}", allowed.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(", "), crate::diag::did_you_mean(v, allowed.iter().copied())),
            ));
        }
    }
    Ok(())
}

fn faces_iter(v: &Value) -> Vec<Vec<f64>> {
    match v {
        Value::Mat(m) => m.iter_rows().map(|r| r.to_vec()).collect(),
        Value::List(l) => l.iter().filter_map(|f| f.as_nums().map(|n| n.to_vec())).collect(),
        _ => Vec::new(),
    }
}

/// Validate the arguments that depend on each other, normalise them, work out the dimension,
/// and build the node. Returns `None` when an operation has nothing to work on.
pub fn finish(b: &'static Builtin, mut args: Args, mut kids: Vec<Node>, f: &Finish) -> Result<Option<Node>> {
    let sp = f.span;
    let name = b.name;
    let mut dim = match b.out {
        Out::D2 => Dim::D2,
        _ => Dim::D3,
    };
    // ---- children ----
    if b.class != Class::Shape {
        if name == "difference" {
            // An empty first child subtracts from nothing; later empties are dropped.
            let first_empty = kids.first().map_or(true, is_empty_group);
            if first_empty {
                return Ok(None);
            }
            let first = kids.remove(0);
            kids.retain(|k| !is_empty_group(k));
            kids.insert(0, first);
        } else {
            kids.retain(|k| !is_empty_group(k));
        }
        if kids.is_empty() {
            return Ok(None);
        }
        if matches!(name, "union" | "difference" | "intersection" | "hull" | "blend" | "minkowski") {
            if kids.iter().any(|k| contains_op(k, "show")) {
                return Err(geo(
                    sp,
                    format!("a scan is never a solid: it can be shown and measured, but not used in {name}()"),
                ));
            }
        }
        let what = format!("one operation ({name})");
        let d = common_dim(&kids, &what, sp, f.line_of)?;
        if let (Some(need), Some(d)) = (b.need, d) {
            if need != d {
                let k = &kids[0];
                return Err(geo(
                    sp,
                    format!("{name}() works on {} shapes, but `{}` (line {}) is {}", dim_name(need), k.op, (f.line_of)(k.src), dim_name(d)),
                ));
            }
        }
        if b.out == Out::Same {
            dim = d.unwrap_or(Dim::D3);
        }
        // half() only cuts or intersects
        if b.class == Class::Operation {
            let bad = match name {
                "intersection" => kids.iter().all(contains_half).then(|| &kids[0]),
                "difference" => contains_half(&kids[0]).then(|| &kids[0]),
                _ => kids.iter().find(|k| contains_half(k)),
            };
            if let Some(k) = bad {
                return Err(geo(
                    sp,
                    format!("half() (line {}) is everything below a plane, so it can only be cut away with difference() or intersected with a solid", (f.line_of)(k.src)),
                ));
            }
        }
    }
    // ---- per shape ----
    match name {
        // a module or a loop is only a way to write several solids; union() makes them one
        "blend" => kids = kids.into_iter().flat_map(one_by_one).collect(),
        "circle" | "sphere" => {
            let given = one_of(&args, &["r", "d"]);
            if given.len() > 1 {
                return Err(argerr(sp, format!("{name}() takes `r` or `d`, not both")));
            }
            let r = args.num("r").or(args.num("d").map(|d| d / 2.0)).unwrap_or(1.0);
            args.remove("d");
            args.set("r", Value::Num(r));
        }
        "ellipse" => {
            let given = one_of(&args, &["r", "d"]);
            if given.len() != 1 {
                return Err(argerr(sp, "ellipse() needs `d=[dx, dy]` or `r=[rx, ry]`".into()));
            }
            let r = args.vec2("r").or(args.vec2("d").map(|d| [d[0] / 2.0, d[1] / 2.0])).unwrap();
            if r[0] <= 0.0 || r[1] <= 0.0 {
                return Err(ty(sp, "ellipse: both sizes must be greater than 0".into()));
            }
            args.remove("d");
            args.set("r", Value::vec2(r));
        }
        "sector" => {
            let given = one_of(&args, &["r", "d"]);
            if given.len() != 1 {
                return Err(argerr(sp, "sector() needs a diameter `d` (or a radius `r=`), and an angle".into()));
            }
            let r = args.num("r").or(args.num("d").map(|d| d / 2.0)).unwrap();
            args.remove("d");
            args.set("r", Value::Num(r));
            let a = args.num("angle").unwrap_or(0.0);
            if !(a > 0.0 && a <= 360.0) {
                return Err(ty(sp, format!("sector: `angle` must be more than 0 and at most 360, got {}", crate::value::fmt_num(a))));
            }
        }
        "ngon" => {
            if args.num("n").unwrap_or(0.0) < 3.0 {
                return Err(ty(sp, "ngon: `n` must be 3 or more".into()));
            }
            if one_of(&args, &["d", "flats"]).len() != 1 {
                return Err(argerr(sp, "ngon() needs either `d=` (across corners) or `flats=` (across flats)".into()));
            }
        }
        "square" | "cube" | "wedge" => {
            let size = args.nums("size").map(|s| s.to_vec()).unwrap_or_default();
            if size.iter().any(|x| *x <= 0.0) {
                return Err(ty(sp, format!("{name}: every size must be greater than 0, got {}", args.get("size").unwrap().repr())));
            }
            if args.has("r") && args.has("chamfer") {
                return Err(argerr(sp, format!("{name}() takes `r=` or `chamfer=`, not both")));
            }
            if name == "square" {
                for k in ["r", "chamfer"] {
                    if let Some(Value::Nums(n)) = args.get(k) {
                        if n.len() != 4 {
                            return Err(ty(sp, format!("square: `{k}` is one number or four, one per corner; got {}", n.len())));
                        }
                    }
                }
            }
        }
        "cylinder" => finish_cylinder(&mut args, sp)?,
        "tube" => {
            if args.num("wall").unwrap() * 2.0 >= args.num("d").unwrap() {
                return Err(ty(sp, "tube: `wall` must be less than half of `d`, or there is no hole".into()));
            }
        }
        "torus" => {
            if args.num("tube").unwrap() >= args.num("d").unwrap() {
                return Err(ty(sp, "torus: `tube` (the tube's diameter) must be less than `d` (the ring's diameter)".into()));
            }
        }
        "capsule" | "slot" => {
            if args.get("from") == args.get("to") {
                return Err(ty(sp, format!("{name}: `from` and `to` are the same point")));
            }
        }
        "band" => {
            if args.num("a") == args.num("b") {
                return Err(ty(sp, "band: `a` and `b` are the same offset, so the ring has no width".into()));
            }
            if let Some(Value::Outline(o)) = args.get("outline") {
                if !o.closed {
                    return Err(ty(sp, "band: the outline must be closed".into()));
                }
            }
        }
        "thread" => {
            if let Some(l) = args.vec2("lead_in") {
                if l[0] < 0.0 || l[1] < 0.0 {
                    return Err(ty(sp, format!("thread: `lead_in` is a length or [bottom, top] lengths, 0 or more, got {}", args.get("lead_in").unwrap().repr())));
                }
                if l[0] + l[1] > args.num("h").unwrap_or(f64::INFINITY) + 1e-9 {
                    return Err(ty(sp, format!("thread: the lead-ins need {} mm together, but `h` is {}", fmt_num(l[0] + l[1]), fmt_num(args.num("h").unwrap()))));
                }
            }
            if args.num("starts").map_or(false, |s| s > 64.0) {
                return Err(ty(sp, "thread: `starts` goes from 1 to 64".into()));
            }
        }
        "polygon" => {
            if matches!(args.get("points"), Some(Value::Outline(o)) if !o.closed) {
                return Err(ty(sp, "polygon: this outline is open (`closed=false`), which makes a path, not an area; drop `closed=false` to fill it".into()));
            }
            let n = args.get("points").and_then(|p| p.as_points2()).map_or(0, |p| p.len());
            if n < 3 {
                return Err(ty(sp, format!("polygon: needs at least 3 points, got {n}")));
            }
            if let Some(paths) = args.get("paths") {
                for (fi, face) in faces_iter(paths).iter().enumerate() {
                    if let Some(bad) = face.iter().find(|i| **i >= n as f64) {
                        return Err(Diagnostic::new(ErrorKind::Index, sp, format!("polygon: path {fi} uses point {bad}, but there are only {n} points (0..{})", n - 1)));
                    }
                }
            }
        }
        "polyhedron" => {
            let n = match args.get("points") {
                Some(Value::Mat(m)) => m.rows(),
                _ => 0,
            };
            let faces = faces_iter(args.get("faces").unwrap());
            if n < 4 || faces.len() < 4 {
                return Err(ty(sp, format!("polyhedron: a solid needs at least 4 points and 4 faces, got {n} points and {} faces", faces.len())));
            }
            for (fi, face) in faces.iter().enumerate() {
                if face.len() < 3 {
                    return Err(ty(sp, format!("polyhedron: face {fi} has {} points; a face needs at least 3", face.len())));
                }
                if let Some(bad) = face.iter().find(|i| **i >= n as f64) {
                    return Err(Diagnostic::new(ErrorKind::Index, sp, format!("polyhedron: face {fi} uses point {bad}, but there are only {n} points (0..{})", n - 1)));
                }
            }
        }
        "text" => {
            for k in ["language", "script"] {
                if args.has(k) {
                    return Err(argerr(sp, format!("text: `{k}=` is not supported yet; leave it out")));
                }
            }
            check_enum(name, "halign", &args, &["left", "center", "right"], sp)?;
            check_enum(name, "valign", &args, &["top", "center", "baseline", "bottom"], sp)?;
            check_enum(name, "direction", &args, &["ltr", "rtl", "ttb", "btt"], sp)?;
        }
        "offset" => {
            if one_of(&args, &["r", "delta"]).len() != 1 {
                return Err(argerr(sp, "offset() needs either `r=` (round corners) or `delta=` (sharp corners)".into()));
            }
        }
        "import" => {
            let file = args.str("file").unwrap().to_string();
            let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
            dim = match ext.as_str() {
                "stl" | "3mf" | "obj" => Dim::D3,
                "svg" | "dxf" => Dim::D2,
                _ => return Err(ty(sp, format!("import: \"{file}\" is not a supported file type; import reads STL, 3MF, OBJ, SVG and DXF"))),
            };
            args.set("path", Value::str(&(f.resolve)(&file)));
        }
        "linear_extrude" => {
            if args.has("chamfer") && args.has("fillet") {
                return Err(argerr(sp, "linear_extrude() takes `chamfer=` or `fillet=`, not both".into()));
            }
        }
        "rotate_extrude" => {
            let a = args.num("angle").unwrap();
            if a == 0.0 || a.abs() > 360.0 {
                return Err(ty(sp, format!("rotate_extrude: `angle` must be between -360 and 360 and not 0, got {}", crate::value::fmt_num(a))));
            }
        }
        "loft" => finish_loft(&mut args, sp)?,
        "sweep" | "pipe" => {
            let key = if name == "sweep" { "path" } else { "points" };
            let n = args.get(key).and_then(|p| p.as_points3()).map_or(0, |p| p.len());
            if n < 2 {
                return Err(ty(sp, format!("{name}: the path needs at least 2 points, got {n}")));
            }
            if name == "pipe" {
                if let Some(w) = args.num("wall") {
                    if w * 2.0 >= args.num("d").unwrap() {
                        return Err(ty(sp, "pipe: `wall` must be less than half of `d`".into()));
                    }
                }
            }
        }
        "strut" => {
            let n = args.get("points").and_then(|p| p.as_points3()).map_or(0, |p| p.len());
            if n < 2 {
                return Err(ty(sp, format!("strut: `points` needs at least 2 points, got {n}")));
            }
            for key in ["d", "wide"] {
                let Some(v) = args.get(key) else { continue };
                let list = v.as_num().map(|x| vec![x; n]).or_else(|| v.as_nums().map(|l| l.to_vec()));
                let Some(list) = list.filter(|l| l.iter().all(|x| *x > 0.0 && x.is_finite())) else {
                    return Err(ty(sp, format!("strut: `{key}` is a size in mm above 0, or a list with one for every point, got {}", v.describe())));
                };
                if list.len() != n {
                    return Err(ty(sp, format!("strut: `{key}` has {} sizes for {n} points; give one number for all, or one per point", list.len())));
                }
            }
            if !args.has("wide") && (args.has("across") || args.has("edge")) {
                return Err(argerr(sp, "strut: `across` and `edge` are for a rib: give `wide`, its width, too".into()));
            }
        }
        "patch" => {
            let ok = match args.get("grid") {
                Some(Value::List(rows)) if rows.len() >= 2 => {
                    let n = match &rows[0] {
                        Value::Mat(m) if m.cols == 3 => m.rows(),
                        _ => 0,
                    };
                    n >= 2 && rows.iter().all(|r| matches!(r, Value::Mat(m) if m.cols == 3 && m.rows() == n))
                }
                _ => false,
            };
            if !ok {
                return Err(ty(sp, "patch: `grid` must be rows of [x, y, z] points, at least 2 by 2, every row the same length".into()));
            }
        }
        "shell" => {
            check_enum(name, "open", &args, &["top", "bottom", "both", "none"], sp)?;
            let mut k = &kids[0];
            let single = kids.len() == 1;
            while is_passthrough(k.op) && k.children.len() == 1 {
                k = &k.children[0];
            }
            if !single || !matches!(k.op, "linear_extrude" | "loft") {
                return Err(geo(
                    sp,
                    format!("shell() hollows one linear_extrude() or loft(); `{}` (line {}) is neither, and hollowing it isn't reliable", k.op, (f.line_of)(k.src)),
                ));
            }
        }
        "rotate" => {
            if args.has("v") && !matches!(args.get("a"), Some(Value::Num(_))) {
                return Err(argerr(sp, "rotate(): with an axis `v`, `a` is one angle, not a list".into()));
            }
            if args.vec3("v") == Some([0.0; 3]) {
                return Err(ty(sp, "rotate: the axis `v` is [0, 0, 0]".into()));
            }
            if dim == Dim::D2 {
                let flat = match (args.get("a"), args.vec3("v")) {
                    (Some(Value::Num(_)), None) => true,
                    (Some(Value::Num(_)), Some(v)) => v[0] == 0.0 && v[1] == 0.0,
                    _ => args.vec3("a").map_or(true, |a| a[0] == 0.0 && a[1] == 0.0),
                };
                if !flat {
                    return Err(geo(sp, "rotate: a 2D shape stays in the XY plane, so it can only turn about Z; extrude it first, then rotate the solid".into()));
                }
            }
        }
        "translate" if dim == Dim::D2 => {
            if args.vec3("v").map_or(false, |v| v[2] != 0.0) {
                return Err(geo(sp, "translate: a 2D shape stays in the XY plane, so it cannot move along Z; extrude it first, then move the solid".into()));
            }
        }
        "scale" => {
            let v = args.vec3("v").unwrap();
            if v.iter().any(|x| *x == 0.0) {
                return Err(ty(sp, format!("scale: a factor of 0 flattens the shape to nothing, got {}", args.get("v").unwrap().repr())));
            }
            if dim == Dim::D2 && v[2] != 1.0 {
                args.set("v", Value::vec3([v[0], v[1], 1.0]));
            }
        }
        "mirror" => {
            if args.vec3("v") == Some([0.0; 3]) {
                return Err(ty(sp, "mirror: the normal `v` is [0, 0, 0]".into()));
            }
        }
        "color" => {
            if let Some(a) = args.remove("alpha") {
                let a = a.as_num().unwrap();
                if !(0.0..=1.0).contains(&a) {
                    return Err(ty(sp, "color: `alpha` goes from 0 to 1".into()));
                }
                let mut c = args.nums("c").unwrap().to_vec();
                c[3] = a;
                args.set("c", Value::nums(c));
            }
        }
        "place" => {
            if args.frames("f").is_empty() {
                return Ok(None);
            }
        }
        "wrap" => {}
        _ => {}
    }
    Ok(Some(Node { op: name, args, children: kids, src: f.src, dim, fe: f.fe, fn_: f.fn_, highlight: false }))
}

/// Cylinder arguments in, `h`, `r1`, `r2`, `center` (and `round`, `chamfer`, `from`, `to`) out.
///
/// `r=` is the edge rounding when a diameter is given, and the radius when none is
/// (the habit from OpenSCAD, which the test designs rely on).
fn finish_cylinder(args: &mut Args, sp: Span) -> Result<()> {
    let from_to = one_of(args, &["from", "to"]).len();
    if from_to == 1 {
        return Err(argerr(sp, "cylinder() needs both `from=` and `to=`, or neither".into()));
    }
    if from_to == 2 {
        if args.has("h") {
            return Err(argerr(sp, "cylinder(): with `from=` and `to=` the height is the distance between them; leave `h` out".into()));
        }
        let (a, b) = (args.vec3("from").unwrap(), args.vec3("to").unwrap());
        let h = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
        if h == 0.0 {
            return Err(ty(sp, "cylinder: `from` and `to` are the same point".into()));
        }
        args.set("h", Value::Num(h));
        if args.bool("center") {
            return Err(argerr(sp, "cylinder(): `center` has no meaning with `from=` and `to=`".into()));
        }
    } else if !args.has("h") {
        return Err(argerr(sp, "cylinder() needs a height `h`".into()));
    }
    let g = |n: &str| args.num(n);
    let (d, r, d1, d2, r1, r2) = (g("d"), g("r"), g("d1"), g("d2"), g("r1"), g("r2"));
    let ends = d1.is_some() || d2.is_some() || r1.is_some() || r2.is_some();
    if d.is_some() && ends {
        return Err(argerr(sp, "cylinder(): give `d` for a straight cylinder, or `d1` and `d2` for a cone, not both".into()));
    }
    if (d1.is_some() && r1.is_some()) || (d2.is_some() && r2.is_some()) {
        return Err(argerr(sp, "cylinder(): an end takes a diameter or a radius, not both".into()));
    }
    let (bottom, top, round);
    if let Some(d) = d {
        bottom = d / 2.0;
        top = d / 2.0;
        round = r;
    } else if ends {
        let b = d1.map(|x| x / 2.0).or(r1);
        let t = d2.map(|x| x / 2.0).or(r2);
        match (b, t) {
            (Some(b), Some(t)) => {
                bottom = b;
                top = t;
            }
            _ => return Err(argerr(sp, "cylinder(): a cone needs both ends, `d1` (bottom) and `d2` (top)".into())),
        }
        round = r;
    } else if let Some(r) = r {
        bottom = r;
        top = r;
        round = None;
    } else {
        return Err(argerr(sp, "cylinder() needs a diameter `d`".into()));
    }
    if bottom == 0.0 && top == 0.0 {
        return Err(ty(sp, "cylinder: both ends have zero size".into()));
    }
    if round.is_some() && args.has("chamfer") {
        return Err(argerr(sp, "cylinder() takes edge rounding `r=` or `chamfer=`, not both".into()));
    }
    // an edge treatment has to fit on the rim and in the height
    let height = match (args.vec3("from"), args.vec3("to")) {
        (Some(a), Some(b)) => Some(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt()),
        _ => args.num("h"),
    };
    for (what, e) in [("rounding `r`", round), ("`chamfer`", args.num("chamfer"))] {
        let Some(e) = e else { continue };
        let widest = bottom.max(top);
        if e > widest + 1e-9 {
            return Err(ty(sp, format!("cylinder: the {what} of {} does not fit a radius of {}", fmt_num(e), fmt_num(widest))));
        }
        if let Some(h) = height {
            if 2.0 * e > h + 1e-9 {
                return Err(ty(sp, format!("cylinder: the {what} of {} on both rims does not fit a height of {}", fmt_num(e), fmt_num(h))));
            }
        }
    }
    for k in ["d", "r", "d1", "d2", "r1", "r2"] {
        args.remove(k);
    }
    args.set("r1", Value::Num(bottom));
    args.set("r2", Value::Num(top));
    if let Some(r) = round {
        if r > 0.0 {
            args.set("round", Value::Num(r));
        }
    }
    Ok(())
}

/// `loft([[z, outline], ...])`: at least two sections, each `[z or frame, outline or points]`.
/// Outlines must have equal corner counts; plain point lists equal point counts.
fn finish_loft(args: &mut Args, sp: Span) -> Result<()> {
    let secs = match args.get("sections").and_then(|s| s.elements()) {
        Some(e) if e.len() >= 2 => e,
        _ => return Err(ty(sp, "loft: needs a list of at least 2 sections, each `[z, outline]`".into())),
    };
    let mut counts: Vec<(bool, usize)> = Vec::new();
    for (i, s) in secs.iter().enumerate() {
        let pair = match s {
            Value::List(p) if p.len() == 2 => p,
            other => return Err(ty(sp, format!("loft: section {i} must be `[z, outline]` or `[frame, outline]`, got {}", other.describe()))),
        };
        match &pair[0] {
            Value::Num(z) if z.is_finite() => {}
            Value::Frame(_) => {}
            other => return Err(ty(sp, format!("loft: section {i} starts with {}; it must start with a height or a frame", other.describe()))),
        }
        match &pair[1] {
            Value::Outline(o) => {
                if !o.closed {
                    return Err(ty(sp, format!("loft: the outline of section {i} is open; sections must be closed")));
                }
                counts.push((true, o.items.len()))
            }
            Value::Mat(m) if m.cols == 2 && m.rows() >= 3 => counts.push((false, m.rows())),
            other => return Err(ty(sp, format!("loft: section {i} needs an outline or a list of [x, y] points, got {}", other.describe()))),
        }
    }
    let first = counts[0];
    for (i, c) in counts.iter().enumerate() {
        if c.0 != first.0 {
            return Err(ty(sp, format!("loft: section 0 is {} and section {i} is {}; use one kind for all sections", kind(first.0), kind(c.0))));
        }
        if c.1 != first.1 {
            return Err(ty(
                sp,
                if first.0 {
                    format!("loft: outlines are matched corner to corner, but section 0 has {} corners and section {i} has {}", first.1, c.1)
                } else {
                    format!("loft: plain point lists are joined in order and must have equal counts, but section 0 has {} points and section {i} has {}", first.1, c.1)
                },
            ));
        }
    }
    fn kind(o: bool) -> &'static str {
        if o {
            "an outline"
        } else {
            "a plain point list"
        }
    }
    Ok(())
}
