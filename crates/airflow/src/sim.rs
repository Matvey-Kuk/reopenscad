//! A lattice with its collision model chosen at run time.
use crate::collide::{Bgk, Collision, Model, Rlb, Rlbb, Rr3, Rr3b, Trt};
use crate::lattice::Lattice;
use crate::par::Par;
use crate::real::Real;

/// Whether a solve may use the graphics processor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Gpu {
    /// Use it where there is one that can take the grid; else the processor.
    #[default]
    Auto,
    /// The processor only.
    Off,
}

/// Tests only: makes the graphics path fail at one point, as if the
/// machine had done so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuFail {
    /// No device.
    NoDevice,
    /// The solver's program for it does not build.
    Kernel,
    /// The grid does not fit its memory.
    Memory,
    /// It stops in the step with this number (counted from 0).
    MidRun(usize),
    /// It gives other bits than the processor in the start check.
    SelfCheck,
    /// The start check's processor side keeps numbers below the 32-bit
    /// range's lower end, as a device might: the check must catch it.
    KeepsTiny,
}

/// What did the steps of a solve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RanOn {
    Gpu,
    Processor,
}

impl RanOn {
    pub fn label(self) -> &'static str {
        match self {
            RanOn::Gpu => "gpu",
            RanOn::Processor => "processor",
        }
    }
}

pub(crate) static TOUCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Tests only: how often this process has entered the graphics module
/// (device lookup, kernel build, start check, every step handed over).
/// Always 0 where there is no such module.
#[doc(hidden)]
pub fn gpu_touch_count() -> u64 {
    TOUCHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The name of the graphics processor a solve would use, or why there is
/// none, in plain words. Cheap: nothing is built.
pub fn gpu_available() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        crate::gpu::Metal::device_name()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(NOT_HERE.into())
    }
}

#[cfg(not(target_os = "macos"))]
const NOT_HERE: &str = "the graphics processor is used on macOS only so far";

pub struct Flow<R: Real> {
    /// The graphics processor that takes the plain cells of each step, if
    /// one is used (`use_gpu`). First, so that it lets go of the fields'
    /// memory before the lattice frees it.
    #[cfg(target_os = "macos")]
    pub(crate) gpu: Option<Box<crate::gpu::Metal>>,
    /// After `use_gpu`, change the numbers in its fields freely, but
    /// replace no field (or the whole) by another without calling
    /// `use_gpu` again: the graphics processor keeps the old one's memory.
    pub lat: Lattice<R>,
    pub model: Model,
    /// Relaxation time of the molecular viscosity: `3 nu + 1/2`.
    pub tau: f64,
    /// Smagorinsky constant; 0 switches the eddy model off.
    pub cs: f64,
    /// Why the graphics processor is not used, if it was asked for, in
    /// plain words.
    pub fell_back: Option<String>,
    fail: Option<GpuFail>,
}

impl<R: Real> Flow<R> {
    pub fn new(lat: Lattice<R>, model: Model, tau: f64, cs: f64) -> Flow<R> {
        Flow {
            lat,
            model,
            tau,
            cs,
            #[cfg(target_os = "macos")]
            gpu: None,
            fell_back: None,
            fail: None,
        }
    }

    /// What does the steps now.
    pub fn ran_on(&self) -> RanOn {
        #[cfg(target_os = "macos")]
        if self.gpu.is_some() {
            return RanOn::Gpu;
        }
        RanOn::Processor
    }

