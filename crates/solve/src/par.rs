//! Deterministic parallel helpers: fixed chunks, ordered sums.
//! A result never depends on the thread count, only on the chunk size.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

/// Nodes per chunk. Fixed: part of the result's definition for sums.
pub const CHUNK: usize = 2048;

/// A fixed team of threads that lives as long as its `Par` (and clones).
/// Work is handed out chunk by chunk; which thread takes which chunk never
/// affects a result.
#[derive(Clone)]
pub struct Par {
    pub threads: usize,
    team: Option<Arc<Team>>,
}

impl std::fmt::Debug for Par {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Par({})", self.threads)
    }
}

type Job = &'static (dyn Fn() + Sync);

struct State {
    job: Option<Job>,
    /// Helpers still wanted for the current job.
    slots: usize,
    running: usize,
    panicked: bool,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    /// Bumped for every job: lets idle helpers spin briefly before sleeping.
    epoch: AtomicU64,
    start: Condvar,
    done: Condvar,
}

struct Team {
    shared: Arc<Shared>,
    /// Held while a job runs: a second, nested call runs serially instead.
    busy: Mutex<()>,
    handles: Mutex<Vec<thread::JoinHandle<()>>>,
}

fn helper(sh: Arc<Shared>) {
    let mut seen = 0u64;
    loop {
        // Back-to-back jobs are the rule: look for the next one for a moment
        // before going to sleep.
        for _ in 0..4000 {
            if sh.epoch.load(Ordering::Acquire) != seen {
                break;
            }
            std::hint::spin_loop();
        }
        let job;
        {
            let mut g = sh.state.lock().unwrap();
            loop {
                if g.quit {
                    return;
                }
                let e = sh.epoch.load(Ordering::Acquire);
                if e != seen {
                    seen = e;
                    if g.slots > 0 {
                        g.slots -= 1;
                        g.running += 1;
                        job = g.job.unwrap();
                        break;
                    }
                }
                g = sh.start.wait(g).unwrap();
            }
        }
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_ok();
        let mut g = sh.state.lock().unwrap();
        g.running -= 1;
        g.panicked |= !ok;
        if g.running == 0 {
            sh.done.notify_all();
        }
    }
}

impl Drop for Team {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().quit = true;
        self.shared.start.notify_all();
        for h in self.handles.lock().unwrap().drain(..) {
            let _ = h.join();
        }
    }
}

impl Team {
    fn new(helpers: usize) -> Team {
        let shared = Arc::new(Shared {
            state: Mutex::new(State { job: None, slots: 0, running: 0, panicked: false, quit: false }),
            epoch: AtomicU64::new(0),
            start: Condvar::new(),
            done: Condvar::new(),
        });
        let handles = (0..helpers)
            .map(|_| {
                let sh = shared.clone();
                thread::spawn(move || helper(sh))
            })
            .collect();
        Team { shared, busy: Mutex::new(()), handles: Mutex::new(handles) }
    }

    /// Runs `work` on this thread and on up to `helpers` others; returns when
    /// all have returned.
    fn run(&self, helpers: usize, work: &(dyn Fn() + Sync)) {
        let Ok(_busy) = self.busy.try_lock() else {
            return work();
        };
        // SAFETY: the reference is only used by helpers between here and the
        // wait below, which does not return before every helper that took the
        // job has finished it and no further helper can take it (slots = 0,
        // job = None, both set under the lock that helpers take it under).
        let job: Job = unsafe { std::mem::transmute::<&(dyn Fn() + Sync), Job>(work) };
        let sh = &self.shared;
        {
            let mut g = sh.state.lock().unwrap();
            g.job = Some(job);
            g.slots = helpers;
            sh.epoch.fetch_add(1, Ordering::Release);
        }
        sh.start.notify_all();
        let mine = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        let mut g = sh.state.lock().unwrap();
        g.slots = 0;
        g.job = None;
        while g.running > 0 {
            g = sh.done.wait(g).unwrap();
        }
        let bad = std::mem::take(&mut g.panicked);
        drop(g);
        if let Err(e) = mine {
            std::panic::resume_unwind(e);
        }
        assert!(!bad, "a worker thread panicked");
    }
}

impl Par {
    pub fn new(threads: usize) -> Par {
        let threads = threads.max(1);
        Par { threads, team: (threads > 1).then(|| Arc::new(Team::new(threads - 1))) }
    }

    /// All hardware threads.
    pub fn all() -> Par {
        Par::new(Par::hardware())
    }

    pub fn hardware() -> usize {
        thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    }

    fn run(&self, pieces: usize, work: &(dyn Fn() + Sync)) {
        match &self.team {
            Some(t) if pieces > 1 => t.run((self.threads - 1).min(pieces - 1), work),
            _ => work(),
        }
    }

