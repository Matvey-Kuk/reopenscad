//! Changing from one path to the other in the middle of a run, the single
//! operations on millions of numbers, and the start check itself.
mod gpu_support;
use gpu_support::*;
use reopenscad_airflow::api::{Gpu, GpuFail, RanOn};
use reopenscad_airflow::{Builder, Flow, Model, Par};

const SMALLEST: f32 = f32::MIN_POSITIVE;

/// A box with a ball in it, a force on every cell and a first flow; `size`
/// is the size of both (ordinary or tiny).
fn make(size: f32) -> Flow<f32> {
    let mut b = Builder::new([20, 18, 16], [true, false, false]);
    b.solid_fn(2, |p| ((p[0] - 9.3).powi(2) + (p[1] - 8.1).powi(2) + (p[2] - 7.7).powi(2)).sqrt() - 3.1);
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, 0.56, 0.16);
    f.lat.store_u();
    f.lat.store_tau();
    f.lat.enable_force();
    for c in 0..f.lat.cells() {
        f.lat.force[c] = [size * (1 + c % 7) as f32, -size * (c % 5) as f32, size * (c % 3) as f32];
    }
    let s = size as f64 * 300.0;
    f.lat.init(|p| (s * (p[0] as f64 * 0.7).sin(), [s * (p[1] as f64 * 0.5).sin(), s * (p[2] as f64 * 0.6).cos(), 0.5 * s]));
    f
}

fn differ(a: &Flow<f32>, b: &Flow<f32>) -> bool {
    a.lat.populations().iter().zip(b.lat.populations()).any(|(x, y)| x.to_bits() != y.to_bits())
        || a.lat.u.iter().flatten().zip(b.lat.u.iter().flatten()).any(|(x, y)| x.to_bits() != y.to_bits())
        || a.lat.tau_out.iter().zip(&b.lat.tau_out).any(|(x, y)| x.to_bits() != y.to_bits())
        || a.lat.bforce.iter().flatten().zip(b.lat.bforce.iter().flatten()).any(|(x, y)| x.to_bits() != y.to_bits())
}

/// The run goes from one path to the other and back, both ways, compared
/// with a pure processor run after every step (the wall forces too).
#[test]
fn changes_of_path_both_ways() {
    let _g = alone();
    for size in [1e-5f32, 1e-20, 1e-38, 1e-42] {
        for threads in [1usize, 3, 8] {
            let par = Par::new(threads);
            let (mut want, mut got) = (make(size), make(size));
            let mut on = Vec::new();
            for step in 0..400usize {
                match step {
                    // Processor first, then the graphics processor, which
                    // stops in step 180; again from 260, stops in step 330.
                    90 => drop(got.use_gpu(Some(GpuFail::MidRun(180)))),
                    260 => drop(got.use_gpu(Some(GpuFail::MidRun(330)))),
                    _ => {}
                }
                want.step(&par);
                got.step(&par);
                on.push(got.ran_on());
                assert!(!differ(&want, &got), "size {size:e}, {threads} threads: differs after step {step} ({:?})", got.ran_on());
            }
            if here() {
                let gpu = |k: usize| on[k] == RanOn::Gpu;
                assert!(!gpu(89) && gpu(90) && gpu(179) && !gpu(180) && !gpu(259) && gpu(260) && gpu(329) && !gpu(330), "the path did not change where it was meant to: {on:?}");
            }
        }
    }
}

/// Rising warm air, the case that differed, on 1, 3 and 8 threads.
#[test]
fn threads_and_rising_air() {
    let _g = alone();
    let s = capped(heat(1.0, true), 500);
    let (want, _) = solve(&s, Gpu::Off, None);
    for threads in [1usize, 3, 8] {
        for gpu in [Gpu::Off, Gpu::Auto] {
            let mut t = s.clone();
            t.options.threads = threads;
            let (got, _) = solve(&t, gpu, None);
            same(&format!("{threads} threads, {gpu:?}"), &s, &want, &got);
        }
    }
}

/// The start check refuses a path that keeps tiny numbers, and the run
/// then goes on the processor with the same result.
#[test]
fn start_check_refuses_a_path_that_keeps_tiny_numbers() {
    let _g = alone();
    let s = capped(heat(1.0, true), 200);
    let (want, _) = solve(&s, Gpu::Off, None);
    let (got, _) = solve(&s, Gpu::Auto, Some(GpuFail::KeepsTiny));
    same("a path that keeps tiny numbers", &s, &want, &got);
    assert_eq!(got.info.ran_on, RanOn::Processor);
    if here() {
        assert!(got.info.fell_back.unwrap().contains("start check"));
    }
}

