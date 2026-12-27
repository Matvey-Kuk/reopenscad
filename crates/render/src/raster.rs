//! Z-buffer rasteriser: camera, triangle fill, section caps, shading and
//! image-space feature edges. Everything runs at the supersampled size and
//! is averaged down by [`downsample`].

use crate::color;
use crate::image::{mix, Rgb};
use crate::nearest::SurfaceIndex;
use crate::par;
use std::borrow::Cow;

pub(crate) type V3 = [f64; 3];

#[inline]
pub(crate) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
pub(crate) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
pub(crate) fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Maps world millimetres to image pixels. `right`, `up` and `back` (towards
/// the viewer) are orthonormal world directions; `center` lands on pixel
/// (`cx`, `cy`); `scale` is pixels per millimetre (at the centre plane when
/// perspective is on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub right: V3,
    pub up: V3,
    pub back: V3,
    pub center: V3,
    pub scale: f64,
    pub cx: f64,
    pub cy: f64,
    /// Distance from `center` to the eye; `None` is orthographic.
    pub eye_dist: Option<f64>,
}

impl Camera {
    /// Basis for an azimuth/elevation in degrees. Azimuth 0 looks from the
    /// front (-Y), 90 from the right (+X); elevation 90 looks down from +Z.
    pub fn basis(az: f64, el: f64) -> (V3, V3, V3) {
        let (sa, ca) = az.to_radians().sin_cos();
        let (se, ce) = el.to_radians().sin_cos();
        let snap = |v: V3| v.map(|c| if c.abs() < 1e-12 { 0.0 } else if (c.abs() - 1.0).abs() < 1e-12 { c.signum() } else { c });
        let back = snap([sa * ce, -ca * ce, se]);
        let up = snap([-sa * se, ca * se, ce]);
        (snap(cross(up, back)), up, back)
    }

    /// (right, up, towards-viewer) coordinates of a world point, in mm.
    pub fn view_coords(&self, p: V3) -> V3 {
        let v = sub(p, self.center);
        [dot(v, self.right), dot(v, self.up), dot(v, self.back)]
    }

    /// Pixel position and view depth (larger is nearer). `None` behind a
    /// perspective eye.
    pub fn project(&self, p: V3) -> Option<[f64; 3]> {
        let v = self.view_coords(p);
        let f = match self.eye_dist {
            None => 1.0,
            Some(d) => {
                let w = d - v[2];
                if w < d * 0.02 {
                    return None;
                }
                d / w
            }
        };
        Some([self.cx + v[0] * self.scale * f, self.cy - v[1] * self.scale * f, v[2]])
    }

    /// Pixel position of a world point.
    pub fn world_to_px(&self, p: V3) -> Option<[f64; 2]> {
        self.project(p).map(|q| [q[0], q[1]])
    }

    /// World point at pixel (`sx`, `sy`) and view depth `z`.
    pub fn unproject(&self, sx: f64, sy: f64, z: f64) -> V3 {
        let f = match self.eye_dist {
            None => 1.0,
            Some(d) => d / (d - z),
        };
        let x = (sx - self.cx) / (self.scale * f);
        let y = (self.cy - sy) / (self.scale * f);
        [0, 1, 2].map(|k| self.center[k] + x * self.right[k] + y * self.up[k] + z * self.back[k])
    }

    pub fn mm_per_px(&self) -> f64 {
        1.0 / self.scale
    }

    /// The same camera for an image `k` times larger whose origin is at
    /// pixel (`ox`, `oy`) of this one.
    pub(crate) fn sub_image(&self, ox: f64, oy: f64, k: f64) -> Camera {
        Camera { scale: self.scale * k, cx: (self.cx - ox) * k, cy: (self.cy - oy) * k, ..*self }
    }

    #[inline]
    fn key(&self, z: f64) -> f64 {
        match self.eye_dist {
            None => z,
            Some(d) => 1.0 / (d - z),
        }
    }
    #[inline]
    fn z_of_key(&self, key: f64) -> f64 {
        match self.eye_dist {
            None => key,
            Some(d) => d - 1.0 / key,
        }
    }
}

