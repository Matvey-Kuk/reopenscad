//! Reading mesh files and cleaning them: weld, drop broken triangles, describe what is left.
//!
//! Nothing is invented: holes stay open and no vertex is moved. Welding joins only vertices
//! whose coordinates are bitwise equal as `f32` (with `-0.0` counted as `0.0`); no distance
//! tolerance is used, because a tolerance can close real slits and move measured surface.
//! Scanner exports repeat each vertex exactly, so the exact weld recovers the connectivity.

use crate::ScanError;
use reopenscad_geom::predicates::collinear;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    StlBinary,
    StlAscii,
    Obj,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::StlBinary => "binary STL",
            Format::StlAscii => "ASCII STL",
            Format::Obj => "OBJ",
        }
    }
}

/// A welded triangle mesh as read from a file. Coordinates are kept as `f32`, the precision
/// of STL.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawMesh {
    pub verts: Vec<[f32; 3]>,
    pub tris: Vec<[u32; 3]>,
}

/// One boundary loop: the rim of a hole, or the outer edge of an open scan.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundaryLoop {
    pub edges: usize,
    pub length: f64,
    pub centre: [f64; 3],
    pub bounds: ([f64; 3], [f64; 3]),
    /// False when the chain of open edges did not return to its start (branching boundary).
    pub closed: bool,
}

/// What the file held and what cleaning did.
#[derive(Clone, Debug, PartialEq)]
pub struct CleanReport {
    pub format: Format,
    /// Triangles and vertex records in the file.
    pub source_triangles: usize,
    /// Triangles dropped: a non-finite coordinate, two corners at the same point, or all
    /// three on one line (decided exactly).
    pub dropped_nonfinite: usize,
    pub dropped_degenerate: usize,
    /// Triangles and vertices kept.
    pub triangles: usize,
    pub vertices: usize,
    /// Connected pieces, and the triangle counts of the largest (at most 8).
    pub components: usize,
    pub largest_components: Vec<usize>,
    /// Edges with only one triangle, and the loops they form, longest first (at most
    /// 1000 are kept; `boundary_loop_count` is the full number).
    pub open_edges: usize,
    pub boundary_loop_count: usize,
    pub boundary_loops: Vec<BoundaryLoop>,
    pub open_length: f64,
    /// Edges shared by three or more triangles.
    pub non_manifold_edges: usize,
    /// Edges whose two triangles disagree about which side is outside.
    pub inconsistent_edges: usize,
    pub bounds: ([f64; 3], [f64; 3]),
    pub area: f64,
    /// Enclosed volume; only when the mesh is closed and consistently oriented.
    pub volume: Option<f64>,
}

impl CleanReport {
    pub fn is_closed(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0
    }
}

/// Exact-weld table: open addressing over the vertex list.
struct Welder {
    table: Vec<u32>,
    mask: usize,
    verts: Vec<[f32; 3]>,
}

impl Welder {
    fn new(expected_records: usize) -> Welder {
        let cap = (expected_records.max(16)).next_power_of_two();
        Welder { table: vec![u32::MAX; cap], mask: cap - 1, verts: Vec::with_capacity(expected_records / 5 + 16) }
    }

    fn grow(&mut self) {
        let cap = self.table.len() * 2;
        self.table = vec![u32::MAX; cap];
        self.mask = cap - 1;
        for (i, v) in self.verts.iter().enumerate() {
            let mut h = Self::hash(v) & self.mask;
            while self.table[h] != u32::MAX {
                h = (h + 1) & self.mask;
            }
            self.table[h] = i as u32;
        }
    }

    #[inline]
    fn hash(p: &[f32; 3]) -> usize {
        let a = p[0].to_bits() as u64 | (p[1].to_bits() as u64) << 32;
        let b = p[2].to_bits() as u64;
        let mut x = a.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        x ^= x >> 29;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        (x ^ (x >> 32)) as usize
    }

