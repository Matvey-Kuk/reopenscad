//! Measurements of the lighten engine. Usage: l1 <case> [args].
use reopenscad_geom::testkit::cuboid;
use reopenscad_lighten::*;
use reopenscad_structure::{GridSize, Load, LoadKind, Material, Region, Support, SupportKind};

fn bx(lo: [f64; 3], hi: [f64; 3]) -> Region {
    Region::Box { lo, hi }
}
fn fix(name: &str, r: Region) -> Support {
    Support { name: name.into(), kind: SupportKind::Fix { region: r, axes: [true; 3] } }
}
fn force(name: &str, r: Region, f: [f64; 3]) -> Load {
    Load { name: name.into(), kind: LoadKind::Force { region: r, force: f } }
}

pub fn print_run(name: &str, r: &Result<LightenResult, LightenUnknown>) {
    match r {
        Err(e) => println!("{name}: no result: {e}"),
        Ok(r) => {
            println!("### {name}");
            println!("grid {} mm, {} cells, thinnest member asked {:.2} mm, converged {}", r.grid, r.cells, r.min_member, r.converged);
            println!("| iteration | beta | kept | objective N mm | change | grey | solver iterations |");
            println!("|---|---|---|---|---|---|---|");
            for h in &r.history {
                if h.iteration <= 3 || h.iteration % 10 == 0 || h.iteration == r.history.len() || std::env::var_os("L1_ALL").is_some() {
                    println!("| {} | {} | {:.4} | {:.6e} | {:.3} | {:.3} | {} |", h.iteration, h.beta, h.kept, h.objective, h.change, h.grey, h.solver_iterations);
                }
            }
            let its: usize = r.history.iter().map(|h| h.solver_iterations).sum();
            println!("envelope compliance {:?}, final {:?}; {} design iterations, {} solver iterations, optimise {:.1} s, shape {:.1} s, verify {:.1} s", r.envelope_compliance, r.compliance, r.history.len(), its, r.times.optimise_s, r.times.shape_s, r.times.verify_s);
            if let Some(m) = &r.mesh {
                println!(
                    "part: {} triangles (surface {}), volume {:.1} of {:.1} mm3 ({:.2} %), bodies {}, level {:.3}, islands {} ({} cells), hollows {} ({} cells), thinnest {:.2} mm (5 % under {:.2}; outside kept regions {:.2}), overhang {:.1} of {:.1} mm2",
                    m.tris.len(),
                    r.surface.as_ref().unwrap().tris.len(),
                    r.volume,
                    r.envelope_volume,
                    100.0 * r.volume / r.envelope_volume,
                    r.bodies,
                    r.cleaned.level,
                    r.cleaned.islands,
                    r.cleaned.island_cells,
                    r.cleaned.hollows,
                    r.cleaned.hollow_cells,
                    r.thinnest,
                    r.thin_5pct,
                    r.thinnest_generated,
                    r.overhang_area.0,
                    r.overhang_area.1
                );
            }
            for v in &r.verified {
                match &v.report {
                    Ok(rep) => println!(
                        "verified \"{}\": mass {:.2} g, movement {:.4} mm [{:.4}, {:.4}], safety {:.2} [{:.2}, {:.2}] ({}), {:?}",
                        v.setup,
                        rep.solved.mass,
                        rep.deflection.value,
                        rep.deflection.lo,
                        rep.deflection.hi,
                        rep.safety.value,
                        rep.safety.lo,
                        rep.safety.hi,
                        rep.mode.name(),
                        rep.safe
                    ),
                    Err(e) => println!("verified \"{}\": unknown: {e}", v.setup),
                }
                if let Ok(rep) = &v.report {
                    println!("  verification grid {} mm, {} cells; notes: {:?}", rep.solved.frame.h, rep.solved.solid_cells, rep.solved.warnings);
                }
            }
            if let Some(m) = &r.mesh {
                probe(m);
            }
            for w in &r.warnings {
                println!("warning: {w}");
            }
        }
    }
}

