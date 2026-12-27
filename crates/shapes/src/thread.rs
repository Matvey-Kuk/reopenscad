//! `thread(d, pitch, h, fit=, internal=)`: a screw thread as one directly
//! built closed solid.
//!
//! # Profile
//!
//! The ISO metric basic profile: flanks at 60 degrees to each other, a flat
//! of `pitch / 8` at the major diameter `d` and a flat of `pitch / 4` at the
//! minor diameter `d - 1.0825 * pitch`.
//!
//! * External (`internal = false`): a threaded rod.
//! * Internal (`internal = true`): the solid to subtract to make a threaded
//!   hole. It has the same profile, so a bolt fits it exactly at `fit = 0`.
//!
//! `fit` is a radial clearance: every radius of an external thread is
//! `fit` smaller than the basic profile, every radius of an internal one
//! `fit` larger. A bolt and a hole made with the same `fit` are therefore
//! `2 * fit` apart radially (and `2 * fit * cos 30` square to the flanks).
//!
//! The default is [`default_thread_fit`]: `min(0.2, 0.135 * pitch)`. From
//! a pitch of 1.5 mm up that is [`THREAD_FIT`], 0.2 mm: bolt and hole from
//! an FDM printer with a 0.4 mm nozzle then turn freely by hand. Finer
//! threads are shallower than twice that (an M3x0.5 thread is 0.27 mm
//! deep), so their clearance shrinks with the pitch: a bolt and a hole
//! that both use the default always overlap radially by at least half the
//! thread depth (`depth - 2 * fit >= 0.2713 * pitch`), so the bolt cannot
//! be pulled straight out. [`ThreadParams::engagement_with`] gives that
//! overlap for any pair. Use 0 for a thread that mates with a bought metal
//! part, more for a coarse nozzle.
//!
//! # Shape of the mesh
//!
//! The surface is cut by the planes `z = 0` and `z = h`, so the ends are
//! flat and the thread simply runs out through them as on a sawn-off bolt.
//! `lead_in` adds a 45 degree chamfer at an end, in mm of radius: an
//! external thread tapers down by that much towards its end, an internal
//! one opens up by that much from its minor radius, which is what makes a
//! printed bolt start easily.
//!
//! There are as many meridians (steps around) as a `cylinder` of the major
//! radius has at the same `$fe`/`$fn`, at the same angles: the crest points
//! of a rod and the root points of a hole are bit for bit the points of
//! that cylinder in X and Y. On every meridian the mesh has only the
//! corners of the profile (four per pitch), the points where a lead-in
//! cone crosses it, and the two ends. Neighbouring meridians are joined
//! corner to corner, so crest and root are flat facets of a cylinder and
//! each flank is one strip of well-shaped triangles along the helix: 8
//! triangles per pitch and meridian.
//!
//! Nothing is small: a corner or crossing closer to an end plane (or to a
//! stronger neighbour on its meridian) than half the rise from one
//! meridian to the next is left out, which moves the surface there by
//! less than that rise. Where the thread runs out through an end plane the
//! triangles are as pointed as the helix angle makes them, not more than
//! about five times so. The ends are closed with rings of points that
//! halve in number as they halve in radius, not with a fan from the axis.

use crate::error::{finite, Result, ShapeError};
use crate::shape2d::fmt_num;
use crate::tess::{sincos_frac, Tess};
use crate::transform::V3;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// Largest default radial clearance of a thread, in mm: the default for
/// pitches from 1.5 mm up. See [`default_thread_fit`].
pub const THREAD_FIT: f64 = 0.2;

/// Share of the pitch the default clearance may take, so that two default
/// threads keep half their depth in each other.
const FIT_PER_PITCH: f64 = 0.135;

/// The default radial clearance for a thread of this pitch:
/// `min(THREAD_FIT, 0.135 * pitch)`. A bolt and a hole that both use it
/// overlap radially by `depth - 2 * fit`, which is at least half the
/// thread depth (M3x0.5: fit 0.0675, overlap 0.136 of 0.271 mm; M8x1.25:
/// fit 0.169, overlap 0.339 of 0.677; M16x2: fit 0.2, overlap 0.683 of
/// 1.083).
pub fn default_thread_fit(pitch: f64) -> f64 {
    if pitch > 0.0 {
        THREAD_FIT.min(FIT_PER_PITCH * pitch)
    } else {
        THREAD_FIT
    }
}

