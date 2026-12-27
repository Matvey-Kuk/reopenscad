//! `overhang`, `edges`, and the simple measures (`bounds`, `volume`, `area`, `centroid`).

use crate::hang::{Excused, Limits};
use crate::index::Aabb;
use crate::v::*;
use crate::Unknown;
use reopenscad_geom::predicates::orient3d;
use reopenscad_geom::Mesh;

pub fn bounds(mesh: &Mesh) -> Result<Aabb, Unknown> {
    mesh.bounds().ok_or(Unknown::Empty("part"))
}

pub fn volume(mesh: &Mesh) -> Result<f64, Unknown> {
    if mesh.is_empty() {
        return Err(Unknown::Empty("part"));
    }
    Ok(mesh.volume())
}

pub fn area(mesh: &Mesh) -> Result<f64, Unknown> {
    if mesh.is_empty() {
        return Err(Unknown::Empty("part"));
    }
    Ok(mesh.area())
}

/// Centre of volume of a closed mesh.
pub fn centroid(mesh: &Mesh) -> Result<V3, Unknown> {
    let (lo, hi) = mesh.bounds().ok_or(Unknown::Empty("part"))?;
    // Measured from the box centre to keep the sums small.
    let o = mid(lo, hi);
    let mut vol6 = 0.0;
    let mut c = [0.0; 3];
    for t in 0..mesh.tris.len() {
        let [p, q, r] = mesh.tri(t);
        let (p, q, r) = (sub(p, o), sub(q, o), sub(r, o));
        let v = dot(p, cross(q, r));
        vol6 += v;
        for k in 0..3 {
            c[k] += v * (p[k] + q[k] + r[k]);
        }
    }
    if !(vol6.abs() > 0.0) || !vol6.is_finite() {
        return Err(Unknown::Degenerate("the part has no volume".into()));
    }
    Ok(add(o, scale(c, 1.0 / (4.0 * vol6))))
}

/// One connected patch of surface that needs support, made by one source statement: faces
/// that share an edge but come from different statements (a thread's flank and the web it
/// runs into) are separate patches.
#[derive(Clone, Debug, PartialEq)]
pub struct OverhangRegion {
    pub area: f64,
    /// Area-weighted centre of the patch.
    pub centroid: V3,
    pub bounds: Aabb,
    /// Lowest point of the patch above the bed, mm.
    pub height: f64,
    /// The flattest face in the patch, in degrees from vertical (90 = a level ceiling).
    pub steepest_deg: f64,
    pub triangles: usize,
    /// The source statement with the largest share of the patch, and a triangle of it.
    pub tri: u32,
    pub src: u32,
    /// Area-weighted mean lean of the patch, degrees from vertical.
    pub mean_deg: f64,
    /// The centre of the flattest face of the patch: where to look.
    pub steepest_at: V3,
}

/// Everything one source statement contributes to the unsupported area.
#[derive(Clone, Debug, PartialEq)]
pub struct OverhangSource {
    pub src: u32,
    pub area: f64,
    pub steepest_deg: f64,
    pub steepest_at: V3,
    /// Number of patches it has a part in.
    pub regions: usize,
}

/// Result of [`overhang`].
#[derive(Clone, Debug, PartialEq)]
pub struct Overhang {
    /// Total unsupported area in mm2.
    pub area: f64,
    pub max_angle_deg: f64,
    /// Height of the bed: the lowest z of the part.
    pub bed_z: f64,
    /// Patches, largest first (at most 32; `region_count` has the full number).
    pub regions: Vec<OverhangRegion>,
    pub region_count: usize,
    /// The same area by source statement, largest first: every source, not only those of the
    /// listed patches. A thread's flanks add up under the thread's statement, so a small
    /// defect elsewhere stands on its own line instead of vanishing in one total.
    pub by_source: Vec<OverhangSource>,
    /// The limits used, and what they left out of the count: bridges, roofs of small holes,
    /// specks. Their area is not in `area`, and their faces are in no region.
    pub limits: Limits,
    pub excused: Excused,
}

/// Faces on the bed are those with every corner within this of the lowest z.
pub const BED_TOLERANCE: f64 = 1e-6;