/// One scene item, ready to draw: world-space vertices and resolved style.
pub(crate) struct Prep<'a> {
    pub field: Option<crate::FieldMap<'a>>,
    pub name: String,
    pub verts: Cow<'a, [V3]>,
    pub tris: &'a [[u32; 3]],
    pub color: Rgb,
    pub opacity: f32,
    pub scan: bool,
    pub lo: V3,
    pub hi: V3,
    /// Per-corner shading normals (world space), when smooth shading applies.
    pub smooth: Option<Vec<[[f32; 3]; 3]>>,
    /// Per-vertex shading normals, used for scans: no crease logic, so
    /// scanner noise shades as a surface instead of as speckle.
    pub vnormals: Option<Vec<[f32; 3]>>,
}

/// Averages face normals around each vertex, but only across edges flatter
/// than the crease angle, so sharp edges stay sharp.
pub(crate) fn smooth_normals(verts: &[V3], tris: &[[u32; 3]], cos_crease: f64) -> Vec<[[f32; 3]; 3]> {
    let nv = verts.len();
    // Area-weighted face normals.
    let fnorm: Vec<V3> = tris.iter().map(|t| cross(sub(verts[t[1] as usize], verts[t[0] as usize]), sub(verts[t[2] as usize], verts[t[0] as usize]))).collect();
    let unit: Vec<V3> = fnorm
        .iter()
        .map(|n| {
            let l = dot(*n, *n).sqrt();
            if l > 0.0 {
                [n[0] / l, n[1] / l, n[2] / l]
            } else {
                [0.0; 3]
            }
        })
        .collect();
    let mut start = vec![0u32; nv + 1];
    for t in tris {
        for i in t {
            start[*i as usize + 1] += 1;
        }
    }
    for i in 0..nv {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut adj = vec![0u32; tris.len() * 3];
    for (ti, t) in tris.iter().enumerate() {
        for i in t {
            adj[fill[*i as usize] as usize] = ti as u32;
            fill[*i as usize] += 1;
        }
    }
    const CH: usize = 1 << 14;
    let parts = par::par_map(tris.len().div_ceil(CH), |j| {
        let mut out = Vec::with_capacity(CH);
        for ti in j * CH..((j + 1) * CH).min(tris.len()) {
            let mut cn = [[0f32; 3]; 3];
            for k in 0..3 {
                let v = tris[ti][k] as usize;
                let around = &adj[start[v] as usize..start[v + 1] as usize];
                let mut s = [0.0; 3];
                if around.len() <= 256 {
                    for u in around {
                        if dot(unit[*u as usize], unit[ti]) >= cos_crease {
                            let n = fnorm[*u as usize];
                            s = [s[0] + n[0], s[1] + n[1], s[2] + n[2]];
                        }
                    }
                }
                let l = dot(s, s).sqrt();
                let n = if l > 0.0 { [s[0] / l, s[1] / l, s[2] / l] } else { unit[ti] };
                cn[k] = [n[0] as f32, n[1] as f32, n[2] as f32];
            }
            out.push(cn);
        }
        out
    });
    parts.concat()
}

/// Area-weighted vertex normals.
pub(crate) fn vertex_normals(verts: &[V3], tris: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0f32; 3]; verts.len()];
    for t in tris {
        let n = cross(sub(verts[t[1] as usize], verts[t[0] as usize]), sub(verts[t[2] as usize], verts[t[0] as usize]));
        if n.iter().all(|c| c.is_finite()) {
            for i in t {
                let a = &mut acc[*i as usize];
                *a = [a[0] + n[0] as f32, a[1] + n[1] as f32, a[2] + n[2] as f32];
            }
        }
    }
    for a in acc.iter_mut() {
        let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
        if l > 0.0 {
            *a = [a[0] / l, a[1] / l, a[2] / l];
        }
    }
    acc
}

/// Clipping plane `coordinate[axis] == value`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clip {
    pub axis: usize,
    pub value: f64,
    /// Remove the side with larger coordinates (otherwise the smaller).
    pub remove_positive: bool,
}

pub(crate) enum Paint<'a> {
    /// Each item in its own colour, lit.
    Items,
    /// World Z through the sequential scale.
    /// `contour` > 0 adds a dark line every that many mm.
    Height { lo: f64, hi: f64, contour: f64 },
    /// Signed distance to another surface through the diverging scale.
    Deviation { index: &'a SurfaceIndex<'a>, range: f64 },
}

