//! Sheet layout: header, panels with rulers and scale bars, section
//! drawings, colour bars and markers.

use crate::color;
use crate::font;
use crate::image::{mix, Image, Rect, Rgb, BLACK, WHITE};
use crate::nearest::SurfaceIndex;
use crate::par;
use crate::raster::{self, cross, dot, sub, Camera, Clip, DrawOpts, Paint, Prep, V3};
use crate::section;
use crate::{Axis, CutStyle, DiffStats, Frame, Marker, MarkerShape, Panel, PanelKind, Projection, RenderError, RenderSpec, Rendered, Scene, Shading, View, What};
use std::borrow::Cow;

/// Scans are smoothed across edges up to 30 degrees: their surfaces are noisier than a model's.
const SCAN_CREASE_COS: f64 = 0.866_025_403_784_438_6;
const INK: Rgb = [34, 36, 40];
const DIM: Rgb = [96, 100, 108];
const STRIP: Rgb = [232, 235, 240];
const GRID: Rgb = [226, 229, 234];
const GRID0: Rgb = [170, 176, 186];
const FRAME: Rgb = [70, 74, 82];

/// Millimetres with at most two decimals, trailing zeros dropped.
pub(crate) fn fmt_mm(v: f64) -> String {
    fmt_dec(v, 2)
}

fn fmt_dec(v: f64, dec: usize) -> String {
    let mut s = format!("{v:.dec$}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// Smallest of 1, 2, 5 x 10^k that is >= `raw`.
pub(crate) fn nice_step(raw: f64) -> f64 {
    if !(raw > 0.0) || !raw.is_finite() {
        return 1.0;
    }
    let e = 10f64.powf(raw.log10().floor());
    let m = raw / e;
    e * if m <= 1.0 + 1e-9 { 1.0 } else if m <= 2.0 + 1e-9 { 2.0 } else if m <= 5.0 + 1e-9 { 5.0 } else { 10.0 }
}

fn step_decimals(step: f64) -> usize {
    if step >= 1.0 {
        0
    } else {
        (-step.log10()).ceil().max(0.0) as usize
    }
}

fn ticks(lo: f64, hi: f64, step: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut k = (lo / step - 1e-9).ceil();
    while k * step <= hi + step * 1e-9 && out.len() < 2000 {
        out.push(k * step);
        k += 1.0;
    }
    out
}

#[derive(Clone, Copy)]
struct Ctx<'a> {
    preps: &'a [Prep<'a>],
    spec: &'a RenderSpec,
    markers: &'a [Marker],
    blo: V3,
    bhi: V3,
    rlo: V3,
    rhi: V3,
    ts: i32,
    /// The frame is the scene bounds, so bounding dimensions may be drawn.
    fit: bool,
}

enum Content<'a> {
    Model { clip: Option<(usize, f64)>, paint: &'a Paint<'a>, which: &'a [usize] },
    /// `which: None` cuts every item.
    Section { axis: usize, value: f64, which: Option<&'a [usize]> },
}

fn prepare<'a>(scene: &Scene<'a>, spec: &RenderSpec) -> Result<Vec<Prep<'a>>, RenderError> {
    let mut out = Vec::with_capacity(scene.items.len());
    let mut solid = 0;
    let cos_crease = spec.edge_angle.to_radians().cos();
    for it in &scene.items {
        let m = it.mesh;
        let bad = |reason: String| RenderError::BadItem { name: it.name.clone(), reason };
        if m.tris.len() >= (1usize << 31) {
            return Err(bad("more than 2^31 triangles".into()));
        }
        if let Some(f) = it.field {
            if f.values.len() != m.verts.len() || !f.max.is_finite() || f.max <= 0.0 {
                return Err(bad("invalid field length or scale".into()));
            }
        }
        let nv = m.verts.len() as u32;
        if let Some((ti, _)) = m.tris.iter().enumerate().find(|(_, t)| t[0] >= nv || t[1] >= nv || t[2] >= nv) {
            return Err(bad(format!("triangle {ti} refers to a vertex that does not exist ({} vertices)", m.verts.len())));
        }
        let verts: Cow<'a, [V3]> = match it.transform {
            None => Cow::Borrowed(&m.verts[..]),
            Some(t) => Cow::Owned(m.verts.iter().map(|p| [0, 1, 2].map(|r| t[r][0] * p[0] + t[r][1] * p[1] + t[r][2] * p[2] + t[r][3])).collect()),
        };
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        if !m.tris.is_empty() {
            for p in verts.iter().filter(|p| p.iter().all(|c| c.is_finite())) {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        let color = it.color.unwrap_or_else(|| {
            if it.scan {
                color::SCAN
            } else {
                solid += 1;
                color::PALETTE[(solid - 1) % color::PALETTE.len()]
            }
        });
        // Shading follows the mesh, not where it came from: normals are averaged only across
        // edges flatter than the crease angle, so flat faces and sharp corners stay crisp and
        // gently curved or noisy surfaces come out smooth. Only meshes too large for
        // per-corner normals fall back to plain vertex normals.
        let lit = matches!(spec.what, What::Sheet | What::View(_) | What::Cut { .. } | What::Groups { .. });
        let smooth = if spec.shading == Shading::Smooth && lit && m.tris.len() <= 2_000_000 { Some(raster::smooth_normals(&verts, &m.tris, if it.scan { cos_crease.min(SCAN_CREASE_COS) } else { cos_crease })) } else { None };
        let vnormals = if spec.shading == Shading::Smooth && it.scan && lit && smooth.is_none() { Some(raster::vertex_normals(&verts, &m.tris)) } else { None };
        out.push(Prep { field: it.field, name: it.name.clone(), verts, tris: &m.tris, color, opacity: it.opacity.clamp(0.0, 1.0), scan: it.scan, lo, hi, smooth, vnormals });
    }
    Ok(out)
}

