//! OpenType fonts with PostScript outlines: the `CFF ` table and its Type 2
//! charstrings (cubic curves, subroutines, flex, CID-keyed fonts).
//!
//! Every read is bounds-checked; a damaged font gives `None`, never a
//! panic, and subroutine calls are followed to a bounded depth. Hints are
//! parsed only to skip them. `CFF2` (variable fonts) is not read.

/// One piece of a glyph contour, in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Line([f64; 2]),
    /// Two control points and the end point.
    Cubic([f64; 2], [f64; 2], [f64; 2]),
}

/// A closed contour: from `start` through the segments and straight back.
#[derive(Clone, Debug, PartialEq)]
pub struct Contour {
    pub start: [f64; 2],
    pub segs: Vec<Seg>,
}

#[derive(Clone, Copy, Debug)]
struct Index {
    count: usize,
    off_size: usize,
    /// position of the first offset
    offsets: usize,
    /// position such that item i is `data[base + off[i] .. base + off[i + 1]]`
    base: usize,
    /// first byte after the INDEX
    end: usize,
}

fn u8_at(d: &[u8], o: usize) -> Option<usize> {
    d.get(o).map(|b| *b as usize)
}
fn u16_at(d: &[u8], o: usize) -> Option<usize> {
    Some(u8_at(d, o)? << 8 | u8_at(d, o + 1)?)
}
fn uint_at(d: &[u8], o: usize, size: usize) -> Option<usize> {
    let mut v = 0usize;
    for k in 0..size {
        v = v << 8 | u8_at(d, o + k)?;
    }
    Some(v)
}

impl Index {
    fn parse(d: &[u8], at: usize) -> Option<Index> {
        let count = u16_at(d, at)?;
        if count == 0 {
            return Some(Index { count: 0, off_size: 1, offsets: at + 2, base: at + 2, end: at + 2 });
        }
        let off_size = u8_at(d, at + 2)?;
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = at + 3;
        let base = offsets + (count + 1) * off_size - 1;
        let last = uint_at(d, offsets + count * off_size, off_size)?;
        let end = base.checked_add(last)?;
        if end > d.len() {
            return None;
        }
        Some(Index { count, off_size, offsets, base, end })
    }
    fn get<'a>(&self, d: &'a [u8], i: usize) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let a = uint_at(d, self.offsets + i * self.off_size, self.off_size)?;
        let b = uint_at(d, self.offsets + (i + 1) * self.off_size, self.off_size)?;
        if b < a {
            return None;
        }
        d.get(self.base + a..self.base + b)
    }
}