/// Half of the directions the depth cue samples in; each is paired with its opposite.
const CUE_RING: [(f32, f32); 6] = [(1.0, 0.0), (0.866, 0.5), (0.5, 0.866), (0.0, 1.0), (-0.5, 0.866), (-0.866, 0.5)];
/// The most a fully recessed point is darkened.
const CUE_STRENGTH: f32 = 0.32;

pub(crate) struct DrawOpts<'a> {
    pub cam: Camera,
    pub w: usize,
    pub h: usize,
    pub ss: usize,
    pub clip: Option<Clip>,
    pub paint: &'a Paint<'a>,
    pub smooth: bool,
    pub edges: bool,
    pub edge_cos: f32,
    /// Darken surfaces that lie below their surroundings.
    pub depth_cue: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Frag {
    pub key: f32,
    pub id: u32,
}

const NONE: u32 = u32::MAX;
const CAP: u32 = 1 << 31;

#[derive(Clone, Copy)]
struct G {
    z: f32,
    n: [f32; 3],
    id: u32,
}

pub(crate) struct LayerOut {
    /// Straight-alpha RGBA at the supersampled size.
    pub rgba: Vec<[u8; 4]>,
    pub frags: Vec<Frag>,
}

fn project_all(p: &Prep, cam: &Camera, clip: Option<Clip>) -> Vec<[f32; 4]> {
    let mut pv = vec![[0f32; 4]; p.verts.len()];
    const CH: usize = 1 << 15;
    let work = |ci: usize, chunk: &mut [[f32; 4]]| {
        for (i, out) in chunk.iter_mut().enumerate() {
            let v = p.verts[ci * CH + i];
            let s = match clip {
                Some(c) => (v[c.axis] - c.value) * if c.remove_positive { 1.0 } else { -1.0 },
                None => 0.0,
            };
            *out = match cam.project(v) {
                Some(q) => [q[0] as f32, q[1] as f32, cam.key(q[2]) as f32, s as f32],
                None => [f32::NAN; 4],
            };
        }
    };
    if pv.len() < 50_000 {
        for (ci, chunk) in pv.chunks_mut(CH).enumerate() {
            work(ci, chunk);
        }
    } else {
        par::par_chunks(&mut pv, CH, work);
    }
    pv
}

#[allow(clippy::too_many_arguments)]
fn raster_band(chunk: &mut [Frag], y_first: usize, w: usize, tris: &[[u32; 3]], pv: &[[f32; 4]], base: u32, clip: bool, persp: bool, occ: Option<&[Frag]>) {
    let rows = chunk.len() / w;
    let (band0, band1) = (y_first as f32, (y_first + rows) as f32);
    for (ti, t) in tris.iter().enumerate() {
        let (a, b, c) = (pv[t[0] as usize], pv[t[1] as usize], pv[t[2] as usize]);
        let ymin = a[1].min(b[1]).min(c[1]);
        let ymax = a[1].max(b[1]).max(c[1]);
        // NaN (behind the eye) fails both comparisons and is skipped below.
        if !(ymax >= band0 && ymin < band1) {
            continue;
        }
        if clip && a[3] > 0.0 && b[3] > 0.0 && c[3] > 0.0 {
            continue;
        }
        let (ax, ay, bx, by, cx, cy) = (a[0] as f64, a[1] as f64, b[0] as f64, b[1] as f64, c[0] as f64, c[1] as f64);
        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if !(area.abs() > 1e-12) {
            continue;
        }
        let inv = 1.0 / area;
        let y0 = ((ymin as f64 - 0.5).ceil().max(y_first as f64)) as usize;
        let y1f = (ymax as f64 - 0.5).floor().min((y_first + rows) as f64 - 1.0);
        let xmin = ax.min(bx).min(cx);
        let xmax = ax.max(bx).max(cx);
        let x0 = (xmin - 0.5).ceil().max(0.0);
        let x1f = (xmax - 0.5).floor().min(w as f64 - 1.0);
        if y1f < y0 as f64 || x1f < x0 {
            continue;
        }
        let (y1, x0, x1) = (y1f as usize, x0 as usize, x1f as usize);
        let (ka, kb, kc) = (a[2] as f64, b[2] as f64, c[2] as f64);
        // Barycentric weights are affine in x: step them along the row.
        let d0 = -(cy - by) * inv;
        let d1 = -(ay - cy) * inv;
        for y in y0..=y1 {
            let py = y as f64 + 0.5;
            let px0 = x0 as f64 + 0.5;
            let mut w0 = ((cx - bx) * (py - by) - (cy - by) * (px0 - bx)) * inv;
            let mut w1 = ((ax - cx) * (py - cy) - (ay - cy) * (px0 - cx)) * inv;
            let row = (y - y_first) * w;
            for x in x0..=x1 {
                let w2 = 1.0 - w0 - w1;
                if w0 >= -1e-7 && w1 >= -1e-7 && w2 >= -1e-7 {
                    let key = w0 * ka + w1 * kb + w2 * kc;
                    let f = &mut chunk[row + x];
                    if key as f32 > f.key {
                        let keep = if clip {
                            let s = if persp {
                                w0 * a[3] as f64 * ka + w1 * b[3] as f64 * kb + w2 * c[3] as f64 * kc
                            } else {
                                w0 * a[3] as f64 + w1 * b[3] as f64 + w2 * c[3] as f64
                            };
                            s <= 0.0
                        } else {
                            true
                        };
                        if keep && occ.map_or(true, |o| key as f32 > o[y * w + x].key) {
                            *f = Frag { key: key as f32, id: base + ti as u32 };
                        }
                    }
                }
                w0 += d0;
                w1 += d1;
            }
        }
    }
}

