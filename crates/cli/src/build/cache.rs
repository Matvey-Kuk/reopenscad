//! Finished geometry, keyed by the evaluated node tree.
//!
//! Two levels: a map in memory, shared by every thread of one run (and by the runs of a
//! parameter sweep), and files under `.cache/` next to the design. The directory name holds
//! the engine version, so another engine's files are never read. Every file ends with a
//! checksum; a file that fails it, or does not parse, is ignored and rebuilt. Deleting the
//! directory is always safe.
//!
//! Keys leave source lines out, so moving code does not rebuild it. Each entry therefore
//! remembers the source ids of its node tree in visiting order, and a hit rewrites the
//! triangles' source ids to those of the tree that asked.

use super::error::BuildError;
use super::mesher::Geo;
use reopenscad_geom::Mesh;
use reopenscad_lang::Node;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Results that took less than this to build are not worth a file.
const DISK_MIN_BUILD: Duration = Duration::from_micros(1500);
/// The directory is trimmed to this size when a run ends.
const DISK_MAX_BYTES: u64 = 2 << 30;
const MAGIC: &[u8; 8] = b"RSCMESH2";

#[derive(Clone)]
struct Stored {
    geo: Geo,
    /// Source ids of the node tree this was built from, parents first.
    srcs: Arc<Vec<u32>>,
}

type Cell = Arc<OnceLock<Result<Stored, BuildError>>>;

#[derive(Default)]
pub struct CacheStats {
    pub memory_hits: AtomicUsize,
    pub disk_hits: AtomicUsize,
    pub built: AtomicUsize,
    pub disk_writes: AtomicUsize,
    pub disk_rejected: AtomicUsize,
    pub disk_nanos: AtomicU64,
}

pub struct Cache {
    mem: Mutex<HashMap<u128, Cell>>,
    disk: Option<Disk>,
    /// Results that are not one solid per node (the pieces of a split and what is known
    /// about them), kept by `load_mesh`/`store_mesh` and `load_note`/`store_note`.
    side_meshes: Mutex<HashMap<u128, (Arc<Mesh>, Arc<Vec<u32>>)>>,
    side_notes: Mutex<HashMap<u128, Arc<Vec<u8>>>>,
    pub stats: CacheStats,
}

struct Disk {
    dir: PathBuf,
    /// Keys that had a file when the run started, or got one since.
    present: Mutex<HashSet<u128>>,
    used: Mutex<HashSet<u128>>,
}

/// Source ids of a node tree, parents first.
pub fn source_list(n: &Node) -> Vec<u32> {
    let mut v = Vec::new();
    n.walk(&mut |x| v.push(x.src));
    v
}

fn remap(mesh: &Mesh, from: &[u32], to: &[u32]) -> Mesh {
    let mut map: HashMap<u32, u32> = HashMap::with_capacity(from.len());
    for (a, b) in from.iter().zip(to) {
        map.entry(*a).or_insert(*b);
    }
    let fallback = to.first().copied().unwrap_or(0);
    let mut out = mesh.clone();
    for s in &mut out.src {
        *s = map.get(s).copied().unwrap_or(fallback);
    }
    out
}

impl Cache {
    /// A cache that lives in memory only.
    pub fn memory() -> Cache {
        Cache { mem: Mutex::new(HashMap::new()), disk: None, side_meshes: Mutex::new(HashMap::new()), side_notes: Mutex::new(HashMap::new()), stats: CacheStats::default() }
    }

