//! Opening a scan: read, hash, and either load the cleaned mesh and its search tree from the
//! cache or import, clean, index and store them.
//!
//! A cache file is named after the 128-bit hash of the source file's bytes and the engine
//! version, and carries a hash of its own payload. A file that is short, damaged, written by
//! another engine version or on a machine with another byte order is ignored and rebuilt. The
//! source file is only ever read.

use crate::hash::{hash128, hex};
use crate::import::{self, BoundaryLoop, CleanReport, Format, RawMesh};
use crate::ScanError;
use reopenscad_analysis::{MeshIndex, Tree};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Bump when the cleaning rules, the tree layout or the cache layout change.
pub const ENGINE_VERSION: u32 = 2;
const MAGIC: &[u8; 8] = b"RSCAN\0\x01\n";
const HEADER: usize = 8 + 4 + 4 + 16 + 8 + 8 + 8 + 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Read and cleaned from the source file.
    Imported,
    /// Loaded from the cache.
    Cache,
}

/// Milliseconds spent in each stage of opening a scan.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OpenTimings {
    pub read_ms: f64,
    pub hash_ms: f64,
    /// Parse, weld and describe (0 when loaded from the cache).
    pub clean_ms: f64,
    /// Building the search tree (0 when loaded from the cache).
    pub index_ms: f64,
    /// Reading and checking the cache file, or writing it.
    pub cache_ms: f64,
    pub total_ms: f64,
}

/// A cleaned scan with its search tree.
#[derive(Clone, Debug)]
pub struct Scan {
    pub index: MeshIndex,
    pub report: CleanReport,
    /// Hash of the source file's bytes.
    pub hash: [u8; 16],
    pub origin: Origin,
    pub timings: OpenTimings,
    /// Something the user should hear about the cache (damaged and rebuilt, could not be written).
    pub cache_note: Option<String>,
    pub cache_file: Option<PathBuf>,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Builds the search tree for a cleaned mesh.
pub fn index_mesh(mesh: RawMesh) -> MeshIndex {
    let verts: Vec<[f64; 3]> = mesh.verts.iter().map(|v| [v[0] as f64, v[1] as f64, v[2] as f64]).collect();
    MeshIndex::from_owned(verts, mesh.tris, Vec::new())
}

/// Cleans and indexes a mesh file held in memory, without a cache.
pub fn from_bytes(bytes: &[u8], name: &str) -> Result<Scan, ScanError> {
    let t0 = Instant::now();
    let hash = hash128(bytes);
    let hash_ms = ms(t0);
    let t = Instant::now();
    let (mesh, report) = import::read(bytes, name)?;
    let clean_ms = ms(t);
    let t = Instant::now();
    let index = index_mesh(mesh);
    let index_ms = ms(t);
    Ok(Scan {
        index,
        report,
        hash,
        origin: Origin::Imported,
        timings: OpenTimings { read_ms: 0.0, hash_ms, clean_ms, index_ms, cache_ms: 0.0, total_ms: ms(t0) },
        cache_note: None,
        cache_file: None,
    })
}

/// Opens a scan file. With a cache directory, the cleaned mesh and its tree are loaded from
/// there when present and valid, and stored there otherwise.
pub fn open(path: &Path, cache_dir: Option<&Path>) -> Result<Scan, ScanError> {
    let t0 = Instant::now();
    let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
    let bytes = std::fs::read(path).map_err(|e| ScanError::Io(format!("cannot read {}: {e}", path.display())))?;
    let read_ms = ms(t0);
    let t = Instant::now();
    let hash = hash128(&bytes);
    let hash_ms = ms(t);
    let file = cache_dir.map(|d| d.join(format!("{}-e{ENGINE_VERSION}.rscan", hex(&hash))));
    let mut note = None;
    if let Some(f) = &file {
        if f.exists() {
            let t = Instant::now();
            match load(f, &hash) {
                Ok((index, report)) => {
                    return Ok(Scan {
                        index,
                        report,
                        hash,
                        origin: Origin::Cache,
                        timings: OpenTimings { read_ms, hash_ms, clean_ms: 0.0, index_ms: 0.0, cache_ms: ms(t), total_ms: ms(t0) },
                        cache_note: None,
                        cache_file: file,
                    });
                }
                Err(why) => note = Some(format!("the cached copy was unusable ({why}) and has been rebuilt")),
            }
        }
    }
    let mut scan = from_bytes(&bytes, &name)?;
    drop(bytes);
    scan.timings.read_ms = read_ms;
    scan.timings.hash_ms = hash_ms;
    if let Some(f) = &file {
        let t = Instant::now();
        if let Err(e) = store(f, &scan) {
            note = Some(format!("the cache could not be written to {}: {e}", f.display()));
        }
        scan.timings.cache_ms = ms(t);
    }
    scan.cache_note = note;
    scan.cache_file = file;
    scan.timings.total_ms = ms(t0);
    Ok(scan)
}

struct W(Vec<u8>);
impl W {
    fn u(&mut self, x: u64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    fn f(&mut self, x: f64) {
        self.0.extend_from_slice(&x.to_le_bytes());
    }
    fn v(&mut self, p: [f64; 3]) {
        for x in p {
            self.f(x);
        }
    }
}

struct R<'a>(&'a [u8]);
impl R<'_> {
    fn u(&mut self) -> Result<u64, String> {
        if self.0.len() < 8 {
            return Err("truncated report".into());
        }
        let (a, b) = self.0.split_at(8);
        self.0 = b;
        Ok(u64::from_le_bytes(a.try_into().unwrap()))
    }
    fn f(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.u()?))
    }
    fn v(&mut self) -> Result<[f64; 3], String> {
        Ok([self.f()?, self.f()?, self.f()?])
    }
}

