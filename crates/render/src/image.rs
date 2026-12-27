//! RGBA canvas with the few drawing primitives the sheets need.

use crate::font;

pub type Rgb = [u8; 3];

pub const WHITE: Rgb = [255, 255, 255];
pub const BLACK: Rgb = [0, 0, 0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }
    pub fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    pub fn contains(&self, o: &Rect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }
}

/// 8-bit RGBA image, row-major, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    clip: [i32; 4],
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

impl Image {
    pub fn new(width: u32, height: u32, bg: Rgb) -> Image {
        let mut data = vec![255u8; width as usize * height as usize * 4];
        if bg != WHITE {
            for p in data.chunks_exact_mut(4) {
                p[..3].copy_from_slice(&bg);
            }
        }
        Image { width, height, data, clip: [0, 0, width as i32, height as i32] }
    }

    /// RGBA of one pixel.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let o = (y as usize * self.width as usize + x as usize) * 4;
        [self.data[o], self.data[o + 1], self.data[o + 2], self.data[o + 3]]
    }

    /// PNG bytes (RGB, opaque).
    pub fn to_png(&self) -> Vec<u8> {
        crate::png::encode_png(self.width, self.height, &self.data, false)
    }

    /// Restricts all drawing to `r` (intersected with the image); `None` resets.
    pub fn set_clip(&mut self, r: Option<Rect>) {
        let (w, h) = (self.width as i32, self.height as i32);
        self.clip = match r {
            None => [0, 0, w, h],
            Some(r) => [r.x.max(0), r.y.max(0), r.right().min(w), r.bottom().min(h)],
        };
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: Rgb) {
        if x >= self.clip[0] && y >= self.clip[1] && x < self.clip[2] && y < self.clip[3] {
            let o = (y as usize * self.width as usize + x as usize) * 4;
            self.data[o..o + 3].copy_from_slice(&c);
        }
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: Rgb, a: f32) {
        if a <= 0.0 {
            return;
        }
        if x >= self.clip[0] && y >= self.clip[1] && x < self.clip[2] && y < self.clip[3] {
            let o = (y as usize * self.width as usize + x as usize) * 4;
            let a = a.min(1.0);
            for k in 0..3 {
                let d = self.data[o + k] as f32;
                self.data[o + k] = (d + (c[k] as f32 - d) * a + 0.5) as u8;
            }
        }
    }

    pub fn fill_rect(&mut self, r: Rect, c: Rgb) {
        let x0 = r.x.max(self.clip[0]);
        let x1 = r.right().min(self.clip[2]);
        for y in r.y.max(self.clip[1])..r.bottom().min(self.clip[3]) {
            for x in x0..x1 {
                let o = (y as usize * self.width as usize + x as usize) * 4;
                self.data[o..o + 3].copy_from_slice(&c);
            }
        }
    }

    pub fn blend_rect(&mut self, r: Rect, c: Rgb, a: f32) {
        for y in r.y.max(self.clip[1])..r.bottom().min(self.clip[3]) {
            for x in r.x.max(self.clip[0])..r.right().min(self.clip[2]) {
                self.blend(x, y, c, a);
            }
        }
    }

    /// One-pixel outline just inside `r`.
    pub fn frame_rect(&mut self, r: Rect, c: Rgb) {
        self.fill_rect(Rect::new(r.x, r.y, r.w, 1), c);
        self.fill_rect(Rect::new(r.x, r.bottom() - 1, r.w, 1), c);
        self.fill_rect(Rect::new(r.x, r.y, 1, r.h), c);
        self.fill_rect(Rect::new(r.right() - 1, r.y, 1, r.h), c);
    }

    /// Anti-aliased line between pixel-space points (pixel centres at +0.5).
    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, width: f64, c: Rgb) {
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return;
        }
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        let hw = width / 2.0;
        if len < 1e-9 {
            self.blend(x0.floor() as i32, y0.floor() as i32, c, width.min(1.0) as f32);
            return;
        }
        let steep = dy.abs() > dx.abs();
        // Work in (major, minor) coordinates.
        let (mut a0, mut b0, mut a1, mut b1) = if steep { (y0, x0, y1, x1) } else { (x0, y0, x1, y1) };
        if a0 > a1 {
            std::mem::swap(&mut a0, &mut a1);
            std::mem::swap(&mut b0, &mut b1);
        }
        let slope = (b1 - b0) / (a1 - a0);
        let cosf = (a1 - a0) / len;
        let span = hw / cosf;
        let (lo, hi) = if steep { (self.clip[1], self.clip[3]) } else { (self.clip[0], self.clip[2]) };
        let i0 = (a0.floor() as i64).max(lo as i64) as i32;
        let i1 = (a1.floor() as i64).min(hi as i64 - 1) as i32;
        for i in i0..=i1 {
            let covx = ((i as f64 + 1.0).min(a1) - (i as f64).max(a0)).clamp(0.0, 1.0);
            let ac = (i as f64 + 0.5).clamp(a0, a1);
            let bc = b0 + slope * (ac - a0);
            let j0 = (bc - span - 0.5).floor() as i32;
            let j1 = (bc + span + 0.5).floor() as i32;
            for j in j0..=j1 {
                let d = ((j as f64 + 0.5) - bc).abs() * cosf;
                let cov = ((hw + 0.5 - d).clamp(0.0, 1.0) * covx) as f32;
                if cov > 0.0 {
                    if steep {
                        self.blend(j, i, c, cov);
                    } else {
                        self.blend(i, j, c, cov);
                    }
                }
            }
        }
    }

    /// Filled anti-aliased disc.
    pub fn disc(&mut self, cx: f64, cy: f64, r: f64, c: Rgb) {
        self.ring(cx, cy, 0.0, r, c);
    }

    /// Anti-aliased annulus between radii `r0` and `r1`.
    pub fn ring(&mut self, cx: f64, cy: f64, r0: f64, r1: f64, c: Rgb) {
        let x0 = (cx - r1 - 1.0).floor() as i32;
        let x1 = (cx + r1 + 1.0).ceil() as i32;
        let y0 = (cy - r1 - 1.0).floor() as i32;
        let y1 = (cy + r1 + 1.0).ceil() as i32;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
                let cov = (r1 + 0.5 - d).clamp(0.0, 1.0) * if r0 > 0.0 { (d - r0 + 0.5).clamp(0.0, 1.0) } else { 1.0 };
                self.blend(x, y, c, cov as f32);
            }
        }
    }

    /// Draws `text` with its top-left corner at (x, y); returns its width.
    pub fn text(&mut self, x: i32, y: i32, text: &str, scale: i32, c: Rgb) -> i32 {
        let mut cx = x;
        for ch in text.chars() {
            let rows = font::glyph(ch);
            for (row, bits) in rows.iter().enumerate() {
                if *bits == 0 {
                    continue;
                }
                for col in 0..5 {
                    if bits & (0x10 >> col) != 0 {
                        self.fill_rect(Rect::new(cx + col * scale, y + row as i32 * scale, scale, scale), c);
                    }
                }
            }
            cx += font::ADVANCE * scale;
        }
        font::text_width(text, scale)
    }

    /// Text on a filled background box with `pad` pixels around it. (x, y) is
    /// the top-left of the box. Returns the box.
    pub fn label(&mut self, x: i32, y: i32, text: &str, scale: i32, fg: Rgb, bg: Rgb, pad: i32) -> Rect {
        let r = Rect::new(x, y, font::text_width(text, scale) + 2 * pad, 9 * scale + 2 * pad - scale);
        self.fill_rect(r, bg);
        self.text(x + pad, y + pad, text, scale, fg);
        r
    }
}