    /// Hands the plain cells of each step to the graphics processor if
    /// there is one that can take this field. Otherwise the processor does
    /// every cell as before and `fell_back` says why. `fail`: tests only.
    pub fn use_gpu(&mut self, fail: Option<GpuFail>) -> bool {
        self.fail = fail;
        match self.try_gpu() {
            Ok(()) => {
                self.fell_back = None;
                true
            }
            Err(e) => {
                self.fell_back = Some(e);
                false
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn try_gpu(&mut self) -> Result<(), String> {
        Err(NOT_HERE.into())
    }

    #[cfg(target_os = "macos")]
    fn try_gpu(&mut self) -> Result<(), String> {
        use crate::gpu::Metal;
        if std::any::TypeId::of::<R>() != std::any::TypeId::of::<f32>() || self.model != Model::Rr3b {
            return Err("the graphics processor runs the standard flow model only".into());
        }
        if self.fail == Some(GpuFail::NoDevice) {
            return Err(crate::gpu::NO_DEVICE.into());
        }
        let g = Box::new(Metal::new(self.fail == Some(GpuFail::Kernel))?);
        // SAFETY: R is f32 (checked just above), so this is the same type,
        // and `self.lat` is not used otherwise while `lat` lives.
        let lat = unsafe { &mut *(&mut self.lat as *mut Lattice<R> as *mut Lattice<f32>) };
        let need = Metal::bytes(lat) as u64;
        let mut has = if g.advised > 0 { g.advised } else { u64::MAX };
        if self.fail == Some(GpuFail::Memory) {
            has = need / 2;
        }
        let largest = (lat.cells() * crate::collide::Q * 4) as u64;
        if need > has || largest > g.max_buffer as u64 || lat.cells() as u64 * crate::collide::Q as u64 > u32::MAX as u64 {
            let size = |b: u64| if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", b.div_ceil(1_000_000)) };
            return Err(format!("the grid needs {} and the graphics processor has {}", size(need), size(has.min(2 * g.max_buffer as u64))));
        }
        Metal::prepare(lat)?;
        let g = start_check(g, self.tau, self.cs, self.fail)?;
        self.gpu = Some(g);
        Ok(())
    }

    /// One step with the graphics processor. If it fails, it is dropped and
    /// the step is done on the processor instead: the field is then as
    /// after any step, and the run goes on from there.
    #[cfg(target_os = "macos")]
    fn step_gpu(&mut self, par: &Par) {
        let Some(mut g) = self.gpu.take() else { return };
        let (t, c) = (self.tau, self.cs);
        // SAFETY: R is f32 (`try_gpu` sets `self.gpu` only then), so this is
        // the same type; `self.lat` is not used otherwise while `lat` lives.
        let lat = unsafe { &mut *(&mut self.lat as *mut Lattice<R> as *mut Lattice<f32>) };
        let m = <Rr3b<f32> as Collision<f32>>::new(t, c);
        let step = lat.steps;
        lat.step_begin();
        let t0 = std::time::Instant::now();
        let done = match g.launch(lat, t, c) {
            Ok(p) => {
                let t1 = std::time::Instant::now();
                lat.step_cells(&m, par, true);
                let t2 = std::time::Instant::now();
                let r = g.wait(p);
                g.spent[0] += (t1 - t0).as_secs_f64();
                g.spent[1] += (t2 - t1).as_secs_f64();
                g.spent[2] += t2.elapsed().as_secs_f64();
                g.steps += 1;
                // The injected failure comes after the graphics processor
                // has written its cells: the worst moment.
                match self.fail {
                    Some(GpuFail::MidRun(n)) if step as usize >= n => Err("stopped (test)".to_string()),
                    _ => r,
                }
            }
            Err(e) => Err(e),
        };
        match done {
            Ok(()) => {
                lat.step_end();
                self.gpu = Some(g);
            }
            Err(_) => {
                // Every cell again on the processor: a step reads the old
                // field only and writes the second copy, which is not the
                // field until `step_end`, so nothing half-written is kept.
                lat.step_cells(&m, par, false);
                lat.step_end();
                self.fell_back = Some(format!("the graphics processor stopped at step {step}; the processor went on from there"));
            }
        }
    }

    /// Lattice viscosity.
    pub fn nu(&self) -> f64 {
        (self.tau - 0.5) / 3.0
    }

    pub fn step(&mut self, par: &Par) {
        #[cfg(target_os = "macos")]
        if self.gpu.is_some() {
            return self.step_gpu(par);
        }
        let (t, c) = (self.tau, self.cs);
        match self.model {
            Model::Bgk => self.lat.step(&<Bgk<R> as Collision<R>>::new(t, c), par),
            Model::Trt => self.lat.step(&<Trt<R> as Collision<R>>::new(t, c), par),
            Model::Rlb => self.lat.step(&<Rlb<R> as Collision<R>>::new(t, c), par),
            Model::Rr3 => self.lat.step(&<Rr3<R> as Collision<R>>::new(t, c), par),
            Model::Rlbb => self.lat.step(&<Rlbb<R> as Collision<R>>::new(t, c), par),
            Model::Rr3b => self.lat.step(&<Rr3b<R> as Collision<R>>::new(t, c), par),
        }
    }

    pub fn run(&mut self, steps: usize, par: &Par) {
        for _ in 0..steps {
            self.step(par);
        }
    }
}

#[cfg(target_os = "macos")]
const DIFFERENT: &str = "the graphics processor gave a different answer in the start check";

/// The start check, run at the start of every stage of every solve (some
/// milliseconds). The graphics processor is used only if every bit agrees
/// with the processor's in all parts:
/// 1. the single operations of a step (`check_ops`);
/// 2. a small box with tiny forces, step by step (`tiny_box`);
/// 3. a small box with a heated chip and gravity, step by step, with the
///    solver's own heat (`warm_chip`).
/// What it cannot see: a difference that needs other values or more steps
/// than these, and a device that goes wrong later in a run.
#[cfg(target_os = "macos")]
fn start_check(mut g: Box<crate::gpu::Metal>, tau: f64, cs: f64, fail: Option<GpuFail>) -> Result<Box<crate::gpu::Metal>, String> {
    let keeps_tiny = fail == Some(GpuFail::KeepsTiny);
    if !check_ops(&mut g, keeps_tiny)? {
        return Err(DIFFERENT.into());
    }
    let g = check_steps(g, &|| tiny_box(tau, cs), 24, keeps_tiny)?;
    let g = check_steps(g, &|| warm_chip(tau, cs), 24, keeps_tiny)?;
    if fail == Some(GpuFail::SelfCheck) {
        return Err(DIFFERENT.into());
    }
    Ok(g)
}

/// The single operations of a step (times, plus, minus, divided by, root,
/// times-then-plus) on all pairs of a list of numbers that holds the edges
/// (`edge_pairs`): whether both processors give the same bits.
#[cfg(target_os = "macos")]
fn check_ops(g: &mut crate::gpu::Metal, keeps_tiny: bool) -> Result<bool, String> {
    let (a, b) = edge_pairs();
    let there = g.edge_ops(&a, &b)?;
    let here = edge_ops_here(&a, &b, keeps_tiny);
    Ok(here.iter().zip(&there).all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan())))
}

/// A small flow of the start check; with heat, the air's temperature and
/// gravity (lattice units).
#[cfg(target_os = "macos")]
type Scene = (Flow<f32>, Option<(crate::heat::Thermal, [f64; 3])>);

/// Runs a scene on both processors and compares every stored number after
/// every step (a tiny difference may be gone again some steps later).
#[cfg(target_os = "macos")]
fn check_steps(g: Box<crate::gpu::Metal>, scene: &dyn Fn() -> Scene, steps: usize, keeps_tiny: bool) -> Result<Box<crate::gpu::Metal>, String> {
    let par = Par::new(1);
    let ((mut a, mut heat), (mut b, _)) = (scene(), scene());
    a.lat.keep_tiny = keeps_tiny;
    crate::gpu::Metal::prepare(&mut b.lat)?;
    b.gpu = Some(g);
    for _ in 0..steps {
        if let Some((t, gravity)) = &heat {
            t.buoyancy(&mut a.lat, *gravity, 1.0 / 298.0, t.ambient, &par);
            b.lat.force.copy_from_slice(&a.lat.force);
        }
        a.step(&par);
        b.step(&par);
        if b.gpu.is_none() {
            return Err(b.fell_back.unwrap_or_else(|| "the graphics processor stopped in the start check".into()));
        }
        // Both flows are the same up to here, so one of them carries the heat.
        if let Some((t, _)) = &mut heat {
            t.step_air(&a.lat, &par);
        }
        let same = a.lat.f.iter().zip(&b.lat.f).all(|(x, y)| x.to_bits() == y.to_bits())
            && a.lat.u.iter().zip(&b.lat.u).all(|(x, y)| x.map(f32::to_bits) == y.map(f32::to_bits))
            && a.lat.tau_out.iter().zip(&b.lat.tau_out).all(|(x, y)| x.to_bits() == y.to_bits())
            && a.lat.bforce.iter().zip(&b.lat.bforce).all(|(x, y)| x.map(f32::to_bits) == y.map(f32::to_bits));
        if !same {
            return Err(DIFFERENT.into());
        }
    }
    let mut g = b.gpu.take().ok_or("the graphics processor stopped in the start check")?;
    // The scene's fields are freed on return.
    g.forget();
    Ok(g)
}

/// A box with a body, mixing lengths, and a force on every cell that is
/// ordinary in most cells and near or below the 32-bit range's end in
/// others; half of the box starts almost at rest.
#[cfg(target_os = "macos")]
fn tiny_box(tau: f64, cs: f64) -> Scene {
    let mut b = crate::boundary::Builder::new([11, 9, 9], [true, false, false]);
    b.solid_fn(2, |p| ((p[0] - 4.3).powi(2) + (p[1] - 4.1).powi(2) + (p[2] - 3.7).powi(2)).sqrt() - 2.1);
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, tau, cs);
    f.lat.store_u();
    f.lat.store_tau();
    f.lat.enable_force();
    let n = f.lat.cells();
    for c in 0..n {
        let k = [1e-6, 1e-6, 1e-33, 1e-6, 1e-20, 1e-6, 3e-38, 1e-6, 1e-6, 1e-42, 1e-6][c % 11];
        // The far half: tiny forces alone.
        let k = if c > n / 2 { [1e-18, 1e-19, 1e-33, 1e-20, 3e-38, 1e-42][c % 6] } else { k };
        f.lat.force[c] = [k * (c % 7) as f32, -2.0 * k * (c % 5) as f32, k * (c % 3) as f32];
    }
    f.lat.mix = (0..n).map(|c| 1.0 + 0.25 * (c % 4) as f32).collect();
    f.lat.init(|p| if p[2] < 5 { (0.001 * (p[0] as f64 * 0.7).sin(), [0.04 * (p[1] as f64 * 0.5).sin(), 0.03 * (p[2] as f64 * 0.6).cos(), 0.02]) } else { (0.0, [1e-36 * p[0] as f64, 0.0, 1e-40]) });
    (f, None)
}