    /// Index of the vertex at `p`. `p` must be finite.
    #[inline]
    fn add(&mut self, mut p: [f32; 3]) -> u32 {
        for x in &mut p {
            if *x == 0.0 {
                *x = 0.0; // -0.0 and 0.0 are the same place
            }
        }
        if self.verts.len() * 2 >= self.table.len() {
            self.grow();
        }
        let mut h = Self::hash(&p) & self.mask;
        loop {
            let i = self.table[h];
            if i == u32::MAX {
                let id = self.verts.len() as u32;
                self.table[h] = id;
                self.verts.push(p);
                return id;
            }
            let q = &self.verts[i as usize];
            if q[0].to_bits() == p[0].to_bits() && q[1].to_bits() == p[1].to_bits() && q[2].to_bits() == p[2].to_bits() {
                return i;
            }
            h = (h + 1) & self.mask;
        }
    }
}

struct Builder {
    weld: Welder,
    tris: Vec<[u32; 3]>,
    source: usize,
    nonfinite: usize,
    degenerate: usize,
}

impl Builder {
    fn new(expected_tris: usize) -> Builder {
        Builder { weld: Welder::new(expected_tris * 2), tris: Vec::with_capacity(expected_tris), source: 0, nonfinite: 0, degenerate: 0 }
    }

    #[inline]
    fn tri(&mut self, t: [[f32; 3]; 3]) {
        self.source += 1;
        if t.iter().any(|p| p.iter().any(|x| !x.is_finite())) {
            self.nonfinite += 1;
            return;
        }
        let i = [self.weld.add(t[0]), self.weld.add(t[1]), self.weld.add(t[2])];
        if i[0] == i[1] || i[1] == i[2] || i[0] == i[2] {
            self.degenerate += 1;
            return;
        }
        let d = |p: [f32; 3]| [p[0] as f64, p[1] as f64, p[2] as f64];
        if collinear(&d(t[0]), &d(t[1]), &d(t[2])) {
            self.degenerate += 1;
            return;
        }
        self.tris.push(i);
    }
}

fn detect(bytes: &[u8], name: &str) -> Result<Format, ScanError> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".obj") {
        return Ok(Format::Obj);
    }
    if lower.ends_with(".3mf") {
        return Err(ScanError::Format("3MF is not supported yet; export the scan as STL or OBJ".into()));
    }
    if bytes.len() >= 84 {
        let n = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as u64;
        if 84 + 50 * n == bytes.len() as u64 {
            return Ok(Format::StlBinary);
        }
    }
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let t = text.trim_start();
    if t.starts_with("solid") {
        return Ok(Format::StlAscii);
    }
    if t.lines().any(|l| l.starts_with("v ") || l.starts_with("f ")) {
        return Ok(Format::Obj);
    }
    Err(ScanError::Format(format!(
        "{name} is neither binary STL (its size does not match its triangle count), ASCII STL nor OBJ"
    )))
}

fn floats3<'a>(it: &mut impl Iterator<Item = &'a str>) -> Option<[f32; 3]> {
    let mut p = [0.0f32; 3];
    for x in &mut p {
        *x = it.next()?.parse().ok()?;
    }
    Some(p)
}