pub(crate) fn render(scene: &Scene, spec: &RenderSpec) -> Result<Rendered, RenderError> {
    if !(64..=16384).contains(&spec.width) || !(64..=16384).contains(&spec.height) {
        return Err(RenderError::BadSpec(format!("image size {}x{} is out of range (64 to 16384 pixels a side)", spec.width, spec.height)));
    }
    let preps = prepare(scene, spec)?;
    let mut blo = [f64::INFINITY; 3];
    let mut bhi = [f64::NEG_INFINITY; 3];
    for p in &preps {
        for k in 0..3 {
            blo[k] = blo[k].min(p.lo[k]);
            bhi[k] = bhi[k].max(p.hi[k]);
        }
    }
    if !(0..3).all(|k| blo[k].is_finite() && bhi[k].is_finite()) {
        return Err(RenderError::Empty);
    }
    let (rlo, rhi) = match spec.frame {
        Frame::Fit => (blo, bhi),
        Frame::Box { lo, hi } => ([0, 1, 2].map(|k| lo[k].min(hi[k])), [0, 1, 2].map(|k| lo[k].max(hi[k]))),
        Frame::Center { center, size } => (center.map(|c| c - size.abs() / 2.0), center.map(|c| c + size.abs() / 2.0)),
    };
    if !(0..3).all(|k| rlo[k].is_finite() && rhi[k].is_finite()) {
        return Err(RenderError::BadSpec("the frame box is not finite".into()));
    }
    let ts = if spec.width >= 900 && spec.height >= 600 { 2 } else { 1 };
    let cx = Ctx { preps: &preps, spec, markers: &scene.markers, blo, bhi, rlo, rhi, ts, fit: spec.frame == Frame::Fit };
    let mut img = Image::new(spec.width, spec.height, WHITE);
    let mut panels = Vec::new();
    let mut diff = None;
    let full = Rect::new(0, 0, spec.width as i32, spec.height as i32);
    let all: Vec<usize> = (0..preps.len()).collect();
    let items = Paint::Items;
    let gap = 3 * ts;

    match &spec.what {
        What::Sheet => {
            let top = header(&mut img, &cx, &scene.title, true, &[]);
            let area = Rect::new(0, top, full.w, full.h - top);
            four_views(&mut img, &cx, area, gap, &Content::Model { clip: None, paint: &items, which: &all }, &mut panels);
        }
        What::Groups { groups, view, cut } => {
            if groups.is_empty() || groups.iter().any(|g| g.items.iter().any(|i| *i >= preps.len())) {
                return Err(RenderError::BadSpec("groups need at least one group, and every item index must exist".into()));
            }
            if cut.map_or(false, |(_, v)| !v.is_finite()) {
                return Err(RenderError::BadSpec("a cut needs a finite value".into()));
            }
            let lines: Vec<String> = cut.iter().map(|(axis, v)| format!("cut plane {} = {} mm", axis.letter(), fmt_mm(*v))).collect();
            let top = header(&mut img, &cx, &scene.title, true, &lines);
            let area = Rect::new(0, top, full.w, full.h - top);
            // A cut without a view, or seen along its own axis, is a section drawing.
            let along = |v: &View, a: Axis| Camera::basis(v.angles().0, v.angles().1).2[a.index()].abs() > 1.0 - 1e-9;
            let drawing = cut.filter(|(a, _)| view.as_ref().map_or(true, |v| along(v, *a)));
            let v3d = match (drawing, view) {
                (Some((a, _)), _) => [View::Right, View::Front, View::Top][a.index()],
                (None, Some(v)) => *v,
                (None, None) => View::Iso,
            };
            let (ex, ey) = {
                let (r, u, _) = Camera::basis(v3d.angles().0, v3d.angles().1);
                extents(&cx, r, u)
            };
            let rects = best_grid(area, groups.len(), gap, (ex.max(1e-9) / ey.max(1e-9)).clamp(0.2, 5.0), 40 * ts);
            // The frame is all groups together, so its dimensions belong to no single panel.
            let cx = Ctx { ts: if rects[0].w < 340 { 1 } else { cx.ts }, fit: false, ..cx };
            // One scale for every group, so the panels compare directly.
            let shared = rects.iter().map(|r| panel_scale(&cx, *r, v3d.angles())).fold(f64::INFINITY, f64::min);
            for (g, r) in groups.iter().zip(&rects) {
                let mut p = match (drawing, cut) {
                    (Some((a, v)), _) => {
                        let title = format!("{}: SECTION {} = {} mm", g.title, a.letter(), fmt_mm(v));
                        draw_panel(&mut img, &cx, *r, &title, v3d.angles(), &Content::Section { axis: a.index(), value: v, which: Some(&g.items) }, Some(shared), PanelKind::Section { axis: a, value: v })
                    }
                    (None, Some((a, v))) => {
                        let removed = if Camera::basis(v3d.angles().0, v3d.angles().1).2[a.index()] < -1e-6 { '<' } else { '>' };
                        let title = format!("{}: {} cut {l} = {} ({l} {removed} {} removed)", g.title, v3d.title(), fmt_mm(*v), fmt_mm(*v), l = a.letter());
                        draw_panel(&mut img, &cx, *r, &title, v3d.angles(), &Content::Model { clip: Some((a.index(), *v)), paint: &items, which: &g.items }, Some(shared), PanelKind::Clipped { axis: *a, value: *v })
                    }
                    (None, None) => draw_panel(&mut img, &cx, *r, &format!("{}: {}", g.title, v3d.title()), v3d.angles(), &Content::Model { clip: None, paint: &items, which: &g.items }, Some(shared), PanelKind::View),
                };
                p.group = Some(g.title.clone());
                panels.push(p);
            }
        }
        What::View(v) => {
            let top = header(&mut img, &cx, &scene.title, true, &[]);
            let area = Rect::new(0, top, full.w, full.h - top);
            panels.push(draw_panel(&mut img, &cx, area, &v.title(), v.angles(), &Content::Model { clip: None, paint: &items, which: &all }, None, PanelKind::View));
        }
        What::Cut { axis, values, view, style } => {
            if values.is_empty() || values.iter().any(|v| !v.is_finite()) {
                return Err(RenderError::BadSpec("a cut needs at least one finite value".into()));
            }
            let a = axis.index();
            let l = axis.letter();
            let line = if values.len() == 1 {
                format!("cut plane {l} = {} mm", fmt_mm(values[0]))
            } else {
                format!("{} sections, {l} = {} to {} mm", values.len(), fmt_mm(values[0]), fmt_mm(values[values.len() - 1]))
            };
            let top = header(&mut img, &cx, &scene.title, true, &[line]);
            let area = Rect::new(0, top, full.w, full.h - top);
            let natural = [View::Right, View::Front, View::Top][a];
            // (clipped?, value) per panel.
            let mut jobs: Vec<(bool, f64)> = Vec::new();
            for v in values {
                match (style, values.len(), view) {
                    (CutStyle::Auto, 1, None) => {
                        jobs.push((true, *v));
                        jobs.push((false, *v));
                    }
                    (CutStyle::Auto, 1, Some(_)) | (CutStyle::Clipped, _, _) => jobs.push((true, *v)),
                    _ => jobs.push((false, *v)),
                }
            }
            let view3d = view.unwrap_or(View::Iso);
            let (ex, ey) = {
                let (r, u, _) = Camera::basis(natural.angles().0, natural.angles().1);
                extents(&cx, r, u)
            };
            let rects = best_grid(area, jobs.len(), gap, (ex.max(1e-9) / ey.max(1e-9)).clamp(0.2, 5.0), 40 * ts);
            // One scale for every section drawing so they compare directly.
            let small = Ctx { ts: if rects[0].w < 340 { 1 } else { cx.ts }, ..cx };
            let mut scale2d: Option<f64> = None;
            for ((clipped, _), r) in jobs.iter().zip(&rects) {
                if !clipped {
                    let s = panel_scale(&small, *r, natural.angles());
                    scale2d = Some(scale2d.map_or(s, |x: f64| x.min(s)));
                }
            }
            // Small cells get the small font so the plot keeps most of the cell.
            let cx = Ctx { ts: if rects[0].w < 340 { 1 } else { cx.ts }, ..cx };
            for ((clipped, v), r) in jobs.iter().zip(&rects) {
                let kind = PanelKind::Section { axis: *axis, value: *v };
                if *clipped {
                    let (_, _, back) = Camera::basis(view3d.angles().0, view3d.angles().1);
                    let removed = if back[a] < -1e-6 { '<' } else { '>' };
                    let title = format!("{} cut {l} = {} ({l} {removed} {} removed)", view3d.title(), fmt_mm(*v), fmt_mm(*v));
                    let kind = PanelKind::Clipped { axis: *axis, value: *v };
                    panels.push(draw_panel(&mut img, &cx, *r, &title, view3d.angles(), &Content::Model { clip: Some((a, *v)), paint: &items, which: &all }, None, kind));
                } else {
                    let title = format!("SECTION {l} = {} mm", fmt_mm(*v));
                    panels.push(draw_panel(&mut img, &cx, *r, &title, natural.angles(), &Content::Section { axis: a, value: *v, which: None }, scale2d, kind));
                }
            }
        }
        What::HeightMap => {
            let line = format!("height map: Z from {} to {} mm, seen from above", fmt_mm(blo[2]), fmt_mm(bhi[2]));
            let top = header(&mut img, &cx, &scene.title, false, &[line]);
            let barw = bar_width(ts);
            let area = Rect::new(0, top, full.w - barw, full.h - top);
            let step = nice_step((bhi[2] - blo[2]) / 12.0);
            let paint = Paint::Height { lo: blo[2], hi: bhi[2], contour: step };
            panels.push(draw_panel(&mut img, &cx, area, "HEIGHT MAP, TOP (from +Z)", View::Top.angles(), &Content::Model { clip: None, paint: &paint, which: &all }, None, PanelKind::View));
            color_bar(&mut img, &cx, Rect::new(full.w - barw, top, barw, full.h - top), blo[2], bhi[2], "Z mm", &|t| color::sequential(t), Some(step));
        }
        What::DiffMap { a, b, range, view } => {
            if *a >= preps.len() || *b >= preps.len() || a == b {
                return Err(RenderError::BadSpec(format!("difference map needs two different items; got {a} and {b} of {}", preps.len())));
            }
            let (pa, pb) = (&preps[*a], &preps[*b]);
            if pa.tris.is_empty() || pb.tris.is_empty() {
                return Err(RenderError::BadItem { name: if pa.tris.is_empty() { pa.name.clone() } else { pb.name.clone() }, reason: "it has no triangles to compare".into() });
            }
            if let Some(r) = range {
                if !(*r > 0.0) || !r.is_finite() {
                    return Err(RenderError::BadSpec("the difference range must be a positive number of mm".into()));
                }
            }
            let index = SurfaceIndex::build(&pb.verts, pb.tris);
            let mut st = diff_stats(pa, &index);
            let r = range.unwrap_or_else(|| nice_step((st.p05.abs().max(st.p95.abs()) * 1.25).max(0.01)));
            st.range = r;
            let lines = [
                format!("deviation of '{}' from '{}', mm: red (+) = '{}' is outside, blue (-) = inside", pa.name, pb.name, pa.name),
                format!(
                    "min {}  p5 {}  median {}  p95 {}  max {}  rms {}  (colour scale ±{} mm)",
                    fmt_dec(st.min, 3),
                    fmt_dec(st.p05, 3),
                    fmt_dec(st.p50, 3),
                    fmt_dec(st.p95, 3),
                    fmt_dec(st.max, 3),
                    fmt_dec(st.rms, 3),
                    fmt_mm(r)
                ),
            ];
            let top = header(&mut img, &cx, &scene.title, false, &lines);
            let barw = bar_width(ts);
            let area = Rect::new(0, top, full.w - barw, full.h - top);
            let paint = Paint::Deviation { index: &index, range: r };
            let which = [*a];
            let content = Content::Model { clip: None, paint: &paint, which: &which };
            match view {
                None => four_views(&mut img, &cx, area, gap, &content, &mut panels),
                Some(v) => panels.push(draw_panel(&mut img, &cx, area, &v.title(), v.angles(), &content, None, PanelKind::View)),
            }
            color_bar(&mut img, &cx, Rect::new(full.w - barw, top, barw, full.h - top), -r, r, "dev mm", &|t| color::diverging(t * 2.0 - 1.0), None);
            diff = Some(st);
        }
    }
    Ok(Rendered { image: img, panels, bounds: (blo, bhi), diff })
}

