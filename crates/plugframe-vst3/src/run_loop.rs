//! What has the host's UI thread call the plugin on Linux, which has no system event loop to do so: the host runs a loop
//! of its own, `IRunLoop`, which plugins register timers and descriptors with. A timer takes the plugin's notices, and a
//! descriptor, which another thread writes to, has the open editor take what came to its windows. The SDK has a host
//! give it through the context it sets on the factory, and a host may give it through the one it initializes an instance
//! with, through its component handler, and through the frame it gives the editor's view, too.

use std::cell::Cell;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use plugframe::panics;
use vst3::Steinberg::Linux::{
    FileDescriptor, IEventHandler, IEventHandlerTrait, IRunLoop, IRunLoopTrait, ITimerHandler,
    ITimerHandlerTrait, TimerInterval,
};
use vst3::Steinberg::{FUnknown, kResultOk};
use vst3::{Class, ComPtr, ComRef, ComWrapper};

/// The run loop the host gives through `context`, if it does.
///
/// # Safety
///
/// `context` is null or a live object of the host's.
pub(crate) unsafe fn given(context: *mut FUnknown) -> Option<ComPtr<IRunLoop>> {
    // SAFETY: the caller's.
    unsafe { ComRef::from_raw(context) }.and_then(|context| context.cast())
}

/// A timer the host's run loop calls on its UI thread, every period, until it is dropped.
pub(crate) struct Timer {
    run_loop: ComPtr<IRunLoop>,
    handler: ComPtr<ITimerHandler>,
}

impl Timer {
    /// A timer calling `tick` every `period`; `None` where the run loop takes none. A tick that comes within the
    /// callback, as in a modal dialog the host opens from it, is skipped.
    pub(crate) fn start(
        run_loop: ComPtr<IRunLoop>,
        period: Duration,
        tick: Box<dyn Fn()>,
    ) -> Option<Self> {
        let handler = ComWrapper::new(Ticking(Rc::new(Callback {
            tick,
            running: Cell::new(false),
        })))
        .to_com_ptr::<ITimerHandler>()
        .expect("the class implements the interface it is cast to");
        let period = TimerInterval::try_from(period.as_millis()).ok()?;
        // SAFETY: the run loop and the handler are alive for the call, and the run loop takes a reference of its own.
        let registered = unsafe { run_loop.registerTimer(handler.as_ptr(), period) };
        (registered == kResultOk).then_some(Self { run_loop, handler })
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: the run loop and the handler are alive while the timer holds them.
        unsafe { self.run_loop.unregisterTimer(self.handler.as_ptr()) };
    }
}

/// The callback with what keeps it from running within itself.
struct Callback {
    tick: Box<dyn Fn()>,
    running: Cell<bool>,
}

struct Ticking(Rc<Callback>);

impl Class for Ticking {
    type Interfaces = (ITimerHandler,);
}

impl ITimerHandlerTrait for Ticking {
    unsafe fn onTimer(&self) {
        // The timer may be dropped within the callback, as by a host that closes the plugin there, and this with it.
        let callback = Rc::clone(&self.0);
        if callback.running.replace(true) {
            return;
        }
        panics::caught((), || (callback.tick)());
        callback.running.set(false);
    }
}

/// Asks for a call on the host's UI thread, from any thread.
struct Bell {
    ringing: UnixStream,
    /// It rang, and the call has not come yet.
    rang: AtomicBool,
}

impl Bell {
    fn ring(&self) {
        // One byte at a time is in the stream, which never fills.
        if !self.rang.swap(true, Ordering::SeqCst)
            && let Err(error) = (&self.ringing).write_all(&[1])
        {
            self.rang.store(false, Ordering::SeqCst);
            log::warn!("the editor could not ask for the host's UI thread: {error}");
        }
    }
}

/// Calls from the host's run loop on its UI thread that any thread asks for, until it is dropped.
pub(crate) struct Calls {
    run_loop: ComPtr<IRunLoop>,
    handler: ComPtr<IEventHandler>,
    bell: Arc<Bell>,
}