fn report_bytes(r: &CleanReport) -> Vec<u8> {
    let mut w = W(Vec::new());
    w.u(match r.format {
        Format::StlBinary => 0,
        Format::StlAscii => 1,
        Format::Obj => 2,
    });
    for x in [r.source_triangles, r.dropped_nonfinite, r.dropped_degenerate, r.triangles, r.vertices, r.components, r.open_edges, r.boundary_loop_count, r.non_manifold_edges, r.inconsistent_edges] {
        w.u(x as u64);
    }
    w.u(r.largest_components.len() as u64);
    for &c in &r.largest_components {
        w.u(c as u64);
    }
    w.f(r.open_length);
    w.v(r.bounds.0);
    w.v(r.bounds.1);
    w.f(r.area);
    w.u(r.volume.is_some() as u64);
    w.f(r.volume.unwrap_or(0.0));
    w.u(r.boundary_loops.len() as u64);
    for l in &r.boundary_loops {
        w.u(l.edges as u64);
        w.u(l.closed as u64);
        w.f(l.length);
        w.v(l.centre);
        w.v(l.bounds.0);
        w.v(l.bounds.1);
    }
    w.0
}

fn report_from(bytes: &[u8]) -> Result<CleanReport, String> {
    let mut r = R(bytes);
    let format = match r.u()? {
        0 => Format::StlBinary,
        1 => Format::StlAscii,
        2 => Format::Obj,
        _ => return Err("unknown format tag".into()),
    };
    let mut n = [0usize; 10];
    for x in &mut n {
        *x = r.u()? as usize;
    }
    let k = r.u()? as usize;
    if k > 64 {
        return Err("implausible report".into());
    }
    let mut largest = Vec::with_capacity(k);
    for _ in 0..k {
        largest.push(r.u()? as usize);
    }
    let open_length = r.f()?;
    let bounds = (r.v()?, r.v()?);
    let area = r.f()?;
    let has_volume = r.u()? != 0;
    let volume = r.f()?;
    let nl = r.u()? as usize;
    if nl > 100_000 {
        return Err("implausible report".into());
    }
    let mut loops = Vec::with_capacity(nl);
    for _ in 0..nl {
        let edges = r.u()? as usize;
        let closed = r.u()? != 0;
        loops.push(BoundaryLoop { edges, closed, length: r.f()?, centre: r.v()?, bounds: (r.v()?, r.v()?) });
    }
    Ok(CleanReport {
        format,
        source_triangles: n[0],
        dropped_nonfinite: n[1],
        dropped_degenerate: n[2],
        triangles: n[3],
        vertices: n[4],
        components: n[5],
        largest_components: largest,
        open_edges: n[6],
        boundary_loop_count: n[7],
        boundary_loops: loops,
        open_length,
        non_manifold_edges: n[8],
        inconsistent_edges: n[9],
        bounds,
        area,
        volume: if has_volume { Some(volume) } else { None },
    })
}

