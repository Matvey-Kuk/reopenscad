//! Stress recovery from a displacement field.
use crate::element::{b_at, g_at, sign, strain_with};
use crate::material::{stress, C6};
use crate::model::Model;
use crate::operator::VOID;

fn cell_u(m: &Model, u: &[f64], c: usize) -> [f64; 24] {
    let mut ue = [0.0; 24];
    for (q, n) in m.grid.cell_nodes(c).into_iter().enumerate() {
        ue[3 * q..3 * q + 3].copy_from_slice(&u[3 * n..3 * n + 3]);
    }
    ue
}

/// Stress at every cell centre (zeros in void cells). In a cut cell this is
/// the value at the centre of the whole cell.
pub fn cell_stress(m: &Model, u: &[f64]) -> Vec<[f64; 6]> {
    let b = b_at([0.0; 3], m.grid.h);
    let mut out = vec![[0.0; 6]; m.grid.cells()];
    for c in 0..m.grid.cells() {
        if m.elem[c] == VOID {
            continue;
        }
        let ue = cell_u(m, u, c);
        let mut e = [0.0; 6];
        for r in 0..6 {
            for j in 0..24 {
                e[r] += b[r][j] * ue[j];
            }
        }
        let cm: &C6 = &m.mats[m.mat[c] as usize];
        out[c] = stress(cm, &e);
    }
    out
}

/// Stress at every node: each adjoining cell's stress evaluated at the node
/// (with the internal modes where the formulation has them), averaged with the
/// cells' filled shares as weights. Cells filled less than `min_fill` are left
/// out; a node with no other cell gets zeros.
pub fn node_stress(m: &Model, u: &[f64], min_fill: f64) -> Vec<[f64; 6]> {
    let h = m.grid.h;
    let bn: Vec<_> = (0..8).map(|q| b_at(sign(q), h)).collect();
    let gn: Vec<_> = (0..8).map(|q| g_at(sign(q), h)).collect();
    let mut out = vec![[0.0; 6]; m.grid.nodes()];
    let mut wsum = vec![0.0f64; m.grid.nodes()];
    for c in 0..m.grid.cells() {
        let id = m.elem[c];
        if id == VOID || (m.fill[c] as f64) < min_fill {
            continue;
        }
        let ue = cell_u(m, u, c);
        let rec = &m.recover[id as usize * 216..][..216];
        let gmean = &m.gmean[id as usize * 54..][..54];
        let cm: &C6 = &m.mats[m.mat[c] as usize];
        let w = m.fill[c] as f64;
        for (q, n) in m.grid.cell_nodes(c).into_iter().enumerate() {
            let e = strain_with(rec, gmean, &bn[q], &gn[q], &ue);
            let s = stress(cm, &e);
            for r in 0..6 {
                out[n][r] += w * s[r];
            }
            wsum[n] += w;
        }
    }
    for (o, w) in out.iter_mut().zip(&wsum) {
        if *w > 0.0 {
            for x in o.iter_mut() {
                *x /= w;
            }
        }
    }
    out
}
