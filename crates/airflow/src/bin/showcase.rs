//! Pictures of what the airflow solver does today: slices of speed and
//! temperature as PNG, plus `numbers.txt` with the scales and readings.
//! Usage: `showcase <out dir> [threads=N]`.
use reopenscad_airflow::api::*;
use reopenscad_airflow::cases::*;
use std::fmt::Write as _;
use std::io::Write as _;

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= *b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// PNG with stored (uncompressed) deflate blocks. `rgb` is rows top-down.
fn png(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity((3 * w + 1) * h);
    for y in 0..h {
        raw.push(0);
        raw.extend_from_slice(&rgb[3 * w * y..3 * w * (y + 1)]);
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for v in &raw {
        a = (a + *v as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |name: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = name.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

/// Dark blue to yellow, light rising evenly (a short viridis-like ramp).
fn colour(t: f64) -> [u8; 3] {
    const STOPS: [[f64; 3]; 6] = [[68.0, 1.0, 84.0], [65.0, 68.0, 135.0], [42.0, 120.0, 142.0], [34.0, 168.0, 132.0], [122.0, 209.0, 81.0], [253.0, 231.0, 37.0]];
    let x = t.clamp(0.0, 1.0) * 5.0;
    let i = (x as usize).min(4);
    let f = x - i as f64;
    let mut c = [0u8; 3];
    for k in 0..3 {
        c[k] = (STOPS[i][k] + f * (STOPS[i + 1][k] - STOPS[i][k])) as u8;
    }
    c
}

/// 3 x 5 glyphs for `0123456789.-`, one bit per pixel, rows top-down.
const GLYPHS: [[u8; 5]; 12] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
    [0, 0, 0, 0, 2],
    [0, 0, 7, 0, 0],
];

struct Image {
    w: usize,
    h: usize,
    rgb: Vec<u8>,
}

impl Image {
    fn put(&mut self, x: usize, y: usize, c: [u8; 3]) {
        if x < self.w && y < self.h {
            self.rgb[3 * (x + self.w * y)..3 * (x + self.w * y) + 3].copy_from_slice(&c);
        }
    }
    fn number(&mut self, x: usize, y: usize, text: &str, scale: usize) {
        let mut x = x;
        for ch in text.chars() {
            let g = match ch {
                '0'..='9' => ch as usize - '0' as usize,
                '.' => 10,
                _ => 11,
            };
            for (r, bits) in GLYPHS[g].iter().enumerate() {
                for b in 0..3 {
                    if bits & (4 >> b) != 0 {
                        for dy in 0..scale {
                            for dx in 0..scale {
                                self.put(x + b * scale + dx, y + r * scale + dy, [20, 20, 20]);
                            }
                        }
                    }
                }
            }
            x += 4 * scale;
        }
    }
}

/// Slice of `values` normal to `axis` at cell `at`; the slice's long side
/// runs across the picture. NaN is drawn as wall (grey). Returns the PNG
/// bytes; the colour bar on the right runs from `lo` (bottom) to `hi`.
fn slice(field_n: [usize; 3], values: &[f32], axis: usize, at: usize, lo: f64, hi: f64) -> Vec<u8> {
    let (a, b) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    // Long side horizontal.
    let (ha, va) = if field_n[a] >= field_n[b] { (a, b) } else { (b, a) };
    let (nh, nv) = (field_n[ha], field_n[va]);
    let zoom = (900 + nh - 1) / nh;
    let (pw, ph) = (nh * zoom, nv * zoom);
    let bar = 110;
    let mut img = Image { w: pw + bar, h: ph.max(120), rgb: vec![255; 3 * (pw + bar) * ph.max(120)] };
    for y in 0..ph {
        for x in 0..pw {
            let mut ijk = [0usize; 3];
            ijk[axis] = at;
            ijk[ha] = x / zoom;
            ijk[va] = nv - 1 - y / zoom;
            let v = values[ijk[0] + field_n[0] * (ijk[1] + field_n[1] * ijk[2])];
            let c = if v.is_nan() { [110, 110, 110] } else { colour((v as f64 - lo) / (hi - lo).max(1e-30)) };
            img.put(x, y, c);
        }
    }
    let h = img.h;
    for y in 10..h - 10 {
        let t = 1.0 - (y - 10) as f64 / (h - 21) as f64;
        for x in pw + 12..pw + 34 {
            img.put(x, y, colour(t));
        }
    }
    let label = |v: f64| if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    img.number(pw + 40, 10, &label(hi), 3);
    img.number(pw + 40, h / 2 - 8, &label(0.5 * (lo + hi)), 3);
    img.number(pw + 40, h - 26, &label(lo), 3);
    png(img.w, img.h, &img.rgb)
}

fn range(v: &[f32]) -> (f64, f64) {
    let mut r = (f64::MAX, f64::MIN);
    for x in v {
        if !x.is_nan() {
            r = (r.0.min(*x as f64), r.1.max(*x as f64));
        }
    }
    r
}

fn show(r: Outcome) -> String {
    match r {
        Ok(v) => format!("{:.3} ± {:.3} ({})", v.value, v.band, v.class.label()),
        Err(e) => format!("unknown: {e}"),
    }
}

/// Blue through cyan, green and yellow to red: reads well on black.
fn bright(t: f64) -> [u8; 3] {
    const STOPS: [[f64; 3]; 5] = [[60.0, 90.0, 255.0], [40.0, 220.0, 255.0], [90.0, 255.0, 120.0], [255.0, 235.0, 60.0], [255.0, 80.0, 50.0]];
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    let f = x - i as f64;
    let mut c = [0u8; 3];
    for k in 0..3 {
        c[k] = (STOPS[i][k] + f * (STOPS[i + 1][k] - STOPS[i][k])) as u8;
    }
    c
}

impl Image {
    fn blend(&mut self, x: i64, y: i64, c: [u8; 3], a: f64) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let o = 3 * (x as usize + self.w * y as usize);
            for k in 0..3 {
                self.rgb[o + k] = (self.rgb[o + k] as f64 * (1.0 - a) + c[k] as f64 * a) as u8;
            }
        }
    }
    /// A line about 2 px wide with soft edges.
    fn line(&mut self, a: [f64; 2], b: [f64; 2], ca: [u8; 3], cb: [u8; 3], alpha: f64) {
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let steps = (len * 2.0).ceil().max(1.0) as usize;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let (x, y) = (a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]));
            let c = [(ca[0] as f64 + t * (cb[0] as f64 - ca[0] as f64)) as u8, (ca[1] as f64 + t * (cb[1] as f64 - ca[1] as f64)) as u8, (ca[2] as f64 + t * (cb[2] as f64 - ca[2] as f64)) as u8];
            let (x0, y0) = (x.floor(), y.floor());
            for dy in 0..2 {
                for dx in 0..2 {
                    let w = (1.0 - (x - x0 - dx as f64).abs()) * (1.0 - (y - y0 - dy as f64).abs());
                    self.blend(x0 as i64 + dx, y0 as i64 + dy, c, (alpha * w.max(0.0) * 0.5).min(1.0));
                }
            }
        }
    }
    fn light_number(&mut self, x: usize, y: usize, text: &str, scale: usize) {
        let before = self.rgb.clone();
        self.number(x, y, text, scale);
        for i in 0..self.rgb.len() / 3 {
            if self.rgb[3 * i..3 * i + 3] != before[3 * i..3 * i + 3] {
                self.rgb[3 * i..3 * i + 3].copy_from_slice(&[235, 235, 235]);
            }
        }
    }
}

