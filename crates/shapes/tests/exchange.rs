mod common;
use common::*;
use reopenscad_shapes::*;
use std::collections::HashMap;
use std::time::Instant;

// ---- a small JSON reader, enough to read our own GLB back ----
#[derive(Debug, Clone, PartialEq)]
enum J {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<J>),
    Obj(Vec<(String, J)>),
}
impl J {
    fn get(&self, k: &str) -> &J {
        match self {
            J::Obj(o) => o.iter().find(|(n, _)| n == k).map(|(_, v)| v).unwrap_or(&J::Null),
            _ => &J::Null,
        }
    }
    fn arr(&self) -> &[J] {
        match self {
            J::Arr(a) => a,
            _ => &[],
        }
    }
    fn num(&self) -> f64 {
        match self {
            J::Num(n) => *n,
            other => panic!("not a number: {other:?}"),
        }
    }
    fn str(&self) -> &str {
        match self {
            J::Str(s) => s,
            other => panic!("not a string: {other:?}"),
        }
    }
}
fn parse(s: &[u8], i: &mut usize) -> J {
    let ws = |i: &mut usize| {
        while *i < s.len() && (s[*i] as char).is_whitespace() {
            *i += 1;
        }
    };
    ws(i);
    let v = match s[*i] {
        b'{' => {
            *i += 1;
            let mut o = Vec::new();
            loop {
                ws(i);
                if s[*i] == b'}' {
                    *i += 1;
                    break;
                }
                let J::Str(k) = parse(s, i) else { panic!("key") };
                ws(i);
                assert_eq!(s[*i], b':');
                *i += 1;
                o.push((k, parse(s, i)));
                ws(i);
                if s[*i] == b',' {
                    *i += 1;
                }
            }
            J::Obj(o)
        }
        b'[' => {
            *i += 1;
            let mut a = Vec::new();
            loop {
                ws(i);
                if s[*i] == b']' {
                    *i += 1;
                    break;
                }
                a.push(parse(s, i));
                ws(i);
                if s[*i] == b',' {
                    *i += 1;
                }
            }
            J::Arr(a)
        }
        b'"' => {
            *i += 1;
            let mut bytes = Vec::new();
            while s[*i] != b'"' {
                if s[*i] == b'\\' {
                    *i += 1;
                    match s[*i] {
                        b'n' => bytes.push(b'\n'),
                        b't' => bytes.push(b'\t'),
                        b'r' => bytes.push(b'\r'),
                        b'u' => {
                            let code = u32::from_str_radix(std::str::from_utf8(&s[*i + 1..*i + 5]).unwrap(), 16).unwrap();
                            bytes.extend(char::from_u32(code).unwrap().to_string().bytes());
                            *i += 4;
                        }
                        c => bytes.push(c),
                    }
                } else {
                    bytes.push(s[*i]);
                }
                *i += 1;
            }
            *i += 1;
            J::Str(String::from_utf8(bytes).unwrap())
        }
        b't' => {
            *i += 4;
            J::Bool(true)
        }
        b'f' => {
            *i += 5;
            J::Bool(false)
        }
        b'n' => {
            *i += 4;
            J::Null
        }
        _ => {
            let start = *i;
            while *i < s.len() && matches!(s[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                *i += 1;
            }
            J::Num(std::str::from_utf8(&s[start..*i]).unwrap().parse().unwrap())
        }
    };
    ws(i);
    v
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

#[test]
fn glb() {
    let t = Tess::with_fn(24);
    let a = cube(&CubeParams::new([10.0, 20.0, 30.0]), &t, 1).unwrap();
    let b = sphere(5.0, &t, 2).unwrap();
    let odd_name = "lid \"A\" \\ Æ日本\n";
    let none = Mesh::default();
    let parts: Vec<ExportPart> = vec![
        ("body", &a, [1.0, 0.5, 0.0, 1.0], Affine::translation([0.0; 3])),
        (odd_name, &b, [0.2, 0.4, 0.6, 0.5], Affine::translation([40.0, 0.0, 0.0])),
        ("mirrored", &a, [1.0; 4], Affine::mirroring([1.0, 0.0, 0.0]).unwrap()),
        ("nothing", &none, [1.0; 4], Affine::translation([0.0; 3])),
    ];
    let bytes = write_glb(&parts);
    // container
    assert_eq!(&bytes[0..4], b"glTF");
    assert_eq!((u32_at(&bytes, 4), u32_at(&bytes, 8) as usize), (2, bytes.len()));
    let json_len = u32_at(&bytes, 12) as usize;
    assert_eq!((u32_at(&bytes, 16), json_len % 4), (0x4E4F534A, 0));
    let json = &bytes[20..20 + json_len];
    let bin_at = 20 + json_len;
    let bin_len = u32_at(&bytes, bin_at) as usize;
    assert_eq!((u32_at(&bytes, bin_at + 4), bin_len % 4, bin_at + 8 + bin_len), (0x004E4942, 0, bytes.len()));
    let bin = &bytes[bin_at + 8..];
    let mut i = 0;
    let doc = parse(json, &mut i);
    assert!(json[i..].iter().all(|c| *c == b' '));
    assert_eq!(doc.get("asset").get("version").str(), "2.0");
    assert_eq!(doc.get("buffers").arr()[0].get("byteLength").num() as usize, bin_len);
    // nodes: three parts under one root
    let nodes = doc.get("nodes").arr();
    assert_eq!(nodes.len(), 4);
    let root = doc.get("scenes").arr()[0].get("nodes").arr()[0].num() as usize;
    assert_eq!(nodes[root].get("children").arr().len(), 3);
    assert_eq!(nodes[root].get("matrix").arr().len(), 16);
    assert_eq!(nodes[1].get("name").str(), odd_name);
    let (accessors, views, meshes, materials) = (doc.get("accessors").arr(), doc.get("bufferViews").arr(), doc.get("meshes").arr(), doc.get("materials").arr());
    assert_eq!((meshes.len(), materials.len(), accessors.len(), views.len()), (3, 3, 6, 6));
    assert_eq!(materials[1].get("alphaMode").str(), "BLEND");
    assert_eq!(materials[0].get("alphaMode"), &J::Null);
    let col = materials[0].get("pbrMetallicRoughness").get("baseColorFactor").arr();
    assert!((col[0].num() - 1.0).abs() < 1e-6 && (col[1].num() - 0.214).abs() < 1e-3 && col[2].num() == 0.0);
    for (pi, (mesh, shift, mirrored)) in [(&a, 0.0, false), (&b, 40.0, false), (&a, 0.0, true)].into_iter().enumerate() {
        let prim = &meshes[pi].get("primitives").arr()[0];
        assert_eq!(prim.get("mode").num(), 4.0);
        assert_eq!(nodes[pi].get("mesh").num() as usize, pi);
        let read = |name: &str| -> (Vec<[f32; 3]>, &J) {
            let acc = &accessors[prim.get("attributes").get(name).num() as usize];
            assert_eq!((acc.get("componentType").num(), acc.get("type").str()), (5126.0, "VEC3"));
            let view = &views[acc.get("bufferView").num() as usize];
            let (off, len, count) = (view.get("byteOffset").num() as usize, view.get("byteLength").num() as usize, acc.get("count").num() as usize);
            assert!(off % 4 == 0 && off + len <= bin_len && len == count * 12);
            assert_eq!(view.get("target").num(), 34962.0);
            ((0..count).map(|k| [f32_at(bin, off + k * 12), f32_at(bin, off + k * 12 + 4), f32_at(bin, off + k * 12 + 8)]).collect(), acc)
        };
        let (pos, pacc) = read("POSITION");
        let (nrm, _) = read("NORMAL");
        assert_eq!(pos.len(), mesh.tris.len() * 3);
        // min / max are exact
        for k in 0..3 {
            let (lo, hi) = pos.iter().fold((f32::MAX, f32::MIN), |m, p| (m.0.min(p[k]), m.1.max(p[k])));
            assert_eq!((pacc.get("min").arr()[k].num() as f32, pacc.get("max").arr()[k].num() as f32), (lo, hi));
        }
        // flat normals, unit, on the side the triangle turns; the solid is outward
        let mut volume = 0.0f64;
        for (tri, n) in pos.chunks(3).zip(nrm.chunks(3)) {
            let p: Vec<[f64; 3]> = tri.iter().map(|q| [q[0] as f64, q[1] as f64, q[2] as f64]).collect();
            let (u, v) = ([p[1][0] - p[0][0], p[1][1] - p[0][1], p[1][2] - p[0][2]], [p[2][0] - p[0][0], p[2][1] - p[0][1], p[2][2] - p[0][2]]);
            let c = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            assert!(n[0] == n[1] && n[1] == n[2]);
            for k in 0..3 {
                assert!((c[k] / l - n[0][k] as f64).abs() < 1e-4);
            }
            volume += (p[0][0] * (p[1][1] * p[2][2] - p[1][2] * p[2][1]) - p[0][1] * (p[1][0] * p[2][2] - p[1][2] * p[2][0]) + p[0][2] * (p[1][0] * p[2][1] - p[1][1] * p[2][0])) / 6.0;
        }
        assert!((volume / mesh.volume() - 1.0).abs() < 1e-4, "{volume}");
        let cx = pos.iter().map(|p| p[0] as f64).sum::<f64>() / pos.len() as f64;
        if mirrored {
            assert!(cx < 0.0);
        } else if shift > 0.0 {
            assert!((cx - shift).abs() < 1e-3);
        }
    }
    // nothing at all is still a valid file
    let empty = write_glb(&[]);
    assert_eq!(u32_at(&empty, 8) as usize, empty.len());
    let mut i = 0;
    let doc = parse(&empty[20..], &mut i);
    assert_eq!(doc.get("buffers"), &J::Null);
    if let Ok(dir) = std::env::var("EXCHANGE_DUMP") {
        std::fs::write(format!("{dir}/test.glb"), &bytes).unwrap();
    }
    let big = sphere(50.0, &Tess::with_fe(0.002), 1).unwrap();
    let t0 = Instant::now();
    let out = write_glb(&[("ball", &big, [1.0; 4], Affine::translation([0.0; 3]))]);
    println!("GLB of {} triangles: {} bytes in {:?}", big.tris.len(), out.len(), t0.elapsed());
}

// ---- STEP read back ----
struct Step {
    /// id -> (type, arguments as written)
    ents: HashMap<u32, (String, String)>,
}
impl Step {
    fn read(bytes: &[u8]) -> Step {
        let text = std::str::from_utf8(bytes).unwrap();
        assert!(text.starts_with("ISO-10303-21;\nHEADER;\n") && text.ends_with("ENDSEC;\nEND-ISO-10303-21;\n"));
        assert!(text.contains("FILE_SCHEMA(('AUTOMOTIVE_DESIGN"));
        let data = &text[text.find("DATA;\n").unwrap() + 6..text.rfind("ENDSEC;").unwrap()];
        let mut ents = HashMap::new();
        for line in data.lines() {
            assert!(line.starts_with('#') && line.ends_with(';'), "{line}");
            let eq = line.find('=').unwrap();
            let id: u32 = line[1..eq].parse().unwrap();
            let body = &line[eq + 1..line.len() - 1];
            let open = body.find('(').unwrap();
            assert!(ents.insert(id, (body[..open].to_string(), body[open..].to_string())).is_none());
        }
        Step { ents }
    }
    fn count(&self, ty: &str) -> usize {
        self.ents.values().filter(|e| e.0 == ty).count()
    }
    fn refs(args: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let b = args.as_bytes();
        let mut i = 0;
        let mut quoted = false;
        while i < b.len() {
            if b[i] == b'\'' {
                quoted = !quoted;
            }
            if b[i] == b'#' && !quoted {
                let s = i + 1;
                i = s;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
                out.push(args[s..i].parse().unwrap());
            } else {
                i += 1;
            }
        }
        out
    }
    /// The checks every file must pass; returns (faces, edges, vertices, hole loops).
    fn check(&self) -> (usize, usize, usize, usize) {
        // every reference resolves
        for (id, (_, args)) in &self.ents {
            for r in Step::refs(args) {
                assert!(self.ents.contains_key(&r), "#{id} refers to missing #{r}");
            }
        }
        // every edge curve is used exactly twice, once each way
        let mut uses: HashMap<u32, [u32; 2]> = HashMap::new();
        for (ty, args) in self.ents.values() {
            if ty == "ORIENTED_EDGE" {
                let e = Step::refs(args)[0];
                assert_eq!(self.ents[&e].0, "EDGE_CURVE");
                uses.entry(e).or_default()[usize::from(args.ends_with(".T.)"))] += 1;
            }
        }
        assert_eq!(uses.len(), self.count("EDGE_CURVE"));
        assert!(uses.values().all(|u| *u == [1, 1]));
        // loops are closed chains: each oriented edge ends where the next starts
        for (ty, args) in self.ents.values() {
            if ty != "EDGE_LOOP" {
                continue;
            }
            let ends: Vec<(u32, u32)> = Step::refs(args)
                .iter()
                .map(|oe| {
                    let (_, a) = &self.ents[oe];
                    let ec = Step::refs(a)[0];
                    let r = Step::refs(&self.ents[&ec].1);
                    if a.ends_with(".T.)") {
                        (r[0], r[1])
                    } else {
                        (r[1], r[0])
                    }
                })
                .collect();
            assert!(ends.len() >= 3);
            for k in 0..ends.len() {
                assert_eq!(ends[k].1, ends[(k + 1) % ends.len()].0);
            }
        }
        // every face has exactly one outer bound and lies in its plane; every face is in exactly one shell
        let mut in_shell: HashMap<u32, u32> = HashMap::new();
        for (ty, args) in self.ents.values() {
            if ty == "CLOSED_SHELL" {
                for f in Step::refs(args) {
                    *in_shell.entry(f).or_default() += 1;
                }
            }
        }
        for (id, (ty, args)) in &self.ents {
            if ty != "ADVANCED_FACE" {
                continue;
            }
            assert_eq!(in_shell.get(id), Some(&1));
            let r = Step::refs(args);
            let outer = r.iter().filter(|x| self.ents[*x].0 == "FACE_OUTER_BOUND").count();
            assert_eq!(outer, 1);
            assert_eq!(self.ents[r.last().unwrap()].0, "PLANE");
        }
        // every shell belongs to a solid
        let shells_used: usize = self
            .ents
            .values()
            .filter(|e| e.0 == "MANIFOLD_SOLID_BREP" || e.0 == "BREP_WITH_VOIDS" || e.0 == "ORIENTED_CLOSED_SHELL")
            .map(|e| Step::refs(&e.1).iter().filter(|r| self.ents[*r].0 == "CLOSED_SHELL").count())
            .sum();
        assert_eq!(shells_used, self.count("CLOSED_SHELL"));
        (self.count("ADVANCED_FACE"), self.count("EDGE_CURVE"), self.count("VERTEX_POINT"), self.count("FACE_BOUND"))
    }
}

fn one<'a>(name: &'a str, m: &'a Mesh) -> Vec<ExportPart<'a>> {
    vec![(name, m, [0.8, 0.2, 0.2, 1.0], Affine::translation([0.0; 3]))]
}

#[test]
fn step() {
    let t = Tess::with_fn(16);
    let c = cube(&CubeParams::new([10.0, 20.0, 30.0]), &t, 1).unwrap();
    let s = Step::read(&write_step(&one("cube", &c)).unwrap());
    assert_eq!(s.check(), (6, 12, 8, 0));
    assert_eq!((s.count("MANIFOLD_SOLID_BREP"), s.count("CLOSED_SHELL"), s.count("PLANE"), s.count("STYLED_ITEM")), (1, 1, 6, 1));
    assert!(s.ents.values().any(|e| e.0 == "MANIFOLD_SOLID_BREP" && e.1.starts_with("('cube'")));
    // turned any way it is still six faces
    let turned: Vec<ExportPart> = vec![("turned", &c, [1.0; 4], Affine::rotation_euler([31.0, 17.0, 55.0]))];
    assert_eq!(Step::read(&write_step(&turned).unwrap()).check(), (6, 12, 8, 0));
    let mirrored: Vec<ExportPart> = vec![("m", &c, [1.0; 4], Affine::mirroring([1.0, 1.0, 0.0]).unwrap())];
    assert_eq!(Step::read(&write_step(&mirrored).unwrap()).check(), (6, 12, 8, 0));
    // a cube with a round hole: 6 flat sides, 16 facets, two hole loops; genus 1
    let drill = translate(&cylinder(&CylinderParams::new(40.0, 3.0), &t, 2).unwrap(), [5.0, 10.0, -5.0]).unwrap();
    let holed = reopenscad_geom::boolean(&c, &drill, reopenscad_geom::Op::Difference).unwrap();
    let s = Step::read(&write_step(&one("holed", &holed)).unwrap());
    let (f, e, v, h) = s.check();
    assert_eq!((f, e, v, h), (22, 60, 40, 2));
    assert_eq!(v as i64 - e as i64 + f as i64 - h as i64, 0);
    // a blind hole: a hole loop on one side only, and a floor
    let blind = reopenscad_geom::boolean(&c, &translate(&drill, [0.0, 0.0, 25.0]).unwrap(), reopenscad_geom::Op::Difference).unwrap();
    let (f, e, v, h) = Step::read(&write_step(&one("blind", &blind)).unwrap()).check();
    assert_eq!((f, h, v as i64 - e as i64 + f as i64 - h as i64), (23, 1, 2));
    // a closed hollow box: one solid with a void
    let sq = square(&SquareParams::new([40.0, 30.0]), &t).unwrap();
    let hollow = shell_extrude(&sq, &LinearExtrudeParams::new(20.0), 2.0, ShellOpen::None, &t, 1).unwrap();
    let s = Step::read(&write_step(&one("hollow", &hollow)).unwrap());
    assert_eq!(s.check(), (12, 24, 16, 0));
    assert_eq!((s.count("BREP_WITH_VOIDS"), s.count("MANIFOLD_SOLID_BREP"), s.count("ORIENTED_CLOSED_SHELL"), s.count("CLOSED_SHELL")), (1, 0, 1, 2));
    // an open one: the rim is a face with a hole
    let cup = shell_extrude(&sq, &LinearExtrudeParams::new(20.0), 2.0, ShellOpen::Top, &t, 1).unwrap();
    assert_eq!(Step::read(&write_step(&one("cup", &cup)).unwrap()).check(), (11, 24, 16, 1));
    // two bodies in one part, two parts in one file
    let mut two = c.clone();
    let far = translate(&c, [50.0, 0.0, 0.0]).unwrap();
    let base = two.verts.len() as u32;
    two.verts.extend(&far.verts);
    two.tris.extend(far.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    two.src.extend(&far.src);
    let parts: Vec<ExportPart> = vec![("pair", &two, [1.0; 4], Affine::translation([0.0; 3])), ("Größe 'x'", &holed, [0.0, 0.0, 1.0, 1.0], Affine::translation([0.0, 60.0, 0.0]))];
    let bytes = write_step(&parts).unwrap();
    let s = Step::read(&bytes);
    assert_eq!(s.check(), (12 + 22, 24 + 60, 16 + 40, 2));
    assert_eq!((s.count("MANIFOLD_SOLID_BREP"), s.count("STYLED_ITEM"), s.count("ADVANCED_BREP_SHAPE_REPRESENTATION")), (3, 3, 1));
    assert!(std::str::from_utf8(&bytes).unwrap().contains("'Gr\\X2\\00F600DF\\X0\\e ''x'''"));
    // lettering: flat top and bottom with the counters as holes
    let f = Fonts::bundled_only();
    let label = text(&TextParams::new("B8").font("Liberation Sans:style=Bold"), &f, &Tess::default()).unwrap();
    let solid = linear_extrude(&label, &LinearExtrudeParams::new(2.0), &Tess::default(), 1).unwrap();
    let s = Step::read(&write_step(&one("B8", &solid)).unwrap());
    let (f, _, _, h) = s.check();
    assert_eq!((s.count("MANIFOLD_SOLID_BREP"), h), (2, 8));
    assert!(f < solid.tris.len() / 2);
    // a union at an angle keeps its big faces whole
    let u = reopenscad_geom::boolean(&c, &transform(&c, &Affine::rotation_euler([20.0, 30.0, 40.0])).unwrap(), reopenscad_geom::Op::Union).unwrap();
    let s = Step::read(&write_step(&one("union", &u)).unwrap());
    let (f, ..) = s.check();
    println!("union of two cubes at an angle: {} triangles -> {f} faces", u.tris.len());
    assert!(f <= 12 + 12);
    // not a solid: refused
    let mut open = c.clone();
    open.tris.pop();
    open.src.pop();
    assert!(write_step(&one("open", &open)).unwrap_err().message.contains("not a closed solid"));
    assert_eq!(Step::read(&write_step(&[]).unwrap()).count("SHAPE_REPRESENTATION"), 1);
    if let Ok(dir) = std::env::var("EXCHANGE_DUMP") {
        std::fs::write(format!("{dir}/test.step"), &bytes).unwrap();
    }
    // results of booleans with rounded coordinates: split pieces cut at an angle, a chamfered shell, a wrapped label
    let bar = cylinder(&CylinderParams::new(60.0, 12.0), &Tess::default(), 1).unwrap();
    let pieces = split(&bar, &[Frame::new([0.0, 0.0, 30.0], [35.0, 20.0, 0.0]).unwrap()], &SplitParams::new(2, 0.2), &Tess::default(), 9).unwrap();
    let cone = cylinder(&CylinderParams::cone(30.0, 20.0, 2.0), &Tess::default(), 1).unwrap();
    let cone_pieces = split(&cone, &[Frame::new([0.0, 0.0, 5.0], [0.0; 3]).unwrap()], &SplitParams::new(3, 0.2), &Tess::default(), 9).unwrap();
    let can = shell_extrude(&circle(20.0, &Tess::default()).unwrap(), &LinearExtrudeParams::new(30.0).fillet(3.0, 3.0), 1.6, ShellOpen::Both, &Tess::default(), 1).unwrap();
    let tray = shell_extrude(&sq, &LinearExtrudeParams::new(20.0).chamfer(3.0, 1.0), 2.0, ShellOpen::Top, &Tess::default(), 1).unwrap();
    let mut hard: Vec<(&str, &Mesh)> = vec![("can", &can), ("tray", &tray)];
    hard.extend(pieces.pieces.iter().chain(&cone_pieces.pieces).map(|p| (p.name.as_str(), &p.mesh)));
    for (name, m) in hard {
        let s = Step::read(&write_step(&one(name, m)).unwrap());
        let (f, e, v, h) = s.check();
        println!("{name}: {} triangles -> {f} faces, {e} edges, {v} vertices, {h} hole loops", m.tris.len());
    }
    // outside: bottom, 4 + 4 chamfers, 4 sides, the flat rim; inside: floor, 4 + 4 chamfers, 4 sides
    assert_eq!(Step::read(&write_step(&one("tray", &tray)).unwrap()).check(), (14 + 13, 56, 32, 1));
    // size and speed
    let rod = thread(&ThreadParams::new(16.0, 2.0, 30.0), &Tess::default(), 1).unwrap();
    let t0 = Instant::now();
    let out = write_step(&one("rod", &rod)).unwrap();
    let took = t0.elapsed();
    let s = Step::read(&out);
    let (f, ..) = s.check();
    println!("STEP of a thread, {} triangles: {f} faces, {} bytes in {took:?}", rod.tris.len(), out.len());
}