/// A closed box of still air with a hot chip near one end and gravity: the
/// flow spreads cell by cell from ordinary numbers down to nothing, over
/// the part with walls close by. This is the case the two paths once
/// differed in after 7 steps. Now that nothing below `STORED_LEAST` is
/// kept, a device that only treats tiny numbers otherwise passes it (its
/// numbers do not get that small any more); `check_ops` and `tiny_box`
/// are what catches such a device.
#[cfg(target_os = "macos")]
fn warm_chip(tau: f64, cs: f64) -> Scene {
    let mut b = crate::boundary::Builder::new([18, 6, 5], [false; 3]);
    b.tag_where(|p| (p[0] >= 1 && p[0] < 3 && p[1] >= 2 && p[1] < 4 && p[2] < 2).then_some(2));
    let tags = b.tag.clone();
    let mut f = Flow::<f32>::new(b.build(), Model::Rr3b, tau, cs);
    f.lat.store_u();
    f.lat.store_tau();
    f.lat.enable_force();
    let mut t = crate::heat::Thermal::new(&tags, f.lat.s, [false; 3], 25.0, 1e-3, 1e-4, 0.026, 1200.0, tau);
    t.set_fixed(2, 85.0);
    (f, Some((t, [0.0, 0.0, -1e-4])))
}