/// `thread(d, pitch, h, fit=, internal=, starts=, left=, lead_in=)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThreadParams {
    /// Nominal (major) diameter, as in "M8".
    pub d: f64,
    /// Distance between neighbouring crests.
    pub pitch: f64,
    /// Length along Z; the thread stands on the XY plane.
    pub h: f64,
    /// Radial clearance, see the module text. May be negative (interference).
    pub fit: f64,
    /// The cutter for a threaded hole instead of a rod.
    pub internal: bool,
    /// Number of separate helices. The lead is `starts * pitch`.
    pub starts: u32,
    /// Left-hand thread.
    pub left: bool,
    /// 45 degree lead-in chamfer `[bottom, top]`, in mm of radius.
    pub lead_in: [f64; 2],
}

impl ThreadParams {
    pub fn new(d: f64, pitch: f64, h: f64) -> Self {
        ThreadParams { d, pitch, h, fit: default_thread_fit(pitch), internal: false, starts: 1, left: false, lead_in: [0.0; 2] }
    }
    pub fn fit(mut self, fit: f64) -> Self {
        self.fit = fit;
        self
    }
    pub fn internal(mut self, internal: bool) -> Self {
        self.internal = internal;
        self
    }
    pub fn starts(mut self, starts: u32) -> Self {
        self.starts = starts;
        self
    }
    pub fn left(mut self, left: bool) -> Self {
        self.left = left;
        self
    }
    pub fn lead_in(mut self, bottom: f64, top: f64) -> Self {
        self.lead_in = [bottom, top];
        self
    }

    /// Depth of the basic profile: `5/8` of the height of the sharp
    /// triangle, `0.54127 * pitch`.
    pub fn depth(&self) -> f64 {
        0.625 * self.pitch * 3f64.sqrt() / 2.0
    }
    /// Largest radius of this thread (the crest of a rod, the root of a hole).
    pub fn major_radius(&self) -> f64 {
        self.d / 2.0 + if self.internal { self.fit } else { -self.fit }
    }
    /// Smallest radius of this thread.
    pub fn minor_radius(&self) -> f64 {
        self.major_radius() - self.depth()
    }
    /// How far this thread and its counterpart reach into each other,
    /// radially, in mm: the crest radius of the external one minus the
    /// smallest radius of the hole. Positive: the bolt cannot be pulled
    /// straight out of the hole. Zero or negative: it slides out (the
    /// clearances are larger than the thread is deep, or the diameters do
    /// not belong together).
    ///
    /// One of the two must be internal and the other external; for two of
    /// a kind the answer is negative infinity. Only radii are compared:
    /// pitch, starts and hand must agree for the pair to turn at all.
    pub fn engagement_with(&self, other: &ThreadParams) -> f64 {
        let (bolt, hole) = match (self.internal, other.internal) {
            (false, true) => (self, other),
            (true, false) => (other, self),
            _ => return f64::NEG_INFINITY,
        };
        bolt.major_radius() - hole.minor_radius()
    }
    /// Volume of the true (unfaceted) thread without lead-in.
    pub fn volume(&self) -> f64 {
        let (a, b) = (self.major_radius(), self.minor_radius());
        // mean of r^2 over one pitch: crest 1/8, root 1/4, two flanks 5/16 each
        let mean = a * a / 8.0 + b * b / 4.0 + 0.625 * (a * a + a * b + b * b) / 3.0;
        std::f64::consts::PI * self.h * mean
    }
}

