//! The plugin's notices outside its parameters (`HostNotifier`), as a CLAP host is told them: a notice given on any
//! thread asks the host for a call on its main thread (`request_callback`), where `on_main_thread` takes the notices.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clack_plugin::host::HostSharedHandle;

use crate::errors;

/// How long the instance, as it goes, waits for a call asking the host to finish. A host's `request_callback` returns
/// without waiting for its main thread, as CLAP's thread-safe calls do; one that waits for a lock its main thread holds
/// as it destroys the instance would never let the wait end.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

/// What asks the host for a call on its main thread, from any thread, while the instance lives: once the instance goes,
/// a call asks nothing, and the instance waits, for at most `CLOSE_WAIT`, for a call that is asking to finish before
/// the host it names is released. A call still under way after that is within the host's own `request_callback`:
/// clack reads the host's function and calls it, and touches no host memory once the call starts. The call is made on
/// a `Waking` that the notifier's wake, which holds an `Arc` of it, keeps alive.
pub(crate) struct Waking {
    host: HostSharedHandle<'static>,
    /// The instance lives.
    live: AtomicBool,
    /// The calls asking now.
    asking: AtomicUsize,
}

impl Waking {
    /// Asks `host`, which must stay valid until `close` returns, as far as this reads it: a call `close` stops waiting
    /// for is within the host's own `request_callback`, which clack reads `host` no more for.
    pub(crate) fn new(host: HostSharedHandle<'static>) -> Arc<Self> {
        Arc::new(Self {
            host,
            live: AtomicBool::new(true),
            asking: AtomicUsize::new(0),
        })
    }

    /// Asks the host for a call on its main thread, while the instance lives.
    pub(crate) fn wake(&self) {
        // Counted before the instance is seen to live, so that `close`, which marks it gone before it waits for the
        // count to fall, either waits for this call or is seen by it.
        self.asking.fetch_add(1, Ordering::SeqCst);
        if self.live.load(Ordering::SeqCst) {
            self.host.request_callback();
        }
        self.asking.fetch_sub(1, Ordering::SeqCst);
    }

    /// Marks the instance gone, and waits for a call asking now to finish, for at most `CLOSE_WAIT`: after it, no call
    /// reaches the host but one the host kept waiting, which is logged.
    pub(crate) fn close(&self) {
        if !self.close_within(CLOSE_WAIT) {
            log::warn!("{}", errors::WAKING_UNFINISHED);
        }
    }

    /// Marks the instance gone, and waits for a call asking now to finish, for at most `wait`; whether none is left.
    fn close_within(&self, wait: Duration) -> bool {
        self.live.store(false, Ordering::SeqCst);
        let deadline = Instant::now() + wait;
        while self.asking.load(Ordering::SeqCst) != 0 {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::yield_now();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::NonNull;

    use clap_sys::host::clap_host;
    use clap_sys::version::CLAP_VERSION;

    use super::*;

    static CALLBACKS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn request_callback(_host: *const clap_host) {
        CALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    static HOST: clap_host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: std::ptr::null_mut(),
        name: c"test".as_ptr(),
        vendor: c"plugframe".as_ptr(),
        url: c"".as_ptr(),
        version: c"0".as_ptr(),
        get_extension: None,
        request_restart: None,
        request_process: None,
        request_callback: Some(request_callback),
    };

    #[test]
    fn the_host_is_asked_while_the_instance_lives_and_not_after() {
        // SAFETY: the host is a static, valid for the test.
        let waking = Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(&HOST)) });
        let other = Arc::clone(&waking);
        std::thread::spawn(move || other.wake())
            .join()
            .expect(crate::errors::TEST_PANICS);
        assert_eq!(CALLBACKS.load(Ordering::Relaxed), 1);
        waking.close();
        waking.wake();
        assert_eq!(CALLBACKS.load(Ordering::Relaxed), 1);
    }

    /// The blocking host's call is under way.
    static BLOCKED: AtomicBool = AtomicBool::new(false);
    /// The blocking host's call may return.
    static RELEASED: AtomicBool = AtomicBool::new(false);

    /// Returns only once the test lets it, as a host whose call waits for a lock its main thread holds.
    extern "C" fn blocking_request_callback(_host: *const clap_host) {
        BLOCKED.store(true, Ordering::SeqCst);
        while !RELEASED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
    }

    static BLOCKING_HOST: clap_host = clap_host {
        request_callback: Some(blocking_request_callback),
        ..HOST
    };

    #[test]
    fn closing_waits_for_a_call_the_host_keeps_no_longer_than_its_time() {
        // SAFETY: the host is a static, valid for the test.
        let waking =
            Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(&BLOCKING_HOST)) });
        let other = Arc::clone(&waking);
        let asking = std::thread::spawn(move || other.wake());
        while !BLOCKED.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        assert!(
            !waking.close_within(Duration::from_millis(10)),
            "the host keeps its call"
        );
        RELEASED.store(true, Ordering::SeqCst);
        asking.join().expect(crate::errors::TEST_PANICS);
        assert!(waking.close_within(Duration::ZERO), "the call ended");
    }
}