/// All pairs of the edge numbers of the start check.
#[cfg(target_os = "macos")]
fn edge_pairs() -> (Vec<f32>, Vec<f32>) {
    let least = f32::MIN_POSITIVE;
    let p = |e: i32| 2.0f32.powi(e);
    let stored = crate::lattice::STORED_LEAST as f32;
    let mut v = vec![
        0.0,
        f32::from_bits(1),
        f32::from_bits(0x0040_0000),
        f32::from_bits(0x007f_ffff),
        least,
        f32::from_bits(0x0080_0001),
        2.0 * least,
        3e-38,
        1e-33,
        1e-30,
        f32::from_bits(stored.to_bits() - 1),
        stored,
        f32::from_bits(stored.to_bits() + 1),
        p(-64),
        p(-63),
        f32::from_bits(p(-63).to_bits() - 1),
        // Times the number just above 2^-63: a result below the smallest
        // full number that rounds up to it.
        f32::from_bits(p(-63).to_bits() - 2),
        f32::from_bits(p(-63).to_bits() + 1),
        p(-62),
        1e-12,
        1e-6,
        0.03,
        0.5,
        f32::from_bits(1.0f32.to_bits() - 1),
        1.0,
        f32::from_bits(1.0f32.to_bits() + 1),
        1.5,
        3.0,
        1e6,
        p(63),
        1e19,
        1e30,
    ];
    let neg: Vec<f32> = v.iter().map(|x| -x).collect();
    v.extend(neg);
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for x in &v {
        for y in &v {
            a.push(*x);
            b.push(*y);
        }
    }
    (a, b)
}

