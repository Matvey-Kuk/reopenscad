//! From a density field to a closed surface: clean-up on the grid and
//! marching tetrahedra.
use crate::field::{smooth, Grid, Kind, NONE};
use reopenscad_geom::Mesh;
use std::collections::HashMap;

/// Labels of face-connected groups among the cells where `on` holds; NONE elsewhere.
pub fn groups(g: &Grid, on: &[bool]) -> (Vec<u32>, usize) {
    let mut label = vec![NONE; g.len()];
    let mut count = 0;
    let mut stack = Vec::new();
    for s in 0..g.len() {
        if !on[s] || label[s] != NONE {
            continue;
        }
        label[s] = count;
        stack.push(s);
        while let Some(c) = stack.pop() {
            for n in g.nb[c] {
                if n != NONE && on[n as usize] && label[n as usize] == NONE {
                    label[n as usize] = count;
                    stack.push(n as usize);
                }
            }
        }
        count += 1;
    }
    (label, count as usize)
}

/// What the clean-up found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cleaned {
    /// The surface level chosen.
    pub level: f32,
    /// Cells removed because they belonged to members thinner than asked.
    pub thin_cells: usize,
    /// Empty cells filled to make walls against the outside thick enough.
    pub wall_cells: usize,
    /// Empty cells of holes and slots too narrow to keep, filled.
    pub closed: usize,
    /// Cells of slim members, which count for more in the rounded field so that rounding does not thin them.
    pub held_wide: usize,
    /// Loose pieces removed, and their cells.
    pub islands: usize,
    pub island_cells: usize,
    /// Sealed hollows filled, and their cells.
    pub hollows: usize,
    pub hollow_cells: usize,
    /// Share of the envelope's volume kept on the grid.
    pub kept: f64,
    /// Of that, the share added to bring walls against the outside and narrow holes to the least size.
    pub added: f64,
    /// The wall rule that was applied, in cells (less than asked: the full rule cost too much volume).
    pub wall: f64,
    /// The thickest member outside drawn keep shapes: the diameter in cells of the largest ball that fits in.
    pub thickest: f64,
    /// Pieces that hold supported or loaded cells (more than one: the load path is broken).
    pub held_pieces: usize,
    /// The level was lowered below the one that meets the volume, to keep supports and loads joined.
    pub lowered: bool,
}

/// Removes what no ball of radius `r` cells fits into: the cells that stay
/// are those within `r` of a cell whose whole neighbourhood of radius `r` is
/// solid. Outside the envelope counts as solid: a member that ends flush
/// on a face of the envelope keeps its edge there (counted as empty, every
/// such edge lost a row of cells, and the notch left feather edges in the part).
pub fn open(g: &Grid, solid: &[bool], r: f64) -> Vec<bool> {
    open_in(g, solid, r, true)
}

/// `open` with the outside of the envelope counted as `outside`.
pub fn open_in(g: &Grid, solid: &[bool], r: f64, outside: bool) -> Vec<bool> {
    if r < 1.0 {
        return solid.to_vec();
    }
    let pad = r.ceil() as usize + 1;
    let n = [0, 1, 2].map(|a| g.frame.n[a] + 2 * pad);
    let id = |q: [u32; 3]| (q[0] as usize + pad) + n[0] * ((q[1] as usize + pad) + n[1] * (q[2] as usize + pad));
    let mut dense = vec![outside; n[0] * n[1] * n[2]];
    for c in 0..g.len() {
        dense[id(g.ijk[c])] = solid[c];
    }
    let ri = r.floor() as i64;
    let mut offs: Vec<isize> = Vec::new();
    for dz in -ri..=ri {
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                if ((dx * dx + dy * dy + dz * dz) as f64) <= r * r + 1e-9 {
                    offs.push(dx as isize + n[0] as isize * (dy as isize + n[1] as isize * dz as isize));
                }
            }
        }
    }
    let mut mark = vec![false; dense.len()];
    for c in 0..g.len() {
        if !solid[c] {
            continue;
        }
        let me = id(g.ijk[c]) as isize;
        if offs.iter().all(|o| dense[(me + o) as usize]) {
            for o in &offs {
                mark[(me + o) as usize] = true;
            }
        }
    }
    (0..g.len()).map(|c| solid[c] && mark[id(g.ijk[c])]).collect()
}

