//! Writers for the export formats. Every mesh is validated before a byte is written.

pub mod stl;
pub mod threemf;
pub mod zip;

use std::path::Path;

/// Write a whole file or nothing: the bytes go to a temporary file that is then renamed.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| format!("`{}` is not a file name", path.display()))?;
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write {}: {e}", path.display())
    })
}

/// Space between parts laid out on the plate, in mm.
pub const PLATE_GAP: f64 = 10.0;

/// Where each part goes on the plate, given its bounds in print pose: the move to apply to
/// each, and the plate's width and depth. Parts keep their order and fill rows of a roughly
/// square plate. One part alone stays where it is. `render --print` and every export use this,
/// so a picture of the plate shows the file that is written.
pub fn plate_layout(bounds: &[([f64; 3], [f64; 3])]) -> (Vec<[f64; 3]>, [f64; 2]) {
    if bounds.len() < 2 {
        let size = bounds.first().map_or([0.0; 2], |(lo, hi)| [hi[0] - lo[0], hi[1] - lo[1]]);
        return (vec![[0.0; 3]; bounds.len()], size);
    }
    let area: f64 = bounds.iter().map(|(lo, hi)| (hi[0] - lo[0] + PLATE_GAP) * (hi[1] - lo[1] + PLATE_GAP)).sum();
    let widest = bounds.iter().map(|(lo, hi)| hi[0] - lo[0]).fold(0.0, f64::max);
    let row_width = (area.sqrt() * 1.3).max(widest);
    let (mut x, mut y, mut row_depth, mut width) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let mut moves = Vec::with_capacity(bounds.len());
    for (lo, hi) in bounds {
        let (w, d) = (hi[0] - lo[0], hi[1] - lo[1]);
        if x > 0.0 && x + w > row_width {
            x = 0.0;
            y += row_depth + PLATE_GAP;
            row_depth = 0.0;
        }
        moves.push([x - lo[0], y - lo[1], 0.0]);
        width = width.max(x + w);
        x += w + PLATE_GAP;
        row_depth = row_depth.max(d);
    }
    (moves, [width, y + row_depth])
}

/// Lay footprints (width, depth) out on as many plates of `bed` (width, depth) as they need,
/// `PLATE_GAP` apart: for each footprint, the plate it goes on and where its low corner goes.
/// Deepest first, in rows; a footprint larger than the bed gets a plate to itself.
pub fn plates(sizes: &[[f64; 2]], bed: [f64; 2]) -> Vec<(usize, [f64; 2])> {
    struct Row {
        y: f64,
        depth: f64,
        x: f64,
    }
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by(|a, b| sizes[*b][1].total_cmp(&sizes[*a][1]));
    let mut found: Vec<Vec<Row>> = Vec::new();
    let mut out = vec![(0, [0.0; 2]); sizes.len()];
    for i in order {
        let [w, d] = sizes[i];
        let mut placed = None;
        'plates: for (k, rows) in found.iter_mut().enumerate() {
            for r in rows.iter_mut() {
                if d <= r.depth + 1e-9 && r.x + w <= bed[0] + 1e-9 {
                    placed = Some((k, [r.x, r.y]));
                    r.x += w + PLATE_GAP;
                    break 'plates;
                }
            }
            let y = rows.last().map_or(0.0, |r| r.y + r.depth + PLATE_GAP);
            if y + d <= bed[1] + 1e-9 && w <= bed[0] + 1e-9 {
                rows.push(Row { y, depth: d, x: w + PLATE_GAP });
                placed = Some((k, [0.0, y]));
                break;
            }
        }
        out[i] = placed.unwrap_or_else(|| {
            found.push(vec![Row { y: 0.0, depth: d, x: w + PLATE_GAP }]);
            (found.len() - 1, [0.0, 0.0])
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plates_hold_what_fits_and_no_more() {
        // three 100 x 100 on a 220 x 100 bed: two side by side, the third on a second plate
        let p = plates(&[[100.0, 100.0]; 3], [220.0, 100.0]);
        assert_eq!(p, vec![(0, [0.0, 0.0]), (0, [110.0, 0.0]), (1, [0.0, 0.0])]);
        // a second row when the bed is deep enough; a piece too large gets its own plate
        let p = plates(&[[100.0, 50.0], [100.0, 50.0], [500.0, 10.0]], [100.0, 120.0]);
        assert_eq!(p, vec![(0, [0.0, 0.0]), (0, [0.0, 60.0]), (1, [0.0, 0.0])]);
    }
}
