//! The plugin's notices outside its parameters (`HostNotifier`), as a CLAP host is told them: a notice given on any
//! thread asks the host for a call on its main thread (`request_callback`), where `on_main_thread` takes the notices.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clack_plugin::host::HostSharedHandle;

use crate::errors;

/// How long the instance, as it goes, waits for a call within the host's `request_callback` to return. A host's
/// `request_callback` returns without waiting for its main thread, as CLAP's thread-safe calls do; one that waits for a
/// lock its main thread holds as it destroys the instance would never let the wait end.
const CLOSE_WAIT: Duration = Duration::from_secs(1);

/// What asks the host for a call on its main thread, from any thread, while the instance lives: once the instance goes,
/// a call asks nothing. A call that sees the instance live reads the host's `request_callback` while it counts as
/// asking, and counts as entered before it stops. The instance, as it goes, waits without limit for no call to be
/// asking, which lasts a few instructions and takes no lock, then for at most `CLOSE_WAIT` for no call to be entered,
/// before the host it names is released. A call still entered after that has read all it reads of the host's memory
/// and runs only the host's own `request_callback`. The call is made on a `Waking` that the notifier's wake, which
/// holds an `Arc` of it, keeps alive.
pub(crate) struct Waking {
    host: HostSharedHandle<'static>,
    /// The instance lives.
    live: AtomicBool,
    /// The calls that may see the instance live and read the host's `request_callback`.
    asking: AtomicUsize,
    /// The calls that read the host's `request_callback` and call it.
    entered: AtomicUsize,
}

/// A call counted as asking, from before it sees whether the instance lives until it has read the host's
/// `request_callback`.
struct Asking<'a>(&'a Waking);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.asking.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A call counted as entered, from before it stops counting as asking until the host's `request_callback` returns.
struct Entered<'a>(&'a Waking);

impl Drop for Entered<'_> {
    fn drop(&mut self) {
        self.0.entered.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Waking {
    /// Asks `host`, which must stay valid until `close` returns: no call reads it after that.
    pub(crate) fn new(host: HostSharedHandle<'static>) -> Arc<Self> {
        Arc::new(Self {
            host,
            live: AtomicBool::new(true),
            asking: AtomicUsize::new(0),
            entered: AtomicUsize::new(0),
        })
    }

    /// Asks the host for a call on its main thread, while the instance lives.
    pub(crate) fn wake(&self) {
        let Some(asking) = self.ask() else {
            return;
        };
        let host = self.host.as_raw();
        let Some(request_callback) = host.request_callback else {
            return;
        };
        let host = std::ptr::from_ref(host);
        let _entered = self.enter(asking);
        // SAFETY: the host gives `request_callback` for its `clap_host`, `host`, and CLAP lets any thread call it. Both
        // were read while the call counted as asking, which `close` waits for before the host is released; the call
        // reads neither.
        unsafe { request_callback(host) }
    }

    /// The call, counted as asking, if the instance lives.
    fn ask(&self) -> Option<Asking<'_>> {
        // Counted before the instance is seen to live, so that `close`, which marks it gone before it waits for the
        // count to fall, either waits for this call or is seen by it.
        self.asking.fetch_add(1, Ordering::SeqCst);
        let asking = Asking(self);
        self.live.load(Ordering::SeqCst).then_some(asking)
    }

    /// The call `asking`, counted as entered before it stops counting as asking, so that `close`, which waits for no
    /// call to be asking before it waits for none to be entered, sees it as one or the other.
    fn enter(&self, asking: Asking<'_>) -> Entered<'_> {
        self.entered.fetch_add(1, Ordering::SeqCst);
        drop(asking);
        Entered(self)
    }

    /// Marks the instance gone, waits for no call to be asking, and for a call within the host's `request_callback` to
    /// return, for at most `CLOSE_WAIT`: after it, no call reads the host, and one the host keeps is logged.
    pub(crate) fn close(&self) {
        if !self.close_within(CLOSE_WAIT) {
            log::warn!("{}", errors::WAKING_UNFINISHED);
        }
    }

    /// Marks the instance gone, waits for no call to be asking, and for no call to be entered, for at most `wait`;
    /// whether none is.
    fn close_within(&self, wait: Duration) -> bool {
        self.live.store(false, Ordering::SeqCst);
        while self.asking.load(Ordering::SeqCst) != 0 {
            std::thread::yield_now();
        }
        let deadline = Instant::now() + wait;
        while self.entered.load(Ordering::SeqCst) != 0 {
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

    #[test]
    fn closing_waits_without_limit_for_a_call_that_has_not_read_the_host() {
        // SAFETY: the host is a static, valid for the test.
        let waking = Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(&HOST)) });
        // A call that saw the instance live, and has yet to read the host's `request_callback`.
        let asking = waking.ask().expect(crate::errors::TEST_PANICS);
        let other = Arc::clone(&waking);
        // No time at all for a call within the host's `request_callback`, of which there is none.
        let closing = std::thread::spawn(move || other.close_within(Duration::ZERO));
        while waking.live.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        assert!(
            !closing.is_finished(),
            "the host is not released while a call may read it"
        );
        // The call reads no `request_callback`, as for a host without one, and enters nothing.
        drop(asking);
        assert!(
            closing.join().expect(crate::errors::TEST_PANICS),
            "no call is within the host's request_callback"
        );
        assert!(waking.ask().is_none(), "the instance is gone");
    }
}
