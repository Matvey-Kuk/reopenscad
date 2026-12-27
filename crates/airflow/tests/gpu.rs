//! The graphics-processor path: same bits as the processor, and the
//! processor takes over at every point where the graphics path can fail.
use reopenscad_airflow::api::*;
use reopenscad_airflow::cases::{scene_box, scene_fan_duct, scene_wind};

fn bits(sol: &Solution) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mut add = |x: u32| {
        for b in x.to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    let f = &sol.field;
    for v in &f.velocity {
        v.iter().for_each(|x| add(x.to_bits()));
    }
    for v in f.speed.iter().chain(&f.pressure).chain(&f.temperature) {
        add(v.to_bits());
    }
    h
}

fn solve(mut s: Setup, steps: usize, gpu: Gpu, fail: Option<GpuFail>) -> (Solution, Vec<(RanOn, Option<String>)>) {
    s.options.threads = 2;
    s.options.max_steps = steps;
    s.options.coarse_start = false;
    s.options.gpu = gpu;
    s.options.gpu_fail = fail;
    let mut seen = Vec::new();
    let sol = run(&s, &mut |p: &Progress| {
        seen.push((p.ran_on, p.fell_back.clone()));
        true
    })
    .unwrap();
    (sol, seen)
}

/// Whether this machine has a graphics processor the solver can use.
fn here() -> bool {
    gpu_available().is_ok()
}

#[test]
fn same_bits_on_three_whole_jobs() {
    for (name, s, steps) in [("fan duct", scene_fan_duct(2.0), 600), ("box with heat", { let mut b = scene_box(3.0); b.options.min_cells_across = 4.0; b }, 500), ("wind", scene_wind(8.0), 500)] {
        let (a, _) = solve(s.clone(), steps, Gpu::Off, None);
        let (b, seen) = solve(s.clone(), steps, Gpu::Auto, None);
        println!("{name}: {} cells, {} steps; processor {:.2} s, {} {:.2} s{}", a.info.cells, a.info.steps, a.info.seconds, b.info.ran_on.label(), b.info.seconds, b.info.fell_back.clone().map_or(String::new(), |e| format!(" ({e})")));
        assert_eq!(a.info.ran_on, RanOn::Processor);
        assert_eq!(a.info.fell_back, None, "turned off is not a fallback");
        assert_eq!(a.info.steps, b.info.steps, "{name}");
        assert_eq!(bits(&a), bits(&b), "{name}: the two paths differ");
        let mut asked = s.clone();
        asked.options.gpu = Gpu::Auto;
        if here() {
            assert_eq!(b.info.ran_on, RanOn::Gpu, "{name}: {:?}", b.info.fell_back);
            assert_eq!(b.info.fell_back, None);
            assert!(seen.iter().all(|p| p.0 == RanOn::Gpu));
            assert_eq!(expected_path(&asked), RanOn::Gpu);
        } else {
            assert_eq!(b.info.ran_on, RanOn::Processor);
            assert!(b.info.fell_back.is_some());
            assert_eq!(expected_path(&asked), RanOn::Processor);
        }
    }
}

#[test]
fn the_processor_takes_over_at_every_failure() {
    let s = scene_fan_duct(2.0);
    let (want, _) = solve(s.clone(), 400, Gpu::Off, None);
    for (fail, text) in [
        (GpuFail::NoDevice, "no graphics processor on this computer"),
        (GpuFail::Kernel, "did not take the solver's program"),
        (GpuFail::Memory, "the grid needs"),
        (GpuFail::SelfCheck, "a different answer in the start check"),
        (GpuFail::KeepsTiny, "a different answer in the start check"),
        (GpuFail::MidRun(0), "stopped at step 0; the processor went on from there"),
        (GpuFail::MidRun(137), "stopped at step 137; the processor went on from there"),
    ] {
        let (got, seen) = solve(s.clone(), 400, Gpu::Auto, Some(fail));
        let why = got.info.fell_back.clone().unwrap_or_default();
        println!("{fail:?}: {why}");
        assert_eq!(got.info.ran_on, RanOn::Processor, "{fail:?}");
        assert_eq!(got.info.steps, want.info.steps);
        assert_eq!(bits(&got), bits(&want), "{fail:?}: the result changed");
        if here() {
            assert!(why.contains(text), "{fail:?}: {why}");
            assert!(!why.ends_with('.') && why.chars().next().map_or(false, |c| c.is_lowercase()), "{why}");
            if let GpuFail::MidRun(_) = fail {
                // Reports made before the stop say graphics processor, those after it say why not.
                assert!(seen.iter().all(|p| (p.0 == RanOn::Gpu) == p.1.is_none()), "{fail:?}");
                assert!(seen.last().map_or(true, |p| p.0 == RanOn::Processor));
            }
        } else {
            assert!(!why.is_empty());
        }
        if !matches!(fail, GpuFail::MidRun(_)) {
            let mut t = s.clone();
            t.options.gpu = Gpu::Auto;
            t.options.gpu_fail = Some(fail);
            assert_eq!(expected_path(&t), RanOn::Processor);
        }
    }
    let mut off = s.clone();
    off.options.gpu = Gpu::Off;
    assert_eq!(expected_path(&off), RanOn::Processor);
}
