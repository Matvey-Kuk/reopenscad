//! The plain air cells of a flow step on the Apple GPU (Metal).
//!
//! No crate is used: Metal is reached through the Objective-C runtime that
//! every Mac has (`libobjc`, `Metal.framework`), and the kernel is Metal
//! Shading Language source compiled when the solver starts.
//!
//! Division of work in one step: the GPU writes every cell of kind `FLUID`
//! (nothing but air around it) into the second copy; the processor writes
//! the cells in `bcells` (walls, openings, sponge) with the same code as
//! always, at the same time. Both read the first copy only. The field's
//! memory is shared between the two (Apple GPUs use the main memory), so
//! nothing is copied and everything else in the solver (fans, heat,
//! samples, pictures, resume) reads and writes the field as before.
//!
//! Only `f32` fields and the `Rr3b` collision model.
#![cfg(target_os = "macos")]
use crate::collide::{smag_factor, C, Q, T3, W};
use crate::lattice::Lattice;
use std::ffi::{c_char, c_void, CStr, CString};

type Id = *mut c_void;
type Sel = *const c_void;

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> Id;
    fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(p: *mut c_void);
}
#[link(name = "Metal", kind = "framework")]
extern "C" {
    fn MTLCreateSystemDefaultDevice() -> Id;
}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[repr(C)]
#[derive(Clone, Copy)]
struct MtlSize {
    w: usize,
    h: usize,
    d: usize,
}

fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap();
    // SAFETY: a NUL-terminated name; the runtime copies it.
    unsafe { sel_registerName(c.as_ptr()) }
}

/// `[obj sel args...]` with the exact C prototype of the method.
/// SAFETY (of every use): `objc_msgSend` must be called through a function
/// pointer of the method's own prototype; each use below gives the types of
/// the method it names (from Metal's and Foundation's headers), and `$obj`
/// is a live object of a class that has the method.
macro_rules! msg {
    ($ret:ty; $obj:expr, $sel:expr $(, $arg:expr => $t:ty)*) => {{
        let f: unsafe extern "C" fn(Id, Sel $(, $t)*) -> $ret = std::mem::transmute(objc_msgSend as unsafe extern "C" fn());
        f($obj, sel($sel) $(, $arg)*)
    }};
}

/// An autoreleased NSString. SAFETY: call inside an autorelease pool.
unsafe fn nsstring(s: &str) -> Id {
    let c = CString::new(s).unwrap();
    let cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
    msg!(Id; cls, "stringWithUTF8String:", c.as_ptr() => *const c_char)
}

/// SAFETY: `ns` is null or a live NSString.
unsafe fn text(ns: Id) -> String {
    if ns.is_null() {
        return String::new();
    }
    let p = msg!(*const c_char; ns, "UTF8String");
    if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
}

/// SAFETY: `err` is null or a live NSError.
unsafe fn error_text(err: Id) -> String {
    if err.is_null() { "no error given".into() } else { text(msg!(Id; err, "localizedDescription")) }
}

pub const PAGE: usize = 16384;
pub const NO_DEVICE: &str = "no graphics processor on this computer";
pub const NOT_USABLE: &str = "the graphics processor of this computer is not one the solver can use";

/// Whether the solver can use this device: an Apple chip that shares the
/// main memory and takes a grid that is no multiple of the thread groups
/// (`dispatchThreads`; family Apple4 on). On others that call may end the
/// program, so they are refused before anything is built.
/// SAFETY: `dev` is a live Metal device.
unsafe fn usable(dev: Id) -> bool {
    let has = |name: &str| msg!(bool; dev, "respondsToSelector:", sel(name) => Sel);
    has("supportsFamily:") && has("hasUnifiedMemory") && msg!(bool; dev, "supportsFamily:", 1004isize => isize) && msg!(bool; dev, "hasUnifiedMemory")
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    sx: u32,
    sy: u32,
    sz: u32,
    flags: u32,
    tau: f32,
    smag: f32,
    gx: f32,
    gy: f32,
    gz: f32,
}