/// Exactly antisymmetric edge function: both triangles sharing an edge get
/// the same magnitude with opposite signs.
#[inline]
fn edge_fn(a: (f64, f64), b: (f64, f64), p: (f64, f64)) -> f64 {
    if a <= b {
        (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0)
    } else {
        -((a.0 - b.0) * (p.1 - b.1) - (a.1 - b.1) * (p.0 - b.0))
    }
}

#[inline]
fn covers(e: f64, from: (f64, f64), to: (f64, f64)) -> bool {
    e > 0.0 || (e == 0.0 && (to.1 > from.1 || (to.1 == from.1 && to.0 < from.0)))
}

/// Adds +1 per back-facing and -1 per front-facing surface crossing on the
/// kept side of the clip plane. Every pixel centre is covered by exactly one
/// triangle per crossing, so for a closed solid the total is positive exactly
/// where the view ray enters the solid through the cut.
fn count_band(chunk: &mut [i8], y_first: usize, w: usize, tris: &[[u32; 3]], pv: &[[f32; 4]], persp: bool) {
    let rows = chunk.len() / w;
    let (band0, band1) = (y_first as f32, (y_first + rows) as f32);
    for t in tris {
        let (a, mut b, mut c) = (pv[t[0] as usize], pv[t[1] as usize], pv[t[2] as usize]);
        let ymin = a[1].min(b[1]).min(c[1]);
        let ymax = a[1].max(b[1]).max(c[1]);
        if !(ymax >= band0 && ymin < band1) || (a[3] > 0.0 && b[3] > 0.0 && c[3] > 0.0) {
            continue;
        }
        let area = (b[0] as f64 - a[0] as f64) * (c[1] as f64 - a[1] as f64) - (b[1] as f64 - a[1] as f64) * (c[0] as f64 - a[0] as f64);
        if !(area != 0.0) {
            continue;
        }
        // Screen y points down, so a positive area is a back face.
        let sign: i8 = if area > 0.0 { 1 } else { -1 };
        if area < 0.0 {
            std::mem::swap(&mut b, &mut c);
        }
        let (pa, pb, pc) = ((a[0] as f64, a[1] as f64), (b[0] as f64, b[1] as f64), (c[0] as f64, c[1] as f64));
        let y0 = ((ymin as f64 - 0.5).ceil().max(y_first as f64)) as usize;
        let y1f = (ymax as f64 - 0.5).floor().min((y_first + rows) as f64 - 1.0);
        let x0 = (pa.0.min(pb.0).min(pc.0) - 0.5).ceil().max(0.0);
        let x1f = (pa.0.max(pb.0).max(pc.0) - 0.5).floor().min(w as f64 - 1.0);
        if y1f < y0 as f64 || x1f < x0 {
            continue;
        }
        let (sa, sb, sc) = if persp { ((a[3] * a[2]) as f64, (b[3] * b[2]) as f64, (c[3] * c[2]) as f64) } else { (a[3] as f64, b[3] as f64, c[3] as f64) };
        for y in y0..=y1f as usize {
            for x in x0 as usize..=x1f as usize {
                let p = (x as f64 + 0.5, y as f64 + 0.5);
                let (e0, e1, e2) = (edge_fn(pb, pc, p), edge_fn(pc, pa, p), edge_fn(pa, pb, p));
                if covers(e0, pb, pc) && covers(e1, pc, pa) && covers(e2, pa, pb) && e0 * sa + e1 * sb + e2 * sc <= 0.0 {
                    let v = &mut chunk[(y - y_first) * w + x];
                    *v = v.saturating_add(sign);
                }
            }
        }
    }
}

