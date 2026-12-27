//! The PostScript-outline reader on a hand-made `CFF ` table, so that it is
//! tested on machines without such fonts too.
mod common;
use common::Rng;
use reopenscad_shapes::font::cff::{Cff, Contour, Seg};

fn num(v: f64) -> Vec<u8> {
    if v.fract() != 0.0 {
        let mut o = vec![255];
        o.extend(((v * 65536.0).round() as i32).to_be_bytes());
        o
    } else if (-107.0..=107.0).contains(&v) {
        vec![(v as i32 + 139) as u8]
    } else {
        let mut o = vec![28];
        o.extend((v as i16).to_be_bytes());
        o
    }
}
fn prog(parts: &[(&[f64], &[u8])]) -> Vec<u8> {
    let mut o = Vec::new();
    for (nums, op) in parts {
        for n in *nums {
            o.extend(num(*n));
        }
        o.extend(*op);
    }
    o
}
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut o = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return o;
    }
    o.push(2);
    let mut at = 1u16;
    o.extend(at.to_be_bytes());
    for i in items {
        at += i.len() as u16;
        o.extend(at.to_be_bytes());
    }
    for i in items {
        o.extend(i);
    }
    o
}
fn int5(v: usize) -> Vec<u8> {
    let mut o = vec![29];
    o.extend((v as i32).to_be_bytes());
    o
}

const K: f64 = 55.25; // close to the circle constant, exact in 16.16

fn table() -> Vec<u8> {
    let glyphs = vec![
        prog(&[(&[], &[14])]),
        // a square, with a width in front and alternating h/v lines
        prog(&[(&[50.0, 100.0, 100.0], &[21]), (&[200.0, 200.0, -200.0], &[6]), (&[], &[14])]),
        // hints, a mask whose byte looks like `endchar`, both kinds of subroutine
        prog(&[
            (&[10.0, 20.0], &[18]),
            (&[30.0, 40.0], &[19, 14]),
            (&[0.0, 0.0], &[21]),
            (&[-107.0], &[29]),
            (&[-107.0], &[10]),
            (&[], &[20, 14]),
            (&[-100.0, 0.0], &[5]),
            (&[], &[14]),
        ]),
        // a circle from four curves in three different operators
        prog(&[
            (&[100.0], &[22]),
            (&[K, K - 100.0, 100.0 - K, -K, -K, K - 100.0, K - 100.0, -K], &[30]),
            (&[-K, 100.0 - K, K - 100.0, K], &[30]),
            (&[K, 0.0, 100.0 - K, 100.0 - K, 0.0, K], &[8]),
            (&[], &[14]),
        ]),
        // hflex, then a line and a curve in one operator
        prog(&[
            (&[7.0], &[4]),
            (&[10.0, 20.0, 30.0, 10.0, 10.0, 20.0, 10.0], &[12, 34]),
            (&[0.0, -50.0, -10.0, 0.0, -30.0, 10.0, -40.0, 0.0], &[25]),
            (&[], &[14]),
        ]),
    ];
    let gsubrs = vec![prog(&[(&[100.0, 0.0], &[5]), (&[], &[11])])];
    let lsubrs = vec![prog(&[(&[0.0, 100.0], &[5]), (&[], &[11])])];
    let header = vec![1, 0, 4, 1];
    let names = index(&[b"T".to_vec()]);
    let strings = index(&[]);
    let gs = index(&gsubrs);
    let cs = index(&glyphs);
    let private = prog(&[(&[1.0], &[19])]);
    let private_len = private.len();
    let top_len = 6 + 11;
    let top_index_len = 2 + 1 + 4 + top_len;
    let cs_at = header.len() + names.len() + top_index_len + strings.len() + gs.len();
    let private_at = cs_at + cs.len();
    let mut top = int5(cs_at);
    top.push(17);
    top.extend(int5(private_len));
    top.extend(int5(private_at));
    top.push(18);
    assert_eq!(top.len(), top_len);
    let mut t = header;
    t.extend(names);
    t.extend(index(&[top]));
    t.extend(strings);
    t.extend(gs);
    t.extend(cs);
    // Subrs offset counts from the start of the Private DICT
    t.extend(prog(&[(&[private_len as f64], &[19])]));
    t.extend(index(&lsubrs));
    t
}