/// Side view (z across, x up) of smoke lines around a body in a wind
/// along +z, on black, coloured by speed from 0 to `hi` m/s.
fn tunnel_picture(sol: &Solution, lines: &[reopenscad_airflow::viz::Polyline], hi: f64) -> Vec<u8> {
    let f = &sol.field;
    let zoom = (1100.0 / (f.n[2] as f64)).max(1.0);
    let (pw, ph) = ((f.n[2] as f64 * zoom) as usize, (f.n[0] as f64 * zoom) as usize);
    let bar = 120;
    let mut img = Image { w: pw + bar, h: ph, rgb: vec![0; 3 * (pw + bar) * ph] };
    for p in img.rgb.chunks_mut(3) {
        p.copy_from_slice(&[8, 10, 16]);
    }
    let to_px = |p: [f32; 3]| [(p[2] as f64 - f.origin[2]) / f.dx * zoom, ph as f64 - (p[0] as f64 - f.origin[0]) / f.dx * zoom];
    // Lines behind the body's mid-plane first, then the body, then the rest.
    let mid = f.origin[1] + 0.5 * f.n[1] as f64 * f.dx;
    let draw = |img: &mut Image, front: bool| {
        for l in lines {
            for i in 1..l.points.len() {
                if (l.points[i][1] as f64 >= mid) != front {
                    continue;
                }
                let depth = ((l.points[i][1] as f64 - mid).abs() / (0.5 * f.n[1] as f64 * f.dx)).min(1.0);
                img.line(to_px(l.points[i - 1]), to_px(l.points[i]), bright(l.speed[i - 1] as f64 / hi), bright(l.speed[i] as f64 / hi), 1.0 - 0.6 * depth);
            }
        }
    };
    draw(&mut img, true);
    // Silhouette: any solid cell along the view direction.
    let mut shadow = vec![false; f.n[0] * f.n[2]];
    for k in 0..f.n[2] {
        for j in 0..f.n[1] {
            for i in 0..f.n[0] {
                if f.is_solid(f.at(i, j, k)) {
                    shadow[i + f.n[0] * k] = true;
                }
            }
        }
    }
    for y in 0..ph {
        for x in 0..pw {
            let (i, k) = ((((ph - 1 - y) as f64 / zoom) as usize).min(f.n[0] - 1), ((x as f64 / zoom) as usize).min(f.n[2] - 1));
            if shadow[i + f.n[0] * k] {
                let edge = [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)].iter().any(|(di, dk)| {
                    let (a, b) = (i as i64 + di, k as i64 + dk);
                    a >= 0 && b >= 0 && (a as usize) < f.n[0] && (b as usize) < f.n[2] && !shadow[a as usize + f.n[0] * b as usize]
                });
                img.put(x, y, if edge { [150, 155, 165] } else { [70, 74, 84] });
            }
        }
    }
    draw(&mut img, false);
    for y in 14..ph - 14 {
        let t = 1.0 - (y - 14) as f64 / (ph - 29) as f64;
        for x in pw + 14..pw + 34 {
            img.put(x, y, bright(t));
        }
    }
    let label = |v: f64| if v >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    img.light_number(pw + 42, 14, &label(hi), 3);
    img.light_number(pw + 42, ph / 2 - 8, &label(0.5 * hi), 3);
    img.light_number(pw + 42, ph - 30, "0", 3);
    png(img.w, img.h, &img.rgb)
}