fn four_views(img: &mut Image, cx: &Ctx, area: Rect, gap: i32, content: &Content, panels: &mut Vec<Panel>) {
    // Third-angle layout: top above front, right beside front, so features
    // line up between panels.
    // Split the sheet in proportion to what each row and column has to show.
    let e = sub(cx.rhi, cx.rlo);
    let share = |a: f64, b: f64| if a + b > 0.0 { (a / (a + b)).clamp(0.42, 0.58) } else { 0.5 };
    let (fw, fh) = if cx.spec.projection == Projection::Orthographic { (share(e[0], e[1]), share(e[1], e[2])) } else { (0.5, 0.5) };
    let (w, h) = (area.w - 3 * gap, area.h - 3 * gap);
    let (w0, h0) = ((w as f64 * fw) as i32, (h as f64 * fh) as i32);
    let (x0, y0) = (area.x + gap, area.y + gap);
    let r = [Rect::new(x0, y0, w0, h0), Rect::new(x0 + w0 + gap, y0, w - w0, h0), Rect::new(x0, y0 + h0 + gap, w0, h - h0), Rect::new(x0 + w0 + gap, y0 + h0 + gap, w - w0, h - h0)];
    let views = [(View::Top, r[0]), (View::Iso, r[1]), (View::Front, r[2]), (View::Right, r[3])];
    let shared = [View::Top, View::Front, View::Right].iter().zip([r[0], r[2], r[3]]).map(|(v, r)| panel_scale(cx, r, v.angles())).fold(f64::INFINITY, f64::min);
    for (v, rect) in views {
        let s = if v == View::Iso || cx.spec.projection != Projection::Orthographic { None } else { Some(shared) };
        panels.push(draw_panel(img, cx, rect, &v.title(), v.angles(), content, s, PanelKind::View));
    }
}

fn grid(area: Rect, cols: i32, rows: i32, gap: i32) -> Vec<Rect> {
    let cw = (area.w - gap * (cols + 1)) / cols;
    let ch = (area.h - gap * (rows + 1)) / rows;
    let mut out = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            out.push(Rect::new(area.x + gap + c * (cw + gap), area.y + gap + r * (ch + gap), cw, ch));
        }
    }
    out
}

/// Grid of `n` cells that gives content of aspect `aspect` (w/h) the largest scale.
fn best_grid(area: Rect, n: usize, gap: i32, aspect: f64, chrome: i32) -> Vec<Rect> {
    let mut best = (0.0, 1);
    for cols in 1..=n.max(1) as i32 {
        let rows = (n as i32 + cols - 1) / cols;
        let cw = ((area.w - gap * (cols + 1)) / cols - chrome) as f64;
        let ch = ((area.h - gap * (rows + 1)) / rows - chrome) as f64;
        let s = (cw / aspect).min(ch);
        if s > best.0 {
            best = (s, cols);
        }
    }
    let cols = best.1;
    let rows = (n as i32 + cols - 1) / cols;
    let mut g = grid(area, cols, rows, gap);
    g.truncate(n);
    g
}