pub struct Metal {
    dev: Id,
    queue: Id,
    pso: Id,
    pso_edge: Id,
    /// (address, bytes) -> buffer over that memory.
    bufs: Vec<(usize, usize, Id)>,
    dummy: Id,
    group: [usize; 2],
    pub name: String,
    /// Largest single buffer the device takes, bytes.
    pub max_buffer: usize,
    /// Memory the system advises this process to stay under on the GPU, bytes.
    pub advised: u64,
    /// Seconds spent building the kernel.
    pub build_s: f64,
    /// Whether the kernel was built with contraction and unsafe maths off.
    pub strict: bool,
    /// Seconds so far: handing a step to the GPU, the processor's cells, waiting for the GPU after that; and steps.
    pub spent: [f64; 3],
    pub steps: u64,
}

// The Metal objects used here may be used from any thread.
// SAFETY: the device, queue, pipeline and buffers kept here are documented
// by Metal as usable from any thread; command buffers and encoders, which
// are not, never outlive one step on one thread (`Pending` is not Send).
unsafe impl Send for Metal {}
unsafe impl Sync for Metal {}

/// A step that the GPU is working on. Dropping it waits for the GPU, so
/// the fields it writes cannot be freed under it (a panic in between).
pub struct Pending {
    cb: Id,
    pool: *mut c_void,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // SAFETY: `cb` is the committed command buffer of this step, kept
        // alive by the pool; the pool was pushed on this thread (`Pending`
        // is not Send) and nothing pushed after it is still open.
        unsafe {
            msg!((); self.cb, "waitUntilCompleted");
            objc_autoreleasePoolPop(self.pool);
        }
    }
}

fn shader() -> String {
    // The shortest text that reads back as the same 32-bit number, as Rust
    // prints it: always with a point or an exponent ("0.5f", "1e-5f").
    let lit = |x: f64| format!("{:?}f", x as f32);
    let row = |v: Vec<String>| v.join(", ");
    let mut s = String::new();
    s += "#include <metal_stdlib>\nusing namespace metal;\n#pragma METAL fp contract(off)\n";
    s += "struct P { uint sx; uint sy; uint sz; uint flags; float tau; float smag; float gx; float gy; float gz; };\n";
    for a in 0..3 {
        s += &format!("constant int C{}[19] = {{ {} }};\n", a, row((0..Q).map(|i| C[i][a].to_string()).collect()));
        s += &format!("constant float F{}[19] = {{ {} }};\n", a, row((0..Q).map(|i| lit(C[i][a] as f64)).collect()));
    }
    s += &format!("constant float W[19] = {{ {} }};\n", row((0..Q).map(|i| lit(W[i])).collect()));
    for k in 0..6 {
        s += &format!("constant float T{}[19] = {{ {} }};\n", k, row((0..Q).map(|i| lit(T3[k][i])).collect()));
    }
    s += &format!("constant float THIRD = {};\n", lit(1.0 / 3.0));
    s += &format!("constant float LEAST = {};\n", lit(crate::lattice::STORED_LEAST));
    s += include_str!("flow_step.metal");
    s
}

/// A vector whose memory starts on a page and is whole pages long, as the
/// GPU needs to use it in place. The system allocator gives large blocks
/// this way; the caller checks the address.
/// Returns whether it moved.
fn on_pages<T: Copy>(v: &mut Vec<T>) -> bool {
    let size = std::mem::size_of::<T>();
    if v.is_empty() {
        return false;
    }
    let need = (v.len() * size).div_ceil(PAGE) * PAGE;
    if v.as_ptr() as usize % PAGE == 0 && v.capacity() * size >= need {
        return false;
    }
    // Small blocks may come from a pool that does not start on a page; the
    // allocator's large blocks (from 1 MB surely) do.
    for least in [need, need.max(1 << 20), need.max(4 << 20)] {
        let mut n: Vec<T> = Vec::with_capacity(least.div_ceil(size));
        n.extend_from_slice(v);
        let ok = n.as_ptr() as usize % PAGE == 0;
        *v = n;
        if ok {
            break;
        }
    }
    true
}