/// Unsupported area of a part in its given pose: Z up, the bed at the part's lowest z.
///
/// A face needs support when it looks downward and leans more than `max_angle_deg` from
/// vertical (a vertical wall is 0, a level ceiling 90), unless it rests on the bed. A face at
/// exactly `max_angle_deg` (a 45-degree chamfer with the default) does not. Faces that need
/// support and share an edge are one patch, whatever statements made them: an underside and its
/// rounded rim are one place.
///
/// Exact on the facets up to rounding; the angle comparison has a 1e-9 margin on the normal so
/// that a face built at exactly the limit never flips.
///
/// What a printer manages is left out, with the usual limits for a 0.4 mm nozzle
/// ([`Limits::new`]): bridges, the roofs of small holes, specks. See [`crate::hang`].
pub fn overhang(mesh: &Mesh, max_angle_deg: f64) -> Result<Overhang, Unknown> {
    overhang_with(mesh, &Limits::new(max_angle_deg))
}

/// [`overhang`] with every limit given; `Limits::strict` counts every face that leans too far.
pub fn overhang_with(mesh: &Mesh, limits: &Limits) -> Result<Overhang, Unknown> {
    let max_angle_deg = limits.angle;
    let (lo, _) = mesh.bounds().ok_or(Unknown::Empty("part"))?;
    for (name, v) in [("the longest bridge", limits.bridge), ("the largest hole", limits.hole), ("the width of a printed line", limits.line)] {
        if !(v >= 0.0 && v.is_finite()) {
            return Err(Unknown::Unsupported(format!("{name} must be 0 or more, in mm")));
        }
    }
    if !(0.0..=90.0).contains(&max_angle_deg) {
        return Err(Unknown::Unsupported("the overhang angle must be between 0 and 90 degrees".into()));
    }
    let bed = lo[2];
    let limit = max_angle_deg.to_radians().sin() + 1e-9;
    let n = mesh.tris.len();
    // Lean in degrees from vertical for faces that need support.
    let mut lean: Vec<Option<f64>> = vec![None; n];
    let mut areas = vec![0.0f64; n];
    for i in 0..n {
        let t = mesh.tri(i);
        let nr = tri_normal(&t);
        let l = norm(nr);
        if !(l > 0.0) {
            continue;
        }
        areas[i] = 0.5 * l;
        let down = -nr[2] / l;
        let on_bed = t.iter().all(|p| p[2] <= bed + BED_TOLERANCE);
        if down > limit && !on_bed {
            lean[i] = Some(down.clamp(-1.0, 1.0).asin().to_degrees());
        }
    }
    // What a printer manages is not counted.
    let leans: Vec<bool> = lean.iter().map(|l| l.is_some()).collect();
    let (managed, excused) = crate::hang::excuse(mesh, &leans, &areas, bed, limits);
    for i in 0..n {
        if managed[i] {
            lean[i] = None;
        }
    }
    // Group by shared edges.
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut edges: Vec<(u32, u32, u32)> = Vec::new();
    for i in 0..n {
        if lean[i].is_some() {
            let t = mesh.tris[i];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                edges.push((a.min(b), a.max(b), i as u32));
            }
        }
    }
    edges.sort_unstable();
    for w in edges.windows(2) {
        if w[0].0 == w[1].0 && w[0].1 == w[1].1 {
            let (a, b) = (find(&mut parent, w[0].2), find(&mut parent, w[1].2));
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut regions: Vec<OverhangRegion> = Vec::new();
    let mut slot: Vec<u32> = vec![u32::MAX; n];
    let mut total = 0.0;
    // what each statement has in each patch: (statement, patch) to area, steepest, where, triangle
    let mut shares: std::collections::BTreeMap<(u32, u32), (f64, f64, V3, u32)> = std::collections::BTreeMap::new();
    for i in 0..n {
        let Some(deg) = lean[i] else { continue };
        let root = find(&mut parent, i as u32) as usize;
        if slot[root] == u32::MAX {
            slot[root] = regions.len() as u32;
            regions.push(OverhangRegion {
                area: 0.0,
                centroid: [0.0; 3],
                bounds: ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
                height: f64::INFINITY,
                steepest_deg: 0.0,
                triangles: 0,
                tri: i as u32,
                src: mesh.src.get(i).copied().unwrap_or(0),
                mean_deg: 0.0,
                steepest_at: [0.0; 3],
            });
        }
        let r = &mut regions[slot[root] as usize];
        let t = mesh.tri(i);
        let c = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
        r.area += areas[i];
        r.centroid = add(r.centroid, scale(c, areas[i]));
        r.triangles += 1;
        r.mean_deg += deg * areas[i];
        if deg > r.steepest_deg || r.triangles == 1 {
            r.steepest_deg = deg;
            r.steepest_at = c;
        }
        let s = shares.entry((mesh.src.get(i).copied().unwrap_or(0), slot[root])).or_insert((0.0, deg, c, i as u32));
        s.0 += areas[i];
        if deg > s.1 {
            (s.1, s.2) = (deg, c);
        }
        for p in &t {
            for k in 0..3 {
                r.bounds.0[k] = r.bounds.0[k].min(p[k]);
                r.bounds.1[k] = r.bounds.1[k].max(p[k]);
            }
            r.height = r.height.min(p[2] - bed);
        }
        total += areas[i];
    }
    for r in &mut regions {
        r.centroid = scale(r.centroid, 1.0 / r.area);
        r.mean_deg /= r.area;
    }
    let mut by_source: Vec<OverhangSource> = Vec::new();
    let mut most = vec![0.0f64; regions.len()];
    for (&(src, k), &(area, steepest, at, tri)) in &shares {
        if area > most[k as usize] {
            most[k as usize] = area;
            (regions[k as usize].src, regions[k as usize].tri) = (src, tri);
        }
        match by_source.last_mut().filter(|s| s.src == src) {
            Some(s) => {
                s.area += area;
                s.regions += 1;
                if steepest > s.steepest_deg {
                    (s.steepest_deg, s.steepest_at) = (steepest, at);
                }
            }
            None => by_source.push(OverhangSource { src, area, steepest_deg: steepest, steepest_at: at, regions: 1 }),
        }
    }
    by_source.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.src.cmp(&b.src)));
    regions.sort_by(|a, b| b.area.total_cmp(&a.area).then(a.tri.cmp(&b.tri)));
    let region_count = regions.len();
    regions.truncate(32);
    Ok(Overhang { area: total, max_angle_deg, bed_z: bed, regions, region_count, by_source, limits: *limits, excused })
}

