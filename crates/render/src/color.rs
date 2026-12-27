//! Part palette and colour scales.

use crate::image::Rgb;

/// Strong, mutually distinct part colours, used in order.
pub const PALETTE: [Rgb; 9] = [
    [0x2f, 0x6f, 0xc4],
    [0xe6, 0x7e, 0x22],
    [0x2e, 0x9e, 0x4f],
    [0xc8, 0x3c, 0x4e],
    [0x8e, 0x5b, 0xc0],
    [0x1a, 0x9a, 0x9a],
    [0xc7, 0x9a, 0x1e],
    [0xd0, 0x5f, 0xa8],
    [0x7a, 0x5a, 0x3c],
];

/// Surface colour of an item flagged as a scan.
pub const SCAN: Rgb = [0xc6, 0xc6, 0xc2];
/// Line colour of a scan in 2D section drawings (light grey would vanish on white).
pub const SCAN_LINE: Rgb = [0x48, 0x48, 0x48];
pub const MARKER: Rgb = [0xd4, 0x00, 0xb0];
pub const AXIS: [Rgb; 3] = [[0xd0, 0x28, 0x28], [0x1f, 0x94, 0x2a], [0x1f, 0x5f, 0xd8]];

fn ramp(stops: &[Rgb], t: f64) -> Rgb {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) } * (stops.len() - 1) as f64;
    let i = (t.floor() as usize).min(stops.len() - 2);
    let f = t - i as f64;
    let (a, b) = (stops[i], stops[i + 1]);
    [0, 1, 2].map(|k| (a[k] as f64 + (b[k] as f64 - a[k] as f64) * f).round() as u8)
}

/// Sequential scale (viridis-like), `t` in 0..=1: dark purple (low) to yellow (high).
pub fn sequential(t: f64) -> Rgb {
    ramp(&[[68, 1, 84], [70, 50, 127], [54, 92, 141], [39, 127, 142], [31, 161, 135], [74, 194, 109], [159, 218, 58], [253, 231, 37]], t)
}

/// Diverging scale, `t` in -1..=1: blue (negative), light grey (zero), red (positive).
pub fn diverging(t: f64) -> Rgb {
    ramp(&[[24, 60, 150], [67, 133, 205], [150, 195, 232], [236, 236, 230], [247, 180, 150], [222, 96, 70], [165, 15, 35]], (t + 1.0) / 2.0)
}

pub const UNJUDGED: Rgb = [150; 3];

/// Same scale as the viewer's heat shader. Grey triangles touch unjudged samples.
pub fn field(t: f64) -> Rgb {
    if !t.is_finite() { UNJUDGED }
    else if t > 1.0 { [230, 42, 57] }
    else { ramp(&[[35, 91, 202], [30, 185, 162], [255, 194, 57]], t) }
}