#[inline]
fn slot_of(bases: &[u32], id: u32) -> usize {
    if id & CAP != 0 {
        (id & !CAP) as usize
    } else {
        bases.partition_point(|b| *b <= id) - 1
    }
}

const LIGHT: [f32; 3] = [-0.3586, 0.4931, 0.7926];
const EDGE: Rgb = [24, 26, 30];

/// Draws the items `which` (indices into `preps`) into one layer.
/// `occluder` hides fragments at or behind an earlier layer.
pub(crate) fn render_layer(preps: &[Prep], which: &[usize], o: &DrawOpts, occluder: Option<&[Frag]>) -> LayerOut {
    let (w, h) = (o.w, o.h);
    let cam = &o.cam;
    let persp = cam.eye_dist.is_some();
    let mut bases = Vec::with_capacity(which.len());
    let mut total = 0u32;
    for &k in which {
        bases.push(total);
        total += preps[k].tris.len() as u32;
    }
    let pvs: Vec<Vec<[f32; 4]>> = which.iter().map(|&k| project_all(&preps[k], cam, o.clip)).collect();
    let mut frags = vec![Frag { key: f32::NEG_INFINITY, id: NONE }; w * h];
    let band_rows = (h / (par::threads() * 3)).max(8);
    par::par_chunks(&mut frags, band_rows * w, |bi, chunk| {
        for (slot, &k) in which.iter().enumerate() {
            raster_band(chunk, bi * band_rows, w, preps[k].tris, &pvs[slot], bases[slot], o.clip.is_some(), persp, occluder);
        }
    });
    // Section caps: where the view ray enters a closed solid through the cut.
    let mut capid: Vec<u32> = Vec::new();
    if let Some(cl) = o.clip {
        let eye_side = match cam.eye_dist {
            None => cam.back[cl.axis],
            Some(d) => cam.center[cl.axis] + d * cam.back[cl.axis] - cl.value,
        };
        if (cl.remove_positive && eye_side > 1e-9) || (!cl.remove_positive && eye_side < -1e-9) {
            capid = vec![NONE; w * h];
            let mut counts = vec![0i8; w * h];
            for (slot, &k) in which.iter().enumerate() {
                if preps[k].scan || preps[k].tris.is_empty() {
                    continue;
                }
                par::par_chunks(&mut counts, band_rows * w, |bi, chunk| {
                    chunk.fill(0);
                    count_band(chunk, bi * band_rows, w, preps[k].tris, &pvs[slot], persp);
                });
                for (c, id) in counts.iter().zip(capid.iter_mut()) {
                    if *c > 0 && *id == NONE {
                        *id = slot as u32;
                    }
                }
            }
        }
    }
    drop(pvs);
    let cap_depth = |x: f64, y: f64, cl: &Clip| -> f64 {
        let o0 = cam.unproject(x, y, 0.0);
        match cam.eye_dist {
            None => (cl.value - o0[cl.axis]) / cam.back[cl.axis],
            Some(d) => {
                let eye = cam.center[cl.axis] + d * cam.back[cl.axis];
                d * (1.0 - (cl.value - eye) / (o0[cl.axis] - eye))
            }
        }
    };

    // Geometry buffer: linear depth, view-space normal facing the viewer, and
    // section caps where a clipped solid shows its inside.
    let mut g = vec![G { z: 0.0, n: [0.0, 0.0, 1.0], id: NONE }; w * h];
    par::par_chunks(&mut g, band_rows * w, |bi, chunk| {
        for (i, out) in chunk.iter_mut().enumerate() {
            let idx = bi * band_rows * w + i;
            let f = frags[idx];
            let (x, y) = ((idx % w) as f64 + 0.5, (idx / w) as f64 + 0.5);
            if let (Some(cl), Some(&slot)) = (o.clip.as_ref(), capid.get(idx)) {
                if slot != NONE {
                    let zc = cap_depth(x, y, cl);
                    if zc.is_finite() && occluder.map_or(true, |oc| cam.key(zc) as f32 > oc[idx].key) {
                        let mut pn = [0.0; 3];
                        pn[cl.axis] = if cl.remove_positive { 1.0 } else { -1.0 };
                        *out = G { z: zc as f32, n: [dot(pn, cam.right) as f32, dot(pn, cam.up) as f32, dot(pn, cam.back) as f32], id: CAP | slot };
                        continue;
                    }
                }
            }
            if f.id == NONE {
                continue;
            }
            let slot = slot_of(&bases, f.id);
            let p = &preps[which[slot]];
            let t = p.tris[(f.id - bases[slot]) as usize];
            let (a, b, c) = (p.verts[t[0] as usize], p.verts[t[1] as usize], p.verts[t[2] as usize]);
            let nw = cross(sub(b, a), sub(c, a));
            let mut n = [dot(nw, cam.right), dot(nw, cam.up), dot(nw, cam.back)];
            let l = dot(n, n).sqrt();
            n = if l > 0.0 { [n[0] / l, n[1] / l, n[2] / l] } else { [0.0, 0.0, 1.0] };
            let z = cam.z_of_key(f.key as f64);
            let facing = match cam.eye_dist {
                None => n[2] >= 0.0,
                Some(d) => {
                    let fz = d / (d - z);
                    let xv = (x - cam.cx) / (cam.scale * fz);
                    let yv = (cam.cy - y) / (cam.scale * fz);
                    n[0] * -xv + n[1] * -yv + n[2] * (d - z) >= 0.0
                }
            };
            if !facing {
                n = [-n[0], -n[1], -n[2]];
            }
            *out = G { z: z as f32, n: [n[0] as f32, n[1] as f32, n[2] as f32], id: f.id };
        }
    });

    if !capid.is_empty() {
        for (f, p) in frags.iter_mut().zip(&g) {
            if p.id != NONE && p.id & CAP != 0 {
                f.key = cam.key(p.z as f64) as f32;
            }
        }
    }
    let mm = (1.0 / cam.scale) as f32;
    let hatch = (7 * o.ss) as i64;
    let is_edge = |p: &G, q: &G, behind: Option<&G>, beyond: Option<&G>, horizontal: bool| -> bool {
        if q.id == NONE {
            return true;
        }
        if p.id == q.id {
            return false;
        }
        let (sp, sq) = (slot_of(&bases, p.id), slot_of(&bases, q.id));
        let (ip, iq) = (&preps[which[sp]], &preps[which[sq]]);
        let scan = ip.scan || iq.scan;
        let caps = (p.id & CAP != 0, q.id & CAP != 0);
        if caps.0 != caps.1 || (sp != sq && !scan) {
            return true;
        }
        if caps.0 {
            return false;
        }
        let jump = (p.z - q.z).abs();
        if scan {
            // Scan normals are noisy: judge a depth jump against the depth
            // steps just before and after it instead.
            let step = |a: &G, b: Option<&G>| b.filter(|b| b.id != NONE).map_or(0.0, |b| (a.z - b.z).abs());
            return jump > 3.5 * step(p, behind).max(step(q, beyond)) + 1.5 * mm;
        }
        let k = if horizontal { 0 } else { 1 };
        let slope = |g: &G| (g.n[k] / g.n[2].max(0.05)).abs() * mm;
        if jump > 1.25 * (slope(p) + slope(q)) + 0.3 * mm {
            return true;
        }
        p.n[0] * q.n[0] + p.n[1] * q.n[1] + p.n[2] * q.n[2] < o.edge_cos
    };

    // The cue looks 10 output pixels around a point; a step of a third of that reach (in mm)
    // or more counts as fully below.
    let cue = o.depth_cue && !persp && matches!(o.paint, Paint::Items);
    let cue_reach = 10.0 * o.ss as f32;
    let cue_radii = [0.3 * cue_reach, 0.65 * cue_reach, cue_reach];
    let cue_depth = 0.33 * cue_reach * mm * 0.5;
    let mut rgba = vec![[0u8; 4]; w * h];
    par::par_chunks(&mut rgba, band_rows * w, |bi, chunk| {
        for (i, out) in chunk.iter_mut().enumerate() {
            let idx = bi * band_rows * w + i;
            let p = g[idx];
            if p.id == NONE {
                continue;
            }
            let (xi, yi) = (idx % w, idx / w);
            let (x, y) = (xi as f64 + 0.5, yi as f64 + 0.5);
            let slot = slot_of(&bases, p.id);
            let item = &preps[which[slot]];
            let cap = p.id & CAP != 0;
            let (base, flat) = match o.paint {
                Paint::Items if item.field.is_some() && !cap => 'field: {
                    let field = item.field.unwrap();
                    let t = item.tris[(p.id - bases[slot]) as usize];
                    let [a, b, c] = t.map(|i| item.verts[i as usize]);
                    let [va, vb, vc] = t.map(|i| field.values[i as usize] as f64);
                    // One missing corner excludes the whole triangle, even at
                    // the edge opposite that corner. Never interpolate a sentinel.
                    if !va.is_finite() || !vb.is_finite() || !vc.is_finite() {
                        break 'field (color::UNJUDGED, true);
                    }
                    // World-space barycentrics also work for perspective views.
                    let q = sub(cam.unproject(x, y, p.z as f64), a);
                    let (u, v) = (sub(b, a), sub(c, a));
                    let n = cross(u, v);
                    let value = va + ((vb - va) * dot(cross(q, v), n) + (vc - va) * dot(cross(u, q), n)) / dot(n, n);
                    (color::field(value / field.max), true)
                }
                Paint::Items => (item.color, false),
                Paint::Height { lo, hi, contour } => {
                    let z = cam.unproject(x, y, p.z as f64)[2];
                    let mut c = color::sequential(if hi > lo { (z - lo) / (hi - lo) } else { 0.5 });
                    if *contour > 0.0 && !cap {
                        // The small bias keeps a flat face at an exact multiple in one band.
                        let band = |z: f64| (z / contour + 0.01).floor();
                        for (dx, dy) in [(1usize, 0usize), (0, 1)] {
                            if xi + dx < w && yi + dy < h {
                                let q = g[(yi + dy) * w + xi + dx];
                                if q.id != NONE && band(cam.unproject(x + dx as f64, y + dy as f64, q.z as f64)[2]) != band(z) {
                                    c = mix(c, [0, 0, 0], 0.3);
                                    break;
                                }
                            }
                        }
                    }
                    (c, true)
                }
                Paint::Deviation { index, range } => {
                    let wp = cam.unproject(x, y, p.z as f64);
                    match index.nearest(wp) {
                        Some(hit) => (color::diverging(hit.signed / *range), true),
                        None => ([128, 128, 128], true),
                    }
                }
            };
            let mut col = if cap {
                let fill = mix(base, [255, 255, 255], 0.5);
                if (xi as i64 + yi as i64).rem_euclid(hatch) < o.ss as i64 {
                    mix(base, [0, 0, 0], 0.35)
                } else {
                    fill
                }
            } else if flat {
                base
            } else {
                let mut n = p.n;
                let ti = (p.id - bases[slot]) as usize;
                let t = item.tris[ti];
                let corner = match (o.smooth, &item.smooth, &item.vnormals) {
                    (true, Some(sn), _) => Some(sn[ti]),
                    (true, None, Some(vn)) => Some([vn[t[0] as usize], vn[t[1] as usize], vn[t[2] as usize]]),
                    _ => None,
                };
                if let Some(c3) = corner {
                    let pr = [0, 1, 2].map(|k| cam.project(item.verts[t[k] as usize]));
                    if let [Some(a), Some(b), Some(c)] = pr {
                        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                        if area.abs() > 1e-12 {
                            let w0 = (((c[0] - b[0]) * (y - b[1]) - (c[1] - b[1]) * (x - b[0])) / area).clamp(0.0, 1.0);
                            let w1 = (((a[0] - c[0]) * (y - c[1]) - (a[1] - c[1]) * (x - c[0])) / area).clamp(0.0, 1.0);
                            let w2 = (1.0 - w0 - w1).clamp(0.0, 1.0);
                            let nw = [0, 1, 2].map(|k| w0 * c3[0][k] as f64 + w1 * c3[1][k] as f64 + w2 * c3[2][k] as f64);
                            let nv = [dot(nw, cam.right) as f32, dot(nw, cam.up) as f32, dot(nw, cam.back) as f32];
                            let l = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
                            if l > 1e-6 {
                                let s = if nv[0] * n[0] + nv[1] * n[1] + nv[2] * n[2] < 0.0 { -1.0 / l } else { 1.0 / l };
                                n = [nv[0] * s, nv[1] * s, nv[2] * s];
                            }
                        }
                    }
                }
                let d = (n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]).max(0.0);
                let mut lit = 0.40 + 0.66 * d;
                if cue {
                    // Depth cue: how far this point lies below its surroundings. Opposite
                    // samples are taken in pairs, so a tilted plane cancels out and only
                    // hollows (a recess, the foot of a wall) darken; ridges are left alone.
                    let mut sum = 0.0f32;
                    for (dx, dy) in CUE_RING {
                        for r in cue_radii {
                            // A pair with an end off the model says nothing about a hollow.
                            let z_at = |sx: i64, sy: i64| -> Option<f32> {
                                if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                                    return None;
                                }
                                let q = &g[sy as usize * w + sx as usize];
                                (q.id != NONE).then_some(q.z)
                            };
                            let (ox, oy) = ((dx * r).round() as i64, (dy * r).round() as i64);
                            if let (Some(a), Some(b)) = (z_at(xi as i64 + ox, yi as i64 + oy), z_at(xi as i64 - ox, yi as i64 - oy)) {
                                // the small dead band keeps rounding on a flat face at zero
                                let rise = (a + b) * 0.5 - p.z;
                                sum += (rise / cue_depth - 0.02).clamp(0.0, 1.0);
                            }
                        }
                    }
                    lit *= 1.0 - CUE_STRENGTH * (sum / (CUE_RING.len() * cue_radii.len()) as f32).min(1.0);
                }
                [0, 1, 2].map(|k| (base[k] as f32 * lit).min(255.0) as u8)
            };
            if o.edges {
                let at = |dx: i64, dy: i64| -> Option<&G> {
                    let (nx, ny) = (xi as i64 + dx, yi as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        None
                    } else {
                        Some(&g[ny as usize * w + nx as usize])
                    }
                };
                let mut e = false;
                for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if let Some(q) = at(dx, dy) {
                        e |= is_edge(&p, q, at(-dx, -dy), at(2 * dx, 2 * dy), dx != 0);
                    }
                    // Outlines against the background are a little heavier
                    // than creases, so the silhouette reads first.
                    for k in 2..=o.ss as i64 + 1 {
                        if let Some(q) = at(k * dx, k * dy) {
                            e |= q.id == NONE;
                        }
                    }
                }
                if e {
                    col = mix(col, EDGE, 0.85);
                }
            }
            *out = [col[0], col[1], col[2], 255];
        }
    });
    LayerOut { rgba, frags }
}

/// Averages `ss x ss` blocks (premultiplied) down to the final size.
pub(crate) fn downsample(rgba: &[[u8; 4]], w: usize, h: usize, ss: usize) -> Vec<[u8; 4]> {
    let (fw, fh) = (w / ss, h / ss);
    let mut out = vec![[0u8; 4]; fw * fh];
    let n = (ss * ss) as u32;
    par::par_chunks(&mut out, fw * 32, |ci, chunk| {
        for (i, o) in chunk.iter_mut().enumerate() {
            let (x, y) = (i % fw, ci * 32 + i / fw);
            let mut acc = [0u32; 4];
            for dy in 0..ss {
                let row = (y * ss + dy) * w + x * ss;
                for p in &rgba[row..row + ss] {
                    if p[3] != 0 {
                        acc[0] += p[0] as u32;
                        acc[1] += p[1] as u32;
                        acc[2] += p[2] as u32;
                        acc[3] += 1;
                    }
                }
            }
            if acc[3] > 0 {
                *o = [(acc[0] / acc[3]) as u8, (acc[1] / acc[3]) as u8, (acc[2] / acc[3]) as u8, ((acc[3] * 255 + n / 2) / n) as u8];
            }
        }
    });
    out
}
