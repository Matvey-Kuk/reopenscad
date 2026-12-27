//! Parallel work on plain threads, with one shared budget so nested maps never oversubscribe.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Deep node trees recurse deeply: workers get a large stack.
pub const STACK: usize = 256 << 20;

pub struct Pool {
    spare: AtomicUsize,
}

impl Pool {
    /// A pool that uses up to `threads` threads in total, the caller's included.
    pub fn new(threads: usize) -> Pool {
        Pool { spare: AtomicUsize::new(threads.max(1) - 1) }
    }

    pub fn with_default_threads() -> Pool {
        Pool::new(std::thread::available_parallelism().map_or(4, |n| n.get()))
    }

    fn acquire(&self, want: usize) -> usize {
        let mut cur = self.spare.load(Ordering::Relaxed);
        loop {
            let take = cur.min(want);
            if take == 0 {
                return 0;
            }
            match self.spare.compare_exchange_weak(cur, cur - take, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return take,
                Err(c) => cur = c,
            }
        }
    }

    /// Runs `f` with the number of threads that are free for it, 1 or more.
    pub fn with_threads<R>(&self, f: impl FnOnce(usize) -> R) -> R {
        let extra = self.acquire(usize::MAX);
        let r = f(1 + extra);
        self.spare.fetch_add(extra, Ordering::AcqRel);
        r
    }

    /// Apply `f` to every item, in parallel when threads are free. Results keep the item order.
    pub fn map<T: Sync, R: Send>(&self, items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
        if items.len() <= 1 {
            return items.iter().map(&f).collect();
        }
        let extra = self.acquire(items.len() - 1);
        if extra == 0 {
            return items.iter().map(&f).collect();
        }
        let next = AtomicUsize::new(0);
        let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
        let work = || loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= items.len() {
                break;
            }
            let r = f(&items[i]);
            *slots[i].lock().unwrap() = Some(r);
        };
        std::thread::scope(|s| {
            for _ in 0..extra {
                std::thread::Builder::new().name("reopenscad-build".into()).stack_size(STACK).spawn_scoped(s, || {
                    work();
                    // out of items: free for whatever the others still build
                    self.spare.fetch_add(1, Ordering::AcqRel);
                }).expect("cannot start a build thread");
            }
            work();
        });
        slots.into_iter().map(|m| m.into_inner().unwrap().expect("a build thread stopped early")).collect()
    }
}

/// Run `f` on a thread with a large stack and return its result. Panics are passed on.
pub fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("reopenscad-main".into())
            .stack_size(STACK)
            .spawn_scoped(s, f)
            .expect("cannot start the build thread")
            .join()
            .unwrap_or_else(|p| std::panic::resume_unwind(p))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_keeps_order_and_nests() {
        let pool = Pool::new(4);
        let items: Vec<u32> = (0..50).collect();
        let out = pool.map(&items, |i| {
            let inner: Vec<u32> = (0..4).collect();
            pool.map(&inner, |j| i * 10 + j).iter().sum::<u32>()
        });
        for (i, v) in out.iter().enumerate() {
            assert_eq!(*v, (0..4).map(|j| i as u32 * 10 + j).sum::<u32>());
        }
        assert_eq!(pool.spare.load(Ordering::Relaxed), 3);
    }
}