/// Header: title, bounds, legend and free lines. Returns its height.
fn header(img: &mut Image, cx: &Ctx, title: &str, legend: bool, lines: &[String]) -> i32 {
    if !cx.spec.annotate {
        return 0;
    }
    let ts = cx.ts;
    let big = ts + 1;
    let w = img.width as i32;
    let pad = 4 * ts;
    let mut y = pad;
    let size = [0, 1, 2].map(|k| fmt_mm(cx.bhi[k] - cx.blo[k]));
    let bounds = format!("{} x {} x {} mm", size[0], size[1], size[2]);
    let bw = font::text_width(&bounds, big);
    img.text(w - pad - bw, y, &bounds, big, INK);
    let room = ((w - 3 * pad - bw) / (font::ADVANCE * big)).max(0) as usize;
    let shown: String = if title.chars().count() > room { title.chars().take(room.saturating_sub(2)).chain("..".chars()).collect() } else { title.into() };
    img.text(pad, y, &shown, big, INK);
    y += 9 * big + ts;
    let lh = 9 * ts + 2 * ts;
    let origin = format!("X {} to {}   Y {} to {}   Z {} to {}", fmt_mm(cx.blo[0]), fmt_mm(cx.bhi[0]), fmt_mm(cx.blo[1]), fmt_mm(cx.bhi[1]), fmt_mm(cx.blo[2]), fmt_mm(cx.bhi[2]));
    let ow = font::text_width(&origin, ts);
    img.text(w - pad - ow, y, &origin, ts, DIM);
    let mut first_row_limit = w - 2 * pad - ow;
    if let Some(field) = cx.preps.iter().find_map(|p| p.field) {
        y += lh;
        let width = (w / 5).min(110 * ts);
        for i in 0..width {
            img.fill_rect(Rect::new(pad + i, y, 1, 7 * ts), color::field(i as f64 / width as f64));
        }
        let mut x = width + 2 * pad;
        for word in field.legend.split_whitespace() {
            if x + font::text_width(word, ts) > w - pad {
                y += lh;
                x = pad;
            }
            img.text(x, y, word, ts, INK);
            x += font::text_width(word, ts) + font::ADVANCE * ts;
        }
        y += lh;
    } else if legend {
        let sw = 7 * ts;
        let mut x = pad;
        let mut rows = 0;
        // one entry per name and colour: the same part in several groups is listed once
        let mut seen: Vec<(&str, Rgb)> = Vec::new();
        for (i, p) in cx.preps.iter().enumerate() {
            if seen.contains(&(p.name.as_str(), p.color)) {
                continue;
            }
            seen.push((p.name.as_str(), p.color));
            let label = if p.scan { format!("{} (scan)", p.name) } else { p.name.clone() };
            let label: String = if label.chars().count() > 40 { label.chars().take(38).chain("..".chars()).collect() } else { label };
            let wd = sw + 2 * ts + font::text_width(&label, ts) + 8 * ts;
            if x + wd > first_row_limit && x > pad {
                rows += 1;
                x = pad;
                y += lh;
                first_row_limit = w - pad;
                if rows == 3 && i + 1 < cx.preps.len() {
                    img.text(x, y, &format!("... and {} more parts", cx.preps.len() - i), ts, DIM);
                    break;
                }
            }
            img.fill_rect(Rect::new(x, y, sw, sw), p.color);
            img.frame_rect(Rect::new(x, y, sw, sw), INK);
            img.text(x + sw + 2 * ts, y, &label, ts, INK);
            x += wd;
        }
        y += lh;
    } else if lines.is_empty() {
        y += lh;
    }
    for (i, l) in lines.iter().enumerate() {
        // The first free line shares its row with the extents when there is no legend.
        if i == 0 && !legend {
            img.text(pad, y, l, ts, INK);
            if font::text_width(l, ts) > w - 3 * pad - ow {
                img.fill_rect(Rect::new(w - pad - ow - pad, y, ow + 2 * pad, 9 * ts), WHITE);
                img.text(pad, y, l, ts, INK);
            }
        } else {
            img.text(pad, y, l, ts, INK);
        }
        y += lh;
    }
    y
}

fn bar_width(ts: i32) -> i32 {
    14 * ts + 8 * font::ADVANCE * ts + 8 * ts
}

/// Vertical colour bar with labelled ticks. `map` takes 0..=1 (bottom to top).
#[allow(clippy::too_many_arguments)]
fn color_bar(img: &mut Image, cx: &Ctx, r: Rect, lo: f64, hi: f64, title: &str, map: &dyn Fn(f64) -> Rgb, step: Option<f64>) {
    let signed = step.is_none();
    let ts = cx.ts;
    let x = r.x + 2 * ts;
    let top = r.y + 9 * ts + 12 * ts;
    let h = r.h - (top - r.y) - 12 * ts;
    let bw = 12 * ts;
    img.text(x, r.y + 5 * ts, title, ts, INK);
    for i in 0..h {
        let t = 1.0 - (i as f64 + 0.5) / h as f64;
        img.fill_rect(Rect::new(x, top + i, bw, 1), map(t));
    }
    img.frame_rect(Rect::new(x - 1, top - 1, bw + 2, h + 2), FRAME);
    if !(hi > lo) {
        img.text(x + bw + 3 * ts, top + h / 2, &fmt_mm(lo), ts, INK);
        return;
    }
    let step = step.filter(|s| (hi - lo) / s <= (h / (12 * ts)) as f64).unwrap_or_else(|| nice_step((hi - lo) / ((h / (22 * ts)).max(2)) as f64));
    let dec = step_decimals(step);
    for v in ticks(lo, hi, step) {
        let y = top + ((1.0 - (v - lo) / (hi - lo)) * h as f64).round() as i32;
        img.fill_rect(Rect::new(x + bw, y.min(top + h - 1), 2 * ts, 1), INK);
        let s = if signed && v > 0.0 { format!("+{}", fmt_dec(v, dec)) } else { fmt_dec(v, dec) };
        img.text(x + bw + 3 * ts, (y - 3 * ts).clamp(top - 3 * ts, top + h - 4 * ts), &s, ts, INK);
    }
}

