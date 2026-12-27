//! Regular grid of cubic cells. Cell and node indices run x fastest.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Cells per axis.
    pub n: [usize; 3],
    /// Cell edge.
    pub h: f64,
    /// Position of node (0,0,0).
    pub origin: [f64; 3],
}

impl Grid {
    pub fn new(n: [usize; 3], h: f64, origin: [f64; 3]) -> Grid {
        Grid { n, h, origin }
    }
    pub fn cells(&self) -> usize {
        self.n[0] * self.n[1] * self.n[2]
    }
    pub fn nodes(&self) -> usize {
        (self.n[0] + 1) * (self.n[1] + 1) * (self.n[2] + 1)
    }
    pub fn cell(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.n[0] * (j + self.n[1] * k)
    }
    pub fn node(&self, i: usize, j: usize, k: usize) -> usize {
        i + (self.n[0] + 1) * (j + (self.n[1] + 1) * k)
    }
    pub fn cell_ijk(&self, c: usize) -> [usize; 3] {
        [c % self.n[0], (c / self.n[0]) % self.n[1], c / (self.n[0] * self.n[1])]
    }
    pub fn node_ijk(&self, n: usize) -> [usize; 3] {
        let (sx, sy) = (self.n[0] + 1, self.n[1] + 1);
        [n % sx, (n / sx) % sy, n / (sx * sy)]
    }
    pub fn node_pos(&self, n: usize) -> [f64; 3] {
        let q = self.node_ijk(n);
        [0, 1, 2].map(|a| self.origin[a] + q[a] as f64 * self.h)
    }
    pub fn cell_centre(&self, c: usize) -> [f64; 3] {
        let q = self.cell_ijk(c);
        [0, 1, 2].map(|a| self.origin[a] + (q[a] as f64 + 0.5) * self.h)
    }
    /// The 8 nodes of a cell; local index = bx + 2 by + 4 bz.
    pub fn cell_nodes(&self, c: usize) -> [usize; 8] {
        let [i, j, k] = self.cell_ijk(c);
        let mut out = [0; 8];
        for (q, o) in out.iter_mut().enumerate() {
            *o = self.node(i + (q & 1), j + (q >> 1 & 1), k + (q >> 2 & 1));
        }
        out
    }
}