/// Walls against the outside are members too: where a run of solid cells
/// that starts at a face of the envelope ends at an empty cell after fewer
/// than `wall` cells, the empty cells behind it are filled until the run is
/// `wall` long. Runs are taken along the six grid directions. A pocket
/// either stays that far from a face or is open to it. Returns the cells filled.
pub fn fill_thin_walls(g: &Grid, kind: &[Kind], solid: &mut [bool], wall: f64) -> usize {
    let need = wall.ceil() as usize;
    if need < 2 {
        return 0;
    }
    let before = solid.to_vec();
    let mut filled = 0;
    for c in 0..g.len() {
        if !before[c] {
            continue;
        }
        for d in 0..6 {
            // A face of the envelope behind this cell, material ahead.
            if g.nb[c][d ^ 1] != NONE {
                continue;
            }
            let mut at = c;
            let mut run = 1;
            while run < need {
                let m = g.nb[at][d];
                if m == NONE {
                    break;
                }
                at = m as usize;
                if before[at] {
                    run += 1;
                    continue;
                }
                // The wall ends here, too soon: thicken it.
                let mut fill = at;
                for _ in run..need {
                    if kind[fill] == Kind::Clear {
                        break;
                    }
                    if !solid[fill] {
                        solid[fill] = true;
                        filled += 1;
                    }
                    let m = g.nb[fill][d];
                    if m == NONE {
                        break;
                    }
                    fill = m as usize;
                }
                break;
            }
        }
    }
    filled
}