fn extents(cx: &Ctx, right: V3, up: V3) -> (f64, f64) {
    let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..8 {
        let p = [0, 1, 2].map(|k| if i >> k & 1 == 0 { cx.rlo[k] } else { cx.rhi[k] });
        let (x, y) = (dot(p, right), dot(p, up));
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    (x1 - x0, y1 - y0)
}

fn is_aligned(v: V3) -> Option<(usize, f64)> {
    (0..3).find(|k| v[*k].abs() > 1.0 - 1e-9).map(|k| (k, v[k].signum()))
}

struct Chrome {
    plot: Rect,
    /// (horizontal axis, sign, vertical axis, sign) when the view is axis aligned.
    aligned: Option<(usize, f64, usize, f64)>,
    title_h: i32,
}

fn chrome(cx: &Ctx, rect: Rect, angles: (f64, f64)) -> Chrome {
    let (right, up, _) = Camera::basis(angles.0, angles.1);
    let ortho = cx.spec.projection == Projection::Orthographic;
    let aligned = match (is_aligned(right), is_aligned(up), ortho) {
        (Some((h, hs)), Some((v, vs)), true) => Some((h, hs, v, vs)),
        _ => None,
    };
    if !cx.spec.annotate {
        return Chrome { plot: rect, aligned, title_h: 0 };
    }
    let ts = cx.ts;
    let th = 9 * ts + 6;
    let (ml, mb) = if aligned.is_some() { (5 * font::ADVANCE * ts + 6 * ts, 7 * ts + 5 * ts + 2) } else { (0, 0) };
    let mr = if aligned.is_some() { 4 * ts } else { 0 };
    Chrome { plot: Rect::new(rect.x + ml, rect.y + th, (rect.w - ml - mr).max(8), (rect.h - th - mb).max(8)), aligned, title_h: th }
}

fn fit_scale(cx: &Ctx, plot: Rect, angles: (f64, f64), aligned: bool) -> f64 {
    let (right, up, _) = Camera::basis(angles.0, angles.1);
    let (ex, ey) = extents(cx, right, up);
    let m = if !cx.spec.annotate || cx.spec.projection != Projection::Orthographic {
        1.04
    } else if aligned {
        1.10
    } else {
        1.30
    };
    let s = (plot.w as f64 / (ex * m)).min(plot.h as f64 / (ey * m));
    if s.is_finite() && s > 0.0 {
        s
    } else {
        1.0
    }
}

fn panel_scale(cx: &Ctx, rect: Rect, angles: (f64, f64)) -> f64 {
    let c = chrome(cx, rect, angles);
    fit_scale(cx, c.plot, angles, c.aligned.is_some())
}

#[allow(clippy::too_many_arguments)]
fn draw_panel(img: &mut Image, cx: &Ctx, rect: Rect, title: &str, angles: (f64, f64), content: &Content, scale: Option<f64>, kind: PanelKind) -> Panel {
    let ts = cx.ts;
    let ch = chrome(cx, rect, angles);
    let plot = ch.plot;
    let (right, up, back) = Camera::basis(angles.0, angles.1);
    let center = [0, 1, 2].map(|k| (cx.rlo[k] + cx.rhi[k]) / 2.0);
    let mut scale = scale.unwrap_or_else(|| fit_scale(cx, plot, angles, ch.aligned.is_some()));
    let section = matches!(content, Content::Section { .. });
    let eye_dist = match (cx.spec.projection, section) {
        (Projection::Perspective { fov }, false) => {
            let diag = dot(sub(cx.rhi, cx.rlo), sub(cx.rhi, cx.rlo)).sqrt().max(1e-9);
            let d = (diag / 2.0) / (fov.clamp(5.0, 120.0).to_radians() / 2.0).tan() + diag / 2.0;
            scale *= (d - diag / 2.0) / d;
            Some(d)
        }
        _ => None,
    };
    let cam = Camera { right, up, back, center, scale, cx: plot.x as f64 + plot.w as f64 / 2.0, cy: plot.y as f64 + plot.h as f64 / 2.0, eye_dist };
    let annotate = cx.spec.annotate;
    let mut bar = None;

    // Rulers: one step for both axes, so grid cells are true squares.
    let ruler = ch.aligned.filter(|_| annotate).map(|(ha, hs, va, vs)| {
        let step = nice_step((ts * 46 + 14) as f64 / scale);
        let hx = |px: f64| center[ha] + hs * (px - cam.cx) / scale;
        let vy = |py: f64| center[va] + vs * (cam.cy - py) / scale;
        let (h0, h1) = (hx(plot.x as f64), hx(plot.right() as f64));
        let (v0, v1) = (vy(plot.bottom() as f64), vy(plot.y as f64));
        let hticks: Vec<(f64, f64)> = ticks(h0.min(h1), h0.max(h1), step).into_iter().map(|v| (v, cam.cx + (v - center[ha]) * hs * scale)).collect();
        let vticks: Vec<(f64, f64)> = ticks(v0.min(v1), v0.max(v1), step).into_iter().map(|v| (v, cam.cy - (v - center[va]) * vs * scale)).collect();
        (step, ha, va, hticks, vticks)
    });

    if annotate {
        img.set_clip(Some(rect));
        img.fill_rect(Rect::new(rect.x, rect.y, rect.w, ch.title_h), STRIP);
        let mut tw = img.text(rect.x + 3 * ts, rect.y + 3, title, ts, INK);
        if let Some((step, ..)) = &ruler {
            let s = format!("grid {} mm", fmt_mm(*step));
            if rect.x + 3 * ts + tw + 12 * ts + font::text_width(&s, ts) < rect.right() {
                tw += 6 * ts;
                tw += img.text(rect.x + 3 * ts + tw, rect.y + 3, &s, ts, DIM);
            }
        }
        // Scale bar in the title strip, right aligned.
        if eye_dist.is_none() {
            let mm = nice_step(0.12 * plot.w as f64 / scale);
            let len = (mm * scale).round() as i32;
            let label = format!("{} mm", fmt_mm(mm));
            let lw = font::text_width(&label, ts);
            let x1 = rect.right() - 4 * ts - lw - 3 * ts;
            let x0 = x1 - len;
            if x0 > rect.x + 3 * ts + tw + 6 * ts {
                let y = rect.y + ch.title_h / 2;
                img.fill_rect(Rect::new(x0, y - ts, len, 2 * ts), BLACK);
                img.fill_rect(Rect::new(x0, y - 3 * ts, ts.max(1), 6 * ts), BLACK);
                img.fill_rect(Rect::new(x1 - ts.max(1), y - 3 * ts, ts.max(1), 6 * ts), BLACK);
                img.text(x1 + 3 * ts, rect.y + 3, &label, ts, INK);
                bar = Some((x0, x1, y, mm));
            }
        } else {
            let s = "perspective: no scale";
            let lw = font::text_width(s, ts);
            if rect.right() - lw - 4 * ts > rect.x + 3 * ts + tw + 6 * ts {
                img.text(rect.right() - lw - 4 * ts, rect.y + 3, s, ts, DIM);
            }
        }
    }

    img.set_clip(Some(plot));
    img.fill_rect(plot, WHITE);
    if let Some((_, ha, va, hticks, vticks)) = &ruler {
        let _ = (ha, va);
        for (v, px) in hticks {
            img.fill_rect(Rect::new(px.floor() as i32, plot.y, 1, plot.h), if v.abs() < 1e-9 { GRID0 } else { GRID });
        }
        for (v, py) in vticks {
            img.fill_rect(Rect::new(plot.x, py.floor() as i32, plot.w, 1), if v.abs() < 1e-9 { GRID0 } else { GRID });
        }
    }

    match content {
        Content::Model { clip, paint, which } => {
            let clip = clip.map(|(axis, value)| Clip { axis, value, remove_positive: back[axis] >= -1e-6 });
            draw_model(img, cx, plot, &cam, clip, paint, which);
        }
        Content::Section { axis, value, which } => draw_section(img, cx, plot, &cam, *axis, *value, *which),
    }

    if annotate {
        img.set_clip(Some(rect));
        img.frame_rect(Rect::new(plot.x - 1, plot.y - 1, plot.w + 2, plot.h + 2), FRAME);
        if let Some((step, ha, va, hticks, vticks)) = &ruler {
            let dec = step_decimals(*step);
            let tick = 2 * ts;
            // Axis names sit at the ends of the rulers.
            let hname = format!("{} mm", ['X', 'Y', 'Z'][*ha]);
            let hname_x = plot.right() - font::text_width(&hname, ts);
            let ly = plot.bottom() + tick + 2 * ts;
            img.text(hname_x, ly, &hname, ts, color::AXIS[*ha]);
            let mut last = i32::MIN;
            for (v, px) in hticks {
                let x = px.floor() as i32;
                img.fill_rect(Rect::new(x, plot.bottom(), 1, tick + 1), FRAME);
                let s = fmt_dec(*v, dec);
                let w = font::text_width(&s, ts);
                let lx = x - w / 2;
                if lx > last + 3 * ts && lx >= rect.x && lx + w < hname_x - 4 * ts {
                    img.text(lx, ly, &s, ts, INK);
                    last = lx + w;
                }
            }
            let vname = format!("{}", ['X', 'Y', 'Z'][*va]);
            img.text(rect.x + ts, plot.y + ts, &vname, ts, color::AXIS[*va]);
            for (v, py) in vticks {
                let y = py.floor() as i32;
                img.fill_rect(Rect::new(plot.x - 1 - tick, y, tick + 1, 1), FRAME);
                let s = fmt_dec(*v, dec);
                let w = font::text_width(&s, ts);
                let ty = y - 3 * ts;
                let lx = plot.x - 2 - tick - ts - w;
                let hits_name = ty < plot.y + 9 * ts && lx < rect.x + ts + font::ADVANCE * ts + ts;
                if ty >= plot.y - 2 * ts && ty + 7 * ts <= plot.bottom() + 2 * ts && !hits_name {
                    img.text(lx, ty, &s, ts, INK);
                }
            }
        }
        img.set_clip(Some(plot));
        let mut taken: Vec<Rect> = Vec::new();
        if ch.aligned.is_none() {
            taken.push(triad(img, &cam, plot, ts));
            if cx.fit && eye_dist.is_none() && !section {
                bounding_dims(img, cx, &cam, plot, ts, &mut taken);
            }
        }
        markers(img, cx, &cam, plot, ts, &mut taken, content);
    } else {
        img.set_clip(Some(plot));
        markers(img, cx, &cam, plot, ts, &mut Vec::new(), content);
    }
    img.set_clip(None);
    Panel { title: title.into(), kind, plot, camera: cam, scale_bar: bar, group: None }
}

fn draw_model(img: &mut Image, cx: &Ctx, plot: Rect, cam: &Camera, clip: Option<Clip>, paint: &Paint, which: &[usize]) {
    let (pw, ph) = (plot.w as usize, plot.h as usize);
    let mut ss = cx.spec.supersample.clamp(1, 4) as usize;
    while ss > 1 && pw * ph * ss * ss > 48_000_000 {
        ss -= 1;
    }
    let o = DrawOpts {
        cam: cam.sub_image(plot.x as f64, plot.y as f64, ss as f64),
        w: pw * ss,
        h: ph * ss,
        ss,
        clip,
        paint,
        smooth: cx.spec.shading == Shading::Smooth,
        edges: cx.spec.edges,
        edge_cos: cx.spec.edge_angle.to_radians().cos() as f32,
        depth_cue: cx.spec.depth_cue,
    };
    let opaque: Vec<usize> = which.iter().copied().filter(|k| cx.preps[*k].opacity >= 0.999 && !cx.preps[*k].tris.is_empty()).collect();
    let clear: Vec<usize> = which.iter().copied().filter(|k| cx.preps[*k].opacity < 0.999 && cx.preps[*k].opacity > 0.0 && !cx.preps[*k].tris.is_empty()).collect();
    let put = |rgba: &[[u8; 4]], alpha: f32, img: &mut Image| {
        let small = raster::downsample(rgba, pw * ss, ph * ss, ss);
        for y in 0..ph {
            for x in 0..pw {
                let p = small[y * pw + x];
                if p[3] != 0 {
                    img.blend(plot.x + x as i32, plot.y + y as i32, [p[0], p[1], p[2]], p[3] as f32 / 255.0 * alpha);
                }
            }
        }
    };
    let base = raster::render_layer(cx.preps, &opaque, &o, None);
    put(&base.rgba, 1.0, img);
    for k in clear {
        let layer = raster::render_layer(cx.preps, &[k], &o, Some(&base.frags));
        put(&layer.rgba, cx.preps[k].opacity, img);
    }
}

fn draw_section(img: &mut Image, cx: &Ctx, plot: Rect, cam: &Camera, axis: usize, value: f64, which: Option<&[usize]>) {
    let ts = cx.ts;
    let (w, h) = (plot.w as usize, plot.h as usize);
    let nudge_up = value < (cx.blo[axis] + cx.bhi[axis]) / 2.0;
    let mut any = false;
    let mut outside = false;
    // Solids first, scans on top as lines.
    let wanted = |k: &usize| which.map_or(true, |w| w.contains(k));
    let order = (0..cx.preps.len()).filter(|k| !cx.preps[*k].scan).chain((0..cx.preps.len()).filter(|k| cx.preps[*k].scan)).filter(wanted);
    for k in order {
        let p = &cx.preps[k];
        if p.tris.is_empty() || p.opacity <= 0.0 {
            continue;
        }
        let segs = section::section_segments(&p.verts, p.tris, axis, value, nudge_up);
        if segs.is_empty() {
            continue;
        }
        let px: Vec<[f64; 4]> = segs
            .iter()
            .map(|s| {
                let (a, b) = (cam.view_coords(s[0]), cam.view_coords(s[1]));
                [cam.cx + a[0] * cam.scale, cam.cy - a[1] * cam.scale, cam.cx + b[0] * cam.scale, cam.cy - b[1] * cam.scale]
            })
            .collect();
        // Seen only if some segment's box reaches into the plot.
        let (x0, y0, x1, y1) = (plot.x as f64, plot.y as f64, plot.right() as f64, plot.bottom() as f64);
        any |= px.iter().any(|s| s[0].max(s[2]) >= x0 && s[0].min(s[2]) <= x1 && s[1].max(s[3]) >= y0 && s[1].min(s[3]) <= y1);
        outside = true;
        let closed = !p.scan && segs.len() <= 2_000_000 && section::chain(&segs).iter().all(|c| c.closed);
        if closed {
            let local: Vec<[f64; 4]> = px.iter().map(|s| [s[0] - plot.x as f64, s[1] - plot.y as f64, s[2] - plot.x as f64, s[3] - plot.y as f64]).collect();
            let mut cov = vec![0f32; w * h];
            section::fill_coverage(&local, w, h, &mut cov);
            let fill = mix(p.color, WHITE, 0.4);
            for y in 0..h {
                for x in 0..w {
                    let c = cov[y * w + x];
                    if c > 0.0 {
                        img.blend(plot.x + x as i32, plot.y + y as i32, fill, c * 0.85 * p.opacity.max(0.3));
                    }
                }
            }
        }
        let (line, width) = if p.scan {
            (if p.color == color::SCAN { color::SCAN_LINE } else { p.color }, 0.9 * ts as f64)
        } else {
            (mix(p.color, BLACK, 0.5), 0.8 * ts as f64)
        };
        for s in &px {
            img.line(s[0], s[1], s[2], s[3], width, line);
        }
    }
    if !any {
        let l = ["x", "y", "z"][axis];
        let s = if outside { format!("the plane {l} = {} mm cuts nothing inside this frame", fmt_mm(value)) } else { format!("the plane {l} = {} mm cuts nothing", fmt_mm(value)) };
        img.label(plot.x + (plot.w - font::text_width(&s, ts)) / 2 - 3 * ts, plot.y + plot.h / 2 - 4 * ts - 3 * ts, &s, ts, DIM, WHITE, 3 * ts);
    }
}

/// Axis triad in the lower-left corner; returns the area it covers.
fn triad(img: &mut Image, cam: &Camera, plot: Rect, ts: i32) -> Rect {
    let r = (15 * ts) as f64;
    let (ox, oy) = (plot.x as f64 + r + (10 * ts) as f64, plot.bottom() as f64 - r - (10 * ts) as f64);
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| cam.back[*a].total_cmp(&cam.back[*b]));
    for i in order {
        let d = [cam.right[i], -cam.up[i]];
        let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let c = color::AXIS[i];
        let name = ["X", "Y", "Z"][i];
        if l > 0.2 {
            let (tx, ty) = (ox + d[0] * r, oy + d[1] * r);
            img.line(ox, oy, tx, ty, 1.6 * ts as f64, c);
            let (lx, ly) = (ox + d[0] / l * (l * r + 6.0 * ts as f64), oy + d[1] / l * (l * r + 6.0 * ts as f64));
            img.text(lx.round() as i32 - 5 * ts / 2, ly.round() as i32 - 7 * ts / 2, name, ts, c);
        } else {
            img.ring(ox, oy, 2.0 * ts as f64, 3.2 * ts as f64, c);
            if cam.back[i] > 0.0 {
                img.disc(ox, oy, 1.0 * ts as f64, c);
            }
            img.text(ox as i32 - 9 * ts, oy as i32 + 3 * ts, name, ts, c);
        }
    }
    let e = (r + (9 * ts) as f64) as i32;
    Rect::new(ox as i32 - e, oy as i32 - e, 2 * e, 2 * e)
}