impl Calls {
    /// Has `call` called on the host's UI thread soon after each asking; `None` where the run loop takes no descriptor.
    pub(crate) fn start(run_loop: ComPtr<IRunLoop>, call: Box<dyn Fn()>) -> Option<Self> {
        let (ringing, heard) = UnixStream::pair().ok()?;
        ringing.set_nonblocking(true).ok()?;
        heard.set_nonblocking(true).ok()?;
        let descriptor = heard.as_raw_fd();
        let bell = Arc::new(Bell {
            ringing,
            rang: AtomicBool::new(false),
        });
        let handler = ComWrapper::new(Answering {
            heard,
            bell: Arc::clone(&bell),
            call: call.into(),
        })
        .to_com_ptr::<IEventHandler>()
        .expect("the class implements the interface it is cast to");
        // SAFETY: the run loop and the handler are alive for the call, and the run loop takes a reference of its own; the
        // handler keeps the descriptor open.
        let registered = unsafe { run_loop.registerEventHandler(handler.as_ptr(), descriptor) };
        (registered == kResultOk).then_some(Self {
            run_loop,
            handler,
            bell,
        })
    }

    /// Asks for a call, from any thread; nothing once the calls ended.
    pub(crate) fn asking(&self) -> impl Fn() + Send + Sync + 'static {
        let bell = Arc::clone(&self.bell);
        move || bell.ring()
    }
}

impl Drop for Calls {
    fn drop(&mut self) {
        // SAFETY: the run loop and the handler are alive while the calls hold them.
        unsafe { self.run_loop.unregisterEventHandler(self.handler.as_ptr()) };
    }
}

/// The callback with the descriptor the run loop watches.
struct Answering {
    heard: UnixStream,
    bell: Arc<Bell>,
    call: Rc<dyn Fn()>,
}

impl Class for Answering {
    type Interfaces = (IEventHandler,);
}

