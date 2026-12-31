//! Denormal numbers flushed to zero while the processor runs. A filter or a delay feeding back decays toward zero
//! through denormals, which the processor computes many times slower than other numbers: a tail fading out can then
//! take more than the audio thread has. The floating-point mode is the thread's, which the host owns, so it is set for
//! a processing call and put back as it was.

#[cfg(target_arch = "aarch64")]
mod mode {
    use std::arch::asm;

    /// FPCR's flush-to-zero bit.
    const FLUSH: u64 = 1 << 24;

    pub(super) fn get() -> u64 {
        let fpcr: u64;
        // SAFETY: reading FPCR has no other effect.
        unsafe { asm!("mrs {}, fpcr", out(reg) fpcr, options(nomem, nostack, preserves_flags)) };
        fpcr
    }

    /// # Safety
    ///
    /// `fpcr` is a value read with `get` on this thread, with no bit changed but the flush-to-zero one.
    pub(super) unsafe fn set(fpcr: u64) {
        // SAFETY: only the flush-to-zero bit changes, as the caller says; it changes how denormals compute.
        unsafe { asm!("msr fpcr, {}", in(reg) fpcr, options(nomem, nostack, preserves_flags)) };
    }

    pub(super) fn flushing(fpcr: u64) -> u64 {
        fpcr | FLUSH
    }
}

#[cfg(target_arch = "x86_64")]
mod mode {
    use std::arch::asm;

    /// MXCSR's flush-to-zero and denormals-are-zero bits.
    const FLUSH: u32 = 0x8040;

    pub(super) fn get() -> u64 {
        let mut mxcsr: u32 = 0;
        // SAFETY: `stmxcsr` writes the four bytes of `mxcsr`.
        unsafe { asm!("stmxcsr [{}]", in(reg) &raw mut mxcsr, options(nostack, preserves_flags)) };
        u64::from(mxcsr)
    }

    /// # Safety
    ///
    /// `mxcsr` is a value read with `get` on this thread, with no bit changed but the flush ones.
    pub(super) unsafe fn set(mxcsr: u64) {
        let mxcsr = mxcsr as u32;
        // SAFETY: `ldmxcsr` reads the four bytes of `mxcsr`, which sets no reserved bit and unmasks no exception, as the
        // caller says. It puts back the exception flags too, so that it does not preserve the flags.
        unsafe { asm!("ldmxcsr [{}]", in(reg) &raw const mxcsr, options(nostack, readonly)) };
    }

    pub(super) fn flushing(mxcsr: u64) -> u64 {
        mxcsr | u64::from(FLUSH)
    }
}

/// Denormals flushed to zero on this thread while it lives; the mode before put back when it is dropped.
pub(crate) struct Flushed(u64);

impl Flushed {
    pub(crate) fn new() -> Self {
        let before = mode::get();
        // SAFETY: read just now, with only the flush bits changed.
        unsafe { mode::set(mode::flushing(before)) };
        Self(before)
    }
}

impl Drop for Flushed {
    fn drop(&mut self) {
        // SAFETY: read with `get` in `new`, on this thread, as it is not sent to another.
        unsafe { mode::set(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use super::*;

    /// The smallest normal number times a quarter: a denormal, or zero when flushed.
    fn quarter_of_smallest() -> f32 {
        black_box(f32::MIN_POSITIVE) * black_box(0.25)
    }

    #[test]
    fn denormals_are_flushed_while_it_lives_and_not_after() {
        assert_ne!(quarter_of_smallest(), 0.0);
        {
            let _flushed = Flushed::new();
            assert_eq!(quarter_of_smallest(), 0.0);
        }
        assert_ne!(quarter_of_smallest(), 0.0);
    }
}
