//! Panics stop at the plugin's edge. A panic that unwinds into a host's call aborts the host, and every session open
//! in it; so every function a host calls runs its body through `caught`, which returns the function's fallback
//! instead, and the panic hook logs what panicked where. What the panic left half done stays so: a lock it held is
//! poisoned, and the calls that need that lock fail from then on, each returning its fallback.

use std::panic;
use std::panic::AssertUnwindSafe;

use crate::errors;

/// What `body` returns, or `fallback` if it panics.
pub fn caught<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    panic::catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

/// Logs each panic, then reports it as before.
pub(crate) fn log_panics() {
    let before = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        log::error!("{}: {info}", errors::PANICKED);
        before(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_returns_the_fallback() {
        assert_eq!(
            caught(1, || -> i32 { panic!("{}", errors::TEST_PANICS) }),
            1
        );
        assert_eq!(caught(1, || 2), 2);
    }
}