    /// Calls `f(k, chunk k)` for every `size`-long chunk of `out`.
    pub fn chunks<T: Send, F: Fn(usize, &mut [T]) + Sync>(&self, out: &mut [T], size: usize, f: F) {
        let n = out.len().div_ceil(size);
        if self.threads == 1 || n < 4 {
            for (k, c) in out.chunks_mut(size).enumerate() {
                f(k, c);
            }
            return;
        }
        // Several chunks per grab keeps the lock out of the way.
        let grab = (n / (8 * self.threads)).clamp(1, 16);
        let it = Mutex::new(out.chunks_mut(size * grab).enumerate());
        let work = || loop {
            let next = it.lock().unwrap().next();
            match next {
                Some((g, big)) => {
                    for (k, c) in big.chunks_mut(size).enumerate() {
                        f(g * grab + k, c);
                    }
                }
                None => break,
            }
        };
        self.run(n.div_ceil(grab), &work);
    }

    /// As `chunks`, over two slices cut in step.
    pub fn chunks2<A: Send, B: Send, F: Fn(usize, &mut [A], &mut [B]) + Sync>(
        &self,
        a: &mut [A],
        sa: usize,
        b: &mut [B],
        sb: usize,
        f: F,
    ) {
        let n = a.len().div_ceil(sa);
        debug_assert_eq!(n, b.len().div_ceil(sb));
        if self.threads == 1 || n < 4 {
            for (k, (ca, cb)) in a.chunks_mut(sa).zip(b.chunks_mut(sb)).enumerate() {
                f(k, ca, cb);
            }
            return;
        }
        let it = Mutex::new(a.chunks_mut(sa).zip(b.chunks_mut(sb)).enumerate());
        let work = || loop {
            let next = it.lock().unwrap().next();
            match next {
                Some((k, (ca, cb))) => f(k, ca, cb),
                None => break,
            }
        };
        self.run(n, &work);
    }

    /// Sum of `f(start, end)` over fixed ranges of `0..len`, added in order.
    pub fn sum<F: Fn(usize, usize) -> f64 + Sync>(&self, len: usize, size: usize, f: F) -> f64 {
        let n = len.div_ceil(size);
        let mut part = vec![0.0f64; n];
        self.chunks(&mut part, 1, |k, p| p[0] = f(k * size, ((k + 1) * size).min(len)));
        let mut s = 0.0;
        for p in part {
            s += p;
        }
        s
    }
}

const V: usize = 3 * CHUNK * 4;

/// Four-lane dot product: fixed order, no dependence on anything but the data.
#[inline]
pub fn dot_seq(a: &[f64], b: &[f64]) -> f64 {
    let mut s = [0.0f64; 4];
    let (ca, cb) = (a.chunks_exact(4), b.chunks_exact(4));
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) {
        s[0] += x[0] * y[0];
        s[1] += x[1] * y[1];
        s[2] += x[2] * y[2];
        s[3] += x[3] * y[3];
    }
    let mut t = (s[0] + s[1]) + (s[2] + s[3]);
    for (x, y) in ra.iter().zip(rb) {
        t += x * y;
    }
    t
}

pub fn dot(a: &[f64], b: &[f64], par: &Par) -> f64 {
    par.sum(a.len(), V, |s, e| dot_seq(&a[s..e], &b[s..e]))
}

/// y += alpha x
pub fn axpy(alpha: f64, x: &[f64], y: &mut [f64], par: &Par) {
    par.chunks(y, V, |k, c| {
        let xs = &x[k * V..k * V + c.len()];
        for (yi, xi) in c.iter_mut().zip(xs) {
            *yi += alpha * xi;
        }
    });
}

/// y = x + beta y
pub fn xpby(x: &[f64], beta: f64, y: &mut [f64], par: &Par) {
    par.chunks(y, V, |k, c| {
        let xs = &x[k * V..k * V + c.len()];
        for (yi, xi) in c.iter_mut().zip(xs) {
            *yi = xi + beta * *yi;
        }
    });
}

/// y = a - y
pub fn sub_from(a: &[f64], y: &mut [f64], par: &Par) {
    par.chunks(y, V, |k, c| {
        let xs = &a[k * V..k * V + c.len()];
        for (yi, xi) in c.iter_mut().zip(xs) {
            *yi = xi - *yi;
        }
    });
}

/// FNV-1a over the bits of a vector: the determinism fingerprint.
pub fn hash_bits(v: &[f64]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for x in v {
        for b in x.to_bits().to_le_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_do_not_depend_on_threads() {
        let a: Vec<f64> = (0..100_003).map(|i| ((i * 7919) % 1013) as f64 * 1e-3 - 0.4).collect();
        let d1 = dot(&a, &a, &Par::new(1));
        for t in [2, 3, 8] {
            assert_eq!(d1.to_bits(), dot(&a, &a, &Par::new(t)).to_bits());
        }
    }
}