impl IEventHandlerTrait for Answering {
    unsafe fn onFDIsSet(&self, _fd: FileDescriptor) {
        panics::caught((), || {
            // Nothing to read is a call the run loop made of its own.
            let _ = (&self.heard).read(&mut [0]);
            // Before the call, so that what comes during it rings again.
            self.bell.rang.store(false, Ordering::SeqCst);
            // The calls may be dropped within this one, as by a host that closes the editor there, and this with them.
            let call = Rc::clone(&self.call);
            call();
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;
    use std::os::fd::BorrowedFd;
    use std::ptr;

    use plugframe::wrapper::NOTICE_PERIOD;
    use plugframe::{Editor, HostNotifier, Notice, Parameters, Plugin, PluginError, Setup};
    use vst3::Steinberg::Vst::{
        IComponentHandler, IComponentHandler2, IComponentHandler2Trait, IComponentHandlerTrait,
        IEditController, IEditControllerTrait, ParamID, ParamValue, ViewType,
    };
    use vst3::Steinberg::{
        FIDString, IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewTrait, IPluginBaseTrait,
        IPluginFactory3Trait, IPluginFactoryTrait, TBool, ViewRect, int32, kInvalidArgument,
        kNotImplemented, tresult,
    };
    use vst3::{ComWrapper, Interface};

    use super::*;
    use crate::Vst3Plugin;
    use crate::factory::{Factory, class_id};
    use crate::stream::tests::Passing;
    use crate::view::tests::Controls;

    /// A plugin whose state the host does not have from the start, which it tells the host.
    struct Unsaved;

    impl Plugin for Unsaved {
        const NAME: &'static str = "Unsaved";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Unsaved
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            notifier.notify(Notice::State);
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Controls))
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Unsaved {
        const CLASS_ID: [u32; 4] = [13, 14, 15, 16];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// A host's context with a run loop, whose timers fire, and whose descriptors are looked at, as the test has them.
    #[derive(Default)]
    pub(crate) struct Looping {
        timers: RefCell<Vec<(ComPtr<ITimerHandler>, TimerInterval)>>,
        descriptors: RefCell<Vec<(ComPtr<IEventHandler>, FileDescriptor)>>,
        /// Whether it takes no timer.
        timerless: bool,
        /// What the host does as a timer is let go, once.
        letting_go: Cell<Option<Box<dyn Fn()>>>,
    }

    impl Looping {
        /// The run loop, as a host gives it.
        pub(crate) fn given() -> (ComWrapper<Self>, ComPtr<IRunLoop>) {
            let looping = ComWrapper::new(Self::default());
            let run_loop = looping
                .to_com_ptr::<IRunLoop>()
                .expect("the class implements the interface it is cast to");
            (looping, run_loop)
        }

        /// Calls the handlers of the descriptors there is something to read from; how many it called.
        pub(crate) fn answer(&self) -> usize {
            let descriptors = self.descriptors.borrow().clone();
            let ready = descriptors.into_iter().filter(|&(_, descriptor)| {
                // SAFETY: the handler, which the clone holds, keeps the descriptor open.
                let descriptor = unsafe { BorrowedFd::borrow_raw(descriptor) };
                let mut stream = UnixStream::from(
                    descriptor
                        .try_clone_to_owned()
                        .expect("the test has descriptors to spare"),
                );
                stream.read(&mut [0]).is_ok_and(|read| read > 0)
            });
            // The clone's references go before the calls.
            let ready: Vec<_> = ready
                .map(|(handler, descriptor)| (handler.as_ptr(), descriptor))
                .collect();
            for &(handler, descriptor) in &ready {
                let registered =
                    |(known, _): &(ComPtr<IEventHandler>, _)| known.as_ptr() == handler;
                if self.descriptors.borrow().iter().any(registered) {
                    // SAFETY: the loop's reference keeps the handler alive as the call starts, and as a host may, it
                    // holds none for the call itself.
                    if let Some(handler) = unsafe { ComRef::from_raw(handler) } {
                        // SAFETY: as above.
                        unsafe { handler.onFDIsSet(descriptor) };
                    }
                }
            }
            ready.len()
        }

        fn fire(&self) {
            let handlers: Vec<_> = self
                .timers
                .borrow()
                .iter()
                .map(|(handler, _)| handler.as_ptr())
                .collect();
            for handler in handlers {
                let registered =
                    |(known, _): &(ComPtr<ITimerHandler>, _)| known.as_ptr() == handler;
                if self.timers.borrow().iter().any(registered) {
                    // SAFETY: as in `answer`.
                    if let Some(handler) = unsafe { ComRef::from_raw(handler) } {
                        // SAFETY: as in `answer`.
                        unsafe { handler.onTimer() };
                    }
                }
            }
        }

        fn periods(&self) -> Vec<TimerInterval> {
            self.timers
                .borrow()
                .iter()
                .map(|&(_, period)| period)
                .collect()
        }
    }

    impl Class for Looping {
        type Interfaces = (IRunLoop, IComponentHandler, IPlugFrame);
    }

    impl IComponentHandlerTrait for Looping {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl IPlugFrameTrait for Looping {
        unsafe fn resizeView(&self, _view: *mut IPlugView, _new_size: *mut ViewRect) -> tresult {
            kResultOk
        }
    }

    impl IRunLoopTrait for Looping {
        unsafe fn registerEventHandler(
            &self,
            handler: *mut IEventHandler,
            fd: FileDescriptor,
        ) -> tresult {
            // SAFETY: the plugin passes its live handler.
            let Some(handler) = (unsafe { ComRef::from_raw(handler) }) else {
                return kInvalidArgument;
            };
            self.descriptors
                .borrow_mut()
                .push((handler.to_com_ptr(), fd));
            kResultOk
        }

        unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
            self.descriptors
                .borrow_mut()
                .retain(|(known, _)| known.as_ptr() != handler);
            kResultOk
        }

        unsafe fn registerTimer(
            &self,
            handler: *mut ITimerHandler,
            milliseconds: TimerInterval,
        ) -> tresult {
            if self.timerless {
                return kNotImplemented;
            }
            // SAFETY: the plugin passes its live handler.
            let Some(handler) = (unsafe { ComRef::from_raw(handler) }) else {
                return kInvalidArgument;
            };
            self.timers
                .borrow_mut()
                .push((handler.to_com_ptr(), milliseconds));
            kResultOk
        }

        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            self.timers
                .borrow_mut()
                .retain(|(known, _)| known.as_ptr() != handler);
            if let Some(letting_go) = self.letting_go.take() {
                letting_go();
            }
            kResultOk
        }
    }

    /// A host's component handler that keeps whether it was told the state is dirty.
    struct Dirtying(Arc<AtomicBool>);

    impl Class for Dirtying {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }

    impl IComponentHandlerTrait for Dirtying {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl IComponentHandler2Trait for Dirtying {
        unsafe fn setDirty(&self, state: TBool) -> tresult {
            self.0.store(state != 0, Ordering::Relaxed);
            kResultOk
        }

        unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
            kNotImplemented
        }

        unsafe fn startGroupEdit(&self) -> tresult {
            kResultOk
        }

        unsafe fn finishGroupEdit(&self) -> tresult {
            kResultOk
        }
    }

    /// An `Unsaved` a host makes from its factory with `context` set on it.
    fn made(context: *mut FUnknown) -> ComPtr<IEditController> {
        let factory = Factory::<Unsaved>::new();
        let mut made = ptr::null_mut();
        let iid = IEditController::IID;
        // SAFETY: the context, the ids and the pointer written to are alive for the calls.
        unsafe {
            assert_eq!(factory.setHostContext(context), kResultOk);
            let class = class_id::<Unsaved>();
            let result = factory.createInstance(
                class.as_ptr().cast(),
                ptr::from_ref(&iid).cast(),
                &mut made,
            );
            assert_eq!(result, kResultOk);
            ComPtr::from_raw(made.cast()).expect("the class implements the interface it is cast to")
        }
    }

    /// A host's context whose run loop takes no timer.
    fn timerless() -> ComPtr<FUnknown> {
        ComWrapper::new(Looping {
            timerless: true,
            ..Looping::default()
        })
        .to_com_ptr()
        .expect("the class implements the interface it is cast to")
    }

    #[test]
    fn the_host_s_run_loop_tells_it_the_notices_whichever_context_gives_it() {
        let looping = ComWrapper::new(Looping::default());
        let context = looping
            .to_com_ptr::<FUnknown>()
            .expect("the class implements the interface it is cast to");
        let none = ptr::null_mut();
        for (of_the_factory, of_the_instance) in
            [(context.as_ptr(), none), (none, context.as_ptr())]
        {
            let controller = made(of_the_factory);
            let dirty = Arc::new(AtomicBool::new(false));
            let handler = ComWrapper::new(Dirtying(Arc::clone(&dirty)))
                .to_com_ptr::<IComponentHandler>()
                .expect("the class implements the interface it is cast to");
            // A host may initialize an instance again after it terminated it.
            for _ in 0..2 {
                // SAFETY: the instance, the context and the handler are alive for the calls.
                unsafe {
                    assert_eq!(controller.initialize(of_the_instance), kResultOk);
                    assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
                }
                let period = u64::try_from(NOTICE_PERIOD.as_millis());
                assert_eq!(looping.periods().first().copied(), period.ok());
                assert_eq!(looping.periods().len(), 1);
                looping.fire();
                assert!(dirty.load(Ordering::Relaxed));
                // SAFETY: the instance is alive for the calls. A host may take its handler back only here.
                unsafe {
                    assert_eq!(controller.terminate(), kResultOk);
                    assert_eq!(controller.setComponentHandler(ptr::null_mut()), kResultOk);
                }
                assert_eq!(
                    looping.periods(),
                    [],
                    "no timer outlives the instance's use"
                );
            }
        }
    }

    #[test]
    fn a_component_handler_s_run_loop_tells_the_notices_while_the_host_gives_it() {
        let looping = ComWrapper::new(Looping::default());
        let handler = looping
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let timerless = timerless();
        for context in [ptr::null_mut(), timerless.as_ptr()] {
            let controller = made(ptr::null_mut());
            // SAFETY: the instance, the context and the handler are alive for the calls.
            unsafe {
                assert_eq!(controller.initialize(context), kResultOk);
                assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
                assert_eq!(looping.periods().len(), 1);
                assert_eq!(controller.setComponentHandler(ptr::null_mut()), kResultOk);
                assert_eq!(looping.periods(), []);
                assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
                assert_eq!(looping.periods().len(), 1);
                assert_eq!(controller.terminate(), kResultOk);
            }
            assert_eq!(looping.periods(), []);
        }
    }

    #[test]
    fn a_host_may_take_its_handler_back_as_the_instance_ends_its_timer() {
        let (looping, _) = Looping::given();
        let handler = looping
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let controller = made(ptr::null_mut());
        let taken_back = Rc::new(Cell::new(None));
        looping.letting_go.set(Some(Box::new({
            let (controller, taken_back) = (controller.clone(), Rc::clone(&taken_back));
            move || {
                // SAFETY: the instance is alive for the call.
                taken_back.set(Some(unsafe {
                    controller.setComponentHandler(ptr::null_mut())
                }));
            }
        })));
        // SAFETY: the instance and the handler are alive for the calls.
        unsafe {
            assert_eq!(controller.initialize(ptr::null_mut()), kResultOk);
            assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
            assert_eq!(taken_back.get(), None);
            assert_eq!(controller.terminate(), kResultOk);
        }
        assert_eq!(taken_back.get(), Some(kResultOk));
    }

    #[test]
    fn an_editor_frame_s_run_loop_tells_the_notices_where_the_host_gives_no_other() {
        let of_the_context = ComWrapper::new(Looping::default());
        let context = of_the_context
            .to_com_ptr::<FUnknown>()
            .expect("the class implements the interface it is cast to");
        let timerless = timerless();
        for (context, timers) in [
            (ptr::null_mut(), 1),
            (timerless.as_ptr(), 1),
            (context.as_ptr(), 0),
        ] {
            let looping = ComWrapper::new(Looping::default());
            let frame = looping
                .to_com_ptr::<IPlugFrame>()
                .expect("the class implements the interface it is cast to");
            let dirty = Arc::new(AtomicBool::new(false));
            let handler = ComWrapper::new(Dirtying(Arc::clone(&dirty)))
                .to_com_ptr::<IComponentHandler>()
                .expect("the class implements the interface it is cast to");
            let controller = made(ptr::null_mut());
            // SAFETY: the instance, the view, the context, the handler and the frame are alive for the calls, and the
            // view comes with one reference, which this takes.
            unsafe {
                assert_eq!(controller.initialize(context), kResultOk);
                assert_eq!(controller.setComponentHandler(handler.as_ptr()), kResultOk);
                let view = ComPtr::from_raw(controller.createView(ViewType::kEditor))
                    .expect("the plugin has an editor");
                assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
                assert_eq!(looping.periods().len(), timers);
                looping.fire();
                assert_eq!(dirty.load(Ordering::Relaxed), timers > 0);
                assert_eq!(view.setFrame(ptr::null_mut()), kResultOk);
                assert_eq!(looping.periods(), [], "no timer outlives the frame's use");
                assert_eq!(controller.terminate(), kResultOk);
            }
        }
    }

    #[test]
    fn the_notices_go_from_the_handler_s_run_loop_to_the_frame_s_and_back_as_the_handler_does() {
        let (of_the_handler, of_the_frame) = (Looping::given().0, Looping::given().0);
        let looping = of_the_handler
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let frame = of_the_frame
            .to_com_ptr::<IPlugFrame>()
            .expect("the class implements the interface it is cast to");
        let dirty = Arc::new(AtomicBool::new(false));
        let without = ComWrapper::new(Dirtying(Arc::clone(&dirty)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let controller = made(ptr::null_mut());
        // SAFETY: the instance, the view, the handlers and the frame are alive for the calls, and the view comes with
        // one reference, which this takes.
        unsafe {
            assert_eq!(controller.initialize(ptr::null_mut()), kResultOk);
            assert_eq!(controller.setComponentHandler(looping.as_ptr()), kResultOk);
            let view = ComPtr::from_raw(controller.createView(ViewType::kEditor))
                .expect("the plugin has an editor");
            assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
            assert_eq!(of_the_frame.periods(), []);
            assert_eq!(controller.setComponentHandler(without.as_ptr()), kResultOk);
            assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
            assert_eq!(of_the_frame.periods().len(), 1);
            // The handler's run loop has the notices again: the frame's timer leaves them to it.
            assert_eq!(controller.setComponentHandler(looping.as_ptr()), kResultOk);
            of_the_frame.fire();
            assert_eq!(controller.setComponentHandler(without.as_ptr()), kResultOk);
            of_the_frame.fire();
            assert!(dirty.load(Ordering::Relaxed), "not told before");
            assert_eq!(controller.terminate(), kResultOk);
        }
    }

    #[test]
    fn a_callback_outlives_the_timer_and_the_calls_dropped_within_it() {
        /// Whether a callback that holds it is freed.
        struct Freed(Rc<Cell<bool>>);

        impl Drop for Freed {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        /// A callback that lets go of what `held` holds, and notes in `kept` whether it is there still.
        fn dropping<T: 'static>(
            held: &Rc<RefCell<Option<T>>>,
            kept: &Rc<Cell<bool>>,
        ) -> Box<dyn Fn()> {
            let freed = Rc::new(Cell::new(false));
            let own = Freed(Rc::clone(&freed));
            let (held, kept) = (Rc::clone(held), Rc::clone(kept));
            Box::new(move || {
                let _own = &own;
                // Held apart from the callback, which is gone after the drop where nothing keeps it.
                let (freed, kept) = (Rc::clone(&freed), Rc::clone(&kept));
                drop(held.take());
                kept.set(!freed.get());
            })
        }

        let (looping, run_loop) = Looping::given();
        let kept = Rc::new(Cell::new(false));
        let timer = Rc::new(RefCell::new(None));
        *timer.borrow_mut() =
            Timer::start(run_loop.clone(), NOTICE_PERIOD, dropping(&timer, &kept));
        looping.fire();
        assert!(kept.replace(false), "the timer's");
        let calls = Rc::new(RefCell::new(None));
        *calls.borrow_mut() = Calls::start(run_loop, dropping(&calls, &kept));
        let ask = calls.borrow().as_ref().map(Calls::asking);
        ask.expect("the run loop takes a descriptor")();
        assert_eq!(looping.answer(), 1);
        assert!(kept.get(), "the calls'");
        assert_eq!((looping.periods().len(), looping.answer()), (0, 0));
    }

    #[test]
    fn a_tick_within_a_tick_is_skipped() {
        let (looping, run_loop) = Looping::given();
        let ticks = Rc::new(Cell::new(0));
        let timer = Timer::start(
            run_loop,
            NOTICE_PERIOD,
            Box::new({
                let (looping, ticks) = (looping.clone(), Rc::clone(&ticks));
                move || {
                    ticks.set(ticks.get() + 1);
                    // As a host's modal dialog runs its loop within the call that opened it.
                    if ticks.get() < 3 {
                        looping.fire();
                    }
                }
            }),
        );
        looping.fire();
        assert_eq!(ticks.get(), 1);
        looping.fire();
        assert_eq!(ticks.get(), 2);
        drop(timer);
        looping.fire();
        assert_eq!(ticks.get(), 2, "no tick after the drop");
    }

    #[test]
    fn a_call_asked_for_on_any_thread_comes_once_on_the_run_loop_s() {
        let (looping, run_loop) = Looping::given();
        let called = Rc::new(Cell::new(0));
        let calls = Calls::start(
            run_loop,
            Box::new({
                let called = Rc::clone(&called);
                move || called.set(called.get() + 1)
            }),
        )
        .expect("the run loop takes a descriptor");
        assert_eq!(looping.answer(), 0, "nothing asked");
        let asking = Arc::new(calls.asking());
        let ask = || {
            let asking = Arc::clone(&asking);
            std::thread::spawn(move || asking())
                .join()
                .expect("the thread asks alone");
        };
        ask();
        ask();
        assert_eq!((looping.answer(), called.get()), (1, 1));
        assert_eq!(looping.answer(), 0);
        ask();
        assert_eq!((looping.answer(), called.get()), (1, 2));
        drop(calls);
        ask();
        assert_eq!(looping.answer(), 0, "no call after the drop");
    }
}
