//! Boolean acceptance fuzzer.
//!
//!   cargo run --release -p reopenscad-geom --example fuzz -- --pairs 100000 [--seed 1] [--threads 8]
//!   cargo run --release -p reopenscad-geom --example fuzz -- --designs 5000    # only designs with a known result
//!   cargo run --release -p reopenscad-geom --example fuzz -- --case 12345      # replay one case
//!   cargo run --release -p reopenscad-geom --example fuzz -- --design 12345    # replay one design
//!
//! Every case derives from its number alone, so runs are reproducible and a
//! failure can be replayed. For each pair of solids A and B the three
//! results must be valid closed meshes, vol(A)+vol(B) = vol(A∪B)+vol(A∩B),
//! vol(A−B) = vol(A)−vol(A∩B), and a sample of points must be inside the
//! results exactly when the inputs say so.

use reopenscad_geom::testkit::{dump, fuzz_case, fuzz_design, fuzz_screw, FuzzFailure, FuzzStats};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

fn report(f: &FuzzFailure, dir: &str) {
    eprintln!("FAIL case {} family {} step {}: {:?}", f.seed, f.family, f.step, f.failure_text());
    let _ = std::fs::create_dir_all(dir);
    let base = format!("{dir}/case{}_{}", f.seed, f.step);
    let _ = std::fs::write(format!("{base}_a.mesh"), dump(&f.a));
    let _ = std::fs::write(format!("{base}_b.mesh"), dump(&f.b));
    eprintln!("  operands written to {base}_a.mesh and {base}_b.mesh");
}