/// Reads and cleans a mesh file held in memory. `name` is used for the format (extension) and
/// in messages.
pub fn read(bytes: &[u8], name: &str) -> Result<(RawMesh, CleanReport), ScanError> {
    let format = detect(bytes, name)?;
    let mut b;
    match format {
        Format::StlBinary => {
            let n = (bytes.len() - 84) / 50;
            b = Builder::new(n);
            for rec in bytes[84..].chunks_exact(50) {
                let f = |o: usize| f32::from_le_bytes(rec[o..o + 4].try_into().unwrap());
                b.tri([[f(12), f(16), f(20)], [f(24), f(28), f(32)], [f(36), f(40), f(44)]]);
            }
        }
        Format::StlAscii => {
            let text = std::str::from_utf8(bytes).map_err(|_| ScanError::Format(format!("{name} is not valid text")))?;
            b = Builder::new(bytes.len() / 200);
            let mut cur: Vec<[f32; 3]> = Vec::with_capacity(3);
            for (ln, line) in text.lines().enumerate() {
                let mut it = line.split_ascii_whitespace();
                match it.next() {
                    Some("vertex") => {
                        let p = floats3(&mut it).ok_or_else(|| ScanError::Format(format!("{name}:{}: bad vertex", ln + 1)))?;
                        cur.push(p);
                    }
                    Some("endloop") | Some("endfacet") => {
                        if cur.len() == 3 {
                            b.tri([cur[0], cur[1], cur[2]]);
                        } else if !cur.is_empty() {
                            return Err(ScanError::Format(format!("{name}:{}: a facet with {} vertices", ln + 1, cur.len())));
                        }
                        cur.clear();
                    }
                    _ => {}
                }
            }
        }
        Format::Obj => {
            let text = std::str::from_utf8(bytes).map_err(|_| ScanError::Format(format!("{name} is not valid text")))?;
            let mut pts: Vec<[f32; 3]> = Vec::new();
            b = Builder::new(bytes.len() / 60);
            let mut face: Vec<[f32; 3]> = Vec::new();
            for (ln, line) in text.lines().enumerate() {
                let mut it = line.split_ascii_whitespace();
                match it.next() {
                    Some("v") => {
                        pts.push(floats3(&mut it).ok_or_else(|| ScanError::Format(format!("{name}:{}: bad vertex", ln + 1)))?);
                    }
                    Some("f") => {
                        face.clear();
                        for tok in it {
                            let s = tok.split('/').next().unwrap_or("");
                            let i: i64 = s.parse().map_err(|_| ScanError::Format(format!("{name}:{}: bad face index", ln + 1)))?;
                            let k = if i < 0 { pts.len() as i64 + i } else { i - 1 };
                            let p = *pts.get(k as usize).filter(|_| k >= 0).ok_or_else(|| ScanError::Format(format!("{name}:{}: face index out of range", ln + 1)))?;
                            face.push(p);
                        }
                        for k in 1..face.len().saturating_sub(1) {
                            b.tri([face[0], face[k], face[k + 1]]);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if b.tris.is_empty() {
        return Err(ScanError::Empty(format!("{name} has no usable triangles ({} in the file)", b.source)));
    }
    let mesh = RawMesh { verts: b.weld.verts, tris: b.tris };
    let mut report = describe(&mesh);
    report.format = format;
    report.source_triangles = b.source;
    report.dropped_nonfinite = b.nonfinite;
    report.dropped_degenerate = b.degenerate;
    Ok((mesh, report))
}

fn find(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}

/// Topology and size of a welded mesh.
pub fn describe(mesh: &RawMesh) -> CleanReport {
    let nv = mesh.verts.len();
    let nt = mesh.tris.len();
    let p = |i: u32| {
        let v = mesh.verts[i as usize];
        [v[0] as f64, v[1] as f64, v[2] as f64]
    };
    // Half-edges as lo << 33 | hi << 1 | direction, bucketed by `lo` and sorted on threads.
    let threads = std::thread::available_parallelism().map_or(1, |x| x.get()).clamp(1, 16);
    let bucket = |lo: u32| (lo as usize * threads) / nv.max(1);
    let mut counts = vec![0usize; threads];
    for t in &mesh.tris {
        for k in 0..3 {
            counts[bucket(t[k].min(t[(k + 1) % 3]))] += 1;
        }
    }
    let mut buckets: Vec<Vec<u64>> = counts.iter().map(|&c| Vec::with_capacity(c)).collect();
    for t in &mesh.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (lo, hi, dir) = if a < b { (a, b, 0u64) } else { (b, a, 1u64) };
            buckets[bucket(lo)].push((lo as u64) << 33 | (hi as u64) << 1 | dir);
        }
    }
    std::thread::scope(|s| {
        for b in buckets.iter_mut() {
            s.spawn(move || b.sort_unstable());
        }
    });
    let mut open: Vec<(u32, u32)> = Vec::new();
    let (mut non_manifold, mut inconsistent) = (0usize, 0usize);
    for b in &buckets {
        let mut i = 0;
        while i < b.len() {
            let key = b[i] >> 1;
            let mut j = i + 1;
            while j < b.len() && b[j] >> 1 == key {
                j += 1;
            }
            match j - i {
                1 => {
                    // Keep the triangle's own direction, so loops run consistently.
                    let (lo, hi) = ((key >> 32) as u32, (key & 0xFFFF_FFFF) as u32);
                    open.push(if b[i] & 1 == 0 { (lo, hi) } else { (hi, lo) });
                }
                2 => {
                    if b[i] & 1 == b[i + 1] & 1 {
                        inconsistent += 1;
                    }
                }
                _ => non_manifold += 1,
            }
            i = j;
        }
    }
    drop(buckets);
    // Boundary loops: follow open edges head to tail.
    open.sort_unstable();
    let mut used = vec![false; open.len()];
    let mut loops: Vec<BoundaryLoop> = Vec::new();
    let mut open_length = 0.0;
    for s0 in 0..open.len() {
        if used[s0] {
            continue;
        }
        let start = open[s0].0;
        let mut cur = s0;
        let (mut edges, mut length) = (0usize, 0.0f64);
        let mut c = [0.0f64; 3];
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut closed = false;
        loop {
            used[cur] = true;
            let (a, b) = (p(open[cur].0), p(open[cur].1));
            let l = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
            edges += 1;
            length += l;
            for k in 0..3 {
                c[k] += 0.5 * (a[k] + b[k]) * l;
                lo[k] = lo[k].min(a[k]).min(b[k]);
                hi[k] = hi[k].max(a[k]).max(b[k]);
            }
            let next = open[cur].1;
            if next == start {
                closed = true;
                break;
            }
            let from = open.partition_point(|e| e.0 < next);
            let mut found = None;
            let mut j = from;
            while j < open.len() && open[j].0 == next {
                if !used[j] {
                    found = Some(j);
                    break;
                }
                j += 1;
            }
            match found {
                Some(j) => cur = j,
                None => break,
            }
        }
        if length > 0.0 {
            for x in &mut c {
                *x /= length;
            }
        } else {
            c = p(start);
        }
        open_length += length;
        loops.push(BoundaryLoop { edges, length, centre: c, bounds: (lo, hi), closed });
    }
    loops.sort_by(|a, b| b.length.total_cmp(&a.length).then(b.edges.cmp(&a.edges)));
    let boundary_loop_count = loops.len();
    loops.truncate(1000);
    // Components.
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    for t in &mesh.tris {
        for &v in &t[1..] {
            let (a, b) = (find(&mut parent, t[0]), find(&mut parent, v));
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut size = vec![0u32; nv];
    for t in &mesh.tris {
        let r = find(&mut parent, t[0]);
        size[r as usize] += 1;
    }
    let mut sizes: Vec<usize> = size.iter().filter(|&&s| s > 0).map(|&s| s as usize).collect();
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let components = sizes.len();
    sizes.truncate(8);
    // Size.
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for v in &mesh.verts {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k] as f64);
            hi[k] = hi[k].max(v[k] as f64);
        }
    }
    let o = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
    let (mut area, mut vol6) = (0.0f64, 0.0f64);
    for t in &mesh.tris {
        let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
        let (a, b, c) = ([a[0] - o[0], a[1] - o[1], a[2] - o[2]], [b[0] - o[0], b[1] - o[1], b[2] - o[2]], [c[0] - o[0], c[1] - o[1], c[2] - o[2]]);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        area += 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        vol6 += a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    }
    let closed = open.is_empty() && non_manifold == 0 && inconsistent == 0;
    CleanReport {
        format: Format::StlBinary,
        source_triangles: nt,
        dropped_nonfinite: 0,
        dropped_degenerate: 0,
        triangles: nt,
        vertices: nv,
        components,
        largest_components: sizes,
        open_edges: open.len(),
        boundary_loop_count,
        boundary_loops: loops,
        open_length,
        non_manifold_edges: non_manifold,
        inconsistent_edges: inconsistent,
        bounds: (lo, hi),
        area,
        volume: if closed { Some(vol6 / 6.0) } else { None },
    }
}