/// A run of sharp edges.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeChain {
    /// The polyline; for a closed chain the last point joins the first (it is not repeated).
    pub points: Vec<V3>,
    pub length: f64,
    pub closed: bool,
    /// The point halfway along the chain.
    pub position: V3,
    /// True for an outside corner (material inside the angle), false for an inside corner.
    pub convex: bool,
    /// Smallest and largest angle between the two faces' normals along the chain, degrees
    /// (0 = flat, 90 = a cube's edge).
    pub min_angle_deg: f64,
    pub max_angle_deg: f64,
    pub src: u32,
}

/// Result of [`edges`].
#[derive(Clone, Debug, PartialEq)]
pub struct SharpEdges {
    pub angle_deg: f64,
    pub chains: Vec<EdgeChain>,
    pub total_length: f64,
    /// Number of mesh edges that are sharp.
    pub edge_count: usize,
}

/// Edges where the surface turns by more than `angle_deg` (the angle between the two faces'
/// normals), chained into polylines. Chains end where sharp edges branch, where an outside
/// corner turns into an inside one, and they close on themselves around rims.
///
/// Exact on the facets: whether an edge is an outside or inside corner is decided with an exact
/// predicate; the angle itself is computed in floating point with a 1e-9 degree margin.
pub fn edges(mesh: &Mesh, angle_deg: f64) -> Result<SharpEdges, Unknown> {
    if mesh.is_empty() {
        return Err(Unknown::Empty("part"));
    }
    let n = mesh.tris.len();
    let normals: Vec<V3> = (0..n).map(|i| unit(tri_normal(&mesh.tri(i)))).collect();
    // Directed edges (lo, hi, tri, forward) sorted so the two faces of an edge are adjacent.
    let mut half: Vec<(u32, u32, u32, bool)> = Vec::with_capacity(3 * n);
    for (i, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            half.push((a.min(b), a.max(b), i as u32, a < b));
        }
    }
    half.sort_unstable();
    // Sharp edges: (a, b, angle, convex, src).
    struct Sharp {
        a: u32,
        b: u32,
        deg: f64,
        convex: bool,
        src: u32,
    }
    let mut sharp: Vec<Sharp> = Vec::new();
    let mut i = 0;
    while i < half.len() {
        let mut j = i + 1;
        while j < half.len() && half[j].0 == half[i].0 && half[j].1 == half[i].1 {
            j += 1;
        }
        if j - i == 2 {
            let (t1, t2) = (half[i].2 as usize, half[i + 1].2 as usize);
            let deg = dot(normals[t1], normals[t2]).clamp(-1.0, 1.0).acos().to_degrees();
            if deg > angle_deg + 1e-9 {
                // The third corner of the second face lies below the first face on an outside corner.
                let tri2 = mesh.tris[t2];
                let other = tri2.iter().copied().find(|&v| v != half[i].0 && v != half[i].1).unwrap_or(tri2[0]);
                let [p, q, r] = mesh.tri(t1);
                let convex = orient3d(&p, &q, &r, &mesh.verts[other as usize]) < 0;
                sharp.push(Sharp { a: half[i].0, b: half[i].1, deg, convex, src: mesh.src.get(t1).copied().unwrap_or(0) });
            }
        }
        i = j;
    }
    // Vertex -> incident sharp edges.
    let mut inc: Vec<(u32, u32)> = Vec::with_capacity(2 * sharp.len());
    for (e, s) in sharp.iter().enumerate() {
        inc.push((s.a, e as u32));
        inc.push((s.b, e as u32));
    }
    inc.sort_unstable();
    let at = |v: u32| -> &[(u32, u32)] {
        let lo = inc.partition_point(|x| x.0 < v);
        let hi = inc.partition_point(|x| x.0 <= v);
        &inc[lo..hi]
    };
    // A chain passes through a vertex only when exactly two sharp edges of the same kind meet there.
    let through = |v: u32| -> bool {
        let e = at(v);
        e.len() == 2 && sharp[e[0].1 as usize].convex == sharp[e[1].1 as usize].convex
    };
    let mut used = vec![false; sharp.len()];
    let mut chains: Vec<EdgeChain> = Vec::new();
    let walk = |start: u32, first: u32, used: &mut Vec<bool>| -> EdgeChain {
        let mut verts = vec![start];
        let (mut v, mut e) = (start, first);
        let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
        let mut closed = false;
        loop {
            used[e as usize] = true;
            let s = &sharp[e as usize];
            lo = lo.min(s.deg);
            hi = hi.max(s.deg);
            v = if s.a == v { s.b } else { s.a };
            if v == start {
                closed = true;
                break;
            }
            verts.push(v);
            if !through(v) {
                break;
            }
            let inc = at(v);
            let next = if inc[0].1 == e { inc[1].1 } else { inc[0].1 };
            if used[next as usize] {
                break;
            }
            e = next;
        }
        let points: Vec<V3> = verts.iter().map(|&v| mesh.verts[v as usize]).collect();
        let mut length = 0.0;
        let count = if closed { points.len() } else { points.len() - 1 };
        for k in 0..count {
            length += dist(points[k], points[(k + 1) % points.len()]);
        }
        // The point halfway along.
        let mut position = points[0];
        let mut run = 0.0;
        for k in 0..count {
            let (p, q) = (points[k], points[(k + 1) % points.len()]);
            let l = dist(p, q);
            if run + l >= 0.5 * length && l > 0.0 {
                position = add(p, scale(sub(q, p), (0.5 * length - run) / l));
                break;
            }
            run += l;
        }
        let s = &sharp[first as usize];
        EdgeChain { points, length, closed, position, convex: s.convex, min_angle_deg: lo, max_angle_deg: hi, src: s.src }
    };
    // Open chains start at branch points and ends; whatever is left is closed loops.
    for pass in 0..2 {
        for e in 0..sharp.len() {
            if used[e] {
                continue;
            }
            for v in [sharp[e].a, sharp[e].b] {
                if !used[e] && (pass == 1 || !through(v)) {
                    chains.push(walk(v, e as u32, &mut used));
                }
            }
        }
    }
    let total_length = chains.iter().map(|c| c.length).sum();
    Ok(SharpEdges { angle_deg, chains, total_length, edge_count: sharp.len() })
}