/// Overall X, Y and Z sizes drawn along three outer edges of the bounding box.
fn bounding_dims(img: &mut Image, cx: &Ctx, cam: &Camera, plot: Rect, ts: i32, taken: &mut Vec<Rect>) {
    let centre = [0, 1, 2].map(|k| (cx.blo[k] + cx.bhi[k]) / 2.0);
    let Some(c2) = cam.world_to_px(centre) else { return };
    for i in 0..3 {
        let ext = cx.bhi[i] - cx.blo[i];
        if !(ext > 0.0) {
            continue;
        }
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let mut best: Option<([f64; 2], [f64; 2], f64)> = None;
        for m in 0..4 {
            let mut a = [0.0; 3];
            a[j] = if m & 1 == 0 { cx.blo[j] } else { cx.bhi[j] };
            a[k] = if m & 2 == 0 { cx.blo[k] } else { cx.bhi[k] };
            let mut b = a;
            a[i] = cx.blo[i];
            b[i] = cx.bhi[i];
            if let (Some(pa), Some(pb)) = (cam.world_to_px(a), cam.world_to_px(b)) {
                // Z along the leftmost edge, X and Y along the lowest.
                let score = if i == 2 { -(pa[0] + pb[0]) } else { pa[1] + pb[1] };
                if best.map_or(true, |x| score > x.2 + 1e-6) {
                    best = Some((pa, pb, score));
                }
            }
        }
        let Some((pa, pb, _)) = best else { continue };
        let d = [pb[0] - pa[0], pb[1] - pa[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < (20 * ts) as f64 {
            continue;
        }
        let mut n = [-d[1] / len, d[0] / len];
        let mid = [(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0];
        if (mid[0] - c2[0]) * n[0] + (mid[1] - c2[1]) * n[1] < 0.0 {
            n = [-n[0], -n[1]];
        }
        let off = (7 * ts) as f64;
        let col = color::AXIS[i];
        let (qa, qb) = ([pa[0] + n[0] * off, pa[1] + n[1] * off], [pb[0] + n[0] * off, pb[1] + n[1] * off]);
        let lw = 0.8 * ts as f64;
        for (p, q) in [(pa, qa), (pb, qb)] {
            img.line(p[0] + n[0] * 2.0, p[1] + n[1] * 2.0, q[0] + n[0] * 3.0 * ts as f64, q[1] + n[1] * 3.0 * ts as f64, lw, col);
        }
        img.line(qa[0], qa[1], qb[0], qb[1], lw * 1.3, col);
        let s = format!("{} {}", ["X", "Y", "Z"][i], fmt_mm(ext));
        let (tw, th) = (font::text_width(&s, ts) as f64, (7 * ts) as f64);
        let dist = off + (5 * ts) as f64 + 0.5 * (tw * n[0].abs() + th * n[1].abs());
        let (lx, ly) = (mid[0] + n[0] * dist - tw / 2.0, mid[1] + n[1] * dist - th / 2.0);
        let (bw, bh) = (tw as i32 + 2 * ts, 10 * ts);
        let bx = (lx.round() as i32 - ts).clamp(plot.x, (plot.right() - bw).max(plot.x));
        let by = (ly.round() as i32 - ts).clamp(plot.y, (plot.bottom() - bh).max(plot.y));
        let r = img.label(bx, by, &s, ts, col, WHITE, ts);
        taken.push(r);
    }
}

fn markers(img: &mut Image, cx: &Ctx, cam: &Camera, plot: Rect, ts: i32, taken: &mut Vec<Rect>, content: &Content) {
    let lw = 1.2 * ts as f64;
    // A section drawing shows only the markers its plane passes (within 1 mm).
    let shown: Vec<&Marker> = cx
        .markers
        .iter()
        .filter(|m| match content {
            Content::Section { axis, value, .. } => {
                let (lo, hi) = m.bounds();
                *value >= lo[*axis] - 1.0 && *value <= hi[*axis] + 1.0
            }
            _ => true,
        })
        .collect();
    // Labels keep clear of every marker's own shape.
    for m in &shown {
        let (lo, hi) = m.bounds();
        let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for i in 0..8 {
            if let Some(p) = cam.world_to_px([0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] })) {
                x0 = x0.min(p[0]);
                y0 = y0.min(p[1]);
                x1 = x1.max(p[0]);
                y1 = y1.max(p[1]);
            }
        }
        if x0.is_finite() && (x1 - x0) < plot.w as f64 * 0.6 && (y1 - y0) < plot.h as f64 * 0.6 {
            let g = (4 * ts) as f64;
            taken.push(Rect::new((x0 - g) as i32, (y0 - g) as i32, (x1 - x0 + 2.0 * g) as i32, (y1 - y0 + 2.0 * g) as i32));
        }
    }
    for m in &shown {
        let col = m.color.unwrap_or(color::MARKER);
        let anchor = match &m.shape {
            MarkerShape::Point(p) => cam.world_to_px(*p),
            MarkerShape::Support(p) => {
                let Some([x, y]) = cam.world_to_px(*p) else { continue };
                let d = ts as f64;
                img.line(x - 8.*d, y, x + 8.*d, y, lw, col);
                for i in -2..=2 {
                    let u = x + 4.*d*i as f64;
                    img.line(u, y, u - 3.*d, y + 5.*d, lw, col);
                }
                Some([x,y])
            }
            MarkerShape::Force { at, direction } => {
                let Some([x,y]) = cam.world_to_px(*at) else { continue };
                let (a,b) = (raster::dot(*direction, cam.right), -raster::dot(*direction, cam.up));
                let len = a.hypot(b);
                if len > 1e-9 {
                    let (u,v) = (a * ts as f64 / len, b * ts as f64 / len);
                    for (along, across) in [(22., 0.), (6., 3.), (6., -3.)] {
                        img.line(x, y, x - along*u + across*v, y - along*v - across*u, lw, col);
                    }
                } else {
                    img.ring(x, y, 2.*lw, 3.*lw, col);
                    img.disc(x, y, lw, col);
                }
                Some([x,y])
            }
            MarkerShape::Segment(a, b) => {
                if let (Some(pa), Some(pb)) = (cam.world_to_px(*a), cam.world_to_px(*b)) {
                    img.line(pa[0], pa[1], pb[0], pb[1], lw * 1.5 + 2.0, WHITE);
                    img.line(pa[0], pa[1], pb[0], pb[1], lw * 1.5, col);
                    for p in [pa, pb] {
                        img.disc(p[0], p[1], 2.5 * ts as f64, col);
                    }
                    Some([(pa[0] + pb[0]) / 2.0, (pa[1] + pb[1]) / 2.0])
                } else {
                    None
                }
            }
            MarkerShape::Box { lo, hi } => {
                let corner = |i: usize| cam.world_to_px([0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] }));
                let mut top: Option<[f64; 2]> = None;
                for i in 0..8 {
                    for k in 0..3 {
                        if i >> k & 1 == 0 {
                            if let (Some(a), Some(b)) = (corner(i), corner(i | 1 << k)) {
                                img.line(a[0], a[1], b[0], b[1], lw, col);
                            }
                        }
                    }
                    if let Some(c) = corner(i) {
                        if top.map_or(true, |t| c[1] < t[1] - 1e-9 || ((c[1] - t[1]).abs() <= 1e-9 && c[0] > t[0])) {
                            top = Some(c);
                        }
                    }
                }
                top
            }
        };
        let Some(a) = anchor else { continue };
        if matches!(m.shape, MarkerShape::Point(_)) {
            img.ring(a[0], a[1], 0.0, 5.5 * ts as f64 / 2.0 + 2.0, WHITE);
            img.ring(a[0], a[1], 3.0 * ts as f64 / 2.0 + 1.0, 5.5 * ts as f64 / 2.0 + 1.0, col);
            img.disc(a[0], a[1], 0.9 * ts as f64, col);
        }
        if m.label.is_empty() {
            continue;
        }
        let label: String = if m.label.chars().count() > 48 { m.label.chars().take(46).chain("..".chars()).collect() } else { m.label.clone() };
        let pad = 2 * ts;
        let (bw, bh) = (font::text_width(&label, ts) + 2 * pad, 9 * ts + 2 * pad - ts);
        // Try places around the anchor, nearest first.
        let mut place = None;
        'search: for ring in 1..=6 {
            let d = 14 * ts * ring;
            for (sx, sy) in [(1, -1), (1, 1), (-1, -1), (-1, 1), (0, -1), (0, 1)] {
                let x = a[0] as i32 + if sx > 0 { d } else if sx < 0 { -d - bw } else { -bw / 2 };
                let y = a[1] as i32 + if sy > 0 { d } else { -d - bh };
                let r = Rect::new(x, y, bw, bh);
                if plot.contains(&r) && !taken.iter().any(|t| t.overlaps(&r)) {
                    place = Some(r);
                    break 'search;
                }
            }
        }
        let r = place.unwrap_or_else(|| Rect::new((a[0] as i32 + 10 * ts).clamp(plot.x, (plot.right() - bw).max(plot.x)), (a[1] as i32 - 10 * ts - bh).clamp(plot.y, (plot.bottom() - bh).max(plot.y)), bw, bh));
        let tx = (a[0]).clamp(r.x as f64, r.right() as f64);
        let ty = (a[1]).clamp(r.y as f64, r.bottom() as f64);
        img.line(a[0], a[1], tx, ty, lw, col);
        img.fill_rect(r, WHITE);
        img.frame_rect(r, col);
        img.text(r.x + pad, r.y + pad, &label, ts, INK);
        taken.push(r);
    }
}

