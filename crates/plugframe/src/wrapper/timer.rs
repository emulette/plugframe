//! A timer on the host's main thread, for a format whose host gives no way to ask for a call there: the adapter takes
//! its instance's notices as it fires. macOS adds it to the run loop of the thread that makes it, in its common modes,
//! so that it fires during menus and modal dialogs too; Windows makes it a thread timer, which fires as the thread that
//! made it dispatches its messages. A host's main thread does both. Elsewhere it never fires.

use std::time::Duration;

/// How often an adapter's timer fires: often enough that a host is told within a frame or two of a screen.
pub const NOTICE_PERIOD: Duration = Duration::from_millis(20);

/// A timer that calls its callback on the thread that made it, every period, until it is dropped. It is neither `Send`
/// nor `Sync`: the callback never runs on another thread, nor after the drop. One dropped on another thread all the
/// same, as by a host that frees an adapter's instance there, stops: its callback is freed on its own thread, or never.
pub struct MainTimer {
    #[cfg(any(target_os = "macos", windows))]
    _platform: platform::Timer,
    #[cfg(not(any(target_os = "macos", windows)))]
    _not_send: std::marker::PhantomData<*const ()>,
}

impl MainTimer {
    /// A timer calling `tick` every `period` on this thread, the host's main thread, as it runs its run loop or
    /// dispatches its messages; `None` where the system makes none. A tick that comes within the callback, as in a modal
    /// dialog it opens, is skipped.
    pub fn start(period: Duration, tick: Box<dyn Fn()>) -> Option<Self> {
        #[cfg(any(target_os = "macos", windows))]
        {
            platform::Timer::start(period, tick).map(|platform| Self {
                _platform: platform,
            })
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            let _ = (period, tick);
            Some(Self {
                _not_send: std::marker::PhantomData,
            })
        }
    }
}

impl std::fmt::Debug for MainTimer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("MainTimer").finish_non_exhaustive()
    }
}

/// The callback with what keeps it from running within itself, and the thread it runs on.
#[cfg(any(target_os = "macos", windows, test))]
struct Ticking {
    tick: Box<dyn Fn()>,
    running: std::cell::Cell<bool>,
    #[cfg(any(target_os = "macos", windows))]
    thread: std::thread::ThreadId,
    /// Set as the timer is dropped on another thread: the callback runs no more.
    stopped: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(any(target_os = "macos", windows, test))]
impl Ticking {
    fn new(tick: Box<dyn Fn()>) -> Self {
        Self {
            tick,
            running: std::cell::Cell::new(false),
            #[cfg(any(target_os = "macos", windows))]
            thread: std::thread::current().id(),
            stopped: std::sync::Arc::default(),
        }
    }

    /// Runs the callback, unless it is running or the timer stopped; whether the timer stopped.
    fn fire(&self) -> bool {
        if self.stopped() {
            return true;
        }
        if self.running.replace(true) {
            return false;
        }
        crate::panics::caught((), || (self.tick)());
        self.running.set(false);
        false
    }