trait Text {
    fn failure_text(&self) -> String;
}
impl Text for FuzzFailure {
    fn failure_text(&self) -> String {
        use reopenscad_geom::testkit::PairFailure::*;
        match &self.failure {
            Bool(op, e) => format!("{op:?}: {e}"),
            Invalid(op, e) => format!("{op:?} result invalid: {e}"),
            Volume { what, err, tol } => format!("volume identity {what} off by {err:e} (tolerance {tol:e})"),
            Membership { point, op, expected } => {
                format!("point {point:?} should{} be inside the {op:?} result", if *expected { "" } else { " not" })
            }
            Moved(e) => format!("moving the solid failed: {e}"),
            Defect(op, e) => format!("{op:?} result: {e}"),
            Blowup(e) => format!("blow-up: {e}"),
            Rejoin(e) => format!("cut and joined again: {e}"),
            Design(e) => format!("design: {e}"),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("fuzz [--pairs N | --designs N | --screws N] [--seed S] [--threads T] [--max-failures M] [--slow SECONDS] [--dump DIR] | --case N | --design N | --screw N");
        return;
    }
    let get = |name: &str| -> Option<u64> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok())
    };
    let dump_dir = args
        .iter()
        .position(|a| a == "--dump")
        .and_then(|i| args.get(i + 1).cloned())
        .unwrap_or_else(|| "target/fuzz-failures".to_string());
    if let Some(case) = get("--case").or(get("--design")).or(get("--screw")) {
        let mut stats = FuzzStats::default();
        let r = if get("--screw").is_some() {
            fuzz_screw(case, &mut stats)
        } else if get("--design").is_some() {
            fuzz_design(case, &mut stats)
        } else {
            fuzz_case(case, &mut stats)
        };
        match r {
            Ok(()) => println!("case {case}: ok, {} pair(s) {:?}", stats.pairs, stats.by_family),
            Err(f) => {
                report(&f, &dump_dir);
                std::process::exit(1);
            }
        }
        return;
    }
    let screws = get("--screws").is_some();
    let designs_only = get("--designs").is_some() || screws;
    let target = get("--designs").or(get("--screws")).or(get("--pairs")).unwrap_or(100_000);
    let seed = get("--seed").unwrap_or(1);
    let threads = get("--threads").unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get() as u64));
    let max_failures = get("--max-failures").unwrap_or(20);
    let next = Arc::new(AtomicU64::new(0));
    let done_pairs = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let total = Arc::new(Mutex::new(FuzzStats::default()));
    let failures = Arc::new(Mutex::new(Vec::<String>::new()));
    let t0 = std::time::Instant::now();
    // What each worker is doing, so a stuck case can be named.
    let current: Arc<Vec<(AtomicU64, AtomicU64)>> =
        Arc::new((0..threads).map(|_| (AtomicU64::new(u64::MAX), AtomicU64::new(0))).collect());
    let slow_after = get("--slow").unwrap_or(20);
    {
        let (current, stop, done_pairs) = (current.clone(), stop.clone(), done_pairs.clone());
        std::thread::spawn(move || {
            let mut reported = std::collections::HashSet::new();
            loop {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if stop.load(Ordering::Relaxed) || done_pairs.load(Ordering::Relaxed) >= target {
                    break;
                }
                let now = t0.elapsed().as_secs();
                for c in current.iter() {
                    let case = c.0.load(Ordering::Relaxed);
                    let since = c.1.load(Ordering::Relaxed);
                    if case != u64::MAX && now > since + slow_after && reported.insert(case) {
                        eprintln!("SLOW case {case}: running for more than {slow_after} s");
                    }
                }
            }
        });
    }
    let handles: Vec<_> = (0..threads)
        .map(|worker| {
            let (next, done_pairs, stop, total, failures, dump_dir, current) = (
                next.clone(),
                done_pairs.clone(),
                stop.clone(),
                total.clone(),
                failures.clone(),
                dump_dir.clone(),
                current.clone(),
            );
            std::thread::Builder::new()
                .stack_size(64 << 20)
                .spawn(move || {
                    let mut stats = FuzzStats::default();
                    loop {
                        if stop.load(Ordering::Relaxed) || done_pairs.load(Ordering::Relaxed) >= target {
                            break;
                        }
                        let case = seed.wrapping_mul(1_000_000_007).wrapping_add(next.fetch_add(1, Ordering::Relaxed));
                        current[worker as usize].1.store(t0.elapsed().as_secs(), Ordering::Relaxed);
                        current[worker as usize].0.store(case, Ordering::Relaxed);
                        let before = stats.pairs + if designs_only { stats.designs } else { 0 };
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            if screws {
                                fuzz_screw(case, &mut stats)
                            } else if designs_only {
                                fuzz_design(case, &mut stats)
                            } else {
                                fuzz_case(case, &mut stats)
                            }
                        }));
                        done_pairs.fetch_add(stats.pairs + if designs_only { stats.designs } else { 0 } - before, Ordering::Relaxed);
                        match r {
                            Ok(Ok(())) => {}
                            Ok(Err(f)) => {
                                report(&f, &dump_dir);
                                let mut fl = failures.lock().unwrap();
                                fl.push(format!("case {} ({}, step {}): {}", f.seed, f.family, f.step, f.failure_text()));
                                if fl.len() as u64 >= max_failures {
                                    stop.store(true, Ordering::Relaxed);
                                }
                            }
                            Err(_) => {
                                eprintln!("PANIC in case {case}");
                                let mut fl = failures.lock().unwrap();
                                fl.push(format!("case {case}: panic"));
                                if fl.len() as u64 >= max_failures {
                                    stop.store(true, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    current[worker as usize].0.store(u64::MAX, Ordering::Relaxed);
                    total.lock().unwrap().merge(&stats);
                })
                .unwrap()
        })
        .collect();
    for h in handles {
        let _ = h.join();
    }
    let s = total.lock().unwrap().clone();
    let fl = failures.lock().unwrap();
    println!("seed {seed}, {threads} threads, wall time {:.1} s", t0.elapsed().as_secs_f64());
    println!("pairs checked: {} (each: union, intersection, difference)", s.pairs);
    println!("  of which inside chains: {} (longest chain {})", s.chain_pairs, s.longest_chain);
    println!("solids moved inside chains (rotation and shift, result validated): {}", s.moved);
    println!("pairs refused as nearly coincident over a large area (an error with an explanation, not a result): {}", s.refused);
    println!(
        "solids cut in two and joined again: {} (most triangles afterwards: {:.2} times the solid's own; allowed {} times plus 8)",
        s.rejoined,
        s.worst_rejoin,
        reopenscad_geom::testkit::MAX_REJOIN
    );
    println!("pairs whose three results were searched for triangles that cross or touch (all with operands that do not, under 4000 triangles): {}", s.checked_clean);
    println!(
        "  among them pairs with faces within a millionth of their size of each other without coinciding, or made from such: {} ({} first of their chain)",
        s.unsound, s.near_miss
    );
    println!("chains ended early because the solid had grown past 20,000 triangles: {}", s.overgrown);
    println!("most output triangles per input triangle: {:.2} (allowed {} plus 2000 triangles)", s.worst_growth, reopenscad_geom::testkit::MAX_GROWTH);
    for (k, v) in &s.by_family {
        println!("  {k:>14}: {v}");
    }
    println!("failures: {}", fl.len());
    for f in fl.iter() {
        println!("  {f}");
    }
    println!("membership points compared: {}", s.membership_points);
    println!("pairs refused because a result would pass through itself: {} {:?}", s.crossing_refused, s.refused_by_family);
    println!("pairs refused because an operand passes through itself: {}", s.unclean_refused);
    println!(
        "designs with a result known in advance (one body, volume and area as derived by hand): {} {:?}, {} operations, {} refused",
        s.designs, s.designs_by_kind, s.design_ops, s.design_refused
    );
    println!("worst volume error / tolerance: {:.3}", s.worst_ratio);
    println!(
        "kernel time: {:.1} s total, {:.1} µs per boolean on average; triangles in {} / out {}",
        s.seconds,
        1e6 * s.seconds / (3 * s.pairs.max(1)) as f64,
        s.in_tris,
        s.out_tris
    );
    println!(
        "slowest pair: {:.3} s (case {}, {}, {} input triangles)",
        s.slowest.0, s.slowest.1, s.slowest.2, s.slowest.3
    );
    if !fl.is_empty() {
        std::process::exit(1);
    }
}