fn diff_stats(a: &Prep, index: &SurfaceIndex) -> DiffStats {
    let n = a.tris.len();
    let stride = n.div_ceil(400_000).max(1);
    let count = n.div_ceil(stride);
    const CH: usize = 4096;
    let parts = par::par_map(count.div_ceil(CH), |j| {
        let mut out = Vec::with_capacity(CH);
        for s in j * CH..((j + 1) * CH).min(count) {
            let t = a.tris[s * stride];
            let (p, q, r) = (a.verts[t[0] as usize], a.verts[t[1] as usize], a.verts[t[2] as usize]);
            let nrm = cross(sub(q, p), sub(r, p));
            let area = dot(nrm, nrm).sqrt() / 2.0;
            let c = [0, 1, 2].map(|k| (p[k] + q[k] + r[k]) / 3.0);
            if let (true, Some(h)) = (area > 0.0 && area.is_finite(), index.nearest(c)) {
                out.push((h.signed, area));
            }
        }
        out
    });
    let mut v: Vec<(f64, f64)> = parts.concat();
    v.sort_by(|x, y| x.0.total_cmp(&y.0));
    let total: f64 = v.iter().map(|x| x.1).sum();
    if v.is_empty() || !(total > 0.0) {
        return DiffStats { samples: 0, min: 0.0, max: 0.0, mean: 0.0, rms: 0.0, p05: 0.0, p50: 0.0, p95: 0.0, range: 0.0 };
    }
    let pct = |q: f64| {
        let mut acc = 0.0;
        for (d, w) in &v {
            acc += w;
            if acc >= q * total {
                return *d;
            }
        }
        v[v.len() - 1].0
    };
    DiffStats {
        samples: v.len(),
        min: v[0].0,
        max: v[v.len() - 1].0,
        mean: v.iter().map(|x| x.0 * x.1).sum::<f64>() / total,
        rms: (v.iter().map(|x| x.0 * x.0 * x.1).sum::<f64>() / total).sqrt(),
        p05: pct(0.05),
        p50: pct(0.5),
        p95: pct(0.95),
        range: 0.0,
    }
}