/// A binary STL file.
fn write_stl(path: &std::path::Path, tris: &[[[f64; 3]; 3]]) {
    let mut b = vec![0u8; 80];
    b.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for [p, q, r] in tris {
        let (u, v) = ([q[0] - p[0], q[1] - p[1], q[2] - p[2]], [r[0] - p[0], r[1] - p[1], r[2] - p[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-300);
        for x in n.iter().map(|x| x / l).chain(p.iter().copied()).chain(q.iter().copied()).chain(r.iter().copied()) {
            b.extend_from_slice(&(x as f32).to_le_bytes());
        }
        b.extend_from_slice(&[0, 0]);
    }
    std::fs::write(path, b).unwrap();
}

/// Is `p` inside the closed mesh (parity of crossings of a ray along +x)?
fn inside(tris: &[[[f64; 3]; 3]], p: [f64; 3]) -> bool {
    let mut n = 0;
    for [a, b, c] in tris {
        let e = |u: &[f64; 3], v: &[f64; 3]| (v[1] - u[1]) * (p[2] - u[2]) - (v[2] - u[2]) * (p[1] - u[1]);
        let (d0, d1, d2) = (e(a, b), e(b, c), e(c, a));
        if (d0 > 0.0 && d1 > 0.0 && d2 > 0.0) || (d0 < 0.0 && d1 < 0.0 && d2 < 0.0) {
            let s = d0 + d1 + d2;
            let x = (d1 * a[0] + d2 * b[0] + d0 * c[0]) / s;
            n += (x > p[0]) as usize;
        }
    }
    n % 2 == 1
}

/// L1_PROBE="x,y,z,step": the part around a point, three slices of 48 x 32 samples.
fn probe(m: &reopenscad_geom::Mesh) {
    let Some(v) = std::env::var("L1_PROBE").ok() else { return };
    let v: Vec<f64> = v.split(',').filter_map(|x| x.parse().ok()).collect();
    let (o, st) = ([v[0] + 1.3e-7, v[1] + 2.7e-7, v[2] + 3.1e-7], v[3]);
    let tris = mesh_tris(m);
    for (name, a, b) in [("x right, y down", 0, 1), ("x right, z down", 0, 2), ("y right, z down", 1, 2)] {
        println!("slice through {:?}, {name}, step {st} mm:", &v[..3]);
        for j in -16..16 {
            let mut line = String::new();
            for i in -24..24 {
                let mut q = o;
                q[a] += i as f64 * st;
                q[b] += j as f64 * st;
                line.push(if inside(&tris, q) { '#' } else { '.' });
            }
            println!("{line}");
        }
    }
}

/// A PNG (no compression) of the triangles, seen from direction (yaw, pitch) in degrees; z is up.
fn write_png(path: &std::path::Path, tris: &[[[f64; 3]; 3]], yaw: f64, pitch: f64) {
    let (w, h) = (900usize, 700usize);
    let (cy, sy, cp, sp) = (yaw.to_radians().cos(), yaw.to_radians().sin(), pitch.to_radians().cos(), pitch.to_radians().sin());
    // Camera axes: right, up, towards the viewer.
    let right = [-sy, cy, 0.0];
    let back = [cy * cp, sy * cp, sp];
    let up = [-cy * sp, -sy * sp, cp];
    let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cam = |p: &[f64; 3]| [dot(p, &right), dot(p, &up), dot(p, &back)];
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for t in tris {
        for p in t {
            let q = cam(p);
            for a in 0..2 {
                lo[a] = lo[a].min(q[a]);
                hi[a] = hi[a].max(q[a]);
            }
        }
    }
    let sc = (0.92 * w as f64 / (hi[0] - lo[0])).min(0.92 * h as f64 / (hi[1] - lo[1]));
    let px = |q: [f64; 3]| [0.5 * w as f64 + sc * (q[0] - 0.5 * (lo[0] + hi[0])), 0.5 * h as f64 - sc * (q[1] - 0.5 * (lo[1] + hi[1])), q[2]];
    let mut depth = vec![f64::NEG_INFINITY; w * h];
    let mut img = vec![[245u8, 245, 247]; w * h];
    let light = { let l = [0.35f64, 0.55, 0.76]; l };
    for t in tris {
        let [a, b, c] = [px(cam(&t[0])), px(cam(&t[1])), px(cam(&t[2]))];
        let (u, v) = ([t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]], [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = dot(&n, &n).sqrt();
        if l == 0.0 {
            continue;
        }
        let n = [n[0] / l, n[1] / l, n[2] / l];
        let nc = cam(&n);
        if nc[2] <= 0.0 {
            continue;
        }
        let shade = 0.25 + 0.75 * (nc[0] * light[0] + nc[1] * light[1] + nc[2] * light[2]).max(0.0);
        let col = [(70.0 + 150.0 * shade) as u8, (110.0 + 130.0 * shade) as u8, (130.0 + 120.0 * shade).min(255.0) as u8];
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-12 {
            continue;
        }
        let (x0, x1) = (a[0].min(b[0]).min(c[0]).floor().max(0.0) as usize, a[0].max(b[0]).max(c[0]).ceil().min(w as f64 - 1.0) as usize);
        let (y0, y1) = (a[1].min(b[1]).min(c[1]).floor().max(0.0) as usize, a[1].max(b[1]).max(c[1]).ceil().min(h as f64 - 1.0) as usize);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = ((b[0] - fx) * (c[1] - fy) - (b[1] - fy) * (c[0] - fx)) / area;
                let w1 = ((c[0] - fx) * (a[1] - fy) - (c[1] - fy) * (a[0] - fx)) / area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                if z > depth[x + w * y] {
                    depth[x + w * y] = z;
                    img[x + w * y] = col;
                }
            }
        }
    }
    // PNG: stored (uncompressed) deflate blocks.
    let mut raw = Vec::with_capacity((3 * w + 1) * h);
    for y in 0..h {
        raw.push(0u8);
        for x in 0..w {
            raw.extend_from_slice(&img[x + w * y]);
        }
    }
    let mut z = vec![0x78u8, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(ck) = chunks.next() {
        z.push(chunks.peek().is_none() as u8);
        z.extend_from_slice(&(ck.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(ck.len() as u16)).to_le_bytes());
        z.extend_from_slice(ck);
    }
    let (mut s1, mut s2) = (1u32, 0u32);
    for b in &raw {
        s1 = (s1 + *b as u32) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    z.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());
    let crc = |d: &[u8]| {
        let mut c = !0u32;
        for b in d {
            c ^= *b as u32;
            for _ in 0..8 {
                c = if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    };
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = name.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc(&body).to_be_bytes());
    };
    let mut head = Vec::new();
    head.extend_from_slice(&(w as u32).to_be_bytes());
    head.extend_from_slice(&(h as u32).to_be_bytes());
    head.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &head);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

fn mesh_tris(m: &reopenscad_geom::Mesh) -> Vec<[[f64; 3]; 3]> {
    (0..m.tris.len()).map(|t| m.tri(t)).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let case = args.first().map(String::as_str).unwrap_or("cantilever");
    let h: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let al = Material::builtin("AL6061-T6").unwrap();
    match case {
        "cantilever" => {
            let m = cuboid([0.0; 3], [60.0, 10.0, 20.0], 0);
            let mut p = LightenProblem::new(&m, al, Target::Fraction(0.4)).setup(
                "tip",
                vec![fix("wall", bx([0.0, 0.0, 0.0], [0.0, 10.0, 20.0]))],
                vec![force("tip", bx([60.0, 0.0, 8.0], [60.0, 10.0, 12.0]), [0.0, 0.0, -100.0])],
            );
            p.grid = GridSize::Size(h);
            p.min_member = Some(4.0 * h);
            p.overhang = std::env::var("L1_OVERHANG").ok().and_then(|v| v.parse().ok());
            p.threads = std::env::var("L1_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            p.max_iterations = std::env::var("L1_ITS").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
            print_run("cantilever 60 x 10 x 20", &lighten(&p));
        }
        "scale" => {
            // l1 scale <length> <iterations>: a cantilever of length x length/4 x 0.4 length at 1 mm cells.
            let l = h;
            let its: usize = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(100);
            let m = cuboid([0.0; 3], [l, (0.25 * l).round(), (0.4 * l).round()], 0);
            let (w, d) = ((0.25 * l).round(), (0.4 * l).round());
            let mut p = LightenProblem::new(&m, al, Target::Fraction(0.3)).setup(
                "tip",
                vec![fix("wall", bx([0.0, 0.0, 0.0], [0.0, w, d]))],
                vec![force("tip", bx([l, 0.0, 0.4 * d], [l, w, 0.6 * d]), [0.0, 0.0, -1000.0])],
            );
            p.grid = GridSize::Size(1.0);
            p.min_member = Some(4.0);
            p.max_iterations = its;
            p.cell_budget = 3_000_000;
            p.suggest = its < 100;
            p.threads = std::env::var("L1_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            let t = std::time::Instant::now();
            let r = lighten(&p);
            if let Ok(r) = &r {
                let its_total: usize = r.history.iter().map(|h| h.solver_iterations).sum();
                println!(
                    "| {} | {} | {} | {:.1} | {:.2} | {:.1} | {:.0} | {:.1} | {:.1} | {} |",
                    r.cells,
                    r.history.len(),
                    its_total,
                    its_total as f64 / r.history.len() as f64,
                    r.times.optimise_s / r.history.len() as f64,
                    r.times.optimise_s,
                    r.bytes as f64 / r.cells as f64,
                    r.times.shape_s,
                    r.times.verify_s,
                    r.converged
                );
            }
            print_run(&format!("cantilever {l} long, {:.1} s in all", t.elapsed().as_secs_f64()), &r);
        }
        "lbracket" => {
            // An L: 60 x 60, legs 24 wide, 10 thick. Held on top of the upright leg, pulled down at the end of the other.
            let m = reopenscad_geom::testkit::extrude(&[[0.0, 0.0], [60.0, 0.0], [60.0, 24.0], [24.0, 24.0], [24.0, 60.0], [0.0, 60.0]], 0.0, 10.0, 0);
            let mut p = LightenProblem::new(&m, al, Target::Fraction(0.5)).setup(
                "pull",
                vec![fix("top", bx([0.0, 60.0, 0.0], [24.0, 60.0, 10.0]))],
                vec![force("end", bx([60.0, 8.0, 0.0], [60.0, 16.0, 10.0]), [0.0, -200.0, 0.0])],
            );
            p.grid = GridSize::Size(h);
            p.min_member = Some(4.0 * h);
            let r = lighten(&p);
            print_run("L bracket", &r);
            if let Ok(r) = &r {
                if let Ok(rep) = &r.verified[0].report {
                    println!("worst place {:?}, at a sharp inner corner: {}", rep.safety_at, rep.solved.safety_at_sharp_corner);
                }
                // The solid envelope for comparison.
                let mut q = reopenscad_structure::Problem::new(&m, Material::builtin("AL6061-T6").unwrap())
                    .fix("top", bx([0.0, 60.0, 0.0], [24.0, 60.0, 10.0]))
                    .force("end", bx([60.0, 8.0, 0.0], [60.0, 16.0, 10.0]), [0.0, -200.0, 0.0]);
                q.grid = GridSize::Size(reopenscad_structure::grid_series(h, -2));
                match reopenscad_structure::analyse(&q, &[]) {
                    Ok(e) => println!(
                        "solid envelope: mass {:.2} g, movement {:.4} mm, safety {:.2} [{:.2}, {:.2}] at {:?}, sharp corner {}",
                        e.solved.mass, e.deflection.value, e.safety.value, e.safety.lo, e.safety.hi, e.safety_at, e.solved.safety_at_sharp_corner
                    ),
                    Err(e) => println!("solid envelope: {e}"),
                }
            }
        }
        "bracket" => {
            // The wall bracket of the structural tests: two screws, the wall behind it, a load on the arm's end.
            use reopenscad_structure::{testparts, Duration, Print, Seat};
            let m = testparts::bracket(4.0);
            let seats = vec![Seat { at: [6.0, 0.0, 22.0], out: [1.0, 0.0, 0.0] }, Seat { at: [6.0, 0.0, -22.0], out: [1.0, 0.0, 0.0] }];
            let mut p = LightenProblem::new(&m, Material::builtin("PETG").unwrap(), Target::Fraction(0.5)).setup(
                "shelf",
                vec![Support { name: "screws".into(), kind: SupportKind::Screw { seats, head: 8.0, d: 4.5, into: Some(testparts::wall()) } }],
                vec![force("shelf", bx([56.0, -8.0, 10.0], [66.0, 8.0, 10.0]), [0.0, 0.0, -19.6])],
            );
            p.setups[0].duration = Duration::Sustained;
            p.build_z = [0.0, 1.0, 0.0];
            p.print = Some(Print::new(3, 40.0));
            p.grid = GridSize::Size(h);
            p.min_member = Some(3.2);
            let r = lighten(&p);
            print_run(&format!("wall bracket at grid {h}"), &r);
            if let (Ok(r), Some(dir)) = (&r, std::env::var_os("L1_OUT")) {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir).unwrap();
                write_stl(&dir.join("before.stl"), &mesh_tris(&m));
                write_stl(&dir.join("after.stl"), &mesh_tris(r.mesh.as_ref().unwrap()));
                // The density field: one line per cell, and the cells over one half as cubes.
                let hh = 0.5 * r.grid;
                let mut csv = String::from("x,y,z,density\n");
                let mut cubes = Vec::new();
                for (c, (_, d)) in r.field.cells().enumerate() {
                    let o = r.field.centre(c);
                    csv.push_str(&format!("{:.3},{:.3},{:.3},{:.3}\n", o[0], o[1], o[2], d));
                    if d > 0.5 {
                        let at = |i: usize| -> [f64; 3] {
                            let sgn = [if i & 1 == 0 { -hh } else { hh }, if i & 2 == 0 { -hh } else { hh }, if i & 4 == 0 { -hh } else { hh }];
                            let d = r.field.frame().vec_to_asm(sgn);
                            [0, 1, 2].map(|k| o[k] + d[k])
                        };
                        for f in [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]] {
                            cubes.push([at(f[0]), at(f[1]), at(f[2])]);
                            cubes.push([at(f[0]), at(f[2]), at(f[3])]);
                        }
                    }
                }
                std::fs::write(dir.join("density.csv"), csv).unwrap();
                write_stl(&dir.join("suggestion-cells.stl"), &cubes);
                // The solid envelope under the same setup, for "before".
                let mut q = reopenscad_structure::Problem::new(&m, Material::builtin("PETG").unwrap());
                q.supports = p.setups[0].supports.clone();
                q.loads = p.setups[0].loads.clone();
                q.duration = Duration::Sustained;
                q.build_z = p.build_z;
                q.print = p.print;
                q.grid = GridSize::Size(reopenscad_structure::grid_series(h, -2));
                match reopenscad_structure::analyse(&q, &[]) {
                    Ok(e) => println!(
                        "solid envelope: mass {:.2} g, movement {:.4} mm [{:.4}, {:.4}], safety {:.2} [{:.2}, {:.2}] ({}), {:?}, sharp corner {}",
                        e.solved.mass, e.deflection.value, e.deflection.lo, e.deflection.hi, e.safety.value, e.safety.lo, e.safety.hi, e.mode.name(), e.safe, e.solved.safety_at_sharp_corner
                    ),
                    Err(e) => println!("solid envelope: {e}"),
                }
                if let Ok(rep) = &r.verified[0].report {
                    println!("after: worst place {:?}, sharp corner {}", rep.safety_at, rep.solved.safety_at_sharp_corner);
                }
            }
            if let Ok(r) = &r {
                // The field on a fixed lattice of points, to compare two grids.
                let mut bits = String::new();
                let (mut solid, mut all) = (0, 0);
                for k in 0..30 {
                    for i in 0..33 {
                        let v = r.field.sample([1.0 + 2.0 * i as f64, 0.5, -29.0 + 2.0 * k as f64]);
                        if let Some(v) = v {
                            all += 1;
                            solid += (v > 0.5) as usize;
                        }
                        bits.push(match v {
                            None => ' ',
                            Some(v) if v > 0.5 => '#',
                            Some(_) => '.',
                        });
                    }
                    bits.push('\n');
                }
                println!("field at y = 0.5 on a 2 mm lattice ({solid} of {all} points solid), x to the right, z downwards from -29:\n{bits}");
            }
        }
        "stand" | "tree" | "stool" | "branch" => {
            // A small stand: a top plate on four feet, pressed down all over and pushed sideways both ways.
            // l1 stand <grid> [fraction] [member mm]; L1_ISO=1 for a material without layers; L1_OUT for files.
            use reopenscad_structure::{Print, LoadKind};
            let frac: f64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.18);
            let member: f64 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(4.0);
            // "tree": a round top on one central foot, in a round design space.
            // "branch": six separate loaded pads on top, one round foot in the middle.
            let branch = case == "branch";
            let pads: Vec<[f64; 2]> = (0..6).map(|k| (k as f64 * 60.0f64).to_radians()).map(|t| [27.0 * t.cos(), 27.0 * t.sin()]).collect();
            let tree = case == "tree" || branch;
            // "stool": a small loaded pad on top, four feet set in from the edge, a round design space.
            let stool = case == "stool";
            let (a, top) = if tree { (34.0, 56.0) } else if stool { (34.0, 48.0) } else { (32.0, 48.0) };
            let m = if tree || stool { reopenscad_geom::testkit::prism(64, a, top, 0) } else { cuboid([-a, -a, 0.0], [a, a, top], 0) };
            let iso = std::env::var_os("L1_ISO").is_some();
            let mat = if iso { al.clone() } else { Material::builtin("PETG").unwrap() };
            let feet = || -> Vec<Support> {
                let mut v = Vec::new();
                if tree {
                    let r = if branch { 7.0 } else { 9.0 };
                    return vec![fix("foot", bx([-r, -r, 0.0], [r, r, 0.0]))];
                }
                for (i, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
                    let (x0, y0) = if stool { (sx * 19.0, sy * 19.0) } else { (sx * (a - 6.0), sy * (a - 6.0)) };
                    if stool {
                        v.push(fix(&format!("foot {}", i + 1), bx([x0 - 4.5, y0 - 4.5, 0.0], [x0 + 4.5, y0 + 4.5, 0.0])));
                        continue;
                    }
                    v.push(fix(&format!("foot {}", i + 1), bx([x0 - 5.0, y0 - 5.0, 0.0], [x0 + 5.0, y0 + 5.0, 0.0])));
                }
                v
            };
            let pad_loads = |name: &str, f: [f64; 3]| -> Vec<Load> {
                pads.iter().enumerate().map(|(k, c)| force(&format!("{name} {}", k + 1), bx([c[0] - 5.6, c[1] - 5.6, top], [c[0] + 5.6, c[1] + 5.6, top]), [f[0] / 6.0, f[1] / 6.0, f[2] / 6.0])).collect()
            };
            let deck = || if stool { bx([-8.0, -8.0, top], [8.0, 8.0, top]) } else { bx([-a, -a, top], [a, a, top]) };
            let deck_area = if stool { 256.0 } else { 4.0 * a * a };
            let scale = if iso { 20.0 } else { 1.0 };
            let mut p = LightenProblem::new(&m, mat.clone(), Target::Fraction(frac))
                .setup("weight", feet(), vec![Load { name: "weight".into(), kind: LoadKind::Pressure { region: deck(), pressure: scale * 200.0 / deck_area } }])
                .setup("push x", feet(), vec![force("push x", deck(), [scale * 40.0, 0.0, 0.0])])
                .setup("push y", feet(), vec![force("push y", deck(), [0.0, scale * 40.0, 0.0])]);
            if branch {
                p.setups[0].loads = pad_loads("weight", [0.0, 0.0, -scale * 200.0]);
                p.setups[1].loads = pad_loads("push x", [scale * 40.0, 0.0, 0.0]);
                p.setups[2].loads = pad_loads("push y", [0.0, scale * 40.0, 0.0]);
            }
            if !iso {
                p.print = Some(if branch { Print::new(4, 40.0) } else { Print::new(3, 20.0) });
            }
            p.keep = vec![cuboid([-a, -a, top - 3.0], [a, a, top], 0)];
            if stool {
                p.keep = vec![reopenscad_geom::testkit::translate(&reopenscad_geom::testkit::prism(32, 11.0, 3.0, 0), [0.0, 0.0, top - 3.0])];
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    p.keep.push(cuboid([sx * 19.0 - 4.5, sy * 19.0 - 4.5, 0.0], [sx * 19.0 + 4.5, sy * 19.0 + 4.5, 2.0], 0));
                }
                p.keep_mounts = false;
            }
            if tree {
                p.keep = vec![reopenscad_geom::testkit::translate(&reopenscad_geom::testkit::prism(64, a, 2.5, 0), [0.0, 0.0, top - 2.5]), cuboid([-9.0, -9.0, 0.0], [9.0, 9.0, 2.0], 0)];
                p.keep_mounts = false;
            }
            if branch {
                use reopenscad_geom::testkit::{prism, translate};
                p.keep = vec![prism(32, 10.0, 2.0, 0)];
                for c in &pads {
                    p.keep.push(translate(&prism(24, 5.5, 3.0, 0), [c[0], c[1], top - 3.0]));
                }
            }
            p.symmetry = vec![SymPlane { point: [0.0; 3], normal: [1.0, 0.0, 0.0] }, SymPlane { point: [0.0; 3], normal: [0.0, 1.0, 0.0] }];
            p.grid = GridSize::Size(h);
            p.min_member = Some(member);
            p.max_iterations = std::env::var("L1_ITS").ok().and_then(|v| v.parse().ok()).unwrap_or(100);
            p.overhang = std::env::var("L1_OVERHANG").ok().and_then(|v| v.parse().ok());
            p.snapshots = std::env::var("L1_SNAP").ok().map_or(vec![5, 15, 25, 40], |v| v.split(',').filter_map(|x| x.parse().ok()).collect());
            let r = lighten(&p);
            print_run(&format!("{case} at grid {h}, keep {frac}, member {member}, {}", if iso { "aluminium" } else { "PETG 3 walls 20 %" }), &r);
            if let (Ok(r), Some(dir)) = (&r, std::env::var_os("L1_OUT")) {
                let dir = std::path::PathBuf::from(dir);
                std::fs::create_dir_all(&dir).unwrap();
                write_stl(&dir.join("before.stl"), &mesh_tris(&m));
                let part = mesh_tris(r.mesh.as_ref().unwrap());
                write_stl(&dir.join("after.stl"), &part);
                write_png(&dir.join("after-side.png"), &part, 30.0, 15.0);
                write_png(&dir.join("after-below.png"), &part, 35.0, -35.0);
                write_png(&dir.join("after-front.png"), &part, 0.0, 0.0);
                for (it, s) in &r.snapshots {
                    write_stl(&dir.join(format!("iter-{it:02}.stl")), &mesh_tris(s));
                    write_png(&dir.join(format!("iter-{it:02}.png")), &mesh_tris(s), 30.0, 15.0);
                }
                for (k, s) in p.setups.iter().enumerate() {
                    let mut q = reopenscad_structure::Problem::new(&m, mat.clone());
                    q.supports = s.supports.clone();
                    q.loads = s.loads.clone();
                    q.print = p.print;
                    q.grid = GridSize::Size(reopenscad_structure::grid_series(h, -2));
                    match reopenscad_structure::analyse(&q, &[]) {
                        Ok(e) => println!(
                            "solid envelope \"{}\": mass {:.2} g, movement {:.4} mm [{:.4}, {:.4}], safety {:.2} [{:.2}, {:.2}] ({}), {:?}; optimiser compliance envelope {:.3} -> {:.3}",
                            s.name, e.solved.mass, e.deflection.value, e.deflection.lo, e.deflection.hi, e.safety.value, e.safety.lo, e.safety.hi, e.mode.name(), e.safe, r.envelope_compliance[k], r.compliance[k]
                        ),
                        Err(e) => println!("solid envelope \"{}\": {e}", s.name),
                    }
                }
                println!("snapshots at {:?}; grey at the end {:.3}", r.snapshots.iter().map(|x| x.0).collect::<Vec<_>>(), r.history.last().unwrap().grey);
            }
        }
        "crank" => {
            // The crank arm of designs/planetary-gearbox: l1 crank <grid> <crank.stl in print pose> <out dir> [fraction].
            use reopenscad_geom::testkit::{prism, translate};
            use reopenscad_structure::Print;
            let bytes = std::fs::read(&args[2]).expect("the crank arm's STL");
            let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
            let mut index = std::collections::HashMap::new();
            let (mut verts, mut tris) = (Vec::new(), Vec::new());
            // The part is exported upside down (print = [180, 0, 0]) and dropped to z = 0.
            // In the assembly it spans z = 32.7 to 42.7: (x, y, z) -> (x, -y, 42.7 - z).
            let (arm_z, arm_top) = (32.7, 42.7);
            for t in 0..count {
                let mut tri = [0u32; 3];
                for k in 0..3 {
                    let o = 84 + 50 * t + 12 + 12 * k;
                    let key: [u32; 3] = [0, 1, 2].map(|a| u32::from_le_bytes(bytes[o + 4 * a..o + 4 * a + 4].try_into().unwrap()));
                    tri[k] = *index.entry(key).or_insert_with(|| {
                        let v = key.map(|v| f32::from_bits(v) as f64);
                        verts.push([v[0], -v[1], arm_top - v[2]]);
                        verts.len() as u32 - 1
                    });
                }
                tris.push(tri);
            }
            let m = reopenscad_geom::Mesh { src: vec![0; tris.len()], verts, tris };
            m.validate().expect("the crank arm's mesh is a closed solid");
            let dir = std::path::PathBuf::from(&args[3]);
            let frac: f64 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(0.5);
            // 10 N on the handle, across the arm. The hand is about 22.9 mm above the middle of the arm
            // (middle of the handle, z = 60.6), so the arm is also twisted: a couple on the two halves of the thread.
            let hand = 10.0;
            let couple = hand * 22.9 / 5.0;
            let hex = || vec![fix("drive hex", bx([-5.0, -5.0, 33.2], [5.0, 5.0, 40.0]))];
            let upper = || bx([52.4, -2.6, 37.7], [57.6, 2.6, arm_top]);
            let lower = || bx([52.4, -2.6, arm_z], [57.6, 2.6, 37.7]);
            let whole = || bx([52.4, -2.6, arm_z], [57.6, 2.6, arm_top]);
            let turn = |name: &str, sign: f64| vec![force(&format!("{name}, upper thread"), upper(), [0.0, sign * (0.5 * hand + couple), 0.0]), force(&format!("{name}, lower thread"), lower(), [0.0, sign * (0.5 * hand - couple), 0.0])];
            let mat = Material::builtin("PETG").unwrap();
            let mut p = LightenProblem::new(&m, mat.clone(), Target::Fraction(frac))
                .setup("turn forward", hex(), turn("forward", 1.0))
                .setup("press down", hex(), vec![force("press", whole(), [0.0, 0.0, -hand])]);
            if std::env::var_os("L1_BACK").is_some() {
                // The mirror image of "turn forward"; with the mirror plane it changes nothing but the time.
                p = p.setup("turn back", hex(), turn("back", -1.0));
            }
            let env = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
            p.print = Some(Print::new(env("L1_WALLS", 4.0) as u32, 40.0));
            p.build_z = [0.0, 0.0, -1.0];
            if env("L1_OVERHANG", 45.0) > 0.0 {
                p.overhang = Some(env("L1_OVERHANG", 45.0));
            }
            // Kept: the hub round the drive hex and the bolt hole, the boss round the handle's thread.
            p.keep = vec![translate(&prism(48, 8.5, 10.0, 0), [0.0, 0.0, arm_z]), translate(&prism(48, 6.5, 10.0, 0), [55.0, 0.0, arm_z])];
            // The whole face that lies on the bed (z = 42.7 in the assembly) stays, as a skin:
            // every pocket then opens upwards in the print.
            let skin = env("L1_SKIN", 2.4);
            p.keep.push(reopenscad_geom::testkit::cuboid([-20.0, -20.0, arm_top - skin], [80.0, 20.0, arm_top + 1.0], 0));
            p.symmetry = vec![SymPlane { point: [0.0; 3], normal: [0.0, 1.0, 0.0] }];
            p.grid = GridSize::Size(h);
            p.min_member = Some(env("L1_MEMBER", 4.0));
            // Threads per setup; the machine is shared.
            p.threads = env("L1_THREADS", 2.0) as usize;
            let t = std::time::Instant::now();
            let r = lighten(&p);
            print_run(&format!("crank arm at grid {h}, keep {frac}; {:.0} s in all", t.elapsed().as_secs_f64()), &r);
            if let Ok(r) = &r {
                std::fs::create_dir_all(&dir).unwrap();
                let part = r.mesh.as_ref().unwrap();
                write_stl(&dir.join("crank-arm-before.stl"), &mesh_tris(&m));
                write_stl(&dir.join("crank-arm-after.stl"), &mesh_tris(part));
                for (name, yaw, pitch) in [("top", 60.0, 50.0), ("below", 60.0, -50.0), ("side", 90.0, 8.0)] {
                    write_png(&dir.join(format!("crank-arm-after-{name}.png")), &mesh_tris(part), yaw, pitch);
                }
                write_png(&dir.join("crank-arm-before-top.png"), &mesh_tris(&m), 60.0, 50.0);
                // The kept shapes are whole in the part; nothing of the part is outside the arm.
                let common = |a: &reopenscad_geom::Mesh, b: &reopenscad_geom::Mesh| reopenscad_geom::boolean(a, b, reopenscad_geom::Op::Intersection).unwrap().volume();
                for (k, keep) in p.keep.iter().enumerate() {
                    println!("keep shape {k}: {:.3} mm3 of it lies in the arm, {:.3} mm3 of that in the lightened part", common(keep, &m), common(keep, part));
                }
                println!("thinnest outside kept regions {:.2} mm; overhang beyond 45 degrees {:?}", r.thinnest_generated, reopenscad_lighten::shape::overhang_area(part, p.build_z, 45.0));
                println!("lightened part outside the arm: {:.4} mm3; triangles {}", part.volume() - common(part, &m), part.tris.len());
                for (k, s) in p.setups.iter().enumerate() {
                    let mut q = reopenscad_structure::Problem::new(&m, mat.clone());
                    q.supports = s.supports.clone();
                    q.loads = s.loads.clone();
                    q.print = p.print;
                    q.build_z = p.build_z;
                    q.grid = GridSize::Size(reopenscad_structure::grid_series(h, -2));
                    q.threads = 3;
                    match reopenscad_structure::analyse(&q, &[]) {
                        Ok(e) => println!(
                            "before \"{}\": mass {:.2} g, movement {:.4} mm [{:.4}, {:.4}], safety {:.2} [{:.2}, {:.2}] ({}) at {:?}, {:?}; compliance {:.3} -> {:.3}",
                            s.name, e.solved.mass, e.deflection.value, e.deflection.lo, e.deflection.hi, e.safety.value, e.safety.lo, e.safety.hi, e.mode.name(), e.safety_at, e.safe, r.envelope_compliance[k], r.compliance[k]
                        ),
                        Err(e) => println!("before \"{}\": {e}", s.name),
                    }
                    if let Ok(rep) = &r.verified[k].report {
                        println!("after \"{}\": governed at {:?}, sharp corner {}", s.name, rep.safety_at, rep.solved.safety_at_sharp_corner);
                    }
                }
            }
        }
        "walls" => {
            // l1 walls <grid> <file.stl> [min member]: the thinnest wall of a mesh, measured as lighten does.
            let bytes = std::fs::read(&args[2]).expect("an STL file");
            let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
            let mut index = std::collections::HashMap::new();
            let (mut verts, mut tris) = (Vec::new(), Vec::new());
            for t in 0..count {
                let mut tri = [0u32; 3];
                for k in 0..3 {
                    let o = 84 + 50 * t + 12 + 12 * k;
                    let key: [u32; 3] = [0, 1, 2].map(|a| u32::from_le_bytes(bytes[o + 4 * a..o + 4 * a + 4].try_into().unwrap()));
                    tri[k] = *index.entry(key).or_insert_with(|| {
                        verts.push(key.map(|v| f32::from_bits(v) as f64));
                        verts.len() as u32 - 1
                    });
                }
                tris.push(tri);
            }
            let m = reopenscad_geom::Mesh { src: vec![0; tris.len()], verts, tris };
            let member: f64 = args.get(3).and_then(|v| v.parse().ok()).unwrap_or(2.4);
            let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let t = std::time::Instant::now();
            // L1_ARM: leave out the crank arm's two bosses (its hex pocket, bolt hole and thread), as lighten's kept regions do.
            let arm = std::env::var_os("L1_ARM").is_some();
            let (wall, at) = reopenscad_lighten::thinnest_wall(&m, axes, h, member, &|q| arm && (q[0].hypot(q[1]) < 8.5 || (q[0] - 55.0).hypot(q[1]) < 6.5));
            println!("thinnest wall {wall:.2} mm at [{:.2}, {:.2}, {:.2}] (grid {h}, {} triangles, {:.2} s)", at[0], at[1], at[2], m.tris.len(), t.elapsed().as_secs_f64());
        }
        "arm2" => {
            // The gearbox crank arm as its design asks for it (local z: 0 = the hex pocket's face, 12 = the face on the bed).
            // l1 arm2 <grid> <out dir> <picture prefix> [fraction]
            use reopenscad_geom::testkit::{cuboid, extrude, prism, translate};
            use reopenscad_geom::{boolean, Op};
            use reopenscad_structure::Print;
            let env = |k: &str, d: f64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
            // The outline: a slot 21 mm wide between the shaft's axis and the handle's, 55 mm apart.
            let mut poly: Vec<[f64; 2]> = Vec::new();
            for k in 0..=40 {
                let a = -90.0f64.to_radians() + 180.0f64.to_radians() * k as f64 / 40.0;
                poly.push([55.0 + 10.5 * a.cos(), 10.5 * a.sin()]);
            }
            for k in 0..=40 {
                let a = 90.0f64.to_radians() + 180.0f64.to_radians() * k as f64 / 40.0;
                poly.push([10.5 * a.cos(), 10.5 * a.sin()]);
            }
            let cut = |a: &reopenscad_geom::Mesh, b: &reopenscad_geom::Mesh| boolean(a, b, Op::Difference).unwrap();
            let mut m = extrude(&poly, 0.0, 12.0, 0);
            m = cut(&m, &translate(&prism(6, 4.734, 7.3 + 1.0, 0), [0.0, 0.0, -1.0]));
            m = cut(&m, &translate(&prism(24, 1.7, 7.0, 0), [0.0, 0.0, 6.0]));
            m = cut(&m, &translate(&prism(24, 2.1, 14.0, 0), [55.0, 0.0, -1.0]));
            m.validate().expect("the arm is a closed solid");
            let dir = std::path::PathBuf::from(&args[2]);
            let prefix = args[3].clone();
            let frac: f64 = args.get(4).and_then(|v| v.parse().ok()).unwrap_or(0.6);
            let hand = 10.0;
            let couple = hand * 22.9 / 5.5;
            let hex = || vec![fix("drive hex", bx([-5.0, -5.0, 0.5], [5.0, 5.0, 7.3]))];
            let upper = || bx([51.0, -4.0, 6.0], [59.0, 4.0, 11.5]);
            let lower = || bx([51.0, -4.0, 0.5], [59.0, 4.0, 6.0]);
            let whole = || bx([51.0, -4.0, 0.5], [59.0, 4.0, 11.5]);
            let mat = Material::builtin("PETG").unwrap();
            let mut p = LightenProblem::new(&m, mat.clone(), Target::Fraction(frac))
                .setup("hand on the crank", hex(), vec![force("upper", upper(), [0.0, 0.5 * hand + couple, 0.0]), force("lower", lower(), [0.0, 0.5 * hand - couple, 0.0])])
                .setup("hand presses down", hex(), vec![force("press", whole(), [0.0, 0.0, -hand])]);
            p.print = Some(Print::new(4, 40.0));
            p.build_z = [0.0, 0.0, -1.0];
            p.overhang = Some(45.0);
            // Kept: only the hub round the hexagon and the boss round the thread. No rim.
            p.keep = vec![prism(48, 8.0, 12.0, 0), translate(&prism(48, 6.0, 12.0, 0), [55.0, 0.0, 0.0])];
            let _ = cuboid;
            p.symmetry = vec![SymPlane { point: [0.0; 3], normal: [0.0, 1.0, 0.0] }];
            p.grid = GridSize::Size(h);
            p.min_member = Some(env("L1_MEMBER", 2.4));
            p.threads = 1;
            p.verify = std::env::var_os("L1_NOVERIFY").is_none();

            let t = std::time::Instant::now();
            let r = lighten(&p);
            print_run(&format!("arm2 at grid {h}, keep {frac}; {:.0} s in all", t.elapsed().as_secs_f64()), &r);
            if let Ok(r) = &r {
                std::fs::create_dir_all(&dir).unwrap();
                let part = r.mesh.as_ref().unwrap();
                write_stl(&dir.join(format!("{prefix}.stl")), &mesh_tris(part));
                // top = the pocket side (what shows when the arm is turned over), underside = the bed face.
                for (name, yaw, pitch) in [("top", -70.0, -45.0), ("underside", -70.0, 45.0), ("side", -90.0, -8.0), ("plan", -90.0, -89.0), ("plan-bed", -90.0, 89.0), ("end", -30.0, 30.0)] {
                    write_png(&dir.join(format!("{prefix}-{name}.png")), &mesh_tris(part), yaw, pitch);
                }
                // Symmetry: every vertex mirrored in y against the surface. Kept faces: the solid arm's vertices in the bosses against the surface.
                let grid = reopenscad_structure::voxel::TriGrid::new(mesh_tris(part), vec![0; part.tris.len()], 1.0);
                let boss = |q: &[f64; 3]| q[0].hypot(q[1]) < 7.9 || (q[0] - 55.0).hypot(q[1]) < 5.9;
                let (mut sym, mut sym_out, mut kept) = (0.0f64, 0.0f64, 0.0f64);
                for v in &part.verts {
                    let d = grid.nearest([v[0], -v[1], v[2]], 5.0)[0];
                    sym = sym.max(d);
                    if !boss(v) {
                        sym_out = sym_out.max(d);
                    }
                }
                for v in m.verts.iter().filter(|v| boss(v)) {
                    kept = kept.max(grid.nearest(*v, 5.0)[0]);
                }
                let common = |a: &reopenscad_geom::Mesh, b: &reopenscad_geom::Mesh| boolean(a, b, Op::Intersection).unwrap().volume();
                println!("symmetry error {sym:.4} mm (outside the bosses {sym_out:.4}); kept faces deviate {kept:.5} mm; thinnest_generated {:.2} mm at {:?}; outside the arm {:.4} mm3", r.thinnest_generated, r.thinnest_at, part.volume() - common(part, &m));
                println!("mass saved {:.1} % by volume; overhang {:.1} of {:.1} mm2", 100.0 * (1.0 - r.volume / r.envelope_volume), r.overhang_area.0, r.overhang_area.1);
            }
        }
        "lamp" => {
            // designs/solver-examples/lightened-arm: a 60 x 12 x 24 block held at one end, 30 N down on the far end of its top.
            // l1 lamp <grid> <out dir> <picture prefix>
            use reopenscad_geom::testkit::cuboid;
            use reopenscad_structure::Print;
            let h: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(1.0);
            let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| ".".into()));
            let prefix = args.get(3).cloned().unwrap_or_else(|| "lamp".into());
            // L1_PART=cross: the two-way test part of the print direction. A 48 x 8 x 48
            // block held by its four walls (x = 0, x = 48, z = 0, z = 48; a kept frame
            // 2 mm thick); a kept block at its centre is pushed towards +x and towards
            // -z with the same force. The push along x can go to the x = 48 wall as a
            // strut (pressed) or to the x = 0 wall as a tie (pulled), the push along z to
            // the floor as a strut or to the ceiling as a tie. Layers stacked along z make
            // the ceiling tie the weak member (pulled across its layers), layers stacked
            // along x the tie to the x = 0 wall; stacked along y, none.
            let cross = std::env::var("L1_PART").map_or(false, |v| v == "cross");
            let m = if cross { cuboid([0.0, -4.0, 0.0], [48.0, 4.0, 48.0], 0) } else { cuboid([0.0, -6.0, 0.0], [60.0, 6.0, 24.0], 0) };
            let mat = Material::builtin("PETG").unwrap();
            let mut p = if cross {
                let f: f64 = std::env::var("L1_FORCE").ok().and_then(|v| v.parse().ok()).unwrap_or(100.0);
                LightenProblem::new(&m, mat, Target::Fraction(0.5)).setup(
                    "push",
                    vec![
                        fix("left", bx([0.0, -4.0, 0.0], [0.0, 4.0, 48.0])),
                        fix("right", bx([48.0, -4.0, 0.0], [48.0, 4.0, 48.0])),
                        fix("floor", bx([0.0, -4.0, 0.0], [48.0, 4.0, 0.0])),
                        fix("ceiling", bx([0.0, -4.0, 48.0], [48.0, 4.0, 48.0])),
                    ],
                    vec![force("front", bx([20.0, -4.0, 20.0], [28.0, -4.0, 28.0]), [f / 2.0, 0.0, -f / 2.0]), force("back", bx([20.0, 4.0, 20.0], [28.0, 4.0, 28.0]), [f / 2.0, 0.0, -f / 2.0])],
                )
            } else {
                LightenProblem::new(&m, mat, Target::Fraction(0.5)).setup("lamp", vec![fix("wall", bx([0.0, -6.0, 0.0], [0.0, 6.0, 24.0]))], vec![force("lamp", bx([54.0, -6.0, 24.0], [60.0, 6.0, 24.0]), [0.0, 0.0, -30.0])])
            };
            p.print = Some(Print::new(3, 40.0));
            // L1_BUILD: the print direction, x, y (default) or z. L1_LAYERS=1: the search with the strength term.
            let pose = |n: &str| match n { "x" => [1.0, 0.0, 0.0], "z" => [0.0, 0.0, 1.0], _ => [0.0, 1.0, 0.0] };
            p.build_z = pose(&std::env::var("L1_BUILD").unwrap_or_default());
            p.layers = std::env::var("L1_LAYERS").map_or(false, |v| v != "0");
            if cross {
                // The four walls are one kept frame 2 mm thick (every support must stay joined to the part).
                p.keep_mounts = false;
            }
            p.keep = if cross {
                vec![
                    cuboid([20.0, -4.0, 20.0], [28.0, 4.0, 28.0], 0),
                    cuboid([0.0, -4.0, 0.0], [2.0, 4.0, 48.0], 0),
                    cuboid([46.0, -4.0, 0.0], [48.0, 4.0, 48.0], 0),
                    cuboid([0.0, -4.0, 0.0], [48.0, 4.0, 2.0], 0),
                    cuboid([0.0, -4.0, 46.0], [48.0, 4.0, 48.0], 0),
                ]
            } else { vec![cuboid([40.0, -6.0, 10.0], [44.0, 6.0, 14.0], 0)] };
            // L1_CLEAR=ceiling|left (cross part): no material between the centre block and that wall.
            match std::env::var("L1_CLEAR").unwrap_or_default().as_str() {
                "ceiling" => p.clear = vec![cuboid([2.0, -4.0, 32.0], [46.0, 4.0, 44.0], 0)],
                "left" => p.clear = vec![cuboid([4.0, -4.0, 2.0], [16.0, 4.0, 46.0], 0)],
                _ => {}
            }
            p.grid = GridSize::Size(h);
            p.min_member = Some(std::env::var("L1_MIN").ok().and_then(|v| v.parse().ok()).unwrap_or(4.0));
            // L1_MAX: thickest member, mm; L1_TO: share kept.
            p.max_member = std::env::var("L1_MAX").ok().and_then(|v| v.parse().ok());
            if let Some(t) = std::env::var("L1_TO").ok().and_then(|v| v.parse().ok()) {
                p.target = Target::Fraction(t);
            }
            p.threads = std::env::var("L1_THREADS").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
            let t = std::time::Instant::now();
            let r = lighten(&p);
            print_run(&format!("lamp at grid {h}; {:.0} s in all", t.elapsed().as_secs_f64()), &r);
            if let Ok(r) = &r {
                std::fs::create_dir_all(&dir).unwrap();
                let part = r.mesh.as_ref().unwrap();
                write_stl(&dir.join(format!("{prefix}.stl")), &mesh_tris(part));
                for (name, yaw, pitch) in [("side", -90.0, 0.0), ("top", -60.0, 35.0), ("underside", -60.0, -35.0)] {
                    write_png(&dir.join(format!("{prefix}-{name}.png")), &mesh_tris(part), yaw, pitch);
                }
                println!("thickest {:.1} mm", r.thickest);
                for v in &r.verified {
                    match &v.report {
                        Ok(rep) => println!("own pose: safety {:.2} ({:.2} to {:.2}), {:?}, moves {:.3} mm, weakest at {:.1?}, fine grid alone {:.2}", rep.safety.value, rep.safety.lo, rep.safety.hi, rep.mode, rep.deflection.value, rep.safety_at, rep.solved.safety),
                        Err(e) => println!("own pose: {e}"),
                    }
                }
                // L1_JUDGE="x,y,z": the same shape judged as if printed in each of these directions.
                for n in std::env::var("L1_JUDGE").unwrap_or_default().split(',').filter(|n| !n.is_empty()) {
                    let mut q = reopenscad_structure::Problem::new(part, p.material.clone());
                    q.build_z = pose(n);
                    q.print = p.print;
                    q.supports = p.setups[0].supports.clone();
                    q.loads = p.setups[0].loads.clone();
                    q.threads = p.threads;
                    q.grid = GridSize::Size(reopenscad_structure::grid_series(h, -2));
                    q.narrow_gaps_ok = true;
                    match reopenscad_structure::analyse(&q, &[]) {
                        Ok(rep) => println!("printed along {n}: safety {:.2} ({:.2} to {:.2}), {:?}, moves {:.3} mm", rep.safety.value, rep.safety.lo, rep.safety.hi, rep.mode, rep.deflection.value),
                        Err(e) => println!("printed along {n}: {e}"),
                    }
                }
                println!("thinnest_generated {:.2} mm at {:?}; mass saved {:.1} % by volume", r.thinnest_generated, r.thinnest_at, 100.0 * (1.0 - r.volume / r.envelope_volume));
            }
        }
        _ => eprintln!("unknown case"),
    }
}
