//! A persistent team of threads. Work is cut into fixed index ranges; which
//! thread takes which range never affects a result (pattern of `solve::par`).
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

#[derive(Clone)]
pub struct Par {
    pub threads: usize,
    team: Option<Arc<Team>>,
}

type Job = &'static (dyn Fn() + Sync);

struct State {
    job: Option<Job>,
    slots: usize,
    running: usize,
    panicked: bool,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    epoch: AtomicU64,
    start: Condvar,
    done: Condvar,
}

struct Team {
    shared: Arc<Shared>,
    busy: Mutex<()>,
    handles: Mutex<Vec<thread::JoinHandle<()>>>,
}

fn helper(sh: Arc<Shared>) {
    let mut seen = 0u64;
    loop {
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

    fn run(&self, helpers: usize, work: &(dyn Fn() + Sync)) {
        let Ok(_busy) = self.busy.try_lock() else {
            return work();
        };
        // SAFETY: helpers use the reference only between here and the wait
        // below, which returns after every helper that took the job is done
        // and none can take it any more (slots = 0, job = None, under the lock).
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

    pub fn all() -> Par {
        Par::new(Par::hardware())
    }

    pub fn hardware() -> usize {
        thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
    }

    /// Calls `f(start, end)` for consecutive ranges of `0..n`, `grab` long.
    /// `f` must write only what belongs to its range. In every thread it
    /// runs with tiny numbers taken as zero (`tiny`).
    pub fn for_ranges<F: Fn(usize, usize) + Sync>(&self, n: usize, grab: usize, f: F) {
        let grab = grab.max(1);
        let pieces = n.div_ceil(grab);
        match &self.team {
            Some(t) if pieces > 1 => {
                let next = AtomicUsize::new(0);
                let work = || {
                    crate::tiny::within(true, || loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= pieces {
                            break;
                        }
                        f(k * grab, ((k + 1) * grab).min(n));
                    })
                };
                t.run((self.threads - 1).min(pieces - 1), &work);
            }
            _ => crate::tiny::within(true, || f(0, n)),
        }
    }

    /// Sum of `f(start, end)` over fixed ranges, added in index order.
    pub fn sum<F: Fn(usize, usize) -> f64 + Sync>(&self, n: usize, grab: usize, f: F) -> f64 {
        let grab = grab.max(1);
        let pieces = n.div_ceil(grab);
        let part: Vec<Mutex<f64>> = (0..pieces).map(|_| Mutex::new(0.0)).collect();
        self.for_ranges(pieces, 1, |a, b| {
            for k in a..b {
                *part[k].lock().unwrap() = f(k * grab, ((k + 1) * grab).min(n));
            }
        });
        let mut s = 0.0;
        for p in part {
            s += p.into_inner().unwrap();
        }
        s
    }
}

/// Raw pointers handed to worker threads; the caller guarantees disjoint writes.
#[derive(Clone, Copy)]
pub struct Ptr<T>(pub *const T);
// SAFETY: a bare address; each place that reads through it says why it may.
unsafe impl<T> Send for Ptr<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Ptr<T> {}
#[derive(Clone, Copy)]
pub struct PtrMut<T>(pub *mut T);
// SAFETY: a bare address; each place that writes through it says why no
// other thread touches the same element.
unsafe impl<T> Send for PtrMut<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for PtrMut<T> {}

/// FNV-1a over raw bits: the determinism fingerprint.
pub fn hash_bytes(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100000001b3);
    }
}
pub const HASH0: u64 = 0xcbf29ce484222325;
