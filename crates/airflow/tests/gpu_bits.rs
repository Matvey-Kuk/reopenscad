//! The graphics-processor path must give the bits of the processor path,
//! and the processor must take over wherever the graphics path can fail.
//! On a machine without a usable graphics processor every test still runs:
//! it then checks that the solve fell back and says why.
mod gpu_support;
use gpu_support::*;
use reopenscad_airflow::api::*;

/// (name, setup): walls or none, a fan, heat, heat with rising air, wind,
/// each at two grid sizes; the finer ones are large enough for a coarse start.
fn cases() -> Vec<(&'static str, Setup)> {
    vec![
        ("empty box in wind, 2 mm", empty_wind(2.0)),
        ("empty box in wind, 1 mm", empty_wind(1.0)),
        ("cube in wind, 3 mm", cube_wind(3.0)),
        ("cube in wind, 2 mm", cube_wind(2.0)),
        ("tube with inlet, 1 mm", tube(1.0)),
        ("tube with inlet, 0.5 mm", tube(0.5)),
        ("fan duct, 3 mm", fan(3.0)),
        ("fan duct, 2 mm", fan(2.0)),
        ("heated chip, 1 mm", heat(1.0, false)),
        ("heated chip, 0.5 mm", heat(0.5, false)),
        ("heated chip with rising air, 1 mm", heat(1.0, true)),
    ]
}

fn check_path(name: &str, s: &Setup, sol: &Solution, seen: &[Seen]) {
    let mut asked = s.clone();
    asked.options.gpu = Gpu::Auto;
    asked.options.gpu_fail = None;
    if here() {
        assert_eq!(sol.info.ran_on, RanOn::Gpu, "{name}: did not run on the graphics processor: {:?}", sol.info.fell_back);
        assert_eq!(sol.info.fell_back, None, "{name}");
        assert!(seen.iter().all(|p| p.ran_on == RanOn::Gpu && p.fell_back.is_none()), "{name}: a report says processor");
        assert_eq!(expected_path(&asked), RanOn::Gpu, "{name}");
    } else {
        assert_eq!(sol.info.ran_on, RanOn::Processor, "{name}");
        assert!(sol.info.fell_back.as_deref().map_or(false, |w| !w.is_empty()), "{name}: no reason given");
        assert_eq!(expected_path(&asked), RanOn::Processor, "{name}");
    }
}

/// a. Same bits after N steps, every case, both paths. Also g: a second
/// run on the graphics processor gives the same bits again.
#[test]
fn same_bits_after_n_steps() {
    let _g = alone();
    for (name, s) in cases() {
        // Rising warm air makes the smallest numbers: more steps for it.
        let more: &[usize] = if name.contains("rising") { &[1, 7, 150, 400, 1200] } else { &[1, 7, 150] };
        for &steps in more {
            let s = capped(s.clone(), steps);
            let (cpu, seen_cpu) = solve(&s, Gpu::Off, None);
            let (gpu, seen_gpu) = solve(&s, Gpu::Auto, None);
            println!("{name}, {steps} steps: {} cells, stages {:?}, {} reports; processor {:.2} s, {} {:.2} s", cpu.info.cells, stages(&seen_cpu), seen_cpu.len(), cpu.info.seconds, gpu.info.ran_on.label(), gpu.info.seconds);
            assert_eq!(cpu.info.ran_on, RanOn::Processor);
            assert_eq!(cpu.info.fell_back, None, "{name}: turned off is not a fallback");
            assert!(seen_cpu.iter().all(|p| p.ran_on == RanOn::Processor && p.fell_back.is_none()));
            same(&format!("{name}, {steps} steps, processor against graphics processor"), &s, &cpu, &gpu);
            same_reports(name, &seen_cpu, &seen_gpu);
            check_path(name, &s, &gpu, &seen_gpu);
            if steps == 150 {
                let (again, seen_again) = solve(&s, Gpu::Auto, None);
                same(&format!("{name}: two runs on the graphics processor"), &s, &gpu, &again);
                assert_eq!(seen_gpu, seen_again, "{name}: two runs report differently");
            }
        }
    }
}

