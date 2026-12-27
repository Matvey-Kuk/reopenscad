//! Numbers near the smallest a 32-bit float can hold. The graphics
//! processor rounds them to zero; the processor path must do exactly the
//! same, in every thread, and must hand the calling thread back as it
//! found it. Each test names what it attacks.
mod gpu_support;
use gpu_support::*;
use reopenscad_airflow::api::{run, Gpu, GpuFail, Progress, Unknown};
use reopenscad_airflow::{Builder, Flow, Model, Par};
use std::hint::black_box;

/// Smallest normal 32-bit number, 2^-126.
const SMALLEST: f32 = f32::MIN_POSITIVE;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// A number of either sign whose size is spread evenly in powers of ten from `lo` to `hi`.
    fn spread(&mut self, lo: f64, hi: f64) -> f64 {
        let u = (self.next() >> 11) as f64 / (1u64 << 53) as f64;
        let sign = if self.next() & 1 == 0 { 1.0 } else { -1.0 };
        sign * 10f64.powf(lo.log10() + u * (hi.log10() - lo.log10()))
    }
}

/// A box with a ball in it; `force` and `start` give each cell its force and its first flow.
fn make(force: &dyn Fn(usize) -> [f32; 3], start: &dyn Fn([usize; 3]) -> (f64, [f64; 3]), tau_out: bool) -> Flow<f32> {
    let mut b = Builder::new([20, 18, 16], [true, false, false]);
    b.solid_fn(2, |p| ((p[0] - 9.3).powi(2) + (p[1] - 8.1).powi(2) + (p[2] - 7.7).powi(2)).sqrt() - 3.1);
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.56, 0.16);
    f.lat.store_u();
    if tau_out {
        f.lat.store_tau();
    }
    f.lat.enable_force();
    for c in 0..f.lat.cells() {
        f.lat.force[c] = force(c);
    }
    f.lat.init(start);
    f
}

fn bits_differ(a: &Flow<f32>, b: &Flow<f32>) -> bool {
    a.lat.populations().iter().zip(b.lat.populations()).any(|(x, y)| x.to_bits() != y.to_bits())
        || a.lat.u.iter().zip(&b.lat.u).any(|(x, y)| (0..3).any(|i| x[i].to_bits() != y[i].to_bits()))
        || a.lat.tau_out.iter().zip(&b.lat.tau_out).any(|(x, y)| x.to_bits() != y.to_bits())
}

/// First step after which the processor (with `threads`) and the graphics
/// processor differ in any bit of any stored number; `None`: never (or no
/// graphics processor here, said once).
fn first_difference(force: &dyn Fn(usize) -> [f32; 3], start: &dyn Fn([usize; 3]) -> (f64, [f64; 3]), steps: usize, threads: usize) -> Option<usize> {
    let par = Par::new(threads);
    let (mut a, mut b) = (make(force, start, true), make(force, start, true));
    if !b.use_gpu(None) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| println!("no graphics processor here ({:?}): the two paths are the same path", b.fell_back));
    }
    for k in 0..steps {
        a.step(&par);
        b.step(&par);
        if bits_differ(&a, &b) {
            return Some(k);
        }
    }
    None
}

fn uniform(force: f32) -> impl Fn(usize) -> [f32; 3] {
    move |c| [force * (1 + c % 7) as f32, -force * (c % 5) as f32, force * (c % 3) as f32]
}

fn wavy(start: f64) -> impl Fn([usize; 3]) -> (f64, [f64; 3]) {
    move |p| (start * (p[0] as f64 * 0.7).sin(), [start * (p[1] as f64 * 0.5).sin(), start * (p[2] as f64 * 0.6).cos(), 0.5 * start])
}

