//! c. With `Gpu::Off` the graphics module is never entered. This file is
//! its own test program on purpose: the counter is for the whole process,
//! so nothing else may run here. One test only.
mod gpu_support;
use gpu_support::*;
use reopenscad_airflow::api::*;

#[test]
fn off_never_touches_the_graphics_processor() {
    assert_eq!(gpu_touch_count(), 0, "something entered the graphics module before any solve");
    let fails = [None, Some(GpuFail::NoDevice), Some(GpuFail::Kernel), Some(GpuFail::Memory), Some(GpuFail::SelfCheck), Some(GpuFail::MidRun(3))];
    for (name, s) in [("fan duct", capped(fan(3.0), 60)), ("tube, two stages", capped(tube(0.5), 60)), ("heated chip", capped(heat(1.0, true), 60)), ("cube in wind", capped(cube_wind(3.0), 60))] {
        for fail in fails {
            let mut t = s.clone();
            t.options.gpu = Gpu::Off;
            t.options.gpu_fail = fail;
            assert_eq!(expected_path(&t), RanOn::Processor);
            let (sol, seen) = solve(&t, Gpu::Off, fail);
            assert_eq!(sol.info.ran_on, RanOn::Processor, "{name}");
            assert_eq!(sol.info.fell_back, None, "{name}: turned off is not a fallback");
            assert!(seen.iter().all(|p| p.ran_on == RanOn::Processor && p.fell_back.is_none()), "{name}");
            assert_eq!(gpu_touch_count(), 0, "{name}, {fail:?}: a solve with the graphics processor turned off entered the graphics module");
        }
    }
    // A whole solve to the end, and a cancelled one.
    let s = tube(1.0);
    solve(&s, Gpu::Off, None);
    let mut t = s.clone();
    t.options.gpu = Gpu::Off;
    assert!(matches!(run(&t, &mut |_: &Progress| false), Err(Unknown::Cancelled { .. })));
    assert_eq!(gpu_touch_count(), 0);
    // The counter is alive: the same solve with Auto moves it wherever the module exists.
    let (sol, _) = solve(&capped(fan(3.0), 60), Gpu::Auto, None);
    if cfg!(target_os = "macos") {
        assert!(gpu_touch_count() > 0, "the counter did not move on a run that may use the graphics processor");
        if sol.info.ran_on == RanOn::Gpu {
            assert!(gpu_touch_count() >= 60, "fewer touches than steps: {}", gpu_touch_count());
        }
    } else {
        assert_eq!(gpu_touch_count(), 0);
        assert_eq!(sol.info.ran_on, RanOn::Processor);
        assert!(sol.info.fell_back.is_some());
        assert!(gpu_available().is_err());
    }
}