fn tunnel(dir: &str, threads: usize, grid: f64) {
    use reopenscad_airflow::viz::{slice_to_bytes, streamlines_to_bytes, Quantity, StreamOptions};
    use reopenscad_geom::testkit;
    let mut notes = String::new();
    let cube = testkit::cuboid([-40.0, -40.0, -40.0], [40.0, 40.0, 40.0], 0);
    // A body of revolution 3.5 times as long as it is thick.
    let drop = testkit::scale(&testkit::sphere(1.0, 48, 24, 0), [35.0, 35.0, 122.5]);
    let bodies: [(&str, &str, reopenscad_geom::Mesh, ([f64; 3], [f64; 3]), f64, &str); 2] = [
        ("0-wind-tunnel-cube.png", "An 80 mm cube face-on", cube, ([-40.0, -40.0, -40.0], [40.0, 40.0, 40.0]), 0.0064, "about 1.05 for a cube face-on (from memory, not checked)"),
        ("0-wind-tunnel-streamlined.png", "A streamlined body of revolution, 70 mm thick and 245 mm long (ellipsoid)", drop, ([-35.0, -35.0, -122.5], [35.0, 35.0, 122.5]), std::f64::consts::PI * 0.035 * 0.035, "roughly 0.1 to 0.2 at this Reynolds number depending on where the boundary layer separates (from memory, not checked)"),
    ];
    for (file, what, mesh, bbox, area, reference) in bodies {
        let mut s = Setup::new([-170.0, -170.0, -250.0], [170.0, 170.0, 450.0], grid);
        s.faces = Faces::Wind([0.0, 0.0, 5.0]);
        s.options.threads = threads;
        s.options.max_steps = 16_000;
        s.parts.push(Part { name: "Body".into(), mesh, thermal: None, watts: 0.0 });
        match run(&s, &mut |_| true) {
            Err(e) => writeln!(notes, "{file}: NOT MADE: {e}\n").unwrap(),
            Ok(sol) => {
                let o = StreamOptions { step_cells: 0.5, max_length: 2000.0, max_points: 6000, min_speed: 0.02, both_ways: false };
                // Three sheets of lines: the mid-plane and one each side.
                let lines = sol.wind_tunnel_lines([41, 3], Some(bbox), 24, &o).unwrap();
                let hi = 7.5;
                std::fs::File::create(format!("{dir}/{file}")).unwrap().write_all(&tunnel_picture(&sol, &lines, hi)).unwrap();
                let bytes = streamlines_to_bytes(&lines);
                std::fs::write(format!("{dir}/{}", file.replace(".png", ".lines.bin")), &bytes).unwrap();
                let (_, top) = range(&sol.field.speed);
                let wake = file.replace("0-wind-tunnel", "2-wake-speed");
                std::fs::File::create(format!("{dir}/{wake}")).unwrap().write_all(&slice(sol.field.n, &sol.field.speed, 1, sol.field.n[1] / 2, 0.0, top)).unwrap();
                writeln!(notes, "{wake}").unwrap();
                writeln!(notes, "  Same run: air speed at the last instant on the plane y = 0 (x up, z across), m/s, scale 0 to {top:.2}. Grey = solid. Not averaged, so the wake's eddies show as far as the grid resolves them.").unwrap();
                let sl = sol.field.slice(1, 0.0, Quantity::MeanSpeed);
                std::fs::write(format!("{dir}/{}", file.replace(".png", ".slice.bin")), slice_to_bytes(&sl)).unwrap();
                let d = sol.drag("Body");
                let cd = d.as_ref().map(|d| d.value / (0.5 * sol.units.rho * 25.0 * area)).unwrap_or(f64::NAN);
                let vertices: usize = lines.iter().map(|l| l.points.len()).sum();
                let longest = lines.iter().map(|l| *l.time.last().unwrap() - l.time[0]).fold(0.0f32, f32::max);
                writeln!(notes, "{file}").unwrap();
                writeln!(notes, "  {what} in a 5 m/s wind (left to right), box 340 x 340 x 700 mm, cell {grid} mm.").unwrap();
                writeln!(notes, "  Side view. {} smoke lines ({} vertices) traced through the velocity averaged over the last {} samples: a rake of 41 x 3 from the upwind face plus 24 seeded just behind the body and traced both ways. Colour = air speed, 0 (blue) to {hi} m/s (red); the bar shows {hi}, {} and 0. Lines off the mid-plane are dimmer. Grey = the body's silhouette on the grid.", lines.len(), vertices, sol.field.mean_samples, hi / 2.0).unwrap();
                writeln!(notes, "  Longest travel time along one line: {longest:.3} s (each vertex carries its time, so a viewer can move particles at true relative speed).").unwrap();
                writeln!(notes, "  Cached forms written beside the picture: .lines.bin ({} bytes, format RSAL v1) and .slice.bin (mid-plane mean speed, format RSAS v1).", bytes.len()).unwrap();
                writeln!(notes, "  drag: {} N", show(d)).unwrap();
                writeln!(notes, "  drag coefficient on the frontal area: {cd:.3}   (reference: {reference})").unwrap();
                let i = &sol.info;
                writeln!(notes, "  grid: {} cells, {} steps, settled {}, {:.0} s on {} threads (machine shared with other jobs); Reynolds {:.0}, y+ {:.0}", i.cells, i.steps, i.settled, i.seconds, threads, i.reynolds, i.y_plus).unwrap();
                writeln!(notes).unwrap();
            }
        }
    }
    writeln!(notes, "What these two pictures can and cannot be trusted for:").unwrap();
    writeln!(notes, "  - The shape of the flow far from the body and the size of a bluff body's wake: yes, roughly.").unwrap();
    writeln!(notes, "  - The streamlined body: NO. Where the flow leaves a smooth surface is set by a boundary layer a fraction of a millimetre thick; the cells are {grid} mm and there is no wall model. The wake drawn behind it and its drag are an artefact of the grid, most likely too large. The API marks such a drag as a rough estimate.").unwrap();
    writeln!(notes, "  - Lines are traced through a time-averaged field, so they are smooth and steady. The real wake sheds eddies; an average hides them. Inside the wake the averaged speed is small and noisy, so the lines there wander and end early.").unwrap();
    writeln!(notes, "  - Lines stop where they meet the body, leave the box, or reach still air.").unwrap();
    std::fs::write(format!("{dir}/wind-tunnel.txt"), notes).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = args.first().cloned().unwrap_or_else(|| ".".to_string());
    let threads = args.iter().find_map(|a| a.strip_prefix("threads=").and_then(|v| v.parse().ok())).unwrap_or(4);
    std::fs::create_dir_all(&dir).unwrap();
    if args.iter().any(|a| a == "tunnel") {
        let grid = args.iter().find_map(|a| a.strip_prefix("grid=").and_then(|v| v.parse().ok())).unwrap_or(5.0);
        tunnel(&dir, threads, grid);
        return;
    }
    let mut notes = String::new();
    let save = |name: &str, bytes: Vec<u8>| {
        std::fs::File::create(format!("{dir}/{name}")).unwrap().write_all(&bytes).unwrap();
    };
    let info = |sol: &Solution| {
        let i = &sol.info;
        format!(
            "  grid: {} cells, {} steps, settled {}, {:.0} s on {} threads (machine shared with other jobs)\n  Reynolds {:.0}, cell Reynolds {:.0}, y+ {:.0}, turbulent {}\n",
            i.cells, i.steps, i.settled, i.seconds, threads, i.reynolds, i.cell_reynolds, i.y_plus, i.turbulent
        )
    };

    let want = |name: &str| args.len() < 2 || args.iter().skip(1).all(|a| a.contains('=')) || args.iter().any(|a| a == name);
    // 1. The fan duct.
    let mut s = duct44_setup(1.0);
    if !want("duct") {
        s.options.max_cells = 1;
    }
    s.options.threads = threads;
    s.options.max_steps = 100_000;
    match run(&s, &mut |_| true) {
        Err(Unknown::TooLarge { limit: 1, .. }) => {}
        Err(e) => writeln!(notes, "1-fan-duct-speed.png: NOT MADE: {e}\n").unwrap(),
        Ok(sol) => {
            let (_, hi) = range(&sol.field.speed);
            save("1-fan-duct-speed.png", slice(sol.field.n, &sol.field.speed, 1, sol.field.n[1] / 2, 0.0, hi));
            writeln!(notes, "1-fan-duct-speed.png").unwrap();
            writeln!(notes, "  Fan duct: 40 mm fan (curve 0/32, 6/24, 10/12, 13.6/0 m3/h/Pa) into a duct that lofts from a 38 mm round bore to a 20 x 10 mm slot, open air around.").unwrap();
            writeln!(notes, "  Slice: plane y = 0 (x up, z across, flow left to right), air speed at the last step, m/s. Grey = solid. Scale 0 to {hi:.2} m/s. Cell 1.0 mm.").unwrap();
            writeln!(notes, "  flow at the slot: {} m3/h   (hand estimate: 4.3)", show(sol.flow_rate("slot"))).unwrap();
            writeln!(notes, "  flow at the intake: {} m3/h   (must equal the slot)", show(sol.flow_rate("intake"))).unwrap();
            writeln!(notes, "  fan pressure rise: {} Pa   (hand estimate 26)", show(sol.fan_pressure("fan"))).unwrap();
            writeln!(notes, "  jet speed 10 mm past the slot: {} m/s   (hand estimate 6)", show(sol.speed("jet"))).unwrap();
            write!(notes, "{}", info(&sol)).unwrap();
            writeln!(notes, "  Not trustworthy: the flow is turbulent and there is no wall model, so every number is ±30 % at best. The fan is a flat disc that pushes along the axis: no swirl, no blades, no hub wake. The picture is one instant, not the time mean.\n").unwrap();
        }
    }

    // 2. A 100 mm cube in a 5 m/s wind.
    let mut s = scene_wind(5.0);
    s.options.threads = threads;
    s.options.max_steps = 60_000;
    if !want("cube") {
        s.options.max_cells = 1;
    }
    match run(&s, &mut |_| true) {
        Err(Unknown::TooLarge { limit: 1, .. }) => {}
        Err(e) => writeln!(notes, "2-cube-wake-speed.png: NOT MADE: {e}\n").unwrap(),
        Ok(sol) => {
            let (_, hi) = range(&sol.field.speed);
            save("2-cube-wake-speed.png", slice(sol.field.n, &sol.field.speed, 1, sol.field.n[1] / 2, 0.0, hi));
            let d = sol.drag("Body");
            let cd = d.as_ref().map(|d| d.value / (0.5 * sol.units.rho * 25.0 * 0.01)).unwrap_or(f64::NAN);
            writeln!(notes, "2-cube-wake-speed.png").unwrap();
            writeln!(notes, "  A 100 mm cube face-on in a 5 m/s wind, box 400 x 400 x 700 mm (blockage 6 %).").unwrap();
            writeln!(notes, "  Slice: plane y = 0 (x up, z across, wind left to right), air speed at the last step, m/s. Grey = solid. Scale 0 to {hi:.2} m/s. Cell 5 mm (20 cells across the cube).").unwrap();
            writeln!(notes, "  drag: {} N", show(d)).unwrap();
            writeln!(notes, "  drag coefficient: {cd:.3}   (textbook value for a cube face-on is about 1.05, quoted from memory, not checked)").unwrap();
            write!(notes, "{}", info(&sol)).unwrap();
            writeln!(notes, "  Not trustworthy: drag of a sharp-edged body is the easy case (the flow separates at the edges whatever the grid). A rounded or streamlined body would not be: separation there depends on a boundary layer this grid cannot see. Blockage is not corrected. The picture is one instant.\n").unwrap();
        }
    }

    // 3. A heated chip in a duct.
    let z = [0.0, 0.0, 1.0];
    let mut s = Setup::new([-12.0, -7.0, 0.0], [12.0, 7.0, 60.0], 0.5);
    s.faces = Faces::Closed;
    s.ambient = 25.0;
    s.options.threads = threads;
    s.options.max_steps = 30_000;
    if !want("chip") {
        s.options.max_cells = 1;
    }
    s.parts.push(Part { name: "Tube".into(), mesh: rect_tube(20.0, 10.0, 1.5, -5.0, 65.0), thermal: None, watts: 0.0 });
    s.parts.push(Part { name: "Chip".into(), mesh: reopenscad_geom::testkit::cuboid([-3.0, -5.5, 12.0], [3.0, -1.0, 18.0], 0), thermal: Some(Solid { k: 5.0, emissivity: 0.0 }), watts: 0.2 });
    let rect = |zc: f64| Region::Rect { centre: [0.0, 0.0, zc], axis: z, across: [1.0, 0.0, 0.0], size: [20.0, 10.0], layers: 1.0 };
    s.openings.push(Opening { name: "in".into(), region: rect(0.0), axis: z, kind: OpeningKind::InletSpeed(1.0) });
    s.openings.push(Opening { name: "out".into(), region: rect(60.0), axis: z, kind: OpeningKind::Outlet });
    s.probes.push(Probe { name: "wake".into(), at: [0.25, -3.25, 24.25] });
    match run(&s, &mut |_| true) {
        Err(Unknown::TooLarge { limit: 1, .. }) => {}
        Err(e) => writeln!(notes, "3-heated-chip-temperature.png: NOT MADE: {e}\n").unwrap(),
        Ok(sol) => {
            let (lo, hi) = range(&sol.field.temperature);
            save("3-heated-chip-temperature.png", slice(sol.field.n, &sol.field.temperature, 0, sol.field.n[0] / 2, lo, hi));
            let (_, shi) = range(&sol.field.speed);
            save("3-heated-chip-speed.png", slice(sol.field.n, &sol.field.speed, 0, sol.field.n[0] / 2, 0.0, shi));
            writeln!(notes, "3-heated-chip-temperature.png, 3-heated-chip-speed.png").unwrap();
            writeln!(notes, "  A 6 x 4.5 x 6 mm block (0.2 W, k = 5 W/m/K) on the floor of a 20 x 10 mm duct, air in at 1 m/s and 25 C from the left.").unwrap();
            writeln!(notes, "  Slice: plane x = 0 (y up, z across). Temperature picture: C, scale {lo:.1} to {hi:.1}; the block is drawn with its own temperature, walls that pass no heat are grey. Speed picture: m/s, scale 0 to {shi:.2}. Cell 0.5 mm.").unwrap();
            writeln!(notes, "  hottest point of the block: {} C", show(sol.temperature_of("Chip"))).unwrap();
            writeln!(notes, "  air 6 mm behind the block: {} C", show(sol.temperature_at("wake"))).unwrap();
            writeln!(notes, "  pressure drop inlet to outlet: {} Pa", show(sol.pressure_drop("in", "out"))).unwrap();
            write!(notes, "{}", info(&sol)).unwrap();
            writeln!(notes, "  Not trustworthy: the block temperature is not grid-converged (the same block read a 48 K rise at 2 mm cells and 33 K at 1 mm in the bench), and the air side makes about 6 % more heat than is released (energy balance fails the 1 % target). Treat the temperature rise as ±30 %. No radiation in this picture. The duct walls pass no heat.\n").unwrap();
        }
    }
    writeln!(notes, "Colours: dark purple = low, yellow = high, even steps of lightness. The three numbers on the bar are its top, middle and bottom values.").unwrap();
    writeln!(notes, "These are raw slices of the last time step. Smoke lines: run with `tunnel`.").unwrap();
    let name = args.iter().skip(1).find(|a| !a.contains('=')).cloned().unwrap_or_else(|| "all".to_string());
    std::fs::write(format!("{dir}/slices-{name}.txt"), notes).unwrap();
}
