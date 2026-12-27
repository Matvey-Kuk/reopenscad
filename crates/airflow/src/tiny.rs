//! Numbers too small for full precision (below about 1.2e-38 in 32 bits)
//! are taken as zero in all of the solver's arithmetic. Graphics
//! processors always do so; a processor does it only when asked, through a
//! control register that each thread has for itself. Every job of the
//! solver's threads (`par`), each whole solve and each step run in this
//! mode, so that the two paths give the same bits.

/// A processor of a kind not listed below has no such mode here (and no
/// graphics path either): it keeps the numbers.
#[cfg(target_arch = "aarch64")]
mod control {
    /// FZ of the floating-point control register: inputs and results
    /// below the smallest normal number become zero (32 and 64 bits).
    pub const BITS: u64 = 1 << 24;

    #[inline(always)]
    pub fn read() -> u64 {
        let v: u64;
        // SAFETY: copies this thread's control register, which user code
        // may read, into `v`; touches nothing else.
        unsafe { std::arch::asm!("mrs {v}, fpcr", v = out(reg) v, options(nostack, preserves_flags)) };
        v
    }

    /// SAFETY: `v` is a value of `read`, with or without `BITS`, and the
    /// caller puts the former value back before its own caller goes on.
    #[inline(always)]
    pub unsafe fn write(v: u64) {
        // Not marked `nomem`: the compiler then keeps the calls that
        // read or write memory on their side of the change.
        std::arch::asm!("msr fpcr, {v}", v = in(reg) v, options(nostack, preserves_flags));
    }
}

#[cfg(target_arch = "x86_64")]
mod control {
    /// FTZ (results) and DAZ (inputs) of the SSE control register.
    pub const BITS: u64 = 1 << 15 | 1 << 6;

    #[inline(always)]
    pub fn read() -> u64 {
        let mut v = 0u32;
        // SAFETY: stores this thread's 32-bit control register into `v`,
        // which is 32 bits long and lives through the call; every x86-64
        // processor has the instruction.
        unsafe { std::arch::asm!("stmxcsr [{p}]", p = in(reg) &mut v as *mut u32, options(nostack, preserves_flags)) };
        v as u64
    }

    /// SAFETY: `v` is a value of `read`, with or without `BITS` (so no
    /// reserved bit is set), and the caller puts the former value back
    /// before its own caller goes on.
    #[inline(always)]
    pub unsafe fn write(v: u64) {
        let v = v as u32;
        std::arch::asm!("ldmxcsr [{p}]", p = in(reg) &v as *const u32, options(nostack, preserves_flags));
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
mod control {
    pub const BITS: u64 = 0;
    pub fn read() -> u64 {
        0
    }
    pub unsafe fn write(_: u64) {}
}

/// Puts the thread's control register back when dropped, also when a
/// panic passes through.
struct Back(u64);

impl Drop for Back {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: the value `within` read on this thread (`Back` never
        // leaves that function).
        unsafe { control::write(self.0) }
    }
}

/// Whether this thread takes tiny numbers as zero now.
pub(crate) fn as_zero_now() -> bool {
    control::BITS != 0 && control::read() & control::BITS == control::BITS
}

/// Runs `f` with tiny numbers taken as zero (`as_zero`) or kept, and
/// leaves the thread as it was.
#[inline(always)]
pub(crate) fn within<T>(as_zero: bool, f: impl FnOnce() -> T) -> T {
    let before = control::read();
    let _back = Back(before);
    // SAFETY: only the bits of this mode change, and `_back` puts the
    // former value back when this function is left in any way. The bits
    // change how tiny numbers are rounded and nothing the memory safety of
    // any code rests on. The compiler does not know of the register: it
    // could work out at build time an operation on constants with a tiny
    // result (the solver has none), or move arithmetic across the change;
    // `apart` stops the latter, as `f` is compiled as a function of its own.
    unsafe { control::write(if as_zero { before | control::BITS } else { before & !control::BITS }) };
    apart(f)
}

#[inline(never)]
fn apart<T>(f: impl FnOnce() -> T) -> T {
    f()
}

#[cfg(all(test, any(target_arch = "aarch64", target_arch = "x86_64")))]
mod tests {
    use super::*;
    use std::hint::black_box;

    /// (a tiny result is kept, a tiny input is kept)
    fn keeps() -> (bool, bool) {
        let least = f32::MIN_POSITIVE;
        (black_box(least) * black_box(0.25) != 0.0, black_box(f32::from_bits(1)) * black_box(1e30) != 0.0)
    }

    #[test]
    fn the_mode_is_on_inside_and_gone_after_also_after_a_panic() {
        assert_eq!(keeps(), (true, true));
        assert!(!as_zero_now());
        within(true, || {
            assert_eq!(keeps(), (false, false));
            assert!(as_zero_now());
            within(false, || assert_eq!(keeps(), (true, true)));
            assert_eq!(keeps(), (false, false));
            let r = std::panic::catch_unwind(|| within(false, || panic!("meant")));
            assert!(r.is_err());
            assert_eq!(keeps(), (false, false));
        });
        let r = std::panic::catch_unwind(|| within(true, || panic!("meant")));
        assert!(r.is_err());
        assert_eq!(keeps(), (true, true));
    }

    #[test]
    fn every_thread_of_a_job_is_in_the_mode() {
        for threads in [1, 2, 5] {
            let par = crate::par::Par::new(threads);
            for _ in 0..20 {
                par.for_ranges(64, 1, |_, _| {
                    assert_eq!(keeps(), (false, false));
                    std::thread::sleep(std::time::Duration::from_micros(20));
                });
                assert_eq!(keeps(), (true, true));
            }
        }
    }
}
