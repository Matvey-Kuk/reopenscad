//! Seeded random acceptance tests of the boolean kernel.
//!
//! `fuzz_subset` runs on every `cargo test`. The full run of 100,000 pairs
//! is `cargo test --release -p reopenscad-geom --test fuzz -- --ignored`, or
//! `cargo run --release -p reopenscad-geom --example fuzz -- --pairs 100000`
//! for a report with timings and worst cases.
//!
//! Every case checks, for a pair of solids: union, intersection and
//! difference are valid closed meshes; vol(A) + vol(B) = vol(A∪B) + vol(A∩B)
//! and vol(A−B) = vol(A) − vol(A∩B) within rounding; and random sample
//! points are inside each result exactly when the operands say so.

use reopenscad_geom::testkit::{fuzz_case, fuzz_design, fuzz_screw, random_pair, FuzzFailure, FuzzStats, Rng};
use reopenscad_geom::{boolean, Op};

fn report(f: &FuzzFailure) -> String {
    format!(
        "case {} ({}, step {}): {:?}\n  operands: {} and {} triangles; replay with `--example fuzz -- --case {}`",
        f.seed,
        f.family,
        f.step,
        f.failure,
        f.a.tris.len(),
        f.b.tris.len(),
        f.seed
    )
}

/// Runs cases `first..` until `pairs` pairs were checked.
fn run(first: u64, pairs: u64, threads: u64) -> FuzzStats {
    let next = std::sync::atomic::AtomicU64::new(first);
    let done = std::sync::atomic::AtomicU64::new(0);
    let failures = std::sync::Mutex::new(Vec::<String>::new());
    let total = std::sync::Mutex::new(FuzzStats::default());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                use std::sync::atomic::Ordering::Relaxed;
                let mut stats = FuzzStats::default();
                while done.load(Relaxed) < pairs && failures.lock().unwrap().len() < 5 {
                    let seed = next.fetch_add(1, Relaxed);
                    let before = stats.pairs;
                    if let Err(f) = fuzz_case(seed, &mut stats) {
                        failures.lock().unwrap().push(report(&f));
                    }
                    done.fetch_add(stats.pairs - before, Relaxed);
                }
                total.lock().unwrap().merge(&stats);
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{} failing case(s):\n{}", failures.len(), failures.join("\n"));
    total.into_inner().unwrap()
}

fn threads() -> u64 {
    std::thread::available_parallelism().map_or(4, |n| n.get() as u64)
}

#[test]
fn fuzz_subset() {
    // Small enough for an unoptimised build.
    let pairs = if cfg!(debug_assertions) { 250 } else { 3000 };
    let stats = run(1_000_000, pairs, threads());
    assert!(stats.pairs >= pairs);
    assert!(stats.by_family.len() >= 8, "all families should occur: {:?}", stats.by_family);
}

/// Cases that failed at some time while the kernel was written (open
/// seams from a corner on an edge, triangles crossing by a hair where
/// two cuts all but met, halves of one cut that no longer fitted each
/// other). They are numbers for the generator: a change to the generator
/// gives them other solids, and they then test something else.
#[test]
fn cases_that_once_failed() {
    let cases: &[u64] = if cfg!(debug_assertions) {
        &[2026000021285, 31337000220219, 60606000438880]
    } else {
        &[
            // (A hollow that touches the wall round it in a corner: it
            // has something around it.)
            31415926219912223,
            31415926219918503,
            27182818190300645,
            27182818190308562,
            2000005653,
            4000006717,
            1000218,
            1000605,
            1000607,
            2026000018000,
            2026000021285,
            7919000064249,
            31337000220219,
            31337000221175,
            4242000040765,
            60606000438880,
            1225000024583,
        ]
    };
    let mut stats = FuzzStats::default();
    for &case in cases {
        if let Err(f) = fuzz_case(case, &mut stats) {
            panic!("{}", report(&f));
        }
    }
}

