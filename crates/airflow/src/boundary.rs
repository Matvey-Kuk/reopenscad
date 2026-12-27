//! Building a lattice: which cells are air, wall or open boundary, and where
//! exactly each cell-to-cell link meets a wall.
use crate::collide::{C, OPP, Q};
use crate::lattice::{BCell, Bc, Lattice, FLUID, GHOST, L_BC, L_FLUID, L_WALL, SOLID};
use crate::real::Real;

/// Cell tags: 0 is air, `1..TAG_BC` a solid body, `TAG_BC + k` open boundary k.
pub const TAG_FLUID: u16 = 0;
/// Default wall body (the halo of a closed box).
pub const TAG_WALL: u16 = 1;
pub const TAG_BC: u16 = 0x8000;

/// A link cut by a surface: `key = cell * 32 + direction`.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    pub key: u64,
    pub q: f32,
    pub body: u16,
}

pub struct Builder {
    pub n: [usize; 3],
    pub s: [usize; 3],
    pub periodic: [bool; 3],
    pub tag: Vec<u16>,
    pub cuts: Vec<Cut>,
    /// Extra relaxation time per cell (sponge); empty for none.
    pub sponge: Vec<f32>,
    pub bcs: Vec<Bc>,
    pub bouzidi: bool,
}

impl Builder {
    /// A box of `n` air cells; non-periodic faces are walls until changed.
    pub fn new(n: [usize; 3], periodic: [bool; 3]) -> Builder {
        let s = [n[0] + 2, n[1] + 2, n[2] + 2];
        let mut b = Builder { n, s, periodic, tag: vec![TAG_FLUID; s[0] * s[1] * s[2]], cuts: Vec::new(), sponge: Vec::new(), bcs: Vec::new(), bouzidi: true };
        for axis in 0..3 {
            if !periodic[axis] {
                b.set_face(axis, false, TAG_WALL);
                b.set_face(axis, true, TAG_WALL);
            }
        }
        b
    }