fn stages(seen: &[Seen]) -> Vec<(Stage, usize)> {
    let mut out: Vec<(Stage, usize)> = Vec::new();
    for p in seen {
        match out.last_mut() {
            Some(l) if l.0 == p.stage => l.1 = p.step,
            _ => out.push((p.stage, p.step)),
        }
    }
    out
}

/// a. Same bits at the end of whole solves that run until they settle.
#[test]
fn same_bits_at_the_end_of_a_full_solve() {
    let _g = alone();
    for (name, s) in [("tube with inlet, 1 mm", tube(1.0)), ("heated chip, 1 mm", heat(1.0, false)), ("heated chip with rising air, 1 mm", heat(1.0, true)), ("cube in wind, 3 mm", cube_wind(3.0))] {
        let (cpu, seen_cpu) = solve(&s, Gpu::Off, None);
        let (gpu, seen_gpu) = solve(&s, Gpu::Auto, None);
        println!("{name}: {} steps, settled {}; processor {:.2} s, {} {:.2} s", cpu.info.steps, cpu.info.settled, cpu.info.seconds, gpu.info.ran_on.label(), gpu.info.seconds);
        same(&format!("{name}, whole solve"), &s, &cpu, &gpu);
        same_reports(name, &seen_cpu, &seen_gpu);
        check_path(name, &s, &gpu, &seen_gpu);
    }
}

/// The number of processor threads does not change the bits on either path.
#[test]
fn threads_do_not_change_the_bits() {
    let _g = alone();
    let s = capped(fan(3.0), 120);
    let (want, _) = solve(&s, Gpu::Off, None);
    for threads in [1usize, 3, 8] {
        let mut t = s.clone();
        t.options.threads = threads;
        let (got, _) = solve(&t, Gpu::Auto, None);
        same(&format!("{threads} threads"), &s, &want, &got);
    }
}

/// A flow model the graphics path does not have runs on the processor and says so.
#[test]
fn another_model_runs_on_the_processor() {
    let _g = alone();
    let mut s = capped(tube(1.0), 60);
    s.options.model = reopenscad_airflow::Model::Trt;
    let (off, _) = solve(&s, Gpu::Off, None);
    let (auto, seen) = solve(&s, Gpu::Auto, None);
    same("another model", &s, &off, &auto);
    assert_eq!(auto.info.ran_on, RanOn::Processor);
    assert!(auto.info.fell_back.is_some(), "no reason given");
    assert!(seen.iter().all(|p| p.ran_on == RanOn::Processor));
    assert_eq!(expected_path(&s), RanOn::Processor);
}

/// b. Every injected failure: the solve finishes on the processor, says
/// why in plain words, and every stored field and reading equals a pure
/// processor run. With a coarse start (two stages) and without.
#[test]
fn fallback_matrix() {
    let _g = alone();
    for (name, s) in [("fan duct, 3 mm, one stage", capped(fan(3.0), 300)), ("cube in wind, 2 mm, two stages", capped(cube_wind(2.0), 300)), ("heated chip with rising air", capped(heat(1.0, true), 300))] {
        let (want, seen_want) = solve(&s, Gpu::Off, None);
        assert_eq!(stage_count(&s, &want) == 2, name.contains("two stages"), "{name}");
        for (fail, text) in [(GpuFail::NoDevice, "no graphics processor"), (GpuFail::Kernel, "program"), (GpuFail::Memory, "the grid needs"), (GpuFail::SelfCheck, "start check")] {
            let before = gpu_touch_count();
            let (got, seen) = solve(&s, Gpu::Auto, Some(fail));
            let touches = gpu_touch_count() - before;
            let why = got.info.fell_back.clone().unwrap_or_default();
            println!("{name}, {fail:?}: \"{why}\" ({touches} touches)");
            assert_eq!(got.info.ran_on, RanOn::Processor, "{name}, {fail:?}");
            assert!(!why.is_empty(), "{name}, {fail:?}: no reason given");
            assert!(seen.iter().all(|p| p.ran_on == RanOn::Processor), "{name}, {fail:?}: a report says graphics processor");
            // The reason is that of the stage (a memory text names the stage's grid).
            assert!(seen.iter().all(|p| p.fell_back.as_deref().map_or(false, |w| !w.is_empty())), "{name}, {fail:?}: a report lacks the reason");
            assert_eq!(seen.last().map(|p| p.fell_back.clone()), Some(got.info.fell_back.clone()).filter(|_| !seen.is_empty()), "{name}, {fail:?}: the last report and the result give different reasons");
            same(&format!("{name}, {fail:?} against the processor"), &s, &want, &got);
            same_reports(name, &seen_want, &seen);
            if here() {
                assert!(why.contains(text), "{name}, {fail:?}: \"{why}\" does not say \"{text}\"");
            }
            if fail == GpuFail::NoDevice {
                assert_eq!(touches, 0, "{name}: with no device nothing of the graphics module may be entered");
            }
            let mut t = s.clone();
            t.options.gpu_fail = Some(fail);
            assert_eq!(expected_path(&t), RanOn::Processor, "{name}, {fail:?}");
        }
    }
}

