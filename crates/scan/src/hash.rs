//! A 128-bit content hash for cache keys and cache integrity. Not cryptographic.
//!
//! The input is cut into fixed 4 MiB blocks that are hashed independently (on several threads)
//! and then folded in order, so the digest does not depend on the number of threads.

const BLOCK: usize = 4 << 20;
const K1: u64 = 0x9E37_79B9_7F4A_7C15;
const K2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const K3: u64 = 0x1656_67B1_9E37_79F9;

#[inline]
fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^ (x >> 33)
}

fn block(bytes: &[u8], seed: u64) -> (u64, u64) {
    let (mut a, mut b, mut c, mut d) = (seed ^ K1, seed ^ K2, seed.wrapping_add(K3), seed.rotate_left(32) ^ K1);
    let mut chunks = bytes.chunks_exact(32);
    for ch in &mut chunks {
        let w = |i: usize| u64::from_le_bytes(ch[i..i + 8].try_into().unwrap());
        a = (a ^ w(0)).wrapping_mul(K1).rotate_left(31);
        b = (b ^ w(8)).wrapping_mul(K2).rotate_left(29);
        c = (c ^ w(16)).wrapping_mul(K3).rotate_left(27);
        d = (d ^ w(24)).wrapping_mul(K1).rotate_left(33);
        a ^= d;
        c ^= b;
    }
    let mut tail = [0u8; 32];
    let rest = chunks.remainder();
    tail[..rest.len()].copy_from_slice(rest);
    for i in 0..4 {
        let w = u64::from_le_bytes(tail[8 * i..8 * i + 8].try_into().unwrap());
        a = (a ^ w).wrapping_mul(K1).rotate_left(31) ^ b;
        b = (b ^ a).wrapping_mul(K2).rotate_left(29) ^ c;
        c = c.wrapping_add(d).rotate_left(27).wrapping_mul(K3);
        d ^= a;
    }
    let n = bytes.len() as u64;
    (mix(a ^ c ^ n), mix(b ^ d ^ n.rotate_left(32) ^ K3))
}

/// 128-bit digest of `bytes`.
pub fn hash128(bytes: &[u8]) -> [u8; 16] {
    let blocks: Vec<&[u8]> = bytes.chunks(BLOCK).collect();
    let threads = std::thread::available_parallelism().map_or(1, |x| x.get()).min(blocks.len().max(1));
    let mut digests = vec![(0u64, 0u64); blocks.len()];
    if threads <= 1 {
        for (i, b) in blocks.iter().enumerate() {
            digests[i] = block(b, i as u64);
        }
    } else {
        let per = blocks.len().div_ceil(threads);
        std::thread::scope(|s| {
            for (k, out) in digests.chunks_mut(per).enumerate() {
                let blocks = &blocks;
                s.spawn(move || {
                    for (j, o) in out.iter_mut().enumerate() {
                        let i = k * per + j;
                        *o = block(blocks[i], i as u64);
                    }
                });
            }
        });
    }
    let (mut a, mut b) = (K1 ^ bytes.len() as u64, K2);
    for (x, y) in digests {
        a = mix(a ^ x).wrapping_add(b.rotate_left(17));
        b = mix(b ^ y).wrapping_add(a.rotate_left(41));
    }
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&mix(a).to_le_bytes());
    out[8..].copy_from_slice(&mix(b ^ a).to_le_bytes());
    out
}

pub fn hex(h: &[u8; 16]) -> String {
    h.iter().map(|b| format!("{b:02x}")).collect()
}