    fn stopped(&self) -> bool {
        self.stopped.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Stops the timer, from a drop on another thread.
    fn stop(stopped: &std::sync::atomic::AtomicBool) {
        stopped.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Whether this is the thread the callback runs on, so that it may be freed here.
    #[cfg(target_os = "macos")]
    fn on_its_thread(&self) -> bool {
        std::thread::current().id() == self.thread
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::time::Duration;

    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread::ThreadId;

    use super::Ticking;

    #[repr(C)]
    struct CFRunLoopTimerContext {
        version: isize,
        info: *mut c_void,
        retain: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
        release: Option<unsafe extern "C" fn(*const c_void)>,
        copy_description: Option<unsafe extern "C" fn(*const c_void) -> *const c_void>,
    }

    type Callout = unsafe extern "C" fn(timer: *mut c_void, info: *const c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopCommonModes: *const c_void;
        fn CFAbsoluteTimeGetCurrent() -> f64;
        fn CFRunLoopGetCurrent() -> *mut c_void;
        fn CFRunLoopTimerCreate(
            allocator: *const c_void,
            fire_date: f64,
            interval: f64,
            flags: usize,
            order: isize,
            callout: Callout,
            context: *mut CFRunLoopTimerContext,
        ) -> *mut c_void;
        fn CFRunLoopAddTimer(run_loop: *mut c_void, timer: *mut c_void, mode: *const c_void);
        fn CFRunLoopTimerInvalidate(timer: *mut c_void);
        fn CFRelease(object: *const c_void);
    }

    pub(super) struct Timer {
        timer: *mut c_void,
        stopped: Arc<AtomicBool>,
        thread: ThreadId,
    }

    /// The run loop calls it as the timer fires.
    ///
    /// # Safety
    ///
    /// `timer` is the timer `start` made, firing, and `info` the `Rc<Ticking>` its context holds.
    unsafe extern "C" fn fired(timer: *mut c_void, info: *const c_void) {
        let info = info.cast::<Ticking>();
        // SAFETY: `info` is the `Rc<Ticking>` the timer holds until it is invalidated, which only this thread does
        // while it fires; the firing holds its own count of it, so that a drop within the callback frees it after.
        let ticking = unsafe {
            Rc::increment_strong_count(info);
            Rc::from_raw(info)
        };
        if ticking.fire() {
            // Dropped on another thread, which left the timer to this one, where its `Ticking` may be freed.
            // SAFETY: the timer is the one firing, which the run loop holds as it fires; this releases what `start`
            // held of it, which the drop left.
            unsafe {
                CFRunLoopTimerInvalidate(timer);
                CFRelease(timer);
            }
        }
    }

    /// CoreFoundation calls it as the timer is invalidated: the timer's count of the `Ticking` goes, on its own thread,
    /// or is left where the timer is invalidated on another, as an `Rc` is its thread's.
    ///
    /// # Safety
    ///
    /// `info` is the `Rc<Ticking>` the timer's context holds, and the call is the one CoreFoundation makes as it lets
    /// it go.
    unsafe extern "C" fn release(info: *const c_void) {
        let info = info.cast::<Ticking>();
        // SAFETY: the caller passes the `Rc<Ticking>` the timer holds, alive until this, called once, lets it go.
        if unsafe { &*info }.on_its_thread() {
            // SAFETY: as above, on the `Rc`'s thread.
            drop(unsafe { Rc::from_raw(info) });
        }
    }

    impl Timer {
        pub(super) fn start(period: Duration, tick: Box<dyn Fn()>) -> Option<Self> {
            let ticking = Ticking::new(tick);
            let stopped = Arc::clone(&ticking.stopped);
            let thread = ticking.thread;
            let ticking = Rc::into_raw(Rc::new(ticking));
            let mut context = CFRunLoopTimerContext {
                version: 0,
                info: ticking.cast_mut().cast(),
                retain: None,
                release: Some(release),
                copy_description: None,
            };
            let interval = period.as_secs_f64();
            // SAFETY: the context outlives the call, which copies it; the callout matches CoreFoundation's signature.
            let timer = unsafe {
                CFRunLoopTimerCreate(
                    std::ptr::null(),
                    CFAbsoluteTimeGetCurrent() + interval,
                    interval,
                    0,
                    0,
                    fired,
                    &mut context,
                )
            };
            if timer.is_null() {
                // SAFETY: the `Rc` was made above, and no timer holds it.
                drop(unsafe { Rc::from_raw(ticking) });
                return None;
            }
            // SAFETY: this thread's run loop and the timer are valid; the common modes are CoreFoundation's constant.
            unsafe { CFRunLoopAddTimer(CFRunLoopGetCurrent(), timer, kCFRunLoopCommonModes) };
            Some(Self {
                timer,
                stopped,
                thread,
            })
        }
    }

    impl Drop for Timer {
        fn drop(&mut self) {
            if std::thread::current().id() != self.thread {
                // Invalidated here, the timer would let its `Ticking` go on a thread that cannot free it: its next
                // firing, on its own thread, invalidates it instead.
                Ticking::stop(&self.stopped);
                return;
            }
            // SAFETY: the timer was made by `start`, and this releases what `start` held of it: invalidated on its
            // thread, it fires no more and frees its `Ticking`.
            unsafe {
                CFRunLoopTimerInvalidate(self.timer);
                CFRelease(self.timer);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::thread::ThreadId;
    use std::time::Duration;

    use super::Ticking;

    type TimerProc =
        unsafe extern "system" fn(window: *mut c_void, message: u32, id: usize, time: u32);

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetTimer(
            window: *mut c_void,
            id: usize,
            elapse: u32,
            function: Option<TimerProc>,
        ) -> usize;
        fn KillTimer(window: *mut c_void, id: usize) -> i32;
    }

    thread_local! {
        /// The thread's timers, by the id Windows gave each.
        static TIMERS: RefCell<HashMap<usize, Rc<Ticking>>> = RefCell::new(HashMap::new());
    }

    pub(super) struct Timer {
        id: usize,
        stopped: Arc<AtomicBool>,
        thread: ThreadId,
        /// Not `Send`: a thread timer is its thread's.
        _thread: std::marker::PhantomData<*const ()>,
    }

    /// Windows calls it for the thread's timer `id`, as the thread dispatches the timer's message.
    ///
    /// # Safety
    ///
    /// Only Windows calls it, on the thread that set the timer, with that timer's `id`.
    unsafe extern "system" fn fired(_window: *mut c_void, _message: u32, id: usize, _time: u32) {
        // Out of the map before the callback runs, so that a timer the callback makes or drops changes it freely.
        let ticking = TIMERS.with_borrow(|timers| timers.get(&id).cloned());
        if ticking.is_some_and(|ticking| ticking.fire()) {
            // Dropped on another thread, which could neither kill it nor reach this thread's map.
            kill(id);
        }
    }

    /// Kills this thread's timer `id`, its callback freed once no firing holds it.
    fn kill(id: usize) {
        // SAFETY: the timer is this thread's.
        unsafe { KillTimer(std::ptr::null_mut(), id) };
        // The map gives its `Ticking` out of the borrow, to be freed after it; as the thread ends, the map may be gone.
        let removed = TIMERS
            .try_with(|timers| timers.borrow_mut().remove(&id))
            .ok()
            .flatten();
        drop(removed);
    }

    impl Timer {
        pub(super) fn start(period: Duration, tick: Box<dyn Fn()>) -> Option<Self> {
            let elapse = u32::try_from(period.as_millis()).unwrap_or(u32::MAX).max(1);
            // SAFETY: a thread timer, of no window, calling `fired` on this thread.
            let id = unsafe { SetTimer(std::ptr::null_mut(), 0, elapse, Some(fired)) };
            if id == 0 {
                return None;
            }
            let ticking = Ticking::new(tick);
            let stopped = Arc::clone(&ticking.stopped);
            let thread = ticking.thread;
            let replaced = TIMERS.with_borrow_mut(|timers| timers.insert(id, Rc::new(ticking)));
            drop(replaced);
            Some(Self {
                id,
                stopped,
                thread,
                _thread: std::marker::PhantomData,
            })
        }
    }

    impl Drop for Timer {
        fn drop(&mut self) {
            if std::thread::current().id() == self.thread {
                kill(self.id);
            } else {
                Ticking::stop(&self.stopped);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    #[cfg(any(target_os = "macos", windows))]
    use std::time::{Duration, Instant};

    use super::*;

    /// Lets a test drop a timer on another thread, as a host may.
    #[cfg(any(target_os = "macos", windows))]
    struct Moved(MainTimer);

    // SAFETY: the timer is only dropped on the other thread, which `MainTimer` stops for.
    #[cfg(any(target_os = "macos", windows))]
    unsafe impl Send for Moved {}

    #[test]
    fn a_callback_that_fires_its_own_ticking_runs_once() {
        let runs = Rc::new(Cell::new(0));
        let own: Rc<RefCell<Option<Rc<Ticking>>>> = Rc::default();
        let ticking = Rc::new(Ticking::new(Box::new({
            let runs = Rc::clone(&runs);
            let own = Rc::clone(&own);
            move || {
                runs.set(runs.get() + 1);
                let again = own.borrow().clone();
                assert!(again.is_some_and(|ticking| !ticking.fire()));
            }
        })));
        *own.borrow_mut() = Some(Rc::clone(&ticking));
        assert!(!ticking.fire());
        assert!(!ticking.fire());
        assert_eq!(runs.get(), 2);
        own.borrow_mut().take();
    }

    #[test]
    fn a_stopped_ticking_runs_no_more() {
        let runs = Rc::new(Cell::new(0));
        let ticking = Ticking::new(Box::new({
            let runs = Rc::clone(&runs);
            move || runs.set(runs.get() + 1)
        }));
        Ticking::stop(&ticking.stopped);
        assert!(ticking.fire());
        assert_eq!(runs.get(), 0);
    }

    #[cfg(target_os = "macos")]
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const std::ffi::c_void;
        fn CFRunLoopRunInMode(
            mode: *const std::ffi::c_void,
            seconds: f64,
            return_after_source: u8,
        ) -> i32;
    }

    /// Runs this thread's run loop, or dispatches its messages, for about `seconds`.
    #[cfg(any(target_os = "macos", windows))]
    fn run_for(seconds: f64) {
        #[cfg(target_os = "macos")]
        // SAFETY: runs this thread's run loop in its default mode for at most `seconds`.
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0);
        }
        #[cfg(windows)]
        {
            #[repr(C)]
            struct Message {
                window: *mut std::ffi::c_void,
                message: u32,
                wparam: usize,
                lparam: isize,
                time: u32,
                point: [i32; 2],
            }
            #[link(name = "user32")]
            unsafe extern "system" {
                fn PeekMessageW(
                    message: *mut Message,
                    window: *mut std::ffi::c_void,
                    first: u32,
                    last: u32,
                    remove: u32,
                ) -> i32;
                fn DispatchMessageW(message: *const Message) -> isize;
            }
            const PM_REMOVE: u32 = 1;
            let until = Instant::now() + Duration::from_secs_f64(seconds);
            while Instant::now() < until {
                let mut message = std::mem::MaybeUninit::<Message>::zeroed();
                // SAFETY: reads this thread's messages into `message`, and dispatches the one it read.
                unsafe {
                    while PeekMessageW(message.as_mut_ptr(), std::ptr::null_mut(), 0, 0, PM_REMOVE)
                        != 0
                    {
                        DispatchMessageW(message.as_ptr());
                    }
                }
                std::thread::yield_now();
            }
        }
    }

    /// Runs this thread's loop until `done`, for at most ten seconds.
    #[cfg(any(target_os = "macos", windows))]
    fn run_until(done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() && Instant::now() < deadline {
            run_for(0.01);
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn counting(ticks: &Rc<Cell<u32>>) -> Box<dyn Fn()> {
        let ticks = Rc::clone(ticks);
        Box::new(move || ticks.set(ticks.get() + 1))
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_timer_fires_on_its_thread_until_dropped() {
        let ticks = Rc::new(Cell::new(0));
        let timer = MainTimer::start(Duration::from_millis(1), counting(&ticks));
        assert!(timer.is_some());
        run_until(|| ticks.get() >= 2);
        assert!(ticks.get() >= 2);
        drop(timer);
        run_until(|| Rc::strong_count(&ticks) == 1);
        assert_eq!(Rc::strong_count(&ticks), 1, "the callback is freed");
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_callback_may_drop_its_own_timer_and_start_another() {
        let ticks = Rc::new(Cell::new(0));
        let timer: Rc<RefCell<Option<MainTimer>>> = Rc::default();
        let next: Rc<RefCell<Option<MainTimer>>> = Rc::default();
        let started = MainTimer::start(Duration::from_millis(1), {
            let ticks = Rc::clone(&ticks);
            let timer = Rc::clone(&timer);
            let next = Rc::clone(&next);
            Box::new(move || {
                ticks.set(ticks.get() + 1);
                drop(timer.borrow_mut().take());
                *next.borrow_mut() = MainTimer::start(Duration::from_millis(1), counting(&ticks));
            })
        });
        *timer.borrow_mut() = started;
        run_until(|| ticks.get() >= 3);
        assert!(ticks.get() >= 3, "the second timer fires");
        assert!(timer.borrow().is_none());
        drop(next.borrow_mut().take());
        run_until(|| Rc::strong_count(&ticks) == 1);
        assert_eq!(Rc::strong_count(&ticks), 1, "both callbacks are freed");
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn a_timer_dropped_on_another_thread_stops_and_frees_its_callback() {
        let ticks = Rc::new(Cell::new(0));
        let held = Rc::new(());
        let callback = Rc::downgrade(&held);
        let timer = MainTimer::start(Duration::from_millis(1), {
            let ticks = Rc::clone(&ticks);
            Box::new(move || {
                let _held = &held;
                ticks.set(ticks.get() + 1);
            })
        });
        run_until(|| ticks.get() >= 1);
        let moved = timer.map(Moved);
        std::thread::spawn(move || drop(moved.map(|moved| moved.0)))
            .join()
            .expect(crate::errors::TEST_PANICS);
        run_until(|| callback.upgrade().is_none());
        assert!(
            callback.upgrade().is_none(),
            "the callback is freed on its thread"
        );
    }
}