/// b. The graphics processor stops in the middle: at the first step, in
/// the middle, at the last step of a stage (the step before the stage
/// changes, and the last step of the run) and past the end. The run goes
/// on from the last good step: the steps before the stop were done by the
/// graphics processor (counted), the result equals a pure processor run,
/// and no report repeats or goes back.
#[test]
fn stops_in_the_middle() {
    let _g = alone();
    let cap = 450usize;
    for (name, s) in [("fan duct, 3 mm, one stage", capped(fan(3.0), cap)), ("cube in wind, 3 mm, one stage", capped(cube_wind(3.0), cap)), ("cube in wind, 2 mm, two stages", capped(cube_wind(2.0), cap)), ("heated chip with rising air", capped(heat(1.0, true), cap))] {
        let (want, seen_want) = solve(&s, Gpu::Off, None);
        let n_stages = stage_count(&s, &want);
        assert_eq!(n_stages == 2, name.contains("two stages"), "{name}");
        assert!(!name.contains("cube") || seen_want.len() as u64 >= 2 * n_stages, "{name}: too few progress reports to check ({})", seen_want.len());
        // The cap ends every stage here, so the last step of each stage is cap - 1.
        assert_eq!(want.info.steps, cap, "{name}: the run was meant to end at the cap");
        // What a run costs in touches besides its steps: measured with a stop at step 0.
        let mut base = None;
        for at in [0usize, 1, 220, cap - 2, cap - 1, cap, cap + 50] {
            let before = gpu_touch_count();
            let (got, seen) = solve(&s, Gpu::Auto, Some(GpuFail::MidRun(at)));
            let touches = gpu_touch_count() - before;
            let why = got.info.fell_back.clone();
            println!("{name}, stop at step {at}: {:?}, {touches} touches, stages {:?}", why, stages(&seen));
            same(&format!("{name}, stop at step {at} against the processor"), &s, &want, &got);
            same_reports(name, &seen_want, &seen);
            assert_eq!(got.info.steps, want.info.steps);
            for w in seen.windows(2) {
                assert!(w[1].stage != w[0].stage || w[1].step > w[0].step, "{name}, stop at {at}: a report went back from step {} to {}", w[0].step, w[1].step);
            }
            if !here() {
                assert_eq!(got.info.ran_on, RanOn::Processor);
                assert!(why.is_some());
                continue;
            }
            if at >= cap {
                // Never reached: a whole run on the graphics processor.
                assert_eq!(got.info.ran_on, RanOn::Gpu, "{name}, stop at {at}: {why:?}");
                assert_eq!(why, None);
                assert!(seen.iter().all(|p| p.ran_on == RanOn::Gpu));
                continue;
            }
            assert_eq!(got.info.ran_on, RanOn::Processor, "{name}, stop at {at}");
            let why = why.expect("a reason");
            assert!(why.contains(&format!("step {at}")), "{name}: \"{why}\" does not name step {at}");
            // A report after `step` steps: steps 0..step-1 are done. The
            // stop is in step `at`, so reports up to `at` are still from
            // the graphics processor and later ones from the processor.
            for p in &seen {
                let want_on = if p.step <= at { RanOn::Gpu } else { RanOn::Processor };
                assert_eq!(p.ran_on, want_on, "{name}, stop at {at}: report at step {} of {:?}", p.step, p.stage);
                assert_eq!(p.fell_back.is_some(), p.ran_on == RanOn::Processor, "{name}, stop at {at}: report at step {}", p.step);
            }
            // Each stage hands `at` good steps and the failing one to the
            // graphics processor, and nothing after.
            match base {
                None => base = Some(touches - n_stages),
                Some(b) => assert_eq!(touches, b + n_stages * (at as u64 + 1), "{name}, stop at {at}: the graphics processor was not handed exactly the steps before the stop"),
            }
        }
    }
}

