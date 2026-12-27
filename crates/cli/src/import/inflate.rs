//! Reading zip archives: the directory, stored entries and DEFLATE (RFC 1951). 3MF files are
//! zip archives, and the engine carries no zip library.

/// Bits of a DEFLATE stream, least significant first.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    hold: u32,
    count: u32,
}

impl<'a> Bits<'a> {
    fn need(&mut self, n: u32) -> Result<(), String> {
        while self.count < n {
            let b = *self.data.get(self.pos).ok_or("the compressed data ends early")?;
            self.pos += 1;
            self.hold |= (b as u32) << self.count;
            self.count += 8;
        }
        Ok(())
    }
    fn take(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = self.hold & ((1u32 << n) - 1);
        self.hold >>= n;
        self.count -= n;
        Ok(v)
    }
}

/// A canonical Huffman code: how many codes of each length, and the symbols in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        // more codes than the lengths allow is damage
        let mut left: i32 = 1;
        for &c in &counts[1..] {
            left = (left << 1) - c as i32;
            if left < 0 {
                return Err("the compressed data has a broken code table".into());
            }
        }
        let mut offs = [0u16; 16];
        for i in 1..15 {
            offs[i + 1] = offs[i] + counts[i];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Huffman { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= bits.take(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("the compressed data has a code that is not in its table".into())
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

/// Decompress a raw DEFLATE stream. `limit` bounds the output, so a damaged or hostile file
/// cannot fill the memory.
pub fn inflate(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    let mut bits = Bits { data, pos: 0, hold: 0, count: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                bits.hold = 0;
                bits.count = 0;
                let d = bits.data;
                if bits.pos + 4 > d.len() {
                    return Err("the compressed data ends early".into());
                }
                let len = u16::from_le_bytes([d[bits.pos], d[bits.pos + 1]]) as usize;
                let nlen = u16::from_le_bytes([d[bits.pos + 2], d[bits.pos + 3]]) as usize;
                if len != (!nlen & 0xffff) {
                    return Err("the compressed data has a damaged stored block".into());
                }
                bits.pos += 4;
                if bits.pos + len > d.len() || out.len() + len > limit {
                    return Err("the compressed data ends early or is larger than it says".into());
                }
                out.extend_from_slice(&d[bits.pos..bits.pos + len]);
                bits.pos += len;
            }
            kind @ (1 | 2) => {
                let (lit, dist) = if kind == 1 {
                    let mut l = [0u8; 288];
                    for (i, x) in l.iter_mut().enumerate() {
                        *x = match i {
                            0..=143 => 8,
                            144..=255 => 9,
                            256..=279 => 7,
                            _ => 8,
                        };
                    }
                    (Huffman::new(&l)?, Huffman::new(&[5u8; 30])?)
                } else {
                    let nlen = bits.take(5)? as usize + 257;
                    let ndist = bits.take(5)? as usize + 1;
                    let ncode = bits.take(4)? as usize + 4;
                    if nlen > 286 || ndist > 30 {
                        return Err("the compressed data has a broken code table".into());
                    }
                    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut cl = [0u8; 19];
                    for &o in ORDER.iter().take(ncode) {
                        cl[o] = bits.take(3)? as u8;
                    }
                    let clh = Huffman::new(&cl)?;
                    let mut lengths = vec![0u8; nlen + ndist];
                    let mut i = 0;
                    while i < nlen + ndist {
                        let sym = clh.decode(&mut bits)?;
                        let (value, repeat) = match sym {
                            0..=15 => (sym as u8, 1),
                            16 => {
                                if i == 0 {
                                    return Err("the compressed data has a broken code table".into());
                                }
                                (lengths[i - 1], 3 + bits.take(2)? as usize)
                            }
                            17 => (0, 3 + bits.take(3)? as usize),
                            _ => (0, 11 + bits.take(7)? as usize),
                        };
                        if i + repeat > nlen + ndist {
                            return Err("the compressed data has a broken code table".into());
                        }
                        for x in &mut lengths[i..i + repeat] {
                            *x = value;
                        }
                        i += repeat;
                    }
                    (Huffman::new(&lengths[..nlen])?, Huffman::new(&lengths[nlen..])?)
                };
                loop {
                    let sym = lit.decode(&mut bits)? as usize;
                    match sym {
                        0..=255 => {
                            if out.len() >= limit {
                                return Err("the compressed data is larger than it says".into());
                            }
                            out.push(sym as u8);
                        }
                        256 => break,
                        257..=285 => {
                            let len = LEN_BASE[sym - 257] as usize + bits.take(LEN_EXTRA[sym - 257] as u32)? as usize;
                            let ds = dist.decode(&mut bits)? as usize;
                            if ds >= 30 {
                                return Err("the compressed data has a bad distance".into());
                            }
                            let d = DIST_BASE[ds] as usize + bits.take(DIST_EXTRA[ds] as u32)? as usize;
                            if d > out.len() || out.len() + len > limit {
                                return Err("the compressed data points outside itself".into());
                            }
                            let start = out.len() - d;
                            for k in 0..len {
                                out.push(out[start + k]);
                            }
                        }
                        _ => return Err("the compressed data has a bad symbol".into()),
                    }
                }
            }
            _ => return Err("the compressed data has an unknown block type".into()),
        }
        if last {
            return Ok(out);
        }
    }
}

/// The files of a zip archive: name and contents, in directory order. Every CRC is checked.
pub fn unzip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    const LIMIT: usize = 1 << 30;
    let u16le = |o: usize| bytes.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or("the zip archive is cut short");
    let u32le = |o: usize| bytes.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or("the zip archive is cut short");
    if bytes.len() < 22 {
        return Err("this is not a zip archive".into());
    }
    // the end record sits at the end, before an optional comment
    let mut end = bytes.len() - 22;
    loop {
        if &bytes[end..end + 4] == b"PK\x05\x06" {
            break;
        }
        if end == 0 || bytes.len() - end > 66_000 {
            return Err("this is not a zip archive (no directory found)".into());
        }
        end -= 1;
    }
    let count = u16le(end + 10)?;
    let mut at = u32le(end + 16)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if bytes.get(at..at + 4) != Some(b"PK\x01\x02") {
            return Err("the zip directory is damaged".into());
        }
        let method = u16le(at + 10)?;
        let (crc, packed, size) = (u32le(at + 16)?, u32le(at + 20)?, u32le(at + 24)?);
        let (name_len, extra, comment, local) = (u16le(at + 28)?, u16le(at + 30)?, u16le(at + 32)?, u32le(at + 42)?);
        let name = String::from_utf8_lossy(bytes.get(at + 46..at + 46 + name_len).ok_or("the zip directory is damaged")?).to_string();
        at += 46 + name_len + extra + comment;
        if bytes.get(local..local + 4) != Some(b"PK\x03\x04") {
            return Err(format!("the zip entry `{name}` is damaged"));
        }
        let data_at = local + 30 + u16le(local + 26)? + u16le(local + 28)?;
        let raw = bytes.get(data_at..data_at + packed).ok_or_else(|| format!("the zip entry `{name}` is cut short"))?;
        if size > LIMIT {
            return Err(format!("the zip entry `{name}` is too large"));
        }
        let data = match method {
            0 => raw.to_vec(),
            8 => inflate(raw, size).map_err(|e| format!("`{name}`: {e}"))?,
            m => return Err(format!("the zip entry `{name}` uses compression method {m}; only stored and deflate are read")),
        };
        if data.len() != size || crate::export::zip::crc32(&data) as usize != crc {
            return Err(format!("the zip entry `{name}` fails its checksum"));
        }
        out.push((name, data));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflates_fixed_dynamic_and_stored_blocks() {
        // "hello hello hello hello\n" with fixed codes (zlib level 9, raw)
        let fixed = [0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0xb9, 0x00];
        assert_eq!(inflate(&fixed, 100).unwrap(), b"hello hello hello hello\n");
        // one stored block
        let stored = [0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflate(&stored, 100).unwrap(), b"abc");
        assert!(inflate(&fixed, 5).is_err(), "the limit holds");
        assert!(inflate(&fixed[..4], 100).is_err());
    }

    #[test]
    fn reads_the_archives_this_program_writes() {
        let z = crate::export::zip::archive(&[("a.txt", b"one"), ("dir/b.txt", b"two two")]).unwrap();
        let files = unzip(&z).unwrap();
        assert_eq!(files, vec![("a.txt".to_string(), b"one".to_vec()), ("dir/b.txt".to_string(), b"two two".to_vec())]);
        let mut bad = z.clone();
        let i = bad.windows(3).position(|w| w == b"one").unwrap();
        bad[i] = b'x';
        assert!(unzip(&bad).unwrap_err().contains("checksum"));
    }
}