/// The solid cells at a level: thin members removed, loose pieces dropped,
/// sealed hollows filled. Fixed cells stay what they are.
fn solid_at(g: &Grid, kind: &[Kind], pinned: &[bool], f: &[f32], level: f32, open_r: f64, wall: f64, out: &mut Cleaned) -> Vec<bool> {
    let mut raw: Vec<bool> = f.iter().map(|v| *v > level).collect();
    // Gaps of one or two cells are closed: they would not survive printing,
    // and the surface could not show them.
    let grown: Vec<bool> = (0..raw.len()).map(|c| raw[c] || g.nb[c].iter().any(|n| *n != NONE && raw[*n as usize])).collect();
    for c in 0..raw.len() {
        if !raw[c] && kind[c] != Kind::Clear && g.nb[c].iter().all(|n| *n == NONE || grown[*n as usize]) {
            raw[c] = true;
        }
    }
    let mut solid = open(g, &raw, open_r);
    out.thin_cells = 0;
    for c in 0..f.len() {
        if kind[c] == Kind::Keep {
            solid[c] = true;
        } else if raw[c] && !solid[c] {
            out.thin_cells += 1;
        }
    }
    // Holes, slots and hollow corners that no ball one cell larger fits into
    // are filled: the empty space has a least size too, a little above the
    // material's, so inner corners come out round. The outside counts as
    // empty, so what opens to a face of the envelope stays open.
    out.closed = 0;
    if open_r >= 1.0 && wall > 0.0 {
        let empty: Vec<bool> = solid.iter().map(|v| !*v).collect();
        let roomy = open_in(g, &empty, open_r + VOID_MORE, true);
        for c in 0..solid.len() {
            if empty[c] && !roomy[c] && kind[c] != Kind::Clear {
                solid[c] = true;
                out.closed += 1;
            }
        }
    }
    // Walls between a pocket and the outside are members too.
    out.wall_cells = fill_thin_walls(g, kind, &mut solid, wall);
    if out.wall_cells > 0 {
        // What that leaves as a slit of one cell is closed.
        let grown: Vec<bool> = (0..solid.len()).map(|c| solid[c] || g.nb[c].iter().any(|n| *n != NONE && solid[*n as usize])).collect();
        for c in 0..solid.len() {
            if !solid[c] && kind[c] != Kind::Clear && g.nb[c].iter().all(|n| *n == NONE || grown[*n as usize]) {
                solid[c] = true;
            }
        }
    }
    // Loose pieces: all but the piece with most supported and loaded cells.
    let (label, count) = groups(g, &solid);
    let mut held = vec![0usize; count];
    let mut size = vec![0usize; count];
    for c in 0..f.len() {
        if label[c] != NONE {
            size[label[c] as usize] += 1;
            if pinned[c] {
                held[label[c] as usize] += 1;
            }
        }
    }
    out.held_pieces = held.iter().filter(|x| **x > 0).count();
    let main = (0..count).max_by_key(|k| (held[*k], size[*k], std::cmp::Reverse(*k)));
    (out.islands, out.island_cells) = (0, 0);
    for k in 0..count {
        if Some(k) != main && held[k] == 0 {
            out.islands += 1;
        }
    }
    for c in 0..f.len() {
        if label[c] != NONE && Some(label[c] as usize) != main && held[label[c] as usize] == 0 && kind[c] == Kind::Free {
            solid[c] = false;
            out.island_cells += 1;
        }
    }
    // Sealed hollows: empty cells that no path of empty cells joins to the envelope's surface.
    let empty: Vec<bool> = solid.iter().map(|v| !*v).collect();
    let (label, count) = groups(g, &empty);
    let mut open_air = vec![false; count];
    for c in 0..f.len() {
        if label[c] != NONE && (g.fill[c] < 1.0 || g.nb[c].iter().any(|n| *n == NONE)) {
            open_air[label[c] as usize] = true;
        }
    }
    (out.hollows, out.hollow_cells) = (open_air.iter().filter(|x| !**x).count(), 0);
    for c in 0..f.len() {
        if label[c] != NONE && !open_air[label[c] as usize] && kind[c] == Kind::Free {
            solid[c] = true;
            out.hollow_cells += 1;
        }
    }
    solid
}

/// Blur passes that round the surface (standard deviation sqrt(ROUND / 2) cells).
pub const ROUND: usize = 5;
/// What a kept shape counts for where the part's own material is near: the
/// reduced weight alone, rising to 1 where a member joins it. (With the
/// reduced weight everywhere a member came out necked where it met a kept shape.)
fn joined(weight: f32, own: f32) -> f32 {
    weight + (1.0 - weight) * (4.0 * own).min(1.0)
}

/// Passes of the second, wide rounding that fills hollow corners and wavy edges.
const WIDE_ROUND: usize = 15;
/// How much larger, in cells, the ball is that must fit into empty space than
/// the one that must fit into material: inner corners come out that much rounder.
const VOID_MORE: f64 = 1.0;
/// The most that walls against the outside and narrow holes may add to the
/// target, as a share of the envelope.
const ADD_CAP: f64 = 0.05;
/// What a slim member counts for more than the rest in the rounded field:
/// with `ROUND` passes, 0.2 puts the surface of a wall three cells thick a
/// tenth of a cell outside its cells' faces instead of a third inside. (A bar
/// of that size would need more; none was met in the cases measured.)
const SLIM_GAIN: f32 = 0.2;
/// What a drawn keep shape counts for in the rounded field, against 1 for the rest.
const KEEP_WEIGHT: f32 = 0.6;