/// Operators of a DICT with their operands. Two-byte operators are 1200 + b1.
fn dict(d: &[u8]) -> Option<Vec<(u16, Vec<f64>)>> {
    let mut out = Vec::new();
    let mut ops: Vec<f64> = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let b = d[i] as i32;
        i += 1;
        match b {
            0..=21 => {
                let op = if b == 12 {
                    let b1 = *d.get(i)? as u16;
                    i += 1;
                    1200 + b1
                } else {
                    b as u16
                };
                out.push((op, std::mem::take(&mut ops)));
            }
            28 => {
                ops.push(i16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]) as f64);
                i += 2;
            }
            29 => {
                ops.push(i32::from_be_bytes([*d.get(i)?, *d.get(i + 1)?, *d.get(i + 2)?, *d.get(i + 3)?]) as f64);
                i += 4;
            }
            30 => {
                // packed decimal
                let mut s = String::new();
                'real: loop {
                    let byte = *d.get(i)?;
                    i += 1;
                    for nib in [byte >> 4, byte & 15] {
                        match nib {
                            0..=9 => s.push((b'0' + nib) as char),
                            10 => s.push('.'),
                            11 => s.push('e'),
                            12 => s.push_str("e-"),
                            14 => s.push('-'),
                            15 => break 'real,
                            _ => {}
                        }
                    }
                }
                ops.push(s.parse::<f64>().unwrap_or(0.0));
            }
            32..=246 => ops.push((b - 139) as f64),
            247..=250 => {
                ops.push(((b - 247) * 256 + *d.get(i)? as i32 + 108) as f64);
                i += 1;
            }
            251..=254 => {
                ops.push((-(b - 251) * 256 - *d.get(i)? as i32 - 108) as f64);
                i += 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// A DICT operand used as an offset or a size.
fn offset(v: f64) -> Option<usize> {
    (v >= 0.0 && v < 4294967296.0).then_some(v as usize)
}

fn dict_get(d: &[(u16, Vec<f64>)], op: u16) -> Option<&[f64]> {
    d.iter().find(|(o, _)| *o == op).map(|(_, v)| v.as_slice())
}

/// The parts of a `CFF ` table needed to draw glyphs. Offsets are into the
/// whole font file.
#[derive(Clone, Debug)]
pub struct Cff {
    charstrings: Index,
    global_subrs: Index,
    /// local subroutines per font DICT (one entry unless CID-keyed)
    local_subrs: Vec<Option<Index>>,
    /// FDSelect position for CID-keyed fonts
    fd_select: Option<usize>,
}

impl Cff {
    /// `table` is the range of the `CFF ` table in `d`.
    pub fn parse(d: &[u8], table: (usize, usize)) -> Option<Cff> {
        let t0 = table.0;
        let d_end = table.0.checked_add(table.1)?;
        let d = d.get(..d_end)?;
        if u8_at(d, t0)? != 1 {
            return None;
        }
        let hdr = u8_at(d, t0 + 2)?;
        let names = Index::parse(d, t0 + hdr)?;
        let tops = Index::parse(d, names.end)?;
        let strings = Index::parse(d, tops.end)?;
        let global_subrs = Index::parse(d, strings.end)?;
        let top = dict(tops.get(d, 0)?)?;
        if let Some(&[kind]) = dict_get(&top, 1206) {
            if kind != 2.0 {
                return None;
            }
        }
        let cs = offset(*dict_get(&top, 17)?.first()?)?;
        let charstrings = Index::parse(d, t0 + cs)?;
        let private = |dd: &[(u16, Vec<f64>)]| -> Option<Option<Index>> {
            let Some(&[size, off]) = dict_get(dd, 18) else { return Some(None) };
            let (size, off) = (offset(size)?, t0 + offset(off)?);
            let pd = dict(d.get(off..off.checked_add(size)?)?)?;
            match dict_get(&pd, 19) {
                Some(&[subrs]) => Some(Some(Index::parse(d, off + offset(subrs)?)?)),
                _ => Some(None),
            }
        };
        let mut local_subrs = Vec::new();
        let mut fd_select = None;
        if let Some(&[fda]) = dict_get(&top, 1236) {
            let fonts = Index::parse(d, t0 + offset(fda)?)?;
            for i in 0..fonts.count {
                local_subrs.push(private(&dict(fonts.get(d, i)?)?)?);
            }
            fd_select = Some(t0 + offset(*dict_get(&top, 1237)?.first()?)?);
        } else {
            local_subrs.push(private(&top)?);
        }
        Some(Cff { charstrings, global_subrs, local_subrs, fd_select })
    }

    pub fn glyph_count(&self) -> usize {
        self.charstrings.count
    }

    fn font_dict(&self, d: &[u8], glyph: usize) -> Option<usize> {
        let Some(at) = self.fd_select else { return Some(0) };
        match u8_at(d, at)? {
            0 => u8_at(d, at + 1 + glyph),
            3 => {
                let n = u16_at(d, at + 1)?;
                let (mut lo, mut hi) = (0, n);
                // ranges are sorted by first glyph
                while lo + 1 < hi {
                    let mid = (lo + hi) / 2;
                    if u16_at(d, at + 3 + mid * 3)? <= glyph {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                u8_at(d, at + 3 + lo * 3 + 2)
            }
            _ => None,
        }
    }

    /// The contours of a glyph, or `None` when the charstring is damaged.
    pub fn outline(&self, d: &[u8], glyph: u16) -> Option<Vec<Contour>> {
        let code = self.charstrings.get(d, glyph as usize)?;
        let fd = self.font_dict(d, glyph as usize)?;
        let local = self.local_subrs.get(fd).copied().flatten();
        let mut run = Run {
            d,
            global: self.global_subrs,
            local,
            stack: Vec::with_capacity(48),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_seen: false,
            out: Vec::new(),
            open: false,
            done: false,
            steps: 0,
            transient: [0.0; 32],
        };
        run.exec(code, 0)?;
        Some(run.out)
    }
}

struct Run<'a> {
    d: &'a [u8],
    global: Index,
    local: Option<Index>,
    stack: Vec<f64>,
    x: f64,
    y: f64,
    stems: usize,
    width_seen: bool,
    out: Vec<Contour>,
    open: bool,
    done: bool,
    steps: usize,
    transient: [f64; 32],
}

fn bias(count: usize) -> i64 {
    if count < 1240 {
        107
    } else if count < 33900 {
        1131
    } else {
        32768
    }
}

impl Run<'_> {
    fn line(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        if let (true, Some(c)) = (self.open, self.out.last_mut()) {
            c.segs.push(Seg::Line([self.x, self.y]));
        }
    }
    /// Three relative steps: to the first control point, the second, the end.
    fn curve(&mut self, a: [f64; 2], b: [f64; 2], c: [f64; 2]) {
        let c1 = [self.x + a[0], self.y + a[1]];
        let c2 = [c1[0] + b[0], c1[1] + b[1]];
        self.x = c2[0] + c[0];
        self.y = c2[1] + c[1];
        if let (true, Some(k)) = (self.open, self.out.last_mut()) {
            k.segs.push(Seg::Cubic(c1, c2, [self.x, self.y]));
        }
    }
    fn mv(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        self.out.push(Contour { start: [self.x, self.y], segs: Vec::new() });
        self.open = true;
    }
    /// Drops the glyph width that may come before the first operator's own
    /// operands.
    fn width(&mut self, has_extra: bool) {
        if !self.width_seen {
            self.width_seen = true;
            if has_extra && !self.stack.is_empty() {
                self.stack.remove(0);
            }
        }
    }

    fn exec(&mut self, code: &[u8], depth: u32) -> Option<()> {
        if depth > 10 {
            return None;
        }
        let mut i = 0;
        while i < code.len() && !self.done {
            self.steps += 1;
            if self.steps > 2_000_000 || self.stack.len() > 513 {
                return None;
            }
            let b = code[i] as i32;
            i += 1;
            match b {
                28 => {
                    self.stack.push(i16::from_be_bytes([*code.get(i)?, *code.get(i + 1)?]) as f64);
                    i += 2;
                }
                32..=246 => self.stack.push((b - 139) as f64),
                247..=250 => {
                    self.stack.push(((b - 247) * 256 + *code.get(i)? as i32 + 108) as f64);
                    i += 1;
                }
                251..=254 => {
                    self.stack.push((-(b - 251) * 256 - *code.get(i)? as i32 - 108) as f64);
                    i += 1;
                }
                255 => {
                    let v = i32::from_be_bytes([*code.get(i)?, *code.get(i + 1)?, *code.get(i + 2)?, *code.get(i + 3)?]);
                    self.stack.push(v as f64 / 65536.0);
                    i += 4;
                }
                1 | 3 | 18 | 23 => {
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    self.width(self.stack.len() % 2 == 1);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    i += self.stems.div_ceil(8);
                }
                21 => {
                    self.width(self.stack.len() > 2);
                    let n = self.stack.len();
                    if n < 2 {
                        return None;
                    }
                    let (dx, dy) = (self.stack[n - 2], self.stack[n - 1]);
                    self.mv(dx, dy);
                    self.stack.clear();
                }
                22 | 4 => {
                    self.width(self.stack.len() > 1);
                    let v = *self.stack.last()?;
                    if b == 22 {
                        self.mv(v, 0.0);
                    } else {
                        self.mv(0.0, v);
                    }
                    self.stack.clear();
                }
                5 => {
                    let s = std::mem::take(&mut self.stack);
                    for p in s.chunks_exact(2) {
                        self.line(p[0], p[1]);
                    }
                }
                6 | 7 => {
                    let s = std::mem::take(&mut self.stack);
                    let mut horizontal = b == 6;
                    for v in s {
                        if horizontal {
                            self.line(v, 0.0);
                        } else {
                            self.line(0.0, v);
                        }
                        horizontal = !horizontal;
                    }
                }
                8 => {
                    let s = std::mem::take(&mut self.stack);
                    for p in s.chunks_exact(6) {
                        self.curve([p[0], p[1]], [p[2], p[3]], [p[4], p[5]]);
                    }
                }
                24 => {
                    let s = std::mem::take(&mut self.stack);
                    if s.len() < 8 {
                        return None;
                    }
                    let curves = (s.len() - 2) / 6;
                    for p in s[..curves * 6].chunks_exact(6) {
                        self.curve([p[0], p[1]], [p[2], p[3]], [p[4], p[5]]);
                    }
                    self.line(s[curves * 6], s[curves * 6 + 1]);
                }
                25 => {
                    let s = std::mem::take(&mut self.stack);
                    if s.len() < 8 {
                        return None;
                    }
                    let lines = (s.len() - 6) / 2;
                    for p in s[..lines * 2].chunks_exact(2) {
                        self.line(p[0], p[1]);
                    }
                    let p = &s[lines * 2..];
                    self.curve([p[0], p[1]], [p[2], p[3]], [p[4], p[5]]);
                }
                26 | 27 => {
                    let s = std::mem::take(&mut self.stack);
                    let (mut k, mut first) = (0, 0.0);
                    if s.len() % 4 == 1 {
                        first = s[0];
                        k = 1;
                    }
                    for p in s[k..].chunks_exact(4) {
                        if b == 26 {
                            self.curve([first, p[0]], [p[1], p[2]], [0.0, p[3]]);
                        } else {
                            self.curve([p[0], first], [p[1], p[2]], [p[3], 0.0]);
                        }
                        first = 0.0;
                    }
                }
                30 | 31 => {
                    let s = std::mem::take(&mut self.stack);
                    let mut horizontal = b == 31;
                    let mut k = 0;
                    while s.len() - k >= 4 {
                        let last = if s.len() - k == 5 { s[k + 4] } else { 0.0 };
                        if horizontal {
                            self.curve([s[k], 0.0], [s[k + 1], s[k + 2]], [last, s[k + 3]]);
                        } else {
                            self.curve([0.0, s[k]], [s[k + 1], s[k + 2]], [s[k + 3], last]);
                        }
                        horizontal = !horizontal;
                        k += 4;
                    }
                }
                10 | 29 => {
                    let idx = self.stack.pop()? as i64;
                    let table = if b == 10 { self.local? } else { self.global };
                    let n = idx.saturating_add(bias(table.count));
                    if n < 0 {
                        return None;
                    }
                    let sub = table.get(self.d, n as usize)?;
                    self.exec(sub, depth + 1)?;
                }
                11 => return Some(()),
                14 => {
                    self.done = true;
                    return Some(());
                }
                12 => {
                    let b1 = *code.get(i)?;
                    i += 1;
                    self.escape(b1)?;
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn escape(&mut self, op: u8) -> Option<()> {
        match op {
            34 => {
                let s = std::mem::take(&mut self.stack);
                if s.len() < 7 {
                    return None;
                }
                self.curve([s[0], 0.0], [s[1], s[2]], [s[3], 0.0]);
                self.curve([s[4], 0.0], [s[5], -s[2]], [s[6], 0.0]);
            }
            35 => {
                let s = std::mem::take(&mut self.stack);
                if s.len() < 12 {
                    return None;
                }
                self.curve([s[0], s[1]], [s[2], s[3]], [s[4], s[5]]);
                self.curve([s[6], s[7]], [s[8], s[9]], [s[10], s[11]]);
            }
            36 => {
                let s = std::mem::take(&mut self.stack);
                if s.len() < 9 {
                    return None;
                }
                let y0 = self.y;
                self.curve([s[0], s[1]], [s[2], s[3]], [s[4], 0.0]);
                let back = y0 - (self.y + s[7]);
                self.curve([s[5], 0.0], [s[6], s[7]], [s[8], back]);
            }
            37 => {
                let s = std::mem::take(&mut self.stack);
                if s.len() < 11 {
                    return None;
                }
                let (x0, y0) = (self.x, self.y);
                let dx: f64 = s[0] + s[2] + s[4] + s[6] + s[8];
                let dy: f64 = s[1] + s[3] + s[5] + s[7] + s[9];
                self.curve([s[0], s[1]], [s[2], s[3]], [s[4], s[5]]);
                let end = if dx.abs() > dy.abs() { [s[10], y0 - (y0 + dy)] } else { [x0 - (x0 + dx), s[10]] };
                self.curve([s[6], s[7]], [s[8], s[9]], end);
            }
            // arithmetic, rarely used
            9 => {
                let v = self.stack.pop()?;
                self.stack.push(v.abs());
            }
            10 | 11 | 12 | 24 => {
                let b = self.stack.pop()?;
                let a = self.stack.pop()?;
                self.stack.push(match op {
                    10 => a + b,
                    11 => a - b,
                    12 => {
                        if b != 0.0 {
                            a / b
                        } else {
                            0.0
                        }
                    }
                    _ => a * b,
                });
            }
            14 => {
                let v = self.stack.pop()?;
                self.stack.push(-v);
            }
            26 => {
                let v = self.stack.pop()?;
                self.stack.push(v.max(0.0).sqrt());
            }
            18 => {
                self.stack.pop()?;
            }
            27 => {
                let v = *self.stack.last()?;
                self.stack.push(v);
            }
            28 => {
                let n = self.stack.len();
                if n < 2 {
                    return None;
                }
                self.stack.swap(n - 1, n - 2);
            }
            29 => {
                let k = self.stack.pop()?.max(0.0) as usize;
                let n = self.stack.len();
                self.stack.push(*self.stack.get(n.checked_sub(k.saturating_add(1))?)?);
            }
            30 => {
                let j = self.stack.pop()? as i64;
                let n = self.stack.pop()? as usize;
                let len = self.stack.len();
                if n == 0 || n > len {
                    return None;
                }
                let part = &mut self.stack[len - n..];
                let j = j.rem_euclid(n as i64) as usize;
                part.rotate_right(j);
            }
            3 | 4 | 15 => {
                let b = self.stack.pop()?;
                let a = self.stack.pop()?;
                let v = match op {
                    3 => a != 0.0 && b != 0.0,
                    4 => a != 0.0 || b != 0.0,
                    _ => a == b,
                };
                self.stack.push(if v { 1.0 } else { 0.0 });
            }
            5 => {
                let v = self.stack.pop()?;
                self.stack.push(if v == 0.0 { 1.0 } else { 0.0 });
            }
            20 => {
                let k = self.stack.pop()? as usize;
                let v = self.stack.pop()?;
                *self.transient.get_mut(k)? = v;
            }
            21 => {
                let k = self.stack.pop()? as usize;
                self.stack.push(*self.transient.get(k)?);
            }
            22 => {
                let (v2, v1, s2, s1) = (self.stack.pop()?, self.stack.pop()?, self.stack.pop()?, self.stack.pop()?);
                self.stack.push(if v1 <= v2 { s1 } else { s2 });
            }
            23 => self.stack.push(0.5),
            _ => return None,
        }
        Some(())
    }
}
