//! PNG writer and a small reader, with our own zlib/deflate.
//!
//! The writer emits 8-bit RGB or RGBA, adaptive row filters, and deflate
//! blocks with LZ77 matching and dynamic or fixed Huffman codes, whichever is
//! smaller. Rows are filtered and compressed in
//! fixed-size chunks on several threads; chunk boundaries do not depend on
//! the thread count, so the bytes are deterministic.
//!
//! The reader handles what the writer produces plus ordinary non-interlaced
//! 8-bit RGB/RGBA files (stored, fixed and dynamic deflate blocks).

use crate::par;

/// Encodes 8-bit RGBA pixels (row-major) as PNG. With `keep_alpha == false`
/// the alpha channel is dropped (colour type 2).
pub fn encode_png(width: u32, height: u32, rgba: &[u8], keep_alpha: bool) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    assert_eq!(rgba.len(), w * h * 4, "pixel buffer does not match the image size");
    let ch = if keep_alpha { 4 } else { 3 };
    let stride = w * ch;
    const ROWS: usize = 32;
    let parts = par::par_map(h.div_ceil(ROWS), |job| {
        let y0 = job * ROWS;
        let y1 = (y0 + ROWS).min(h);
        let mut out = Vec::with_capacity((stride + 1) * (y1 - y0));
        let mut prev = vec![0u8; stride];
        let mut cur = vec![0u8; stride];
        let mut cand = vec![0u8; stride];
        let mut best = vec![0u8; stride];
        let load = |y: usize, dst: &mut [u8]| {
            let row = &rgba[y * w * 4..(y + 1) * w * 4];
            if ch == 4 {
                dst.copy_from_slice(row);
            } else {
                for (d, s) in dst.chunks_exact_mut(3).zip(row.chunks_exact(4)) {
                    d.copy_from_slice(&s[..3]);
                }
            }
        };
        if y0 > 0 {
            load(y0 - 1, &mut prev);
        }
        for y in y0..y1 {
            load(y, &mut cur);
            let mut best_score = u64::MAX;
            let mut best_filter = 0u8;
            for filter in 0..5u8 {
                let mut score = 0u64;
                for i in 0..stride {
                    let left = if i >= ch { cur[i - ch] } else { 0 };
                    let up = prev[i];
                    let pred = match filter {
                        0 => 0,
                        1 => left,
                        2 => up,
                        3 => ((left as u16 + up as u16) / 2) as u8,
                        _ => paeth(left, up, if i >= ch { prev[i - ch] } else { 0 }),
                    };
                    let v = cur[i].wrapping_sub(pred);
                    cand[i] = v;
                    score += (v as i8).unsigned_abs() as u64;
                }
                if score < best_score {
                    best_score = score;
                    best_filter = filter;
                    std::mem::swap(&mut best, &mut cand);
                    if score == 0 {
                        break;
                    }
                }
            }
            out.push(best_filter);
            out.extend_from_slice(&best);
            std::mem::swap(&mut prev, &mut cur);
        }
        out
    });
    let mut raw = Vec::with_capacity((stride + 1) * h);
    for p in parts {
        raw.extend_from_slice(&p);
    }
    let mut png = Vec::with_capacity(raw.len() / 8 + 64);
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, if keep_alpha { 6 } else { 2 }, 0, 0, 0]);
    write_chunk(&mut png, b"IHDR", &header);
    write_chunk(&mut png, b"IDAT", &zlib_compress(&raw));
    write_chunk(&mut png, b"IEND", &[]);
    png
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = ((p - a as i16).abs(), (p - b as i16).abs(), (p - c as i16).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// CRC-32 (IEEE, reflected), as PNG chunks require.
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: std::sync::OnceLock<[[u32; 256]; 4]> = std::sync::OnceLock::new();
    let t = TABLE.get_or_init(|| {
        let mut t = [[0u32; 256]; 4];
        for n in 0..256 {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            t[0][n] = c;
        }
        for n in 0..256 {
            for k in 1..4 {
                t[k][n] = t[0][(t[k - 1][n] & 0xff) as usize] ^ (t[k - 1][n] >> 8);
            }
        }
        t
    });
    let mut crc = 0xffff_ffffu32;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        crc ^= u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        crc = t[3][(crc & 0xff) as usize] ^ t[2][((crc >> 8) & 0xff) as usize] ^ t[1][((crc >> 16) & 0xff) as usize] ^ t[0][(crc >> 24) as usize];
    }
    for b in chunks.remainder() {
        crc = t[0][((crc ^ *b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xffff_ffff
}

pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for byte in chunk {
            a += *byte as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct BitWriter {
    out: Vec<u8>,
    bits: u64,
    count: u32,
}

impl BitWriter {
    #[inline]
    fn write(&mut self, value: u32, count: u32) {
        self.bits |= (value as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.bits as u8);
            self.bits >>= 8;
            self.count -= 8;
        }
    }
    /// Huffman codes are sent most-significant bit first.
    #[inline]
    fn code(&mut self, code: u32, length: u32) {
        self.write(code.reverse_bits() >> (32 - length), length);
    }
    fn align(&mut self) {
        if self.count > 0 {
            self.out.push(self.bits as u8);
            self.bits = 0;
            self.count = 0;
        }
    }
}

const LENGTH_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LENGTH_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

#[inline]
fn write_literal(w: &mut BitWriter, symbol: u32) {
    match symbol {
        0..=143 => w.code(0x30 + symbol, 8),
        144..=255 => w.code(0x190 + symbol - 144, 9),
        256..=279 => w.code(symbol - 256, 7),
        _ => w.code(0xc0 + symbol - 280, 8),
    }
}

fn write_match(w: &mut BitWriter, length: usize, distance: usize) {
    let code = LENGTH_BASE.partition_point(|b| *b as usize <= length) - 1;
    write_literal(w, 257 + code as u32);
    w.write((length - LENGTH_BASE[code] as usize) as u32, LENGTH_EXTRA[code] as u32);
    let code = DIST_BASE.partition_point(|b| *b as usize <= distance) - 1;
    w.code(code as u32, 5);
    w.write((distance - DIST_BASE[code] as usize) as u32, DIST_EXTRA[code] as u32);
}

/// Huffman code lengths for the given symbol counts, none longer than
/// `limit`. Counts are halved until the tree is shallow enough.
fn code_lengths(freq: &[u32], limit: u8) -> Vec<u8> {
    let n = freq.len();
    let mut f: Vec<u64> = freq.iter().map(|x| *x as u64).collect();
    loop {
        let mut leaves: Vec<(u64, usize)> = (0..n).filter(|i| f[*i] > 0).map(|i| (f[i], i)).collect();
        let mut out = vec![0u8; n];
        if leaves.len() <= 1 {
            if let Some(l) = leaves.first() {
                out[l.1] = 1;
            }
            return out;
        }
        leaves.sort_unstable();
        let m = leaves.len();
        // Two-queue merge: leaves in order, then internal nodes as created.
        let mut weight: Vec<u64> = leaves.iter().map(|l| l.0).collect();
        let mut parent = vec![usize::MAX; 2 * m - 1];
        let (mut a, mut b) = (0, m);
        for node in m..2 * m - 1 {
            let mut sum = 0;
            for _ in 0..2 {
                let pick = if a < m && (b >= node || weight[a] <= weight[b]) {
                    a += 1;
                    a - 1
                } else {
                    b += 1;
                    b - 1
                };
                sum += weight[pick];
                parent[pick] = node;
            }
            weight.push(sum);
        }
        let mut depth = vec![0u8; 2 * m - 1];
        let mut deepest = 0;
        for node in (0..2 * m - 2).rev() {
            depth[node] = depth[parent[node]].saturating_add(1);
            if node < m {
                out[leaves[node].1] = depth[node];
                deepest = deepest.max(depth[node]);
            }
        }
        if deepest <= limit {
            return out;
        }
        for x in f.iter_mut().filter(|x| **x > 0) {
            *x = (*x + 1) / 2;
        }
    }
}

/// Canonical Huffman codes for a set of code lengths.
fn canonical(lengths: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 16];
    for l in lengths {
        count[*l as usize] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0;
    for bits in 1..16 {
        code = (code + count[bits - 1]) << 1;
        next[bits] = code;
    }
    lengths
        .iter()
        .map(|l| {
            let c = next[*l as usize];
            if *l != 0 {
                next[*l as usize] += 1;
            }
            c
        })
        .collect()
}

/// One non-final deflate block (dynamic Huffman when that is smaller, else
/// fixed) followed by an empty stored block, so the output ends on a byte
/// boundary and pieces can be concatenated.
fn deflate_piece(data: &[u8]) -> Vec<u8> {
    const WINDOW: usize = 32 * 1024;
    const HASH_BITS: u32 = 15;
    const MAX_CHAIN: usize = 16;
    const MAX_MATCH: usize = 258;
    const NONE: u32 = u32::MAX;
    // Tokens: a literal byte, or `MATCH | length << 16 | distance`.
    const MATCH: u32 = 1 << 31;
    let mut tokens: Vec<u32> = Vec::with_capacity(data.len() / 4 + 16);
    let mut head = vec![NONE; 1 << HASH_BITS];
    let mut chain = vec![NONE; WINDOW];
    let hash = |i: usize| {
        let v = (data[i] as u32) | (data[i + 1] as u32) << 8 | (data[i + 2] as u32) << 16;
        (v.wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS)) as usize
    };
    let n = data.len();
    let mut i = 0;
    macro_rules! insert {
        ($k:expr) => {
            if $k + 2 < n {
                let h = hash($k);
                chain[$k % WINDOW] = head[h];
                head[h] = $k as u32;
            }
        };
    }
    while i < n {
        let mut best_len = 0;
        let mut best_dist = 0;
        if i + 2 < n {
            let mut cand = head[hash(i)];
            let limit = (n - i).min(MAX_MATCH);
            let mut steps = 0;
            while cand != NONE && steps < MAX_CHAIN {
                let c = cand as usize;
                if i - c > WINDOW {
                    break;
                }
                let probe = best_len.min(limit - 1);
                if data[c + probe] == data[i + probe] {
                    let mut len = 0;
                    while len < limit && data[c + len] == data[i + len] {
                        len += 1;
                    }
                    if len > best_len {
                        best_len = len;
                        best_dist = i - c;
                        if len == limit {
                            break;
                        }
                    }
                }
                let next = chain[c % WINDOW];
                if next == NONE || next >= cand {
                    break;
                }
                cand = next;
                steps += 1;
            }
        }
        if best_len >= 3 {
            tokens.push(MATCH | (best_len as u32) << 16 | best_dist as u32);
            if best_len <= 32 {
                for k in i..i + best_len {
                    insert!(k);
                }
            } else {
                for k in i..i + 4 {
                    insert!(k);
                }
                for k in i + best_len - 4..i + best_len {
                    insert!(k);
                }
            }
            i += best_len;
        } else {
            tokens.push(data[i] as u32);
            insert!(i);
            i += 1;
        }
    }
    let mut w = BitWriter { out: Vec::with_capacity(data.len() / 6 + 64), bits: 0, count: 0 };
    let split = |t: u32| ((t >> 16 & 0x7fff) as usize, (t & 0xffff) as usize);
    // Symbol statistics decide between the fixed and a tailored code.
    let mut lit_freq = [0u32; 286];
    let mut dist_freq = [0u32; 30];
    lit_freq[256] = 1;
    for t in &tokens {
        if t & MATCH == 0 {
            lit_freq[*t as usize] += 1;
        } else {
            let (len, dist) = split(*t);
            lit_freq[257 + LENGTH_BASE.partition_point(|b| *b as usize <= len) - 1] += 1;
            dist_freq[DIST_BASE.partition_point(|b| *b as usize <= dist) - 1] += 1;
        }
    }
    let lit_len = code_lengths(&lit_freq, 15);
    let mut dist_len = code_lengths(&dist_freq, 15);
    if dist_len.iter().all(|l| *l == 0) {
        dist_len[0] = 1;
    }
    let hlit = (lit_len.iter().rposition(|l| *l != 0).unwrap_or(256) + 1).max(257);
    let hdist = dist_len.iter().rposition(|l| *l != 0).unwrap_or(0) + 1;
    // Code lengths, run-length coded: (symbol, extra bits, extra value).
    let all: Vec<u8> = lit_len[..hlit].iter().chain(&dist_len[..hdist]).copied().collect();
    let mut runs: Vec<(u8, u8, u8)> = Vec::new();
    let mut k = 0;
    while k < all.len() {
        let v = all[k];
        let mut n = 1;
        while k + n < all.len() && all[k + n] == v {
            n += 1;
        }
        k += n;
        if v == 0 {
            while n >= 11 {
                let c = n.min(138);
                runs.push((18, 7, (c - 11) as u8));
                n -= c;
            }
            if n >= 3 {
                runs.push((17, 3, (n - 3) as u8));
                n = 0;
            }
        } else {
            runs.push((v, 0, 0));
            n -= 1;
            while n >= 3 {
                let c = n.min(6);
                runs.push((16, 2, (c - 3) as u8));
                n -= c;
            }
        }
        for _ in 0..n {
            runs.push((v, 0, 0));
        }
    }
    let mut cl_freq = [0u32; 19];
    for r in &runs {
        cl_freq[r.0 as usize] += 1;
    }
    let cl_len = code_lengths(&cl_freq, 7);
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let hclen = (ORDER.iter().rposition(|o| cl_len[*o] != 0).unwrap_or(0) + 1).max(4);
    let fixed_len = |s: usize| match s {
        0..=143 => 8u64,
        144..=255 => 9,
        256..=279 => 7,
        _ => 8,
    };
    let fixed_bits: u64 = (0..286).map(|s| lit_freq[s] as u64 * fixed_len(s)).sum::<u64>() + dist_freq.iter().map(|f| *f as u64 * 5).sum::<u64>();
    let dyn_bits: u64 = 14
        + 3 * hclen as u64
        + runs.iter().map(|r| cl_len[r.0 as usize] as u64 + r.1 as u64).sum::<u64>()
        + (0..286).map(|s| lit_freq[s] as u64 * lit_len[s] as u64).sum::<u64>()
        + (0..30).map(|s| dist_freq[s] as u64 * dist_len[s] as u64).sum::<u64>();
    w.write(0, 1);
    if dyn_bits < fixed_bits {
        w.write(2, 2);
        w.write((hlit - 257) as u32, 5);
        w.write((hdist - 1) as u32, 5);
        w.write((hclen - 4) as u32, 4);
        for o in ORDER.iter().take(hclen) {
            w.write(cl_len[*o] as u32, 3);
        }
        let cl_code = canonical(&cl_len);
        for r in &runs {
            w.code(cl_code[r.0 as usize], cl_len[r.0 as usize] as u32);
            w.write(r.2 as u32, r.1 as u32);
        }
        let (lit_code, dist_code) = (canonical(&lit_len), canonical(&dist_len));
        for t in &tokens {
            if t & MATCH == 0 {
                w.code(lit_code[*t as usize], lit_len[*t as usize] as u32);
            } else {
                let (len, dist) = split(*t);
                let c = LENGTH_BASE.partition_point(|b| *b as usize <= len) - 1;
                w.code(lit_code[257 + c], lit_len[257 + c] as u32);
                w.write((len - LENGTH_BASE[c] as usize) as u32, LENGTH_EXTRA[c] as u32);
                let c = DIST_BASE.partition_point(|b| *b as usize <= dist) - 1;
                w.code(dist_code[c], dist_len[c] as u32);
                w.write((dist - DIST_BASE[c] as usize) as u32, DIST_EXTRA[c] as u32);
            }
        }
        w.code(lit_code[256], lit_len[256] as u32);
    } else {
        w.write(1, 2);
        for t in &tokens {
            if t & MATCH == 0 {
                write_literal(&mut w, *t);
            } else {
                let (len, dist) = split(*t);
                write_match(&mut w, len, dist);
            }
        }
        write_literal(&mut w, 256);
    }
    // Empty stored block: aligns to a byte.
    w.write(0, 3);
    w.align();
    w.out.extend_from_slice(&[0, 0, 0xff, 0xff]);
    w.out
}

/// zlib stream of Huffman-coded deflate blocks with LZ77 matches.
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    const PIECE: usize = 1 << 18;
    let pieces = par::par_map(data.len().div_ceil(PIECE), |k| deflate_piece(&data[k * PIECE..((k + 1) * PIECE).min(data.len())]));
    let mut out = Vec::with_capacity(pieces.iter().map(|p| p.len()).sum::<usize>() + 8);
    out.extend_from_slice(&[0x78, 0x01]);
    for p in pieces {
        out.extend_from_slice(&p);
    }
    // Final empty fixed block: BFINAL=1, BTYPE=01, end-of-block.
    out.extend_from_slice(&[0x03, 0x00]);
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

// ---------------------------------------------------------------------------
// Reader
// ---------------------------------------------------------------------------

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
}

impl BitReader<'_> {
    fn bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0;
        for k in 0..n {
            let byte = *self.data.get(self.pos).ok_or("deflate stream ends early")?;
            v |= (((byte >> self.bit) & 1) as u32) << k;
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.pos += 1;
            }
        }
        Ok(v)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Huffman {
        let mut counts = [0u16; 16];
        for l in lengths {
            counts[*l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for l in 1..16 {
            offs[l] = offs[l - 1] + counts[l - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (s, l) in lengths.iter().enumerate() {
            if *l != 0 {
                symbols[offs[*l as usize] as usize] = s as u16;
                offs[*l as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }
    fn decode(&self, r: &mut BitReader) -> Result<u32, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= r.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize] as u32);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("bad Huffman code".into())
    }
}

/// Inflates a zlib stream and checks its Adler-32.
pub fn zlib_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 6 || data[0] & 0x0f != 8 || (data[0] as u32 * 256 + data[1] as u32) % 31 != 0 {
        return Err("not a zlib stream".into());
    }
    let mut r = BitReader { data: &data[2..], pos: 0, bit: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = r.bits(1)?;
        match r.bits(2)? {
            0 => {
                if r.bit != 0 {
                    r.bit = 0;
                    r.pos += 1;
                }
                let d = r.data;
                if r.pos + 4 > d.len() {
                    return Err("stored block ends early".into());
                }
                let len = d[r.pos] as usize | (d[r.pos + 1] as usize) << 8;
                let nlen = d[r.pos + 2] as usize | (d[r.pos + 3] as usize) << 8;
                if len != !nlen & 0xffff {
                    return Err("stored block length mismatch".into());
                }
                r.pos += 4;
                if r.pos + len > d.len() {
                    return Err("stored block ends early".into());
                }
                out.extend_from_slice(&d[r.pos..r.pos + len]);
                r.pos += len;
            }
            t @ (1 | 2) => {
                let (lit, dist) = if t == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    (Huffman::new(&l), Huffman::new(&[5u8; 30]))
                } else {
                    let hlit = r.bits(5)? as usize + 257;
                    let hdist = r.bits(5)? as usize + 1;
                    let hclen = r.bits(4)? as usize + 4;
                    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut cl = [0u8; 19];
                    for o in ORDER.iter().take(hclen) {
                        cl[*o] = r.bits(3)? as u8;
                    }
                    let clh = Huffman::new(&cl);
                    let mut lens = Vec::with_capacity(hlit + hdist);
                    while lens.len() < hlit + hdist {
                        match clh.decode(&mut r)? {
                            s @ 0..=15 => lens.push(s as u8),
                            16 => {
                                let p = *lens.last().ok_or("repeat with no previous length")?;
                                for _ in 0..3 + r.bits(2)? {
                                    lens.push(p);
                                }
                            }
                            17 => {
                                for _ in 0..3 + r.bits(3)? {
                                    lens.push(0);
                                }
                            }
                            _ => {
                                for _ in 0..11 + r.bits(7)? {
                                    lens.push(0);
                                }
                            }
                        }
                    }
                    if lens.len() != hlit + hdist {
                        return Err("bad code lengths".into());
                    }
                    (Huffman::new(&lens[..hlit]), Huffman::new(&lens[hlit..]))
                };
                loop {
                    let s = lit.decode(&mut r)?;
                    if s < 256 {
                        out.push(s as u8);
                    } else if s == 256 {
                        break;
                    } else {
                        let k = (s - 257) as usize;
                        if k >= 29 {
                            return Err("bad length symbol".into());
                        }
                        let len = LENGTH_BASE[k] as usize + r.bits(LENGTH_EXTRA[k] as u32)? as usize;
                        let k = dist.decode(&mut r)? as usize;
                        if k >= 30 {
                            return Err("bad distance symbol".into());
                        }
                        let d = DIST_BASE[k] as usize + r.bits(DIST_EXTRA[k] as u32)? as usize;
                        if d > out.len() {
                            return Err("distance before start".into());
                        }
                        for _ in 0..len {
                            out.push(out[out.len() - d]);
                        }
                    }
                }
            }
            _ => return Err("bad block type".into()),
        }
        if last == 1 {
            break;
        }
    }
    if r.bit != 0 {
        r.pos += 1;
    }
    let tail = &r.data[r.pos.min(r.data.len())..];
    if tail.len() < 4 || u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]) != adler32(&out) {
        return Err("Adler-32 mismatch".into());
    }
    Ok(out)
}

