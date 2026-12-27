//! f. Memory of the graphics path. Both tests are ignored by default: they
//! take minutes and their numbers need a quiet look. Run them one at a time:
//!
//!   cargo test --release -p reopenscad-airflow --test gpu_memory -- --ignored --nocapture --test-threads 1 fifty_solves
//!   cargo test --release -p reopenscad-airflow --test gpu_memory -- --ignored --nocapture --test-threads 1 five_minutes
//!
//! They print resident memory as they go. On a machine without a graphics
//! processor they measure the fallback instead (and say so).
mod gpu_support;
use gpu_support::*;
use reopenscad_airflow::api::*;

/// Fifty short solves, created and dropped, on every way through the
/// graphics path: resident memory after them is within `ALLOWED_MB` of
/// what it was after the warm-up.
#[test]
#[ignore]
fn fifty_solves_do_not_grow() {
    const ALLOWED_MB: f64 = 24.0;
    let s = capped(fan(3.0), 40);
    let ways: [(&str, Gpu, Option<GpuFail>); 6] = [
        ("graphics processor", Gpu::Auto, None),
        ("stops at step 20", Gpu::Auto, Some(GpuFail::MidRun(20))),
        ("program not taken", Gpu::Auto, Some(GpuFail::Kernel)),
        ("memory too small", Gpu::Auto, Some(GpuFail::Memory)),
        ("start check differs", Gpu::Auto, Some(GpuFail::SelfCheck)),
        ("processor only", Gpu::Off, None),
    ];
    println!("graphics processor here: {:?}", gpu_available());
    let mut bad = Vec::new();
    for (name, gpu, fail) in ways {
        for _ in 0..8 {
            solve(&s, gpu, fail);
        }
        let before = resident_mb();
        let mut peak = before;
        for i in 0..50 {
            solve(&s, gpu, fail);
            let now = resident_mb();
            peak = peak.max(now);
            if i % 10 == 9 {
                println!("  {name}: after {} solves {now:.1} MB", i + 1);
            }
        }
        let after = resident_mb();
        println!("{name}: {before:.1} MB before, {after:.1} MB after 50 solves ({:+.1} MB), highest {peak:.1} MB", after - before);
        if after - before > ALLOWED_MB {
            bad.push(format!("{name}: grew by {:.1} MB over 50 solves", after - before));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// One solve kept running for five minutes: resident memory, sampled every
/// ten seconds after the first thirty, stays within `ALLOWED_MB`.
/// REOPENSCAD_MEMORY_SECONDS changes the length.
#[test]
#[ignore]
fn five_minutes_stay_flat() {
    const ALLOWED_MB: f64 = 32.0;
    let seconds: f64 = std::env::var("REOPENSCAD_MEMORY_SECONDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300.0);
    let mut s = fan(2.0);
    // Never settles, never reaches a cap: it runs until it is cancelled.
    s.options.max_steps = usize::MAX / 4;
    s.options.max_passes = 1e9;
    s.options.settle_tol = 0.0;
    s.options.coarse_start = false;
    s.options.gpu = Gpu::Auto;
    let start = std::time::Instant::now();
    let mut samples: Vec<(f64, f64, usize)> = Vec::new();
    let mut next = 30.0;
    let mut on = None;
    let r = run(&s, &mut |p: &Progress| {
        on = Some((p.ran_on, p.fell_back.clone()));
        let t = start.elapsed().as_secs_f64();
        if t >= next {
            next += 10.0;
            samples.push((t, resident_mb(), p.step));
            println!("  {t:5.0} s, step {}: {:.1} MB", p.step, samples.last().unwrap().1);
        }
        t < seconds
    });
    assert!(matches!(r, Err(Unknown::Cancelled { .. })), "the run ended by itself: {:?}", r.err());
    println!("ran on {on:?}");
    assert!(samples.len() >= 3, "too few samples");
    let (lo, hi) = samples.iter().fold((f64::MAX, f64::MIN), |a, s| (a.0.min(s.1), a.1.max(s.1)));
    println!("{} samples over {:.0} s and {} steps: lowest {lo:.1} MB, highest {hi:.1} MB, first {:.1} MB, last {:.1} MB", samples.len(), start.elapsed().as_secs_f64(), samples.last().unwrap().2, samples[0].1, samples.last().unwrap().1);
    assert!(samples.last().unwrap().1 - samples[0].1 <= ALLOWED_MB, "memory rose by {:.1} MB", samples.last().unwrap().1 - samples[0].1);
}