    #[inline]
    pub fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        x + self.s[0] * (y + self.s[1] * z)
    }

    /// Index of interior cell (i, j, k); -1 and n address the halo.
    #[inline]
    pub fn cell(&self, i: i64, j: i64, k: i64) -> usize {
        self.idx((i + 1) as usize, (j + 1) as usize, (k + 1) as usize)
    }

    pub fn add_bc(&mut self, bc: Bc) -> u16 {
        self.bcs.push(bc);
        assert!(self.bcs.len() < 250, "too many open boundaries");
        TAG_BC + (self.bcs.len() - 1) as u16
    }

    /// Tags a whole halo face.
    pub fn set_face(&mut self, axis: usize, high: bool, tag: u16) {
        let s = self.s;
        let at = if high { s[axis] - 1 } else { 0 };
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        for jb in 0..s[b] {
            for ja in 0..s[a] {
                let mut p = [0; 3];
                p[axis] = at;
                p[a] = ja;
                p[b] = jb;
                let c = self.idx(p[0], p[1], p[2]);
                self.tag[c] = tag;
            }
        }
    }

    /// Tags interior cells by a function of the interior index.
    pub fn tag_where<F: Fn([usize; 3]) -> Option<u16>>(&mut self, f: F) {
        for k in 0..self.n[2] {
            for j in 0..self.n[1] {
                for i in 0..self.n[0] {
                    if let Some(t) = f([i, j, k]) {
                        let c = self.cell(i as i64, j as i64, k as i64);
                        self.tag[c] = t;
                    }
                }
            }
        }
    }

    /// Solid body from a signed function of the cell-centre position in cell
    /// units (interior cell i has its centre at i; negative = inside the
    /// solid). Links to the surface get their exact wall distance.
    pub fn solid_fn<F: Fn([f64; 3]) -> f64>(&mut self, body: u16, f: F) {
        let s = self.s;
        let pos = |c: usize| -> [f64; 3] {
            let x = c % s[0];
            let y = (c / s[0]) % s[1];
            let z = c / (s[0] * s[1]);
            [x as f64 - 1.0, y as f64 - 1.0, z as f64 - 1.0]
        };
        let n = self.tag.len();
        let mut inside = vec![false; n];
        for c in 0..n {
            inside[c] = f(pos(c)) < 0.0;
        }
        for z in 0..s[2] {
            for y in 0..s[1] {
                for x in 0..s[0] {
                    let c = self.idx(x, y, z);
                    if inside[c] {
                        self.tag[c] = body;
                        continue;
                    }
                    for i in 1..Q {
                        let (nx, ny, nz) = (x as i64 + C[i][0] as i64, y as i64 + C[i][1] as i64, z as i64 + C[i][2] as i64);
                        if nx < 0 || ny < 0 || nz < 0 || nx >= s[0] as i64 || ny >= s[1] as i64 || nz >= s[2] as i64 {
                            continue;
                        }
                        let nb = self.idx(nx as usize, ny as usize, nz as usize);
                        if !inside[nb] {
                            continue;
                        }
                        let (p0, p1) = (pos(c), pos(nb));
                        let (mut lo, mut hi) = (0.0f64, 1.0f64);
                        for _ in 0..30 {
                            let m = 0.5 * (lo + hi);
                            let p = [p0[0] + m * (p1[0] - p0[0]), p0[1] + m * (p1[1] - p0[1]), p0[2] + m * (p1[2] - p0[2])];
                            if f(p) < 0.0 {
                                hi = m;
                            } else {
                                lo = m;
                            }
                        }
                        self.cuts.push(Cut { key: c as u64 * 32 + i as u64, q: (0.5 * (lo + hi)).clamp(1e-3, 1.0) as f32, body });
                    }
                }
            }
        }
    }

    /// Number of air cells.
    pub fn air_cells(&self) -> usize {
        let mut n = 0;
        for k in 0..self.n[2] {
            for j in 0..self.n[1] {
                for i in 0..self.n[0] {
                    n += (self.tag[self.cell(i as i64, j as i64, k as i64)] == TAG_FLUID) as usize;
                }
            }
        }
        n
    }

    pub fn build<R: Real>(mut self) -> Lattice<R> {
        let s = self.s;
        let cells = s[0] * s[1] * s[2];
        let mut off = [0isize; Q];
        for i in 0..Q {
            off[i] = C[i][0] as isize + s[0] as isize * (C[i][1] as isize + s[1] as isize * C[i][2] as isize);
        }
        // Ghost layers of periodic axes.
        let mut kind = vec![FLUID; cells];
        for z in 0..s[2] {
            for y in 0..s[1] {
                for x in 0..s[0] {
                    let c = x + s[0] * (y + s[1] * z);
                    let p = [x, y, z];
                    let halo = (0..3).any(|a| p[a] == 0 || p[a] == s[a] - 1);
                    if halo {
                        let per = (0..3).any(|a| self.periodic[a] && (p[a] == 0 || p[a] == s[a] - 1));
                        let wall = (0..3).any(|a| !self.periodic[a] && (p[a] == 0 || p[a] == s[a] - 1));
                        if per {
                            // A ghost copies its tag from the cell it mirrors
                            // (which may itself lie on a wall face).
                            let mut q = p;
                            for a in 0..3 {
                                if self.periodic[a] {
                                    if p[a] == 0 {
                                        q[a] = s[a] - 2;
                                    } else if p[a] == s[a] - 1 {
                                        q[a] = 1;
                                    }
                                }
                            }
                            self.tag[c] = self.tag[q[0] + s[0] * (q[1] + s[1] * q[2])];
                        }
                        if per && !wall {
                            kind[c] = if self.tag[c] == TAG_FLUID { GHOST } else { SOLID };
                            continue;
                        }
                        if self.tag[c] == TAG_FLUID {
                            self.tag[c] = TAG_WALL;
                        }
                        kind[c] = SOLID;
                    } else if self.tag[c] != TAG_FLUID {
                        kind[c] = SOLID;
                    }
                }
            }
        }
        // Nearest cut per link.
        self.cuts.sort_by(|a, b| a.key.cmp(&b.key).then(a.q.total_cmp(&b.q)));
        self.cuts.dedup_by_key(|c| c.key);
        let mut bcells: Vec<BCell> = Vec::new();
        let mut slots = 0u32;
        let mut ci = 0usize;
        let cuts = &self.cuts;
        for z in 0..s[2] {
            for y in 0..s[1] {
                let row = y + s[1] * z;
                if y == 0 || y == s[1] - 1 || z == 0 || z == s[2] - 1 {
                    continue;
                }
                for x in 1..s[0] - 1 {
                    let c = x + s[0] * row;
                    while ci < cuts.len() && cuts[ci].key < c as u64 * 32 {
                        ci += 1;
                    }
                    if kind[c] != FLUID {
                        continue;
                    }
                    let mut e = BCell { cell: c as u32, link: [L_FLUID; Q], q: [0.5; Q], bodies: [0; 4], owner: [0; Q], fslot: 0, sponge: 0.0, wall: false };
                    let own = |e: &mut BCell, i: usize, body: u16| {
                        let k = (0..4).find(|k| e.bodies[*k] == body || e.bodies[*k] == 0).unwrap_or(3);
                        if e.bodies[k] == 0 {
                            e.bodies[k] = body;
                        }
                        e.owner[i] = k as u8;
                    };
                    let mut any = false;
                    let mut cj = ci;
                    for i in 1..Q {
                        let key = c as u64 * 32 + i as u64;
                        while cj < cuts.len() && cuts[cj].key < key {
                            cj += 1;
                        }
                        let nb = (c as isize + off[i]) as usize;
                        let t = self.tag[nb];
                        if cj < cuts.len() && cuts[cj].key == key {
                            e.link[i] = L_WALL;
                            e.q[i] = cuts[cj].q;
                            own(&mut e, i, cuts[cj].body);
                            any = true;
                        } else if t >= TAG_BC {
                            e.link[i] = L_BC + (t - TAG_BC) as u8;
                            any = true;
                        } else if t != TAG_FLUID {
                            e.link[i] = L_WALL;
                            own(&mut e, i, t);
                            any = true;
                        }
                    }
                    if !self.sponge.is_empty() && self.sponge[c] > 0.0 {
                        e.sponge = self.sponge[c];
                        any = true;
                    }
                    if any {
                        e.wall = e.link[1..7].iter().any(|l| *l == L_WALL);
                        e.fslot = slots;
                        slots += e.bodies.iter().filter(|b| **b != 0).count().max(1) as u32;
                        bcells.push(e);
                        kind[c] = bcells.len() as u32;
                    }
                }
            }
        }
        let _ = OPP;
        let mut ghosts = Vec::new();
        let stride = [1, s[0], s[0] * s[1]];
        for axis in 0..3 {
            if !self.periodic[axis] {
                continue;
            }
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            for jb in 0..s[b] {
                for ja in 0..s[a] {
                    let base = ja * stride[a] + jb * stride[b];
                    for (dst, src) in [(0, s[axis] - 2), (s[axis] - 1, 1)] {
                        let (d, r) = (base + dst * stride[axis], base + src * stride[axis]);
                        if kind[d] == GHOST {
                            ghosts.push((d as u32, r as u32));
                        }
                    }
                }
            }
        }
        Lattice {
            n: self.n,
            s,
            off,
            f: vec![R::ZERO; cells * Q],
            g: vec![R::ZERO; cells * Q],
            kind,
            bcells,
            bcs: self.bcs,
            ghosts,
            bouzidi: self.bouzidi,
            mass_fix: true,
            wall_law: false,
            mix: Vec::new(),
            periodic: self.periodic,
            gforce: [0.0; 3],
            force: Vec::new(),
            u: Vec::new(),
            tau_out: Vec::new(),
            bforce: vec![[0.0; 3]; slots as usize],
            steps: 0,
            keep_tiny: false,
        }
    }
}