/// Decodes a non-interlaced 8-bit RGB or RGBA PNG to `(width, height, rgba)`.
/// Every chunk CRC is verified.
pub fn decode_png(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    if png.len() < 8 || png[..8] != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        return Err("not a PNG".into());
    }
    let mut pos = 8;
    let (mut width, mut height, mut ch) = (0u32, 0u32, 0usize);
    let mut idat = Vec::new();
    let mut ended = false;
    while pos + 12 <= png.len() {
        let len = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]]) as usize;
        if pos + 12 + len > png.len() {
            return Err("chunk ends early".into());
        }
        let kind = &png[pos + 4..pos + 8];
        let data = &png[pos + 8..pos + 8 + len];
        let crc = u32::from_be_bytes([png[pos + 8 + len], png[pos + 9 + len], png[pos + 10 + len], png[pos + 11 + len]]);
        if crc != crc32(&png[pos + 4..pos + 8 + len]) {
            return Err(format!("CRC mismatch in {} chunk", String::from_utf8_lossy(kind)));
        }
        match kind {
            b"IHDR" => {
                if len != 13 {
                    return Err("bad IHDR".into());
                }
                width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                ch = match (data[8], data[9], data[12]) {
                    (8, 2, 0) => 3,
                    (8, 6, 0) => 4,
                    _ => return Err("only 8-bit RGB/RGBA, non-interlaced".into()),
                };
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => {
                ended = true;
                break;
            }
            _ => {}
        }
        pos += 12 + len;
    }
    if !ended || ch == 0 {
        return Err("missing IHDR or IEND".into());
    }
    let raw = zlib_decompress(&idat)?;
    let (w, h) = (width as usize, height as usize);
    let stride = w * ch;
    if raw.len() != (stride + 1) * h {
        return Err("pixel data has the wrong size".into());
    }
    let mut rgba = vec![255u8; w * h * 4];
    let mut prev = vec![0u8; stride];
    let mut cur = vec![0u8; stride];
    for y in 0..h {
        let line = &raw[y * (stride + 1)..(y + 1) * (stride + 1)];
        let filter = line[0];
        for i in 0..stride {
            let left = if i >= ch { cur[i - ch] } else { 0 };
            let up = prev[i];
            let pred = match filter {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((left as u16 + up as u16) / 2) as u8,
                4 => paeth(left, up, if i >= ch { prev[i - ch] } else { 0 }),
                _ => return Err("bad row filter".into()),
            };
            cur[i] = line[i + 1].wrapping_add(pred);
        }
        for x in 0..w {
            rgba[(y * w + x) * 4..(y * w + x) * 4 + ch].copy_from_slice(&cur[x * ch..x * ch + ch]);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    Ok((width, height, rgba))
}
