//! The plugin's notices outside its parameters (`HostNotifier`), as a CLAP host is told them: a notice given on any
//! thread asks the host for a call on its main thread (`request_callback`), where `on_main_thread` takes the notices.
//!
//! From when the host stops the plugin until it processes or activates it again, only what the main thread gives of its
//! own, as a change the user makes in the editor, asks the host. A host that takes an instance down may drop it from its
//! list of calls to make before it stops, deactivates and destroys it, as REAPER does: asked for a call after that, it
//! has an instance on its list that is gone when it makes the call. The plugin cannot tell a stop that puts it to sleep
//! from one that takes it down, so what its processor, its worker or a processor that goes gives meanwhile waits.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use clack_plugin::host::HostSharedHandle;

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
    /// The host's main thread, as `this_thread` has it.
    main_thread: usize,
    /// The host stopped the plugin, and has neither started nor activated it since.
    stopped: AtomicBool,
    /// The thread within the host's call that stops or deactivates the plugin, as `this_thread` has it; 0 for none.
    stopping: AtomicUsize,
    /// A wake was put off, for `resume` to ask the host.
    put_off: AtomicBool,
}

/// What tells the thread it is called on from every other that runs, never 0: the address of a thread's own byte, which
/// takes no handle of the thread, as `std::thread::current` allocates on a thread it did not start.
fn this_thread() -> usize {
    thread_local! {
        static BYTE: u8 = const { 0 };
    }
    BYTE.with(|byte| std::ptr::from_ref(byte).addr())
}

/// The host's call that stops or deactivates the plugin, until this is dropped.
pub(crate) struct Stopping<'a>(&'a Waking);