pub fn thread(p: &ThreadParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    crate::error::positive("thread d", p.d)?;
    crate::error::positive("thread pitch", p.pitch)?;
    crate::error::positive("thread h", p.h)?;
    finite("thread fit", p.fit)?;
    crate::error::non_negative("thread lead_in", p.lead_in[0])?;
    crate::error::non_negative("thread lead_in", p.lead_in[1])?;
    if p.starts == 0 || p.starts > 64 {
        return Err(ShapeError::param(format!("thread starts must be 1 to 64, got {}", p.starts)));
    }
    let (r_max, r_min) = (p.major_radius(), p.minor_radius());
    if !(r_min > 0.0) {
        return Err(ShapeError::param(format!(
            "thread: pitch {} is too coarse for d = {}{}: the thread would be {} mm deep and leave no core",
            fmt_num(p.pitch),
            fmt_num(p.d),
            if p.fit != 0.0 { format!(" with fit = {}", fmt_num(p.fit)) } else { String::new() },
            fmt_num(p.depth())
        )));
    }
    if p.lead_in[0] + p.lead_in[1] > p.h * (1.0 + 1e-9) {
        return Err(ShapeError::param(format!(
            "thread lead_in does not fit: bottom and top need {} mm together but h is {}",
            fmt_num(p.lead_in[0] + p.lead_in[1]),
            fmt_num(p.h)
        )));
    }
    let depth = p.depth();
    // a lead-in never goes past the core of a rod (or the root of a hole)
    let limit = if p.internal { depth } else { r_max * 0.75 };
    for c in p.lead_in {
        if c > limit * (1.0 + 1e-9) {
            return Err(ShapeError::param(format!(
                "thread lead_in {} is too large here; at most {}",
                fmt_num(c),
                fmt_num(limit)
            )));
        }
    }
    // as many steps around as a cylinder of that radius: crests (and the
    // points of a hole's root) are the very points `cylinder` makes
    let n = tess.segments(r_max) as u64;
    let lead = p.pitch * p.starts as f64;
    if p.h / p.pitch * 10.0 * n as f64 + (n * n) as f64 > (u32::MAX / 8) as f64 {
        return Err(crate::revolve::too_many());
    }
    let hand = if p.left { -1.0 } else { 1.0 };
    // nothing on a meridian is closer to its neighbour than this
    let tau = (0.5 * lead / n as f64).min(p.pitch / 32.0).max(1e-4_f64.min(p.pitch / 32.0));
    let sigma = if p.internal { -1.0 } else { 1.0 };
    // the cone of a lead-in as radius over height; `sigma * (r - cone) > 0` is cut away
    let cone = |e: usize, z: f64| -> f64 {
        let dist = if e == 0 { z } else { p.h - z };
        if p.internal {
            r_min + p.lead_in[e] - dist
        } else {
            r_max - p.lead_in[e] + dist
        }
    };
    let active = [p.lead_in[0] > 0.0, p.lead_in[1] > 0.0];
    let clip = |z: f64, r: f64| -> f64 {
        let mut r = r;
        for e in 0..2 {
            if active[e] {
                r = if p.internal { r.max(cone(e, z)) } else { r.min(cone(e, z)) };
            }
        }
        r
    };
    const BOTTOM: (i64, u8) = (i64::MIN, 0);
    const TOP: (i64, u8) = (i64::MAX, 0);
    const CORNERS: [(f64, bool); 4] = [(-6.0, false), (-1.0, true), (1.0, true), (6.0, false)];
    struct Node {
        key: (i64, u8),
        z: f64,
        r: f64,
    }
    let mut verts: Vec<V3> = Vec::new();
    // per meridian: the keys of its points, bottom to top, and the index of the first
    let mut keys: Vec<Vec<(i64, u8)>> = Vec::with_capacity(n as usize);
    let mut first: Vec<u32> = Vec::with_capacity(n as usize);
    let mut prof: Vec<(i64, f64, f64)> = Vec::new();
    let mut chain: Vec<Node> = Vec::new();
    for i in 0..n {
        // the profile along this meridian: corner `s` of the helix is at
        // `pitch * v / 16 + shift`, with v = 16 k + (-6, -1, 1, 6)
        let shift = hand * lead * i as f64 / n as f64;
        let k_lo = ((-shift) / p.pitch).floor() as i64 - 1;
        let k_hi = ((p.h - shift) / p.pitch).ceil() as i64 + 1;
        prof.clear();
        for k in k_lo..=k_hi {
            for (j, (v, crest)) in CORNERS.iter().enumerate() {
                let z = p.pitch * (16.0 * k as f64 + v) / 16.0 + shift;
                prof.push((4 * k + j as i64, z, if *crest { r_max } else { r_min }));
            }
        }
        let at = |z: f64| -> f64 {
            let t = prof.partition_point(|c| c.1 <= z).clamp(1, prof.len() - 1);
            let (a, b) = (prof[t - 1], prof[t]);
            let r = if a.2 == b.2 { a.2 } else { a.2 + (b.2 - a.2) * ((z - a.1) / (b.1 - a.1)).clamp(0.0, 1.0) };
            clip(z, r)
        };
        chain.clear();
        chain.push(Node { key: BOTTOM, z: 0.0, r: at(0.0) });
        for w in prof.windows(2) {
            let (a, b) = (w[0], w[1]);
            let cut = |e: usize, z: f64, r: f64| sigma * (r - cone(e, z));
            if a.1 > 0.0 && a.1 < p.h && (0..2).all(|e| !active[e] || cut(e, a.1, a.2) <= 0.0) {
                chain.push(Node { key: (2 * a.0, 0), z: a.1, r: a.2 });
            }
            for e in 0..2 {
                if !active[e] {
                    continue;
                }
                let (ga, gb) = (cut(e, a.1, a.2), cut(e, b.1, b.2));
                if ga * gb < 0.0 {
                    let z = a.1 + (b.1 - a.1) * (ga / (ga - gb));
                    if z > a.1 && z < b.1 && z > 0.0 && z < p.h {
                        chain.push(Node { key: (2 * a.0 + 1, e as u8), z, r: cone(e, z) });
                    }
                }
            }
        }
        chain.push(Node { key: TOP, z: p.h, r: at(p.h) });
        // thin out: an end beats a corner beats a crossing
        let rank = |k: (i64, u8)| if k == BOTTOM || k == TOP { 3 } else if k.0 % 2 == 0 { 2 } else { 1 };
        let mut kept: Vec<usize> = Vec::with_capacity(chain.len());
        for (c, node) in chain.iter().enumerate() {
            match kept.last().copied() {
                Some(l) if node.z - chain[l].z < tau => {
                    if rank(node.key) > rank(chain[l].key) {
                        kept.pop();
                        // (the one before is at least `tau` below the one just dropped)
                        while kept.last().is_some_and(|q| node.z - chain[*q].z < tau) {
                            kept.pop();
                        }
                        kept.push(c);
                    }
                }
                _ => kept.push(c),
            }
        }
        let (c, sn) = sincos_frac(i, n);
        first.push(verts.len() as u32);
        keys.push(kept.iter().map(|c| chain[*c].key).collect());
        for &q in &kept {
            let node = &chain[q];
            verts.push([node.r * c + 0.0, node.r * sn + 0.0, node.z]);
        }
    }
    let dist2 = |a: u32, b: u32| -> f64 {
        let (p, q) = (verts[a as usize], verts[b as usize]);
        (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)
    };
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(verts.len() * 2 + (n * n / 4) as usize);
    // ---- the skin: between each meridian and the next ----
    // Points with the same key are joined (the edges of crest and root run
    // along the helix); what lies between two such rungs is zipped up with
    // the shorter diagonal first.
    let turn = 2 * 4 * p.starts as i64 * if p.left { -1 } else { 1 };
    for i in 0..n as usize {
        let j = (i + 1) % n as usize;
        let (kl, kr) = (&keys[i], &keys[j]);
        // across the seam the first meridian is one turn on: its corner
        // `s` is corner `s - 4 starts` (right hand) of the count so far
        let right = |b: usize| -> (i64, u8) {
            let k = kr[b];
            if j == 0 && k != BOTTOM && k != TOP {
                (k.0 - turn, k.1)
            } else {
                k
            }
        };
        let (l0, r0) = (first[i], first[j]);
        let (mut a, mut b) = (0usize, 0usize);
        let (mut sa, mut sb) = (1usize, 1usize);
        loop {
            // the next rung
            let (ea, eb) = loop {
                if sa == kl.len() - 1 || sb == kr.len() - 1 {
                    break (kl.len() - 1, kr.len() - 1);
                }
                let (x, y) = (kl[sa], right(sb));
                if x == y {
                    break (sa, sb);
                } else if x < y {
                    sa += 1;
                } else {
                    sb += 1;
                }
            };
            while a < ea || b < eb {
                let left = if a == ea {
                    false
                } else if b == eb {
                    true
                } else {
                    dist2(l0 + a as u32 + 1, r0 + b as u32) <= dist2(l0 + a as u32, r0 + b as u32 + 1)
                };
                if left {
                    tris.push([l0 + a as u32, r0 + b as u32, l0 + a as u32 + 1]);
                    a += 1;
                } else {
                    tris.push([l0 + a as u32, r0 + b as u32, r0 + b as u32 + 1]);
                    b += 1;
                }
            }
            if ea == kl.len() - 1 {
                break;
            }
            sa = ea + 1;
            sb = eb + 1;
        }
    }
    // ---- the ends: rings that halve in number as they halve in size ----
    let n32 = n as u32;
    for top in [false, true] {
        let outline: Vec<u32> = (0..n as usize).map(|i| if top { first[i] + keys[i].len() as u32 - 1 } else { first[i] }).collect();
        let z = if top { p.h } else { 0.0 };
        let mut low = f64::INFINITY;
        for &v in &outline {
            low = low.min(verts[v as usize][0].hypot(verts[v as usize][1]));
        }
        let mut tri = |x: u32, y: u32, w: u32| tris.push(if top { [x, y, w] } else { [x, w, y] });
        let mut ring = outline;
        let mut m = n32;
        let mut rho = low;
        while m > 8 {
            // rings of `m` points down to half the radius, about 2.5 edges apart
            let count = ((m as f64 / 23.6).round() as u32).max(1);
            for c in 1..=count {
                let radius = rho - 0.5 * rho * c as f64 / count as f64;
                let m2 = if c == count { m.div_ceil(2).max(6) } else { m };
                let start = verts.len() as u32;
                for k in 0..m2 {
                    let (cs, sn) = sincos_frac(k as u64, m2 as u64);
                    verts.push([radius * cs + 0.0, radius * sn + 0.0, z]);
                }
                // zip the two rings by angle
                let (mut a, mut b) = (0u32, 0u32);
                while a < m || b < m2 {
                    // the next point of the outer ring is at (a + 1) / m of the turn
                    let outer = b == m2 || (a < m && (a as u64 + 1) * m2 as u64 <= (b as u64 + 1) * m as u64);
                    if outer {
                        tri(ring[a as usize], ring[((a + 1) % m) as usize], start + b % m2);
                        a += 1;
                    } else {
                        tri(ring[(a % m) as usize], start + (b + 1) % m2, start + b);
                        b += 1;
                    }
                }
                ring = (start..start + m2).collect();
                m = m2;
            }
            rho *= 0.5;
        }
        let centre = verts.len() as u32;
        verts.push([0.0, 0.0, z]);
        for k in 0..m {
            tri(centre, ring[k as usize], ring[((k + 1) % m) as usize]);
        }
    }
    let mesh = Mesh { verts, src: vec![src; tris.len()], tris };
    // Facets between two meridians join points at different heights. With
    // a steep lead on very few facets they can run into each other: in
    // 30000 random threads that happened only where the rise from one
    // meridian to the next was over 2.4 times the core radius. Ordinary
    // threads are a hundred times below that; from a quarter of the core
    // radius on, the mesh is tested exactly.
    if lead / n as f64 <= 0.25 * r_min {
        return Ok(mesh);
    }
    crate::selfx::refuse_crossing(mesh, "thread", "the lead is too steep for so few facets around; use a finer $fe or a larger $fn, or fewer starts")
}