fn store(file: &Path, scan: &Scan) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let rep = report_bytes(&scan.report);
    let (verts, tris) = (scan.index.verts(), scan.index.tris());
    let mut out: Vec<u8> = Vec::with_capacity(HEADER + rep.len() + verts.len() * 12 + tris.len() * 12 + tris.len() * 24);
    out.resize(HEADER, 0);
    out.extend_from_slice(&rep);
    for v in verts {
        for x in v {
            out.extend_from_slice(&(*x as f32).to_le_bytes());
        }
    }
    for t in tris {
        for i in t {
            out.extend_from_slice(&i.to_le_bytes());
        }
    }
    scan.index.tree().write_compact(&mut out)?;
    let digest = hash128(&out[HEADER..]);
    let mut h: Vec<u8> = Vec::with_capacity(HEADER);
    h.extend_from_slice(MAGIC);
    h.extend_from_slice(&ENGINE_VERSION.to_le_bytes());
    h.extend_from_slice(&0x0102_0304u32.to_ne_bytes());
    h.extend_from_slice(&scan.hash);
    h.extend_from_slice(&(verts.len() as u64).to_le_bytes());
    h.extend_from_slice(&(tris.len() as u64).to_le_bytes());
    h.extend_from_slice(&(rep.len() as u64).to_le_bytes());
    h.extend_from_slice(&digest);
    out[..HEADER].copy_from_slice(&h);
    // Write beside the target and rename, so a reader never sees half a file.
    let tmp = file.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, &out)?;
    std::fs::rename(&tmp, file)
}

fn load(file: &Path, source_hash: &[u8; 16]) -> Result<(MeshIndex, CleanReport), String> {
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    if bytes.len() < HEADER || &bytes[..8] != MAGIC {
        return Err("not a scan cache file".into());
    }
    let u32at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let u64at = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
    if u32at(8) != ENGINE_VERSION {
        return Err("written by another engine version".into());
    }
    if u32::from_ne_bytes(bytes[12..16].try_into().unwrap()) != 0x0102_0304 {
        return Err("written on a machine with another byte order".into());
    }
    if &bytes[16..32] != source_hash {
        return Err("belongs to another file".into());
    }
    let (nv, nt, nr) = (u64at(32) as usize, u64at(40) as usize, u64at(48) as usize);
    let payload = &bytes[HEADER..];
    if hash128(payload)[..] != bytes[56..72] {
        return Err("checksum mismatch".into());
    }
    let need = nr.checked_add(nv.checked_mul(12).ok_or("overflow")?).and_then(|x| x.checked_add(nt.checked_mul(12)?)).ok_or("overflow")?;
    if payload.len() < need {
        return Err("truncated".into());
    }
    let report = report_from(&payload[..nr])?;
    let vb = &payload[nr..nr + nv * 12];
    let verts: Vec<[f64; 3]> = vb
        .chunks_exact(12)
        .map(|c| {
            let f = |o: usize| f32::from_le_bytes(c[o..o + 4].try_into().unwrap()) as f64;
            [f(0), f(4), f(8)]
        })
        .collect();
    let tb = &payload[nr + nv * 12..need];
    let tris: Vec<[u32; 3]> = tb
        .chunks_exact(12)
        .map(|c| {
            let f = |o: usize| u32::from_le_bytes(c[o..o + 4].try_into().unwrap());
            [f(0), f(4), f(8)]
        })
        .collect();
    let tree = Tree::read_compact(&payload[need..]).map_err(|e| e.to_string())?;
    let index = MeshIndex::from_parts(verts, tris, Vec::new(), tree)?;
    Ok((index, report))
}