/// e. Progress: reports arrive, steps rise within a stage, the coarse
/// stage comes first, simulated time rises, and each carries the path.
#[test]
fn progress_reports() {
    let _g = alone();
    let s = capped(cube_wind(2.0), 600);
    for (gpu, fail) in [(Gpu::Off, None), (Gpu::Auto, None), (Gpu::Auto, Some(GpuFail::MidRun(250)))] {
        let (sol, seen) = solve(&s, gpu, fail);
        assert!(seen.len() >= 4, "{gpu:?} {fail:?}: only {} reports", seen.len());
        let st = stages(&seen);
        assert_eq!(st.iter().map(|x| x.0).collect::<Vec<_>>(), vec![Stage::CoarseStart, Stage::Running], "{gpu:?} {fail:?}");
        for w in seen.windows(2) {
            if w[0].stage == w[1].stage {
                assert!(w[1].step > w[0].step, "steps do not rise: {} then {}", w[0].step, w[1].step);
                assert!(f64::from_bits(w[1].sim_time) > f64::from_bits(w[0].sim_time));
                assert_eq!((w[0].cells, w[0].min_steps, w[0].max_steps), (w[1].cells, w[1].min_steps, w[1].max_steps));
            }
        }
        assert!(seen.iter().all(|p| p.step <= p.max_steps && p.step > 0));
        let last = seen.last().unwrap();
        assert_eq!(last.ran_on, sol.info.ran_on, "the last report and the result disagree");
        assert_eq!(last.fell_back, sol.info.fell_back);
        if here() && fail.is_some() {
            // The path changes once in each stage, from graphics processor to processor.
            for stage in [Stage::CoarseStart, Stage::Running] {
                let of: Vec<RanOn> = seen.iter().filter(|p| p.stage == stage).map(|p| p.ran_on).collect();
                let changes = of.windows(2).filter(|w| w[0] != w[1]).count();
                assert_eq!((of.first(), of.last(), changes), (Some(&RanOn::Gpu), Some(&RanOn::Processor), 1), "{stage:?}");
            }
        }
    }
}

/// d. The crate keeps nothing between runs: a run cancelled on one path
/// stops at the same step with the same error as on the other, and the
/// next run, on the other path, is the same as if nothing had come before.
#[test]
fn cancelled_then_run_again_on_the_other_path() {
    let _g = alone();
    let s = capped(cube_wind(3.0), 700);
    let (want, _) = solve(&s, Gpu::Off, None);
    let cancel = |gpu: Gpu| {
        let mut t = s.clone();
        t.options.gpu = gpu;
        let mut n = 0;
        let r = run(&t, &mut |_: &Progress| {
            n += 1;
            n < 3
        });
        match r {
            Err(Unknown::Cancelled { step }) => step,
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("not cancelled"),
        }
    };
    let (a, b) = (cancel(Gpu::Auto), cancel(Gpu::Off));
    assert_eq!(a, b, "cancelled at different steps");
    for (first, then) in [(Gpu::Auto, Gpu::Off), (Gpu::Off, Gpu::Auto)] {
        cancel(first);
        let (got, _) = solve(&s, then, None);
        same(&format!("cancelled on {first:?}, then a whole run on {then:?}"), &s, &want, &got);
    }
}