/// Sizes of force and of first flow from ordinary down to the smallest
/// number there is, starts from rest included, on 1, 3 and 8 threads.
#[test]
fn every_size_of_force_and_flow() {
    let _g = alone();
    let mut bad = Vec::new();
    for threads in [1usize, 3, 8] {
        for force in [0.0f32, 1e-6, 1e-19, 1e-20, 1e-21, 1e-30, 1e-36, 3e-38, SMALLEST, 1e-39, 1e-42, 1e-45, -1e-45] {
            for start in [0.0f64, 1e-3, 1e-19, 1e-20, 1e-21, 1e-36, SMALLEST as f64, 1e-40, 1e-45] {
                if let Some(k) = first_difference(&uniform(force), &wavy(start), 60, threads) {
                    bad.push(format!("force {force:e}, first flow {start:e}, {threads} threads: differs after step {k}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of the combinations differ:\n{}", bad.len(), bad.join("\n"));
}

/// Numbers right at the edge: the smallest normal number times factors
/// just below, at and just above one, two, a half; and their negatives.
/// Results that round up to the smallest normal number are among them.
#[test]
fn right_at_the_edge() {
    let _g = alone();
    let mut bad = Vec::new();
    let near = |x: f32, by: i32| f32::from_bits((x.to_bits() as i32 + by) as u32);
    let mut sizes = Vec::new();
    for base in [SMALLEST, 2.0 * SMALLEST, 3.0 * SMALLEST, 4.0 * SMALLEST, 18.0 * SMALLEST, 36.0 * SMALLEST, 1.0e-20, 1.0842022e-19] {
        for by in [-2, -1, 0, 1, 2] {
            sizes.push(near(base, by));
        }
    }
    for (i, size) in sizes.iter().enumerate() {
        let size = *size;
        // As a force on still air, and as the first flow with no force.
        if let Some(k) = first_difference(&uniform(size), &wavy(0.0), 30, 3) {
            bad.push(format!("force {size:e} (bits {:08x}) on still air: differs after step {k}", size.to_bits()));
        }
        let s = size as f64 * if i % 2 == 0 { 1.0 } else { -1.0 };
        if let Some(k) = first_difference(&uniform(0.0), &|_| (s, [s, -s, 0.5 * s]), 30, 3) {
            bad.push(format!("first flow {s:e}: differs after step {k}"));
        }
    }
    assert!(bad.is_empty(), "{} edge values differ:\n{}", bad.len(), bad.join("\n"));
}

/// Every cell its own size, spread from 1e-45 up to 1e-15, either sign,
/// several seeds, many steps: millions of sums, products, divisions and
/// square roots with one or both sides tiny.
#[test]
fn scattered_sizes_over_many_steps() {
    let _g = alone();
    let mut bad = Vec::new();
    for seed in 1..=6u64 {
        for (lo, hi) in [(1e-45, 1e-30), (1e-45, 1e-15), (1e-39, 1e-37), (1e-24, 1e-16)] {
            let mut r = Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1);
            let forces: Vec<[f32; 3]> = (0..22 * 20 * 18).map(|_| [r.spread(lo, hi) as f32, r.spread(lo, hi) as f32, r.spread(lo, hi) as f32]).collect();
            let starts: Vec<[f64; 4]> = (0..22 * 20 * 18).map(|_| [r.spread(lo, hi), r.spread(lo, hi), r.spread(lo, hi), r.spread(lo, hi)]).collect();
            let at = |p: [usize; 3]| starts[(p[0] + 22 * (p[1] + 20 * p[2])) % starts.len()];
            if let Some(k) = first_difference(&|c| forces[c % forces.len()], &|p| (at(p)[0], [at(p)[1], at(p)[2], at(p)[3]]), 300, 3) {
                bad.push(format!("seed {seed}, sizes {lo:e} to {hi:e}: differs after step {k}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A tiny disturbance on top of an ordinary flow, for hundreds of steps.
#[test]
fn tiny_on_top_of_ordinary_for_hundreds_of_steps() {
    let _g = alone();
    let mut bad = Vec::new();
    for force in [1e-25f32, 1e-38, 1e-41] {
        if let Some(k) = first_difference(&uniform(force), &wavy(0.02), 600, 3) {
            bad.push(format!("force {force:e} on a flow of 0.02: differs after step {k}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The processor path alone gives the same bits whatever the number of
/// threads when numbers are tiny (a worker thread that kept tiny numbers
/// while the others rounded them would show here, also without a
/// graphics processor).
#[test]
fn threads_agree_on_tiny_numbers() {
    let _g = alone();
    let run_with = |threads: usize| {
        let par = Par::new(threads);
        let mut f = make(&uniform(1e-39), &wavy(1e-36), true);
        for _ in 0..80 {
            f.step(&par);
        }
        f
    };
    let one = run_with(1);
    for threads in [2usize, 3, 8, 16] {
        assert!(!bits_differ(&one, &run_with(threads)), "1 thread and {threads} threads differ on tiny numbers");
    }
}

/// Whether this thread still computes tiny numbers as the standard says.
fn keeps_tiny_numbers() -> bool {
    let quarter = black_box(SMALLEST) * black_box(0.25f32);
    let sum = black_box(f32::from_bits(1)) + black_box(f32::from_bits(1));
    let wide = black_box(f64::MIN_POSITIVE) * black_box(0.25f64);
    quarter.to_bits() == 0x0020_0000 && sum.to_bits() == 2 && wide > 0.0
}

/// After a solve the calling thread computes tiny numbers as before: after
/// one that ends, one that is cancelled, one whose progress function
/// panics, and one whose lattice is broken so the step itself panics; on
/// 1, 3 and 8 threads, with the graphics processor asked for and not.
#[test]
fn the_calling_thread_is_handed_back_as_it_was() {
    let _g = alone();
    assert!(keeps_tiny_numbers(), "this thread rounds tiny numbers to zero before any solve");
    let mut bad = Vec::new();
    for threads in [1usize, 3, 8] {
        for (gpu, fail) in [(Gpu::Off, None), (Gpu::Auto, None), (Gpu::Auto, Some(GpuFail::MidRun(40)))] {
            let mut s = capped(heat(1.0, true), 120);
            s.options.threads = threads;
            s.options.gpu = gpu;
            s.options.gpu_fail = fail;
            let what = format!("{threads} threads, {gpu:?}, {fail:?}");
            solve(&s, gpu, fail);
            if !keeps_tiny_numbers() {
                bad.push(format!("after a finished solve ({what})"));
            }
            let mut w = capped(cube_wind(3.0), 400);
            w.options.threads = threads;
            w.options.gpu = gpu;
            w.options.gpu_fail = fail;
            assert!(matches!(run(&w, &mut |_: &Progress| false), Err(Unknown::Cancelled { .. })));
            if !keeps_tiny_numbers() {
                bad.push(format!("after a cancelled solve ({what})"));
            }
            let mut inside = true;
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = run(&w, &mut |_: &Progress| {
                    inside = keeps_tiny_numbers();
                    panic!("the progress function panics (meant)")
                });
            }));
            assert!(r.is_err());
            if !keeps_tiny_numbers() {
                bad.push(format!("after a solve whose progress function panicked ({what})"));
            }
            if !inside {
                println!("note: inside the progress function tiny numbers are rounded to zero ({what})");
            }
            // The step itself panics: a boundary cell that does not match the grid.
            let r = std::panic::catch_unwind(|| {
                let par = Par::new(threads);
                let mut f = make(&uniform(1e-6), &wavy(1e-3), false);
                if gpu == Gpu::Auto {
                    f.use_gpu(fail);
                }
                f.step(&par);
                f.lat.bcells[0].cell += 1;
                f.step(&par);
            });
            assert!(r.is_err(), "a broken lattice did not panic");
            if !keeps_tiny_numbers() {
                bad.push(format!("after a step that panicked ({what})"));
            }
        }
    }
    // A new thread started after all that is ordinary too.
    assert!(std::thread::spawn(keeps_tiny_numbers).join().unwrap(), "a new thread rounds tiny numbers to zero");
    assert!(bad.is_empty(), "the calling thread was left rounding tiny numbers to zero:\n{}", bad.join("\n"));
}

/// Stored numbers are never tiny after a step: nothing between zero and
/// the smallest normal number is left in the field on either path.
#[test]
fn no_tiny_number_is_stored() {
    let _g = alone();
    for use_gpu in [false, true] {
        let par = Par::new(3);
        let mut f = make(&uniform(1e-39), &wavy(1e-36), true);
        if use_gpu {
            f.use_gpu(None);
        }
        for step in 0..50 {
            f.step(&par);
            let tiny = |x: f32| x != 0.0 && x.abs() < SMALLEST;
            let n = f.lat.populations().iter().filter(|x| tiny(**x)).count() + f.lat.u.iter().flatten().filter(|x| tiny(**x)).count();
            assert_eq!(n, 0, "{n} tiny numbers stored after step {step} (graphics processor asked: {use_gpu}, ran on {:?})", f.ran_on());
        }
    }
}