/// Runs `f` with tiny numbers taken as zero on this thread, as a flow step
/// does; `None` where this test does not know how.
#[cfg(target_os = "macos")]
#[inline(never)]
fn tiny_as_zero<T>(f: impl FnOnce() -> T) -> Option<T> {
    #[cfg(target_arch = "aarch64")]
    {
        let before: u64;
        // SAFETY: sets and restores bit 24 (FZ) of this thread's control register.
        unsafe {
            std::arch::asm!("mrs {v}, fpcr", v = out(reg) before);
            std::arch::asm!("msr fpcr, {v}", v = in(reg) before | (1 << 24));
        }
        let r = f();
        unsafe { std::arch::asm!("msr fpcr, {v}", v = in(reg) before) };
        Some(r)
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = f;
        None
    }
}

#[cfg(target_os = "macos")]
const OPS: [&str; 6] = ["a * b", "a + b", "a - b", "a / b", "root of |a|", "a * b + a"];

/// (pairs that differ per operation, the first of each) between the two.
#[cfg(target_os = "macos")]
fn compare(g: &mut reopenscad_airflow::gpu::Metal, a: &[f32], b: &[f32]) -> Option<([usize; 6], Vec<String>)> {
    use std::hint::black_box;
    let here = tiny_as_zero(|| {
        let mut out = Vec::with_capacity(6 * a.len());
        for (x, y) in a.iter().zip(b) {
            let (x, y) = (black_box(*x), black_box(*y));
            let m = black_box(x * y);
            out.extend_from_slice(&black_box([m, x + y, x - y, x / y, x.abs().sqrt(), m + x]));
        }
        out
    })?;
    let there = g.edge_ops(a, b).unwrap();
    let (mut n, mut first) = ([0usize; 6], Vec::new());
    for (k, (x, y)) in here.iter().zip(&there).enumerate() {
        if x.to_bits() != y.to_bits() && !(x.is_nan() && y.is_nan()) {
            if n[k % 6] == 0 {
                first.push(format!("{}: a {:08x} b {:08x} processor {:08x} graphics processor {:08x}", OPS[k % 6], a[k / 6].to_bits(), b[k / 6].to_bits(), x.to_bits(), y.to_bits()));
            }
            n[k % 6] += 1;
        }
    }
    Some((n, first))
}