impl Metal {
    /// `break_kernel`: tests only, the kernel's source is made invalid.
    pub fn new(break_kernel: bool) -> Result<Metal, String> {
        crate::sim::TOUCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: plain calls into the Objective-C runtime with the
        // prototypes of the methods called; the pool is popped on this
        // thread, after every autoreleased object made in between.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let r = Metal::make(break_kernel);
            objc_autoreleasePoolPop(pool);
            r
        }
    }

    /// (Memory the system advises for the graphics processor, largest
    /// single buffer), bytes; `None` without a device.
    pub fn room() -> Option<(u64, u64)> {
        crate::sim::TOUCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: as in `new`; the device is released before returning.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let dev = MTLCreateSystemDefaultDevice();
            let r = if dev.is_null() {
                None
            } else if !usable(dev) {
                msg!((); dev, "release");
                None
            } else {
                let share = msg!(u64; dev, "recommendedMaxWorkingSetSize");
                let one = msg!(usize; dev, "maxBufferLength") as u64;
                msg!((); dev, "release");
                Some((if share > 0 { share } else { u64::MAX }, one))
            };
            objc_autoreleasePoolPop(pool);
            r
        }
    }

    /// The device's name, or why there is none. Cheap: builds nothing.
    pub fn device_name() -> Result<String, String> {
        crate::sim::TOUCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: as in `new`; the device is released before returning.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let dev = MTLCreateSystemDefaultDevice();
            let r = if dev.is_null() {
                Err(NO_DEVICE.to_string())
            } else if !usable(dev) {
                msg!((); dev, "release");
                Err(NOT_USABLE.to_string())
            } else {
                let n = text(msg!(Id; dev, "name"));
                msg!((); dev, "release");
                Ok(n)
            };
            objc_autoreleasePoolPop(pool);
            r
        }
    }

    /// SAFETY: call inside an autorelease pool.
    unsafe fn make(break_kernel: bool) -> Result<Metal, String> {
        let dev = MTLCreateSystemDefaultDevice();
        if dev.is_null() {
            return Err(NO_DEVICE.into());
        }
        if !usable(dev) {
            msg!((); dev, "release");
            return Err(NOT_USABLE.into());
        }
        let name = text(msg!(Id; dev, "name"));
        let max_buffer = msg!(usize; dev, "maxBufferLength");
        let advised = msg!(u64; dev, "recommendedMaxWorkingSetSize");
        let t = std::time::Instant::now();
        let opts = msg!(Id; msg!(Id; objc_getClass(b"MTLCompileOptions\0".as_ptr() as *const c_char), "alloc"), "init");
        let mut strict = false;
        if msg!(bool; opts, "respondsToSelector:", sel("setMathMode:") => Sel) {
            // Safe: no optimisation that could change a result. Precise functions.
            msg!((); opts, "setMathMode:", 0isize => isize);
            msg!((); opts, "setMathFloatingPointFunctions:", 1isize => isize);
            strict = true;
        } else {
            msg!((); opts, "setFastMathEnabled:", false => bool);
        }
        let mut err: Id = std::ptr::null_mut();
        let lib = msg!(Id; dev, "newLibraryWithSource:options:error:", nsstring(&(shader() + if break_kernel { "\nthis is not a program\n" } else { "" })) => Id, opts => Id, &mut err => *mut Id);
        msg!((); opts, "release");
        if lib.is_null() {
            msg!((); dev, "release");
            let _ = error_text(err);
            return Err("the graphics processor did not take the solver's program".into());
        }
        let func = msg!(Id; lib, "newFunctionWithName:", nsstring("flow_step") => Id);
        if func.is_null() {
            msg!((); lib, "release");
            msg!((); dev, "release");
            return Err("the graphics processor did not take the solver's program".into());
        }
        let func_edge = msg!(Id; lib, "newFunctionWithName:", nsstring("edge_ops") => Id);
        let mut err: Id = std::ptr::null_mut();
        let pso = msg!(Id; dev, "newComputePipelineStateWithFunction:error:", func => Id, &mut err => *mut Id);
        msg!((); func, "release");
        msg!((); lib, "release");
        if pso.is_null() {
            let _ = error_text(err);
            msg!((); func_edge, "release");
            msg!((); dev, "release");
            return Err("the graphics processor did not take the solver's program".into());
        }
        let mut err: Id = std::ptr::null_mut();
        let pso_edge = msg!(Id; dev, "newComputePipelineStateWithFunction:error:", func_edge => Id, &mut err => *mut Id);
        msg!((); func_edge, "release");
        let queue = msg!(Id; dev, "newCommandQueue");
        let dummy = msg!(Id; dev, "newBufferWithLength:options:", PAGE => usize, 0usize => usize);
        if queue.is_null() || dummy.is_null() || pso_edge.is_null() {
            for o in [dummy, queue, pso_edge, pso, dev] {
                msg!((); o, "release");
            }
            return Err("the graphics processor is not ready for work".into());
        }
        let w = msg!(usize; pso, "threadExecutionWidth").max(1);
        let most = msg!(usize; pso, "maxTotalThreadsPerThreadgroup").max(w);
        Ok(Metal { dev, queue, pso, pso_edge, bufs: Vec::new(), dummy, group: [w, (most / w).max(1)], name, max_buffer, advised, build_s: t.elapsed().as_secs_f64(), strict, spent: [0.0; 3], steps: 0 })
    }

    /// A buffer over `bytes` at `ptr`, without a copy.
    /// SAFETY: the memory at `ptr` must be readable and writable for
    /// `bytes` rounded up to whole pages, and stay so while a step that
    /// uses the buffer runs.
    unsafe fn buffer(&mut self, ptr: *const u8, bytes: usize) -> Result<Id, String> {
        if bytes == 0 {
            return Ok(self.dummy);
        }
        let len = bytes.div_ceil(PAGE) * PAGE;
        if let Some(b) = self.bufs.iter().find(|b| b.0 == ptr as usize && b.1 == len) {
            return Ok(b.2);
        }
        if ptr as usize % PAGE != 0 {
            return Err("a field does not start on a memory page".into());
        }
        if len > self.max_buffer {
            return Err(format!("a field of {} MB is more than the GPU takes in one piece ({} MB)", len >> 20, self.max_buffer >> 20));
        }
        let b = msg!(Id; self.dev, "newBufferWithBytesNoCopy:length:options:deallocator:", ptr as *mut c_void => *mut c_void, len => usize, 0usize => usize, std::ptr::null_mut() => Id);
        if b.is_null() {
            return Err(format!("the GPU did not take a field of {} MB", len >> 20));
        }
        self.bufs.push((ptr as usize, len, b));
        Ok(b)
    }

    /// Moves the lattice's fields onto whole memory pages (once), as the
    /// graphics processor needs to use them in place. Returns whether any
    /// field moved.
    pub fn prepare(lat: &mut Lattice<f32>) -> Result<bool, String> {
        let moved = on_pages(&mut lat.f) | on_pages(&mut lat.g) | on_pages(&mut lat.kind) | on_pages(&mut lat.u) | on_pages(&mut lat.force) | on_pages(&mut lat.mix) | on_pages(&mut lat.tau_out);
        let ok = [lat.f.as_ptr() as usize, lat.g.as_ptr() as usize, lat.kind.as_ptr() as usize, lat.u.as_ptr() as usize, lat.force.as_ptr() as usize, lat.mix.as_ptr() as usize, lat.tau_out.as_ptr() as usize];
        let lens = [lat.f.len(), lat.g.len(), lat.kind.len(), lat.u.len(), lat.force.len(), lat.mix.len(), lat.tau_out.len()];
        if ok.iter().zip(lens).any(|(p, n)| n > 0 && p % PAGE != 0) {
            return Err("the graphics processor cannot share this computer's memory layout".into());
        }
        Ok(moved)
    }

    /// Bytes of the fields the GPU would hold for this lattice.
    pub fn bytes(lat: &Lattice<f32>) -> usize {
        (lat.f.len() + lat.g.len() + lat.kind.len() + lat.mix.len() + lat.tau_out.len()) * 4 + (lat.u.len() + lat.force.len()) * 12
    }

    /// Starts the plain cells of one step: reads `lat.f`, writes `lat.g`
    /// (and `u`, `tau_out`). Call between `step_begin` and `step_end`.
    pub fn launch(&mut self, lat: &mut Lattice<f32>, tau: f64, cs: f64) -> Result<Pending, String> {
        crate::sim::TOUCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // No buffer may outlive the memory it lies over: fields that moved
        // leave none behind (nor do they pile up).
        if Metal::prepare(lat)? || self.bufs.len() > 32 {
            self.forget();
        }
        if lat.cells() as u64 * Q as u64 > u32::MAX as u64 {
            return Err("the grid has more cells than the kernel's indices reach".into());
        }
        // SAFETY: the buffers handed to the GPU lie over the lattice's own
        // vectors (checked to start on a page and to hold whole pages in
        // `prepare` and `buffer`). The caller keeps the lattice untouched
        // but for `step_cells(.., true)` until `wait` or the drop of the
        // returned value; the kernel writes only cells of kind FLUID and
        // that call only the others, so no byte has two writers.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let r = self.launch_in(lat, tau, cs);
            match r {
                Ok(cb) => Ok(Pending { cb, pool }),
                Err(e) => {
                    objc_autoreleasePoolPop(pool);
                    Err(e)
                }
            }
        }
    }

    /// SAFETY: as `launch`, inside an autorelease pool.
    unsafe fn launch_in(&mut self, lat: &mut Lattice<f32>, tau: f64, cs: f64) -> Result<Id, String> {
        let has_mix = lat.mix.len() == lat.kind.len();
        let flags = (!lat.force.is_empty()) as u32 | (has_mix as u32) << 1 | ((!lat.u.is_empty()) as u32) << 2 | ((!lat.tau_out.is_empty()) as u32) << 3;
        let p = Params { sx: lat.s[0] as u32, sy: lat.s[1] as u32, sz: lat.s[2] as u32, flags, tau: tau as f32, smag: smag_factor(cs) as f32, gx: lat.gforce[0] as f32, gy: lat.gforce[1] as f32, gz: lat.gforce[2] as f32 };
        let bufs = [
            self.buffer(lat.f.as_ptr() as *const u8, lat.f.len() * 4)?,
            self.buffer(lat.g.as_ptr() as *const u8, lat.g.len() * 4)?,
            self.buffer(lat.kind.as_ptr() as *const u8, lat.kind.len() * 4)?,
            self.buffer(lat.u.as_ptr() as *const u8, lat.u.len() * 12)?,
            self.buffer(lat.force.as_ptr() as *const u8, lat.force.len() * 12)?,
            self.buffer(lat.mix.as_ptr() as *const u8, if has_mix { lat.mix.len() * 4 } else { 0 })?,
            self.buffer(lat.tau_out.as_ptr() as *const u8, lat.tau_out.len() * 4)?,
        ];
        let cb = msg!(Id; self.queue, "commandBuffer");
        let enc = msg!(Id; cb, "computeCommandEncoder");
        if cb.is_null() || enc.is_null() {
            return Err("the GPU gave no command buffer".into());
        }
        msg!((); enc, "setComputePipelineState:", self.pso => Id);
        for (i, b) in bufs.iter().enumerate() {
            msg!((); enc, "setBuffer:offset:atIndex:", *b => Id, 0usize => usize, i => usize);
        }
        msg!((); enc, "setBytes:length:atIndex:", &p as *const Params as *const c_void => *const c_void, std::mem::size_of::<Params>() => usize, 7usize => usize);
        let grid = MtlSize { w: lat.n[0], h: lat.n[1], d: lat.n[2] };
        let group = MtlSize { w: self.group[0], h: self.group[1], d: 1 };
        msg!((); enc, "dispatchThreads:threadsPerThreadgroup:", grid => MtlSize, group => MtlSize);
        msg!((); enc, "endEncoding");
        msg!((); cb, "commit");
        Ok(cb)
    }

    /// Lets go of the buffers made so far (their memory is the caller's):
    /// call when the fields they lie over are about to be freed.
    pub fn forget(&mut self) {
        // SAFETY: each buffer was made by `buffer` and is released once; no
        // step is running (a `Pending` borrows nothing but is always waited
        // for before the caller can get here).
        unsafe {
            for b in self.bufs.drain(..) {
                msg!((); b.2, "release");
            }
        }
    }

    /// The single operations of the step on pairs of numbers, as the
    /// graphics processor does them: for each pair (a, b) the six results
    /// a * b, a + b, a - b, a / b, the root of |a|, and a * b + a.
    pub fn edge_ops(&mut self, a: &[f32], b: &[f32]) -> Result<Vec<f32>, String> {
        crate::sim::TOUCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let n = a.len().min(b.len());
        // SAFETY: three buffers of the device's own memory, each as long as
        // what is copied in or out of it; the kernel reads n numbers of the
        // first two and writes 6 n of the third; the copy out happens after
        // the wait. Everything made here is released or autoreleased.
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let make = |len: usize| msg!(Id; self.dev, "newBufferWithLength:options:", (len * 4).max(16) => usize, 0usize => usize);
            let (ba, bb, bo) = (make(n), make(n), make(6 * n));
            let mut out = vec![0.0f32; 6 * n];
            let mut r = Err("the graphics processor is not ready for work".to_string());
            if !ba.is_null() && !bb.is_null() && !bo.is_null() {
                std::ptr::copy_nonoverlapping(a.as_ptr(), msg!(*mut f32; ba, "contents"), n);
                std::ptr::copy_nonoverlapping(b.as_ptr(), msg!(*mut f32; bb, "contents"), n);
                let cb = msg!(Id; self.queue, "commandBuffer");
                let enc = msg!(Id; cb, "computeCommandEncoder");
                if !cb.is_null() && !enc.is_null() {
                    msg!((); enc, "setComputePipelineState:", self.pso_edge => Id);
                    for (i, buf) in [ba, bb, bo].iter().enumerate() {
                        msg!((); enc, "setBuffer:offset:atIndex:", *buf => Id, 0usize => usize, i => usize);
                    }
                    let w = msg!(usize; self.pso_edge, "threadExecutionWidth").max(1);
                    msg!((); enc, "dispatchThreads:threadsPerThreadgroup:", MtlSize { w: n, h: 1, d: 1 } => MtlSize, MtlSize { w, h: 1, d: 1 } => MtlSize);
                    msg!((); enc, "endEncoding");
                    msg!((); cb, "commit");
                    msg!((); cb, "waitUntilCompleted");
                    if msg!(usize; cb, "status") == 4 {
                        std::ptr::copy_nonoverlapping(msg!(*const f32; bo, "contents"), out.as_mut_ptr(), 6 * n);
                        r = Ok(());
                    }
                }
            }
            for o in [ba, bb, bo] {
                msg!((); o, "release");
            }
            objc_autoreleasePoolPop(pool);
            r.map(|()| out)
        }
    }

    /// Waits for the GPU's part of the step, without a time limit of its
    /// own: a step the system gives up on comes back as an error, but if
    /// the system never answered, the solve would wait for ever.
    pub fn wait(&mut self, p: Pending) -> Result<(), String> {
        // SAFETY: `p.cb` is this step's committed command buffer, alive
        // until `p` is dropped at the end of this function.
        unsafe {
            msg!((); p.cb, "waitUntilCompleted");
            // MTLCommandBufferStatusCompleted = 4, Error = 5.
            let status = msg!(usize; p.cb, "status");
            if status == 4 { Ok(()) } else { Err(format!("the GPU did not finish the step: {}", error_text(msg!(Id; p.cb, "error")))) }
        }
    }
}

impl Drop for Metal {
    fn drop(&mut self) {
        if std::env::var_os("REOPENSCAD_GPU_TRACE").is_some() {
            eprintln!("gpu: {} steps; handing over {:.2} s, processor's cells {:.2} s, waiting for the GPU after them {:.2} s", self.steps, self.spent[0], self.spent[1], self.spent[2]);
        }
        // SAFETY: each object was made by a `new...` method here and is
        // released once; buffers made without a copy own no memory, and no
        // step is running (see `forget`).
        unsafe {
            for b in self.bufs.drain(..) {
                msg!((); b.2, "release");
            }
            for o in [self.dummy, self.pso_edge, self.pso, self.queue, self.dev] {
                msg!((); o, "release");
            }
        }
    }
}
