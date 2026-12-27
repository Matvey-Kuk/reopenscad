//! Minimal data-parallel helpers on std threads. Work is split into indexed
//! jobs so results never depend on the thread count.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub(crate) fn threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16)
}

/// Runs `f(0..n)` on the pool, each index exactly once.
pub(crate) fn par_for<F: Fn(usize) + Sync>(n: usize, f: F) {
    let t = threads().min(n);
    if t <= 1 {
        for i in 0..n {
            f(i);
        }
        return;
    }
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..t {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

/// `(0..n).map(f)` in parallel, results in index order.
pub(crate) fn par_map<T: Send, F: Fn(usize) -> T + Sync>(n: usize, f: F) -> Vec<T> {
    let slots: Vec<Mutex<Option<T>>> = (0..n).map(|_| Mutex::new(None)).collect();
    par_for(n, |i| {
        let v = f(i);
        *slots[i].lock().unwrap() = Some(v);
    });
    slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect()
}

/// Calls `f(chunk_index, chunk)` for every `chunk`-sized piece of `data`.
pub(crate) fn par_chunks<T: Send, F: Fn(usize, &mut [T]) + Sync>(data: &mut [T], chunk: usize, f: F) {
    let chunk = chunk.max(1);
    let n = data.len().div_ceil(chunk);
    let t = threads().min(n);
    if t <= 1 {
        for (i, c) in data.chunks_mut(chunk).enumerate() {
            f(i, c);
        }
        return;
    }
    let it = Mutex::new(data.chunks_mut(chunk).enumerate());
    std::thread::scope(|s| {
        for _ in 0..t {
            s.spawn(|| loop {
                let job = it.lock().unwrap().next();
                match job {
                    Some((i, c)) => f(i, c),
                    None => break,
                }
            });
        }
    });
}