/// The single operations on 16 million random pairs: numbers of the size a
/// flow has, and of every size there is.
#[cfg(target_os = "macos")]
#[test]
fn single_operations_on_millions_of_pairs() {
    let _g = alone();
    let Ok(mut g) = reopenscad_airflow::gpu::Metal::new(false) else {
        return println!("no graphics processor here: nothing to compare");
    };
    let mut r = 0x9E3779B97F4A7C15u64;
    let mut next = move || {
        r ^= r << 13;
        r ^= r >> 7;
        r ^= r << 17;
        r
    };
    let mut bad = Vec::new();
    for (name, lo, hi) in [("sizes of a flow, 2^-40 to 2^3", 87u64, 130u64), ("every size", 0, 254)] {
        let mut total = [0usize; 6];
        for _ in 0..8 {
            let mut some = || (0..1 << 20).map(|_| { let v = next(); f32::from_bits((v as u32 & 0x807f_ffff) | ((lo + (v >> 33) % (hi - lo + 1)) as u32) << 23) }).collect::<Vec<f32>>();
            let (a, b) = (some(), some());
            let Some((n, first)) = compare(&mut g, &a, &b) else { return println!("not on this kind of processor") };
            if total == [0; 6] {
                bad.extend(first.into_iter().map(|f| format!("{name}: {f}")));
            }
            (0..6).for_each(|k| total[k] += n[k]);
        }
        println!("{name}: 8388608 pairs, differing {total:?} of {OPS:?}");
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Results a hair below the smallest normal number that round up to it:
/// one kind of processor calls them tiny (zero), another does not. The
/// list of the start check has no such pair.
#[cfg(target_os = "macos")]
#[test]
fn results_that_round_up_to_the_smallest_number() {
    let _g = alone();
    let Ok(mut g) = reopenscad_airflow::gpu::Metal::new(false) else {
        return println!("no graphics processor here: nothing to compare");
    };
    let (mut a, mut b) = (Vec::new(), Vec::new());
    // (1 - 2m 2^-24)(1 + m 2^-23) = 1 - 2 m^2 2^-47: rounds to 1.
    for e in 1..126i32 {
        let (p, q) = (2f32.powi(-e), 2f32.powi(e - 126));
        for m in 1..40u32 {
            for (s, t) in [(1.0f32, 1.0f32), (-1.0, 1.0)] {
                a.push(s * f32::from_bits(p.to_bits() - 2 * m));
                b.push(t * f32::from_bits(q.to_bits() + m));
            }
        }
    }
    let exact = a.iter().zip(&b).filter(|(x, y)| { let v = (**x as f64 * **y as f64).abs(); v < SMALLEST as f64 && (v as f32) == SMALLEST }).count();
    println!("{} pairs, {exact} of them round up to the smallest normal number", a.len());
    assert!(exact > 1000);
    let Some((n, first)) = compare(&mut g, &a, &b) else { return println!("not on this kind of processor") };
    println!("differing {n:?} of {OPS:?}");
    assert_eq!(n, [0; 6], "{}", first.join("\n"));
}

/// A field given new memory between steps while the graphics processor is
/// in use (`Lattice::mix` is public): the new numbers must be used, also
/// when the memory comes back at an address used before.
#[test]
fn a_field_replaced_between_steps() {
    let _g = alone();
    let par = Par::new(3);
    let (mut a, mut b) = (make(1e-5), make(1e-5));
    b.use_gpu(None);
    let n = a.lat.cells();
    let mut addresses = Vec::new();
    for k in 0..24usize {
        for f in [&mut a, &mut b] {
            f.lat.mix = Vec::new();
            f.lat.mix = (0..n).map(|c| 1.0 + 0.5 * ((c + k) % 9) as f32).collect();
        }
        a.step(&par);
        b.step(&par);
        addresses.push(b.lat.mix.as_ptr() as usize);
        assert!(!differ(&a, &b), "replacement {k}: the graphics processor used something else than the new numbers");
    }
    addresses.sort_unstable();
    addresses.dedup();
    println!("24 replacements at {} addresses", addresses.len());
}

/// As above with every old block kept alive, so that each new one has its
/// own address and the graphics path meets more than 32 blocks. Ignored:
/// a failure may end the whole test program.
#[test]
#[ignore]
fn a_field_replaced_at_many_addresses() {
    let _g = alone();
    let par = Par::new(3);
    let (mut a, mut b) = (make(1e-5), make(1e-5));
    b.use_gpu(None);
    let n = a.lat.cells();
    let mut kept = Vec::new();
    for k in 0..80usize {
        let new: Vec<f32> = (0..n).map(|c| 1.0 + 0.5 * ((c + k) % 9) as f32).collect();
        a.lat.mix = new.clone();
        kept.push(std::mem::replace(&mut b.lat.mix, new));
        a.step(&par);
        b.step(&par);
        println!("block {k}: {:?}", b.ran_on());
        assert!(!differ(&a, &b), "block {k}: differs");
    }
}

/// As `a_field_replaced_between_steps` with blocks of 17 MB, which the
/// system's allocator may give back and map anew at the same address.
/// Ignored: needs 1.5 GB.
#[test]
#[ignore]
fn a_large_field_replaced_between_steps() {
    let _g = alone();
    let par = Par::new(4);
    let big = || {
        let mut f = Flow::<f32>::new(Builder::new([160, 160, 160], [true, true, false]).build(), Model::Rr3b, 0.56, 0.16);
        f.lat.init(|p| (0.0, [0.03 * (p[1] as f64 * 0.5).sin(), 0.02 * (p[2] as f64 * 0.6).cos(), 0.01]));
        f
    };
    let (mut a, mut b) = (big(), big());
    b.use_gpu(None);
    let n = a.lat.cells();
    for k in 0..12usize {
        for f in [&mut a, &mut b] {
            f.lat.mix = Vec::new();
            // Something else takes the block in between.
            drop(std::hint::black_box(vec![1u8; 300 << 20]));
            f.lat.mix = (0..n).map(|c| 1.0 + 0.5 * ((c + k) % 9) as f32).collect();
        }
        a.step(&par);
        b.step(&par);
        println!("replacement {k}: at {:x}, {:?}", b.lat.mix.as_ptr() as usize, b.ran_on());
        assert!(!differ(&a, &b), "replacement {k}: the graphics processor used something else than the new numbers");
    }
}
