//! The timer that takes the plugin's notices on Linux, which has no system event loop to add one to: the host runs a
//! loop of its own, `IRunLoop`, which plugins register timers with. The SDK has a host give it through the context it
//! sets on the factory, and a host may give it through the one it initializes an instance with too.

use std::cell::Cell;
use std::time::Duration;

use plugframe::panics;
use vst3::Steinberg::Linux::{
    IRunLoop, IRunLoopTrait, ITimerHandler, ITimerHandlerTrait, TimerInterval,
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
        let handler = ComWrapper::new(Ticking {
            tick,
            running: Cell::new(false),
        })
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
struct Ticking {
    tick: Box<dyn Fn()>,
    running: Cell<bool>,
}

impl Class for Ticking {
    type Interfaces = (ITimerHandler,);
}

impl ITimerHandlerTrait for Ticking {
    unsafe fn onTimer(&self) {
        if self.running.replace(true) {
            return;
        }
        panics::caught((), || (self.tick)());
        self.running.set(false);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use plugframe::wrapper::NOTICE_PERIOD;
    use plugframe::{HostNotifier, Notice, Parameters, Plugin, PluginError, Setup};
    use vst3::Steinberg::Linux::{FileDescriptor, IEventHandler};
    use vst3::Steinberg::Vst::{
        IComponentHandler, IComponentHandler2, IComponentHandler2Trait, IComponentHandlerTrait,
        IEditController, IEditControllerTrait, ParamID, ParamValue,
    };
    use vst3::Steinberg::{
        FIDString, IPluginBaseTrait, IPluginFactory3Trait, IPluginFactoryTrait, TBool, int32,
        kInvalidArgument, kNotImplemented, tresult,
    };
    use vst3::{ComWrapper, Interface};

    use super::*;
    use crate::Vst3Plugin;
    use crate::factory::{Factory, class_id};
    use crate::stream::tests::Passing;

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

    /// A host's context with a run loop, whose timers fire as the test has them.
    #[derive(Default)]
    struct Looping(RefCell<Vec<(ComPtr<ITimerHandler>, TimerInterval)>>);

    impl Looping {
        fn fire(&self) {
            let timers = self.0.borrow().clone();
            for (handler, _) in timers {
                // SAFETY: the clone holds the handler for the call.
                unsafe { handler.onTimer() };
            }
        }

        fn periods(&self) -> Vec<TimerInterval> {
            self.0.borrow().iter().map(|&(_, period)| period).collect()
        }
    }

    impl Class for Looping {
        type Interfaces = (IRunLoop,);
    }

    impl IRunLoopTrait for Looping {
        unsafe fn registerEventHandler(
            &self,
            _handler: *mut IEventHandler,
            _fd: FileDescriptor,
        ) -> tresult {
            kNotImplemented
        }

        unsafe fn unregisterEventHandler(&self, _handler: *mut IEventHandler) -> tresult {
            kNotImplemented
        }

        unsafe fn registerTimer(
            &self,
            handler: *mut ITimerHandler,
            milliseconds: TimerInterval,
        ) -> tresult {
            // SAFETY: the plugin passes its live handler.
            let Some(handler) = (unsafe { ComRef::from_raw(handler) }) else {
                return kInvalidArgument;
            };
            self.0
                .borrow_mut()
                .push((handler.to_com_ptr(), milliseconds));
            kResultOk
        }

        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            self.0
                .borrow_mut()
                .retain(|(known, _)| known.as_ptr() != handler);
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
                // SAFETY: the instance is alive for the call.
                assert_eq!(unsafe { controller.terminate() }, kResultOk);
                assert_eq!(
                    looping.periods(),
                    [],
                    "no timer outlives the instance's use"
                );
            }
        }
    }

    #[test]
    fn a_tick_within_a_tick_is_skipped() {
        let looping = ComWrapper::new(Looping::default());
        let run_loop = looping
            .to_com_ptr::<IRunLoop>()
            .expect("the class implements the interface it is cast to");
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
}
