//! Ctrl-C while a shape is being designed: the first one asks for the shape so far, the second
//! ends the program as always. Only `check` on the command line does this.

use std::sync::atomic::{AtomicBool, Ordering};

static ALLOWED: AtomicBool = AtomicBool::new(false);
static ASKED: AtomicBool = AtomicBool::new(false);

/// This process is a command line that wants it.
pub fn allow() {
    ALLOWED.store(true, Ordering::Relaxed);
}

/// Ctrl-C was pressed while it was watched for.
pub fn asked() -> bool {
    ASKED.load(Ordering::Relaxed)
}

/// Starts or stops watching for it.
pub fn watch(on: bool) {
    if ALLOWED.load(Ordering::Relaxed) {
        set(on && !asked());
    }
}

#[cfg(unix)]
fn set(on: bool) {
    const SIGINT: i32 = 2;
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    extern "C" fn pressed(_: i32) {
        ASKED.store(true, Ordering::Relaxed);
        // the next one does what it does without us
        unsafe { signal(SIGINT, 0) };
    }
    unsafe { signal(SIGINT, if on { pressed as extern "C" fn(i32) as usize } else { 0 }) };
}

#[cfg(not(unix))]
fn set(_: bool) {}