    /// A cache backed by `<dir>/.cache/`. If the directory cannot be made, the cache works in
    /// memory only and the reason is returned for a warning.
    pub fn for_design_dir(dir: &Path) -> (Cache, Option<String>) {
        let root = dir.join(".cache");
        let mine = root.join(format!("engine-{}", crate::ENGINE_VERSION));
        if let Err(e) = std::fs::create_dir_all(&mine) {
            return (Cache::memory(), Some(format!("cannot use the cache directory {}: {e}", mine.display())));
        }
        let mut present = HashSet::new();
        if let Ok(rd) = std::fs::read_dir(&mine) {
            for e in rd.flatten() {
                if let Some(k) = e.file_name().to_str().and_then(|n| n.strip_suffix(".mesh")).and_then(|h| u128::from_str_radix(h, 16).ok()) {
                    present.insert(k);
                }
            }
        }
        // Files of other engine versions can never be read again.
        if let Ok(rd) = std::fs::read_dir(&root) {
            for e in rd.flatten() {
                let name = e.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("engine-") && e.path() != mine {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        let disk = Disk { dir: mine, present: Mutex::new(present), used: Mutex::new(HashSet::new()) };
        (Cache { mem: Mutex::new(HashMap::new()), disk: Some(disk), side_meshes: Mutex::new(HashMap::new()), side_notes: Mutex::new(HashMap::new()), stats: CacheStats::default() }, None)
    }

    pub fn has_disk(&self) -> bool {
        self.disk.is_some()
    }

    /// The geometry for `key`: from memory, from disk, or from `build`. `srcs` are the source
    /// ids of the asking tree (see [`source_list`]). Only one thread builds a given key.
    pub fn get_or_build(&self, key: u128, srcs: &[u32], build: impl FnOnce() -> Result<Geo, BuildError>) -> Result<Geo, BuildError> {
        let (cell, fresh) = {
            let mut m = self.mem.lock().unwrap();
            match m.get(&key) {
                Some(c) => (c.clone(), false),
                None => {
                    let c: Cell = Arc::new(OnceLock::new());
                    m.insert(key, c.clone());
                    (c, true)
                }
            }
        };
        let mut built_here = false;
        let stored = cell.get_or_init(|| {
            built_here = true;
            if let Some(s) = self.disk_load(key) {
                self.stats.disk_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(s);
            }
            let t = Instant::now();
            let geo = build()?;
            let took = t.elapsed();
            self.stats.built.fetch_add(1, Ordering::Relaxed);
            if took >= DISK_MIN_BUILD {
                if let Geo::D3(s) = &geo {
                    if s.halves.is_empty() {
                        self.disk_store(key, &s.mesh, srcs);
                    }
                }
            }
            Ok(Stored { geo, srcs: Arc::new(srcs.to_vec()) })
        });
        if !built_here && !fresh {
            self.stats.memory_hits.fetch_add(1, Ordering::Relaxed);
        }
        let stored = stored.as_ref().map_err(|e| e.clone())?;
        if stored.srcs.as_slice() == srcs {
            return Ok(stored.geo.clone());
        }
        Ok(match &stored.geo {
            Geo::D3(s) if !s.mesh.is_empty() => Geo::D3(super::mesher::Solid { mesh: Arc::new(remap(&s.mesh, &stored.srcs, srcs)), halves: s.halves.clone() }),
            g => g.clone(),
        })
    }

    /// A mesh stored with `store_mesh`, with its source ids renamed from the list it was
    /// stored with to `srcs`. `None` when it is not there or the lists differ in length.
    pub fn load_mesh(&self, key: u128, srcs: &[u32]) -> Option<Arc<Mesh>> {
        let hit = self.side_meshes.lock().unwrap().get(&key).cloned();
        let (mesh, stored) = match hit {
            Some(h) => {
                self.stats.memory_hits.fetch_add(1, Ordering::Relaxed);
                h
            }
            None => {
                let s = self.disk_load(key)?;
                let Geo::D3(solid) = s.geo else { return None };
                self.stats.disk_hits.fetch_add(1, Ordering::Relaxed);
                self.side_meshes.lock().unwrap().insert(key, (solid.mesh.clone(), s.srcs.clone()));
                (solid.mesh, s.srcs)
            }
        };
        if stored.as_slice() == srcs {
            return Some(mesh);
        }
        (stored.len() == srcs.len()).then(|| Arc::new(remap(&mesh, &stored, srcs)))
    }

    pub fn store_mesh(&self, key: u128, mesh: &Arc<Mesh>, srcs: &[u32]) {
        self.side_meshes.lock().unwrap().insert(key, (mesh.clone(), Arc::new(srcs.to_vec())));
        self.disk_store(key, mesh, srcs);
    }

    fn note_path(disk: &Disk, key: u128) -> PathBuf {
        disk.dir.join(format!("{key:032x}.note"))
    }

    /// A small record stored with `store_note`.
    pub fn load_note(&self, key: u128) -> Option<Arc<Vec<u8>>> {
        if let Some(hit) = self.side_notes.lock().unwrap().get(&key) {
            return Some(hit.clone());
        }
        let bytes = Arc::new(std::fs::read(Cache::note_path(self.disk.as_ref()?, key)).ok()?);
        self.side_notes.lock().unwrap().insert(key, bytes.clone());
        Some(bytes)
    }

    pub fn store_note(&self, key: u128, bytes: Vec<u8>) {
        if let Some(disk) = self.disk.as_ref() {
            let tmp = disk.dir.join(format!("{key:032x}.note.{}.tmp", std::process::id()));
            if !(std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, Cache::note_path(disk, key)).is_ok()) {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        self.side_notes.lock().unwrap().insert(key, Arc::new(bytes));
    }

    fn path(disk: &Disk, key: u128) -> PathBuf {
        disk.dir.join(format!("{key:032x}.mesh"))
    }

    fn disk_load(&self, key: u128) -> Option<Stored> {
        let disk = self.disk.as_ref()?;
        if !disk.present.lock().unwrap().contains(&key) {
            return None;
        }
        let t = Instant::now();
        let path = Cache::path(disk, key);
        let r = std::fs::read(&path).ok().and_then(|b| decode(&b));
        self.stats.disk_nanos.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
        match r {
            Some((mesh, srcs)) => {
                disk.used.lock().unwrap().insert(key);
                Some(Stored { geo: Geo::solid(mesh), srcs: Arc::new(srcs) })
            }
            None => {
                // Corrupt or cut short: never trusted. It is rebuilt and written again.
                self.stats.disk_rejected.fetch_add(1, Ordering::Relaxed);
                let _ = std::fs::remove_file(&path);
                disk.present.lock().unwrap().remove(&key);
                None
            }
        }
    }

    fn disk_store(&self, key: u128, mesh: &Mesh, srcs: &[u32]) {
        let Some(disk) = self.disk.as_ref() else { return };
        let t = Instant::now();
        let bytes = encode(mesh, srcs);
        let path = Cache::path(disk, key);
        let tmp = disk.dir.join(format!("{key:032x}.{}.tmp", std::process::id()));
        if std::fs::write(&tmp, &bytes).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            disk.present.lock().unwrap().insert(key);
            disk.used.lock().unwrap().insert(key);
            self.stats.disk_writes.fetch_add(1, Ordering::Relaxed);
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
        self.stats.disk_nanos.fetch_add(t.elapsed().as_nanos() as u64, Ordering::Relaxed);
    }

    /// Keep the directory bounded: when it has grown past the limit, files this run did not
    /// use are removed, oldest first.
    pub fn trim(&self) {
        let Some(disk) = self.disk.as_ref() else { return };
        let used = disk.used.lock().unwrap();
        let Ok(rd) = std::fs::read_dir(&disk.dir) else { return };
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf, bool)> = Vec::new();
        let mut total = 0u64;
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            let key = name.strip_suffix(".mesh").and_then(|h| u128::from_str_radix(h, 16).ok());
            let stale_tmp = name.ends_with(".tmp") && md.modified().ok().and_then(|m| m.elapsed().ok()).map_or(false, |a| a > Duration::from_secs(3600));
            if stale_tmp {
                let _ = std::fs::remove_file(e.path());
                continue;
            }
            total += md.len();
            files.push((md.modified().unwrap_or(std::time::UNIX_EPOCH), md.len(), e.path(), key.map_or(false, |k| used.contains(&k))));
        }
        if total <= DISK_MAX_BYTES {
            return;
        }
        files.sort_by_key(|f| f.0);
        for (_, len, path, in_use) in files {
            if total <= DISK_MAX_BYTES / 2 {
                break;
            }
            if !in_use && std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

// ---------- file format ----------
//
// magic[8] | n_srcs u32 | srcs u32* | n_verts u32 | verts f64*3 | n_tris u32 | tris u32*3 |
// tri_src u32* | checksum u64 of everything before it. Little-endian.

fn checksum(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0x9E3779B97F4A7C15 ^ bytes.len() as u64;
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let w = u64::from_le_bytes(c.try_into().unwrap());
        h = (h ^ w).wrapping_mul(0x100000001b3).rotate_left(29);
    }
    for b in chunks.remainder() {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3).rotate_left(29);
    }
    h ^ (h >> 32)
}

fn encode(mesh: &Mesh, srcs: &[u32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(32 + srcs.len() * 4 + mesh.verts.len() * 24 + mesh.tris.len() * 16);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(srcs.len() as u32).to_le_bytes());
    for s in srcs {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b.extend_from_slice(&(mesh.verts.len() as u32).to_le_bytes());
    for v in &mesh.verts {
        for c in v {
            b.extend_from_slice(&c.to_le_bytes());
        }
    }
    b.extend_from_slice(&(mesh.tris.len() as u32).to_le_bytes());
    for t in &mesh.tris {
        for i in t {
            b.extend_from_slice(&i.to_le_bytes());
        }
    }
    for s in &mesh.src {
        b.extend_from_slice(&s.to_le_bytes());
    }
    let sum = checksum(&b);
    b.extend_from_slice(&sum.to_le_bytes());
    b
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.b.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u32s(&mut self, n: usize) -> Option<Vec<u32>> {
        let s = self.take(n.checked_mul(4)?)?;
        Some(s.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect())
    }
}

fn decode(bytes: &[u8]) -> Option<(Mesh, Vec<u32>)> {
    if bytes.len() < MAGIC.len() + 8 || &bytes[..MAGIC.len()] != MAGIC {
        return None;
    }
    let (body, tail) = bytes.split_at(bytes.len() - 8);
    if checksum(body) != u64::from_le_bytes(tail.try_into().ok()?) {
        return None;
    }
    let mut r = Reader { b: body, at: MAGIC.len() };
    let n = r.u32()? as usize;
    let srcs = r.u32s(n)?;
    let nv = r.u32()? as usize;
    let raw = r.take(nv.checked_mul(24)?)?;
    let verts: Vec<[f64; 3]> = raw
        .chunks_exact(24)
        .map(|c| {
            let f = |i: usize| f64::from_le_bytes(c[i * 8..i * 8 + 8].try_into().unwrap());
            [f(0), f(1), f(2)]
        })
        .collect();
    let nt = r.u32()? as usize;
    let flat = r.u32s(nt.checked_mul(3)?)?;
    let tris: Vec<[u32; 3]> = flat.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    let src = r.u32s(nt)?;
    if r.at != body.len() {
        return None;
    }
    if flat.iter().any(|i| *i as usize >= nv) || verts.iter().flatten().any(|c| !c.is_finite()) {
        return None;
    }
    Some((Mesh { verts, tris, src }, srcs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tetra() -> Mesh {
        Mesh { verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]], src: vec![7, 7, 8, 9] }
    }

    #[test]
    fn file_round_trip_and_corruption() {
        let m = tetra();
        let bytes = encode(&m, &[7, 8, 9]);
        let (back, srcs) = decode(&bytes).unwrap();
        assert_eq!(back, m);
        assert_eq!(srcs, vec![7, 8, 9]);
        // any flipped bit, and any truncation, is rejected
        for i in (0..bytes.len()).step_by(7) {
            let mut bad = bytes.clone();
            bad[i] ^= 0x10;
            assert!(decode(&bad).is_none(), "flipped byte {i} was accepted");
        }
        assert!(decode(&bytes[..bytes.len() - 3]).is_none());
        assert!(decode(b"").is_none());
    }

    #[test]
    fn a_hit_takes_the_source_lines_of_the_asking_tree() {
        let c = Cache::memory();
        let g = c.get_or_build(1, &[7, 8, 9], || Ok(Geo::solid(tetra()))).unwrap();
        assert_eq!(g.mesh().unwrap().src, vec![7, 7, 8, 9]);
        let g = c.get_or_build(1, &[20, 21, 22], || panic!("must not rebuild")).unwrap();
        assert_eq!(g.mesh().unwrap().src, vec![20, 20, 21, 22]);
        assert_eq!(c.stats.memory_hits.load(Ordering::Relaxed), 1);
    }
}