impl Drop for Stopping<'_> {
    fn drop(&mut self) {
        self.0.stopping.store(0, Ordering::SeqCst);
    }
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
    /// Asks `host`, which must stay valid until `close` returns: no call reads it after that. On the host's main thread.
    pub(crate) fn new(host: HostSharedHandle<'static>) -> Arc<Self> {
        Arc::new(Self {
            host,
            live: AtomicBool::new(true),
            asking: AtomicUsize::new(0),
            entered: AtomicUsize::new(0),
            main_thread: this_thread(),
            stopped: AtomicBool::new(false),
            stopping: AtomicUsize::new(0),
            put_off: AtomicBool::new(false),
        })
    }

    /// The notifier's wake: asks the host for a call on its main thread, or puts that off until the plugin resumes
    /// where the host has it stopped and this is not the main thread's own. Whether it asked.
    pub(crate) fn wake(&self) -> bool {
        !self.puts_off() && self.ask_host()
    }

    /// Whether a wake on this thread is put off, which it then is noted as.
    fn puts_off(&self) -> bool {
        if !self.stopped.load(Ordering::SeqCst) {
            return false;
        }
        let here = this_thread();
        // A processor that goes tells on the main thread too, within the host's call that deactivates the plugin.
        if here == self.main_thread && here != self.stopping.load(Ordering::SeqCst) {
            return false;
        }
        self.put_off.store(true, Ordering::SeqCst);
        // Where the plugin resumed meanwhile, `resume` found this noted and asks the host, or this finds it noted still
        // and asks.
        self.stopped.load(Ordering::SeqCst) || !self.put_off.swap(false, Ordering::SeqCst)
    }

    /// As the host stops or deactivates the plugin, on the thread it does so on: until what this returns is dropped, no
    /// wake on this thread asks the host, and until `resume`, only the main thread's do.
    pub(crate) fn stop(&self) -> Stopping<'_> {
        self.stopping.store(this_thread(), Ordering::SeqCst);
        self.stopped.store(true, Ordering::SeqCst);
        Stopping(self)
    }

    /// As the host starts or activated the plugin: wakes ask the host again, now if one was put off.
    pub(crate) fn resume(&self) {
        self.stopped.store(false, Ordering::SeqCst);
        if self.put_off.swap(false, Ordering::SeqCst) {
            self.ask_host();
        }
    }

    /// As the host destroys the instance, before any of it goes: no call asks the host from here on. `close` waits for
    /// those that do.
    pub(crate) fn end(&self) {
        self.live.store(false, Ordering::SeqCst);
    }

    /// Asks the host for a call on its main thread, while the instance lives, whether the plugin is stopped or not, as
    /// an open editor needs it for what comes to its windows. Whether it asked.
    pub(crate) fn ask_host(&self) -> bool {
        let Some(asking) = self.ask() else {
            return false;
        };
        let host = self.host.as_raw();
        let Some(request_callback) = host.request_callback else {
            return false;
        };
        let host = std::ptr::from_ref(host);
        let _entered = self.enter(asking);
        // SAFETY: the host gives `request_callback` for its `clap_host`, `host`, and CLAP lets any thread call it. Both
        // were read while the call counted as asking, which `close` waits for before the host is released; the call
        // reads neither.
        unsafe { request_callback(host) };
        true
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
            log::warn!(
                "the host's request_callback had not returned a second after the instance began to be destroyed: the instance is destroyed without waiting for it"
            );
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
    use std::cell::RefCell;
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;

    use clack_extensions::gui::GuiApiType;
    use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_plugin_gui};
    use clap_sys::ext::state::{CLAP_EXT_STATE, clap_host_state};
    use clap_sys::host::clap_host;
    use clap_sys::plugin::clap_plugin;
    use plugframe::{
        Block, Editor, EditorContext, HostNotifier, Notice, OpenEditor, Parameters, ParentWindow,
        Plugin, PluginError, Processor, Setup,
    };

    use super::*;
    use crate::ClapPlugin;
    use crate::testing::{BARE_HOST, with_initialized};

    static CALLBACKS: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn request_callback(_host: *const clap_host) {
        CALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    static HOST: clap_host = clap_host {
        request_callback: Some(request_callback),
        ..BARE_HOST
    };

    #[test]
    fn the_host_is_asked_while_the_instance_lives_and_not_after() {
        // SAFETY: the host is a static, valid for the test.
        let waking = Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(&HOST)) });
        let other = Arc::clone(&waking);
        std::thread::spawn(move || other.wake())
            .join()
            .expect("the test panics");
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
        asking.join().expect("the test panics");
        assert!(waking.close_within(Duration::ZERO), "the call ended");
    }

    #[test]
    fn closing_waits_without_limit_for_a_call_that_has_not_read_the_host() {
        // SAFETY: the host is a static, valid for the test.
        let waking = Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(&HOST)) });
        // A call that saw the instance live, and has yet to read the host's `request_callback`.
        let asking = waking.ask().expect("the test panics");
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
            closing.join().expect("the test panics"),
            "no call is within the host's request_callback"
        );
        assert!(waking.ask().is_none(), "the instance is gone");
    }

    thread_local! {
        /// The notifier of the `Learning` last made on the test's thread.
        static NOTIFIER: RefCell<HostNotifier> = RefCell::default();
    }

    /// Tells the host as each of its parts ends: its processor that the state changed as it starts over, and the voices
    /// as it goes, and its editor the parameters' names as it goes.
    struct Learning(HostNotifier);

    impl Processor for Learning {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {
            self.0.notify(Notice::State);
        }
    }

    impl Drop for Learning {
        fn drop(&mut self) {
            self.0.notify(Notice::Voices);
        }
    }

    struct Closing(HostNotifier);

    impl Editor for Closing {
        fn size(&self) -> (f64, f64) {
            (100.0, 100.0)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            _context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            Err("the test opens no editor".into())
        }
    }

    impl Drop for Closing {
        fn drop(&mut self) {
            self.0.notify(Notice::ParameterNames);
        }
    }

    struct Learner;

    impl Plugin for Learner {
        const NAME: &'static str = "Learner";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = Learning;

        fn new() -> Self {
            Learner
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            NOTIFIER.set(notifier);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Learning, PluginError> {
            Ok(Learning(notifier()))
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Closing(notifier())))
        }
    }

    impl ClapPlugin for Learner {
        const ID: &'static str = "dev.plugframe.test.learner";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    fn notifier() -> HostNotifier {
        NOTIFIER.with_borrow(HostNotifier::clone)
    }

    /// What a test's host counts, from any thread.
    #[derive(Default)]
    struct Counts {
        /// Its `request_callback`'s calls.
        asked: AtomicUsize,
        /// Its `mark_dirty`'s calls.
        dirty: AtomicUsize,
    }

    impl Counts {
        /// How often the host was asked for a call on its main thread, and told that the state changed.
        fn so_far(&self) -> (usize, usize) {
            (
                self.asked.load(Ordering::SeqCst),
                self.dirty.load(Ordering::SeqCst),
            )
        }

        /// The counts of `host`, one that `counting_host` made.
        ///
        /// # Safety
        ///
        /// `host` is `counting_host`'s.
        unsafe fn of<'a>(host: *const clap_host) -> &'a Self {
            // SAFETY: the host's data is counts that last for ever, as `counting_host` makes it.
            unsafe { &*(*host).host_data.cast::<Counts>() }
        }
    }

    unsafe extern "C" fn count_asked(host: *const clap_host) {
        // SAFETY: the plugin calls its host's function with that host.
        unsafe { Counts::of(host) }
            .asked
            .fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn count_dirty(host: *const clap_host) {
        // SAFETY: as above.
        unsafe { Counts::of(host) }
            .dirty
            .fetch_add(1, Ordering::SeqCst);
    }

    static HOST_STATE: clap_host_state = clap_host_state {
        mark_dirty: Some(count_dirty),
    };

    /// The host's state extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_STATE {
            std::ptr::from_ref(&HOST_STATE).cast()
        } else {
            std::ptr::null()
        }
    }

    /// A host of its own for one test, with what it counts.
    fn counting_host() -> (&'static clap_host, &'static Counts) {
        let counts: &'static Counts = Box::leak(Box::default());
        let host = Box::leak(Box::new(clap_host {
            host_data: std::ptr::from_ref(counts).cast_mut().cast(),
            get_extension: Some(extension),
            request_callback: Some(count_asked),
            ..BARE_HOST
        }));
        (host, counts)
    }

    /// The host's calls of a `Learner`, on the test's thread, the host's main thread and, as it stops the plugin, its
    /// audio thread, as a host's that takes a plugin down.
    #[derive(Clone, Copy)]
    struct Calls(*const clap_plugin);

    impl Calls {
        fn activate(self) {
            // SAFETY: clack's function of the plugin it made, valid for the test, on its main thread, as below.
            assert!(unsafe {
                (*self.0).activate.expect("the test panics")(self.0, 48_000.0, 1, 64)
            });
        }

        fn start(self) {
            // SAFETY: as above, the plugin active.
            assert!(unsafe { (*self.0).start_processing.expect("the test panics")(self.0) });
        }

        fn stop(self) {
            // SAFETY: as above, the plugin processing.
            unsafe { (*self.0).stop_processing.expect("the test panics")(self.0) };
        }

        fn deactivate(self) {
            // SAFETY: as above, the plugin active and stopped.
            unsafe { (*self.0).deactivate.expect("the test panics")(self.0) };
        }

        fn main_thread(self) {
            // SAFETY: as above.
            unsafe { (*self.0).on_main_thread.expect("the test panics")(self.0) };
        }

        /// Asks for the editor's window, which has the plugin make its editor.
        fn make_editor(self) {
            // SAFETY: as above, with nul-terminated ids; the extension's table is its id's.
            unsafe {
                let gui = (*self.0).get_extension.expect("the test panics")(
                    self.0,
                    CLAP_EXT_GUI.as_ptr(),
                )
                .cast::<clap_plugin_gui>()
                .as_ref()
                .expect("the test panics");
                let api = GuiApiType::default_for_current_platform().expect("the test panics");
                assert!(gui.is_api_supported.expect("the test panics")(
                    self.0,
                    api.0.as_ptr(),
                    false
                ));
            }
        }
    }

    /// Gives `notice` as a plugin's worker does, on a thread of its own.
    fn from_a_worker(notice: Notice) {
        let notifier = notifier();
        std::thread::spawn(move || notifier.notify(notice))
            .join()
            .expect("the test panics");
    }

    #[test]
    fn what_the_plugin_tells_as_the_host_takes_it_down_does_not_ask_the_host() {
        let (host, counts) = counting_host();
        with_initialized::<Learner, _>(host, |plugin| {
            let calls = Calls(plugin);
            calls.make_editor();
            calls.activate();
            calls.start();
            calls.stop();
            assert_eq!(counts.so_far().0, 0, "the processor starts over");
            from_a_worker(Notice::Latency);
            assert_eq!(counts.so_far().0, 0, "a worker between the two calls");
            calls.deactivate();
            assert_eq!(counts.so_far().0, 0, "the processor goes");
            from_a_worker(Notice::ParameterTexts);
            assert_eq!(counts.so_far().0, 0, "a worker after them");
        });
        assert_eq!(counts.so_far().0, 0, "the editor goes");
    }

    #[test]
    fn what_waited_reaches_the_host_once_it_activates_the_plugin_again() {
        let (host, counts) = counting_host();
        with_initialized::<Learner, _>(host, |plugin| {
            let calls = Calls(plugin);
            calls.activate();
            calls.start();
            calls.stop();
            calls.deactivate();
            assert_eq!(counts.so_far(), (0, 0));
            calls.activate();
            assert_eq!(counts.so_far(), (1, 0));
            calls.main_thread();
            assert_eq!(counts.so_far(), (1, 1));
            calls.start();
            assert_eq!(counts.so_far().0, 1, "nothing waits any more");
            from_a_worker(Notice::State);
            assert_eq!(counts.so_far().0, 2, "asked at once again");
            calls.stop();
            calls.deactivate();
        });
    }

    #[test]
    fn what_waited_reaches_the_host_as_it_wakes_the_plugin_without_activating_it() {
        let (host, counts) = counting_host();
        with_initialized::<Learner, _>(host, |plugin| {
            let calls = Calls(plugin);
            calls.activate();
            calls.start();
            calls.stop();
            assert_eq!(counts.so_far(), (0, 0));
            calls.start();
            assert_eq!(counts.so_far(), (1, 0));
            calls.main_thread();
            assert_eq!(counts.so_far(), (1, 1));
            calls.stop();
            calls.deactivate();
        });
    }

    #[test]
    fn what_the_user_changes_in_the_editor_reaches_the_host_while_the_plugin_is_inactive() {
        let (host, counts) = counting_host();
        with_initialized::<Learner, _>(host, |plugin| {
            let calls = Calls(plugin);
            calls.activate();
            calls.start();
            calls.stop();
            calls.deactivate();
            assert_eq!(counts.so_far(), (0, 0), "the processor's own notice waits");
            // The same notice, given on the main thread, as the editor gives it.
            notifier().notify(Notice::State);
            assert_eq!(counts.so_far(), (1, 0));
            notifier().notify(Notice::State);
            assert_eq!(counts.so_far(), (1, 0), "asked once while pending");
            calls.main_thread();
            assert_eq!(counts.so_far(), (1, 1));
        });
    }

    #[test]
    fn an_open_editor_s_events_ask_the_host_while_the_plugin_is_stopped() {
        let (host, counts) = counting_host();
        // SAFETY: the host lasts for ever.
        let waking = Waking::new(unsafe { HostSharedHandle::from_raw(NonNull::from(host)) });
        drop(waking.stop());
        let from_another_thread = |call: fn(&Waking) -> bool| {
            let waking = Arc::clone(&waking);
            std::thread::spawn(move || call(&waking))
                .join()
                .expect("the test panics")
        };
        assert!(!from_another_thread(Waking::wake), "a notice waits");
        assert_eq!(counts.so_far().0, 0);
        assert!(from_another_thread(Waking::ask_host));
        assert_eq!(counts.so_far().0, 1);
    }
}