/// Designs whose result is known in advance (see `fuzz_design`): no
/// operation refused, one body, volume and area as derived by hand.
#[test]
fn designs_with_a_known_result() {
    let n = if cfg!(debug_assertions) { 40 } else { 600 };
    let mut stats = FuzzStats::default();
    for case in 5_000_000..5_000_000 + n {
        if let Err(f) = fuzz_design(case, &mut stats) {
            panic!("{}", report(&f));
        }
    }
    assert!(stats.designs_by_kind.len() == 4, "all kinds should occur: {:?}", stats.designs_by_kind);
    assert_eq!(stats.design_refused, 0);
}

/// Screw threads against planes through their axis, slabs, boxes and
/// bars, and the nut cut the same way (see `fuzz_screw`): nothing
/// refused, no shell inside out, the volumes as they must be.
#[test]
fn screws_cut() {
    let n = if cfg!(debug_assertions) { 12 } else { 400 };
    let mut stats = FuzzStats::default();
    // (And three that were refused once: a face filled anew with a
    // triangle of three points in a line.)
    for case in (9_000_000..9_000_000 + n).chain([5000001806, 5000001873, 5000002007]) {
        if let Err(f) = fuzz_screw(case, &mut stats) {
            panic!("{}", report(&f));
        }
    }
    // (The few cases of a debug run need not have every kind.)
    assert!(cfg!(debug_assertions) || stats.designs_by_kind.len() == 4, "all kinds should occur: {:?}", stats.designs_by_kind);
    assert_eq!(stats.design_refused, 0);
}

/// Designs that were refused or came out wrong at some time: a tooth
/// left lying on its flat unjoined, a segment of a ring whose seam face
/// was divided the other way round than its neighbour's, a ball or a
/// ring resting on the floor of the block it was cut from.
#[test]
fn designs_that_once_failed() {
    let cases: &[u64] =
        if cfg!(debug_assertions) { &[77000003626, 77000019426] } else { &[77000003626, 77000000540, 77000004138, 77000009987, 77000019426, 77000019695, 123000003672, 4711000033413, 4711000059771] };
    let mut stats = FuzzStats::default();
    for &case in cases {
        if let Err(f) = fuzz_design(case, &mut stats) {
            panic!("{}", report(&f));
        }
    }
}

#[test]
#[ignore = "the full acceptance run; use --release"]
fn fuzz_100k() {
    let stats = run(1_000_000, 100_000, threads());
    println!("{stats:#?}");
}

/// The same operands give the same result bit for bit, also when other
/// threads are busy with other operations.
#[test]
fn deterministic() {
    let reference: Vec<_> = (0..40u64)
        .map(|k| {
            let (_, a, b) = random_pair(&mut Rng::new(500 + k));
            [Op::Union, Op::Difference, Op::Intersection].map(|op| boolean(&a, &b, op).ok())
        })
        .collect();
    std::thread::scope(|s| {
        for t in 0..4u64 {
            let reference = &reference;
            s.spawn(move || {
                for k in (0..40u64).rev() {
                    let k = (k + 10 * t) % 40;
                    let (_, a, b) = random_pair(&mut Rng::new(500 + k));
                    for (i, op) in [Op::Union, Op::Difference, Op::Intersection].into_iter().enumerate() {
                        let again = boolean(&a, &b, op).ok();
                        let (x, y) = (again.as_ref(), reference[k as usize][i].as_ref());
                        assert_eq!(x.is_some(), y.is_some());
                        if let (Some(x), Some(y)) = (x, y) {
                            assert_eq!(x.tris, y.tris);
                            assert_eq!(x.src, y.src);
                            let bits = |m: &reopenscad_geom::Mesh| -> Vec<[u64; 3]> {
                                m.verts.iter().map(|v| v.map(f64::to_bits)).collect()
                            };
                            assert_eq!(bits(x), bits(y));
                        }
                    }
                }
            });
        }
    });
}