/// One separate solid of a part.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Net volume in mm3: the outer shell less its cavities.
    pub volume: f64,
    /// Bounds of the outer shell.
    pub bounds: Aabb,
    /// Triangles of the shell and of its cavities.
    pub triangles: usize,
    /// Closed voids inside the body.
    pub cavities: usize,
    /// A triangle of the outer shell and its source id.
    pub tri: u32,
    pub src: u32,
}

/// The separate solids of a closed mesh, largest first.
///
/// Triangles that share an edge belong to one shell (shells that only touch at a point or
/// along an edge stay apart). A shell with positive volume is a body; a shell with negative
/// volume is a cavity and belongs to the smallest body that encloses it (decided exactly, with
/// one of the cavity's corners). A solid floating inside a cavity is a body of its own.
/// A part that prints as one piece has exactly one body.
pub fn bodies(mesh: &Mesh) -> Result<Vec<Body>, Unknown> {
    let n = mesh.tris.len();
    if n == 0 {
        return Err(Unknown::Empty("part"));
    }
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(3 * n);
    for (i, t) in mesh.tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.push((a.min(b), a.max(b), i as u32));
        }
    }
    edges.sort_unstable();
    let mut k = 0;
    while k < edges.len() {
        let mut e = k + 1;
        while e < edges.len() && edges[e].0 == edges[k].0 && edges[e].1 == edges[k].1 {
            let (a, b) = (find(&mut parent, edges[k].2), find(&mut parent, edges[e].2));
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
            e += 1;
        }
        if e - k != 2 {
            return Err(Unknown::Unsupported("the mesh is not closed, so its bodies cannot be told apart".into()));
        }
        k = e;
    }
    struct Shell {
        vol6: f64,
        bounds: Aabb,
        tris: Vec<u32>,
    }
    let o = mesh.bounds().map(|(lo, hi)| mid(lo, hi)).unwrap_or([0.0; 3]);
    let mut slot: Vec<u32> = vec![u32::MAX; n];
    let mut shells: Vec<Shell> = Vec::new();
    for i in 0..n {
        let root = find(&mut parent, i as u32) as usize;
        if slot[root] == u32::MAX {
            slot[root] = shells.len() as u32;
            shells.push(Shell { vol6: 0.0, bounds: ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]), tris: Vec::new() });
        }
        let s = &mut shells[slot[root] as usize];
        let t = mesh.tri(i);
        s.vol6 += dot(sub(t[0], o), cross(sub(t[1], o), sub(t[2], o)));
        for p in &t {
            for k in 0..3 {
                s.bounds.0[k] = s.bounds.0[k].min(p[k]);
                s.bounds.1[k] = s.bounds.1[k].max(p[k]);
            }
        }
        s.tris.push(i as u32);
    }
    let solid: Vec<usize> = (0..shells.len()).filter(|&i| shells[i].vol6 > 0.0).collect();
    if solid.is_empty() {
        return Err(Unknown::Degenerate("the part has no volume".into()));
    }
    let mut out: Vec<Body> = solid
        .iter()
        .map(|&i| {
            let s = &shells[i];
            Body { volume: s.vol6 / 6.0, bounds: s.bounds, triangles: s.tris.len(), cavities: 0, tri: s.tris[0], src: mesh.src.get(s.tris[0] as usize).copied().unwrap_or(0) }
        })
        .collect();
    let cavities: Vec<usize> = (0..shells.len()).filter(|&i| shells[i].vol6 <= 0.0).collect();
    if !cavities.is_empty() {
        // Shells are indexed only when a cavity needs to know whether it lies inside one.
        let mut index: Vec<Option<crate::index::MeshIndex>> = solid.iter().map(|_| None).collect();
        for &c in &cavities {
            let p = mesh.verts[mesh.tris[shells[c].tris[0] as usize][0] as usize];
            let mut owner: Option<usize> = None;
            for (k, &i) in solid.iter().enumerate() {
                let b = &shells[i].bounds;
                if (0..3).any(|a| p[a] < b.0[a] || p[a] > b.1[a]) {
                    continue;
                }
                if owner.map_or(false, |o| shells[solid[o]].vol6 <= shells[i].vol6) {
                    continue;
                }
                let ix = index[k].get_or_insert_with(|| {
                    let mut m = Mesh::new();
                    m.verts = mesh.verts.clone();
                    m.tris = shells[i].tris.iter().map(|&t| mesh.tris[t as usize]).collect();
                    m.src = vec![0; m.tris.len()];
                    crate::index::MeshIndex::new(&m)
                });
                if ix.locate(p) == crate::index::Location::Inside {
                    owner = Some(k);
                }
            }
            match owner {
                Some(k) => {
                    out[k].volume += shells[c].vol6 / 6.0;
                    out[k].triangles += shells[c].tris.len();
                    out[k].cavities += 1;
                }
                None => return Err(Unknown::Unsupported("a shell of the mesh is inside out and inside no other, so its bodies cannot be told apart".into())),
            }
        }
    }
    out.sort_by(|a, b| b.volume.total_cmp(&a.volume).then(a.tri.cmp(&b.tri)));
    Ok(out)
}