fn area(cs: &[Contour]) -> f64 {
    let cr = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - q[0] * p[1];
    let mut a = 0.0;
    for c in cs {
        let mut cur = c.start;
        for s in &c.segs {
            match *s {
                Seg::Line(p) => {
                    a += 0.5 * cr(cur, p);
                    cur = p;
                }
                Seg::Cubic(x, y, p) => {
                    a += (6.0 * cr(cur, x) + 3.0 * cr(cur, y) + cr(cur, p) + 3.0 * cr(x, y) + 3.0 * cr(x, p) + 6.0 * cr(y, p)) / 20.0;
                    cur = p;
                }
            }
        }
        a += 0.5 * cr(cur, c.start);
    }
    a
}

#[test]
fn charstrings() {
    let t = table();
    // the table may sit anywhere in the file
    let mut file = vec![0xaa; 37];
    file.extend(&t);
    file.extend([0x55; 9]);
    let cff = Cff::parse(&file, (37, t.len())).expect("parses");
    assert_eq!(cff.glyph_count(), 5);
    assert_eq!(cff.outline(&file, 0).unwrap(), vec![]);
    let sq = cff.outline(&file, 1).unwrap();
    assert_eq!(sq, vec![Contour { start: [100.0, 100.0], segs: vec![Seg::Line([300.0, 100.0]), Seg::Line([300.0, 300.0]), Seg::Line([100.0, 300.0])] }]);
    let sub = cff.outline(&file, 2).unwrap();
    assert_eq!(sub, vec![Contour { start: [0.0, 0.0], segs: vec![Seg::Line([100.0, 0.0]), Seg::Line([100.0, 100.0]), Seg::Line([0.0, 100.0])] }]);
    let circle = cff.outline(&file, 3).unwrap();
    assert_eq!((circle.len(), circle[0].segs.len(), circle[0].start), (1, 4, [100.0, 0.0]));
    assert_eq!(circle[0].segs[0], Seg::Cubic([100.0, K], [K, 100.0], [0.0, 100.0]));
    assert_eq!(circle[0].segs[1], Seg::Cubic([-K, 100.0], [-100.0, K], [-100.0, 0.0]));
    assert_eq!(circle[0].segs[2], Seg::Cubic([-100.0, -K], [-K, -100.0], [0.0, -100.0]));
    assert_eq!(circle[0].segs[3], Seg::Cubic([K, -100.0], [100.0, -K], [100.0, 0.0]));
    assert!((area(&circle) / (std::f64::consts::PI * 1e4) - 1.0).abs() < 1e-3);
    let flex = cff.outline(&file, 4).unwrap();
    assert_eq!(
        flex[0],
        Contour {
            start: [0.0, 7.0],
            segs: vec![
                Seg::Cubic([10.0, 7.0], [30.0, 37.0], [40.0, 37.0]),
                Seg::Cubic([50.0, 37.0], [70.0, 7.0], [80.0, 7.0]),
                Seg::Line([80.0, -43.0]),
                Seg::Cubic([70.0, -43.0], [40.0, -33.0], [0.0, -33.0]),
            ]
        }
    );
    assert!(cff.outline(&file, 5).is_none());
}

/// Damaged tables: any answer, but no panic and no endless loop.
#[test]
fn damaged() {
    let t = table();
    for cut in 0..t.len() {
        if let Some(c) = Cff::parse(&t[..cut], (0, cut)) {
            for g in 0..8 {
                let _ = c.outline(&t[..cut], g);
            }
        }
    }
    let mut rng = Rng::new(5);
    let mut parsed = 0;
    for _ in 0..200_000 {
        let mut d = t.clone();
        for _ in 0..1 + rng.below(3) {
            let at = rng.below(d.len() as u64) as usize;
            d[at] = rng.below(256) as u8;
        }
        if let Some(c) = Cff::parse(&d, (0, d.len())) {
            parsed += 1;
            for g in 0..6 {
                let _ = c.outline(&d, g);
            }
        }
    }
    assert!(parsed > 1000);
    // a subroutine that calls itself
    let mut d = t.clone();
    let needle = prog(&[(&[100.0, 0.0], &[5]), (&[], &[11])]);
    let at = d.windows(needle.len()).position(|w| w == needle.as_slice()).unwrap();
    d[at] = 32; // -107
    d[at + 1] = 29; // callgsubr
    let c = Cff::parse(&d, (0, d.len())).unwrap();
    assert!(c.outline(&d, 2).is_none());
}