/// Smooths the field, then picks the level at which the cleaned solid (thin
/// members under `2 * open_r + 1` cells removed, loose pieces dropped, sealed
/// hollows filled) keeps `want` of the envelope's volume. Returns the field
/// to extract and what was done. `pinned`: cells at supports and loads.
/// `join`: if they come apart at that level, lower it until they are joined.
pub fn clean(g: &Grid, kind: &[Kind], pinned: &[bool], drawn: &[f32], rho: &[f32], want: f64, passes: usize, open_r: f64, wall: f64, join: bool) -> (Vec<f32>, Cleaned) {
    let mut f = rho.to_vec();
    for _ in 0..passes {
        f = smooth(g, &f, 1, false, [false; 3]);
        for c in 0..f.len() {
            match kind[c] {
                Kind::Keep => f[c] = 1.0,
                Kind::Clear => f[c] = 0.0,
                Kind::Free => {}
            }
        }
    }
    let total: f64 = g.fill.iter().map(|x| *x as f64).sum();
    let mut out = Cleaned::default();
    let volume = |solid: &[bool]| (0..solid.len()).filter(|c| solid[*c]).map(|c| g.fill[c] as f64).sum::<f64>() / total;
    let (mut lo, mut hi) = (0.02f32, 0.98f32);
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        // Without what is added for walls and narrow holes: that comes on top of the
        // target. (Paid for by a higher level, it cost whole members elsewhere.)
        if volume(&solid_at(g, kind, pinned, &f, mid, open_r, 0.0, &mut out)) > want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    out.level = 0.5 * (lo + hi);
    let mut solid = solid_at(g, kind, pinned, &f, out.level, open_r, wall, &mut out);
    // Supports and loads must stay joined: if they are not at this level, more is kept.
    while join && out.held_pieces > 1 && out.level > 0.05 {
        out.level *= 0.9;
        out.lowered = true;
        solid = solid_at(g, kind, pinned, &f, out.level, open_r, wall, &mut out);
    }
    out.kept = volume(&solid);
    // What walls against the outside and narrow holes cost comes on top of the
    // target, up to `ADD_CAP` of the envelope. Where the full rule would cost
    // more (a part not much thicker than two walls would be filled up), the
    // wall rule is relaxed a cell at a time, down to none.
    let base = if wall > 0.0 { volume(&solid_at(g, kind, pinned, &f, out.level, open_r, 0.0, &mut Cleaned::default())) } else { out.kept };
    let mut used = wall;
    while used > 0.0 && out.kept - base > ADD_CAP {
        used = (used - 1.0).max(0.0);
        solid = solid_at(g, kind, pinned, &f, out.level, open_r, used, &mut out);
        out.kept = volume(&solid);
    }
    let wall = used;
    out.wall = wall;
    // The thickest member: the largest ball that still fits somewhere outside the drawn keep shapes.
    out.thickest = 1.0;
    let mut r = 1.0;
    while r <= 16.0 {
        let core = open_in(g, &solid, r, false);
        if !(0..solid.len()).any(|c| core[c] && drawn[c] <= 0.5) {
            break;
        }
        out.thickest = 2.0 * r + 1.0;
        r += 0.5;
    }
    out.added = out.kept - base;
    // The field to extract: the cleaned solid itself, blurred. A sharpened
    // density field is nearly 0 or 1, and its surface is a staircase; the
    // blur of the solid is a smooth ramp across every face, so the surface
    // comes out round. The level is the one that keeps the solid's volume.
    //
    // Drawn keep shapes are joined to the part afterwards with their own
    // exact faces. In the field they count by the share of each cell they
    // cover, and for less than the rest (`KEEP_WEIGHT`): alone, a kept shape
    // then lies just inside its exact faces (no skin or ridge of cells beside
    // them), and where a member runs into it the two add up and the surface
    // fills the corner between them like a fillet.
    let (passes, weight) = (ROUND, KEEP_WEIGHT);
    let own: Vec<f32> = (0..solid.len()).map(|c| if solid[c] { 1.0 - drawn[c] } else { 0.0 }).collect();
    let own = smooth(g, &own, passes, false, [false; 3]);
    let kept = smooth(g, drawn, passes, false, [false; 3]);
    let mut f: Vec<f32> = (0..solid.len()).map(|c| own[c] + joined(weight, own[c]) * kept[c]).collect();
    // Rounding takes from what is convex, and a member only just thick enough
    // would come out thinner than asked. Members under two cells more than the
    // least count for a little more: the surface moves out by a fraction of a
    // cell there, smoothly. Tried and dropped: thickening such members by whole
    // cells (cost a lot of volume); raising single cells' values (bumps and
    // pits); a floor made of the slim cells rounded less (scalloped rims).
    out.held_wide = 0;
    if open_r >= 1.0 && wall > 0.0 {
        let core = open(g, &solid, open_r + 1.0);
        let slim: Vec<f32> = (0..f.len()).map(|c| (solid[c] && !core[c] && drawn[c] <= 0.5) as u8 as f32).collect();
        out.held_wide = slim.iter().filter(|v| **v > 0.0).count();
        let slim = smooth(g, &slim, passes, false, [false; 3]);
        for c in 0..f.len() {
            f[c] += SLIM_GAIN * slim[c];
        }
    }
    for c in 0..f.len() {
        if kind[c] == Kind::Clear {
            f[c] = 0.0;
        }
    }
    let (mut lo, mut hi) = (0.05f32, 0.95f32);
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        let v = (0..f.len()).filter(|c| f[*c] > mid || drawn[*c] > 0.5).map(|c| g.fill[c] as f64).sum::<f64>() / total;
        if v > out.kept {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    out.level = 0.5 * (lo + hi);
    // A second, much wider rounding of the same solid. Where it lies outside
    // the first it wins: hollow corners and the dips of a wavy edge fill up to
    // the wide radius. Where it lies inside (everything convex: thin members,
    // ends of walls) the first stays, so nothing gets thinner than above.
    let wide = WIDE_ROUND;
    if wide > passes && open_r >= 1.0 && wall > 0.0 {
        let own: Vec<f32> = (0..solid.len()).map(|c| if solid[c] { 1.0 - drawn[c] } else { 0.0 }).collect();
        let own = smooth(g, &own, wide, false, [false; 3]);
        let kept = smooth(g, drawn, wide, false, [false; 3]);
        let big: Vec<f32> = (0..solid.len()).map(|c| if kind[c] == Kind::Clear { 0.0 } else { own[c] + joined(weight, own[c]) * kept[c] }).collect();
        let volume_over = |x: &[f32], level: f32| (0..x.len()).filter(|c| x[*c] > level || drawn[*c] > 0.5).map(|c| g.fill[c] as f64).sum::<f64>() / total;
        let level_of = |x: &[f32]| {
            let (mut lo, mut hi) = (-0.5f32, 1.5f32);
            for _ in 0..22 {
                let mid = 0.5 * (lo + hi);
                if volume_over(x, mid) > out.kept {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            0.5 * (lo + hi)
        };
        let big_level = level_of(&big);
        for c in 0..f.len() {
            f[c] = f[c].max(big[c] - big_level + out.level);
        }
        // The two together hold a little more than either. The level stays: raised to
        // pay for that, it thinned every member. The volume is corrected by the caller.
    }
    (f, out)
}

/// A box of samples at cell centres with room around the envelope.
pub struct Samples {
    pub n: [usize; 3],
    pub v: Vec<f32>,
    /// Sample (i, j, k) sits at cell position `origin + step * (i, j, k)`.
    pub origin: [f64; 3],
    pub step: f64,
}

const PAD: usize = 4;

impl Samples {
    /// The field at the envelope's cells; continued three cells outwards (so
    /// that the surface crosses the envelope's faces instead of ending on
    /// them), empty beyond.
    pub fn new(g: &Grid, f: &[f32]) -> Samples {
        let n = [0, 1, 2].map(|a| g.frame.n[a] + 2 * PAD);
        let id = |q: [usize; 3]| q[0] + n[0] * (q[1] + n[1] * q[2]);
        let mut v = vec![f32::NAN; n[0] * n[1] * n[2]];
        for (c, q) in g.ijk.iter().enumerate() {
            v[id([q[0] as usize + PAD, q[1] as usize + PAD, q[2] as usize + PAD])] = f[c];
        }
        // Each ring takes the mean of its face neighbours: across an envelope
        // face the field does not change, so no crossing falls just inside it.
        for _ring in 0..PAD - 1 {
            let old = v.clone();
            for k in 1..n[2] - 1 {
                for j in 1..n[1] - 1 {
                    for i in 1..n[0] - 1 {
                        let me = id([i, j, k]);
                        if !old[me].is_nan() {
                            continue;
                        }
                        let (mut sum, mut cnt) = (0.0f32, 0);
                        for o in [me - 1, me + 1, me - n[0], me + n[0], me - n[0] * n[1], me + n[0] * n[1]] {
                            if !old[o].is_nan() {
                                sum += old[o];
                                cnt += 1;
                            }
                        }
                        if cnt > 0 {
                            v[me] = sum / cnt as f32;
                        }
                    }
                }
            }
        }
        for x in v.iter_mut() {
            if x.is_nan() {
                *x = 0.0;
            }
        }
        Samples { n, v, origin: [0.5 - PAD as f64; 3], step: 1.0 }
    }

    /// Half the samples per axis (means of 2 x 2 x 2).
    pub fn halved(&self) -> Samples {
        let n = [0, 1, 2].map(|a| (self.n[a] + 4).div_ceil(2));
        let mut v = vec![0.0f32; n[0] * n[1] * n[2]];
        for k in 0..n[2] {
            for j in 0..n[1] {
                for i in 0..n[0] {
                    let mut sum = 0.0;
                    for d in 0..8usize {
                        let q = [2 * i + (d & 1), 2 * j + (d >> 1 & 1), 2 * k + (d >> 2)];
                        if (0..3).all(|a| q[a] >= 2 && q[a] - 2 < self.n[a]) {
                            sum += self.v[(q[0] - 2) + self.n[0] * ((q[1] - 2) + self.n[1] * (q[2] - 2))];
                        }
                    }
                    v[i + n[0] * (j + n[1] * k)] = sum / 8.0;
                }
            }
        }
        Samples { n, v, origin: [0, 1, 2].map(|a| self.origin[a] - 1.5 * self.step), step: 2.0 * self.step }
    }
}

/// The closed surface where the samples cross `level`, by marching
/// tetrahedra (six per cube, the same split in every cube), facing outwards.
/// Vertices in assembly coordinates.
pub fn surface(g: &Grid, s: &Samples, level: f32) -> Mesh {
    let n = s.n;
    let id = |q: [usize; 3]| (q[0] + n[0] * (q[1] + n[1] * q[2])) as u32;
    // A sample exactly on the level would put a vertex on a grid node.
    let val = |i: u32| {
        let v = s.v[i as usize];
        if (v - level).abs() < 1e-5 {
            level + 1e-5
        } else {
            v
        }
    };
    let pos = |i: u32| {
        let i = i as usize;
        [i % n[0], (i / n[0]) % n[1], i / (n[0] * n[1])]
    };
    let mut verts: Vec<[f64; 3]> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut on_edge: HashMap<(u32, u32), u32> = HashMap::new();
    const PATHS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let grid_pos = |i: u32| {
        let q = pos(i);
        [0, 1, 2].map(|a| s.origin[a] + s.step * q[a] as f64)
    };
    for k in 0..n[2] - 1 {
        for j in 0..n[1] - 1 {
            for i in 0..n[0] - 1 {
                let corner = |d: usize| id([i + (d & 1), j + (d >> 1 & 1), k + (d >> 2)]);
                let mut any = [false; 2];
                for d in 0..8 {
                    any[(val(corner(d)) > level) as usize] = true;
                }
                if !(any[0] && any[1]) {
                    continue;
                }
                for path in PATHS {
                    let t = [corner(0), corner(1 << path[0]), corner(1 << path[0] | 1 << path[1]), corner(7)];
                    let inside: Vec<usize> = (0..4).filter(|q| val(t[*q]) > level).collect();
                    let outside: Vec<usize> = (0..4).filter(|q| val(t[*q]) <= level).collect();
                    if inside.is_empty() || outside.is_empty() {
                        continue;
                    }
                    let mut vert = |a: usize, b: usize| -> u32 {
                        let (p, q) = if t[a] < t[b] { (t[a], t[b]) } else { (t[b], t[a]) };
                        *on_edge.entry((p, q)).or_insert_with(|| {
                            let (vp, vq) = (val(p) as f64, val(q) as f64);
                            let w = ((level as f64 - vp) / (vq - vp)).clamp(0.05, 0.95);
                            let (xp, xq) = (grid_pos(p), grid_pos(q));
                            verts.push(g.frame.to_asm([0, 1, 2].map(|a| xp[a] + w * (xq[a] - xp[a]))));
                            verts.len() as u32 - 1
                        })
                    };
                    let faces: Vec<[u32; 3]> = match (inside.len(), outside.len()) {
                        (1, 3) => vec![[vert(inside[0], outside[0]), vert(inside[0], outside[1]), vert(inside[0], outside[2])]],
                        (3, 1) => vec![[vert(outside[0], inside[0]), vert(outside[0], inside[1]), vert(outside[0], inside[2])]],
                        _ => {
                            let (a, b, c, d) = (inside[0], inside[1], outside[0], outside[1]);
                            let q = [vert(a, c), vert(a, d), vert(b, d), vert(b, c)];
                            vec![[q[0], q[1], q[2]], [q[0], q[2], q[3]]]
                        }
                    };
                    // Outwards: from the inside corners to the outside ones.
                    let mean = |set: &[usize]| {
                        let mut m = [0.0; 3];
                        for q in set {
                            let x = g.frame.to_asm(grid_pos(t[*q]));
                            for a in 0..3 {
                                m[a] += x[a] / set.len() as f64;
                            }
                        }
                        m
                    };
                    let (mi, mo) = (mean(&inside), mean(&outside));
                    let out = [mo[0] - mi[0], mo[1] - mi[1], mo[2] - mi[2]];
                    for f in faces {
                        let (a, b, c) = (verts[f[0] as usize], verts[f[1] as usize], verts[f[2] as usize]);
                        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                        let nrm = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        if nrm[0] * out[0] + nrm[1] * out[1] + nrm[2] * out[2] >= 0.0 {
                            tris.push(f);
                        } else {
                            tris.push([f[0], f[2], f[1]]);
                        }
                    }
                }
            }
        }
    }
    let src = vec![0; tris.len()];
    Mesh { verts, tris, src }
}

/// Separate closed pieces of a mesh (by shared vertices).
pub fn bodies(m: &Mesh) -> usize {
    let mut parent: Vec<u32> = (0..m.verts.len() as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut used = vec![false; m.verts.len()];
    for t in &m.tris {
        for k in 0..3 {
            used[t[k] as usize] = true;
            let (a, b) = (find(&mut parent, t[k]), find(&mut parent, t[(k + 1) % 3]));
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
        }
    }
    (0..m.verts.len()).filter(|v| used[*v] && parent[*v] == *v as u32).count()
}

/// Area of the faces that hang flatter than `angle` degrees from the
/// horizontal, not counting those on the build plate; and the whole area.
pub fn overhang_area(m: &Mesh, build_z: [f64; 3], angle: f64) -> (f64, f64) {
    let l = (build_z[0] * build_z[0] + build_z[1] * build_z[1] + build_z[2] * build_z[2]).sqrt();
    let z = [build_z[0] / l, build_z[1] / l, build_z[2] / l];
    let height = |p: [f64; 3]| p[0] * z[0] + p[1] * z[1] + p[2] * z[2];
    let floor = m.verts.iter().map(|p| height(*p)).fold(f64::INFINITY, f64::min);
    let limit = angle.to_radians().cos();
    let (mut bad, mut all) = (0.0, 0.0);
    for t in 0..m.tris.len() {
        let [a, b, c] = m.tri(t);
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if area == 0.0 {
            continue;
        }
        all += area;
        let down = -(n[0] * z[0] + n[1] * z[1] + n[2] * z[2]) / (2.0 * area);
        let on_plate = height(a).max(height(b)).max(height(c)) < floor + 1e-6;
        // A face at `angle` from the horizontal has its normal `angle` away from straight down.
        if down > limit + 1e-9 && !on_plate {
            bad += area;
        }
    }
    (bad, all)
}

/// Thickness of the material around every cell that is at least half
/// filled, in cells: the largest ball that fits (`thick`), but next to a
/// convex edge not less than the shortest run along a grid axis / sqrt(3).
/// Cells under three cells thick with thicker material within three cells
/// (tapering rims) are left out.
pub fn member_sizes(g: &Grid, thick: &[f32]) -> Vec<(usize, f32)> {
    let mut out = Vec::new();
    for c in 0..g.len() {
        if g.fill[c] < 0.5 {
            continue;
        }
        let mut best = f64::INFINITY;
        for a in 0..3 {
            let mut run = 1.0;
            let mut ends = [g.fill[c] as f64; 2];
            for side in 0..2 {
                let mut at = c;
                for step in 1..=24 {
                    let m = g.nb[at][2 * a + side];
                    if m == NONE || g.fill[m as usize] < 0.125 {
                        break;
                    }
                    at = m as usize;
                    run += 1.0;
                    ends[side] = if step == 24 { 25.0 } else { g.fill[at] as f64 };
                }
            }
            best = best.min(if run >= 2.0 { run - 2.0 + ends[0] + ends[1] } else { g.fill[c] as f64 });
        }
        let t = thick[c].max((best / 3f64.sqrt()) as f32);
        // The tapering rim of a thicker body is not a member: skip it.
        if t < 3.0 {
            let q = g.ijk[c];
            let mut taper = false;
            'window: for dz in -3..=3i64 {
                for dy in -3..=3i64 {
                    for dx in -3..=3i64 {
                        if let Some(m) = g.at([q[0] as i64 + dx, q[1] as i64 + dy, q[2] as i64 + dz]) {
                            if thick[m] >= 3.0 {
                                taper = true;
                                break 'window;
                            }
                        }
                    }
                }
            }
            if taper {
                continue;
            }
        }
        out.push((c, t));
    }
    out
}

/// Smooths a closed surface without shrinking it (Taubin: a step towards the
/// neighbours' mean, then a slightly larger step back). Ripples a cell long
/// go, the volume and the larger shape stay. The same vertices and triangles.
pub fn taubin(m: &mut Mesh, rounds: usize) {
    let n = m.verts.len();
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(6 * m.tris.len());
    for t in &m.tris {
        for e in 0..3 {
            pairs.push((t[e], t[(e + 1) % 3]));
            pairs.push((t[(e + 1) % 3], t[e]));
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    let mut start = vec![0usize; n + 1];
    for (a, _) in &pairs {
        start[*a as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut next = m.verts.clone();
    for round in 0..2 * rounds {
        let step = if round % 2 == 0 { 0.5 } else { -0.53 };
        for i in 0..n {
            let nb = &pairs[start[i]..start[i + 1]];
            if nb.is_empty() {
                continue;
            }
            let mut mean = [0.0f64; 3];
            for (_, b) in nb {
                for a in 0..3 {
                    mean[a] += m.verts[*b as usize][a];
                }
            }
            for a in 0..3 {
                next[i][a] = m.verts[i][a] + step * (mean[a] / nb.len() as f64 - m.verts[i][a]);
            }
        }
        std::mem::swap(&mut m.verts, &mut next);
    }
}