/// The same six results per pair as `gpu::Metal::edge_ops`, on this
/// thread, with numbers below the 32-bit range's end taken as zero (or,
/// for the test of the check itself, kept).
#[cfg(target_os = "macos")]
#[inline(never)]
fn edge_ops_here(a: &[f32], b: &[f32], keep_tiny: bool) -> Vec<f32> {
    crate::tiny::within(!keep_tiny, || {
        let mut out = Vec::with_capacity(6 * a.len());
        for (x, y) in a.iter().zip(b) {
            let (x, y) = (std::hint::black_box(*x), std::hint::black_box(*y));
            let m = std::hint::black_box(x * y);
            out.extend_from_slice(&[m, x + y, x - y, x / y, x.abs().sqrt(), m + x]);
        }
        out
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// Each part of the start check passes here; the single operations and
    /// the tiny box each catch, alone, a processor that treats tiny numbers
    /// otherwise.
    #[test]
    fn the_start_check_catches_other_tiny_numbers() {
        let Ok(mut g) = crate::gpu::Metal::new(false).map(Box::new) else {
            println!("no graphics processor here: nothing to check");
            return;
        };
        for (tau, cs) in [(0.52, 0.16), (0.8, 0.0), (0.5004, 0.16)] {
            let t = std::time::Instant::now();
            assert_eq!(check_ops(&mut g, false), Ok(true));
            println!("single operations: {:.1} ms", 1e3 * t.elapsed().as_secs_f64());
            assert_eq!(check_ops(&mut g, true), Ok(false));
            for (name, scene, steps) in [("tiny box", &(|| tiny_box(tau, cs)) as &dyn Fn() -> Scene, 24), ("warm chip", &|| warm_chip(tau, cs), 24)] {
                let t = std::time::Instant::now();
                g = check_steps(g, scene, steps, false).unwrap_or_else(|e| panic!("{name}: {e}"));
                println!("{name}: {:.1} ms", 1e3 * t.elapsed().as_secs_f64());
                let other = Box::new(crate::gpu::Metal::new(false).unwrap());
                let caught = check_steps(other, scene, steps, true).err();
                println!("{name}, numbers kept: {caught:?}");
                assert!(name == "warm chip" || caught.as_deref() == Some(DIFFERENT), "{name}, tau {tau}: not caught");
            }
        }
    }
}
