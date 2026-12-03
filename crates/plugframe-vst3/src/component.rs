//! The plugin class: one object that is the processor and its own edit controller, as the SDK's single component
//! effect is, so that both read the same parameters. Its buses are one main input and output, both mono or both
//! stereo, and for a plugin with a key input an auxiliary input bus, mono or stereo, which the host turns on as the
//! user picks a key; its component state is plugframe's, the parameters and the plugin's own, a preset's or a
//! project's as the host's stream says.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use plugframe::panics;
use plugframe::wrapper::{AudioSlot, Instance};
use plugframe::{Plugin, Preset};
use vst3::Steinberg::Vst::RestartFlags_::{kLatencyChanged, kParamValuesChanged};
use vst3::Steinberg::Vst::{
    BusDirection, BusDirections_, BusInfo, BusInfo_, BusTypes_, IAudioProcessor, IComponent,
    IComponentHandler, IComponentHandlerTrait, IComponentTrait, IEditController,
    IProcessContextRequirements, IUnitInfo, IoMode, MediaType, MediaTypes_, RoutingInfo,
};
use vst3::Steinberg::{
    FUnknown, IBStream, IPluginBaseTrait, TBool, TUID, kInternalError, kInvalidArgument,
    kNotImplemented, kResultFalse, kResultOk, tresult,
};
use vst3::{Class, ComPtr, ComRef};

use crate::Vst3Plugin;
use crate::enums;
use crate::errors;
use crate::gestures::Gestures;
use crate::programs;
use crate::stream;
use crate::strings;
use crate::view::KeptEditor;

/// The host's component handler.
pub(crate) struct Handler(pub(crate) ComPtr<IComponentHandler>);

// SAFETY: the host gives its handler on its UI thread and it is called there alone, as the SDK asks; the other
// threads only move the pointer with the component, never call it.
unsafe impl Send for Handler {}

/// What the component and its editor's view share: the instance, and the host's handler.
pub(crate) struct Shared<P: Vst3Plugin> {
    pub(crate) instance: Instance<P>,
    /// The editor's edits under way, logged as the host was sent them.
    pub(crate) gestures: Gestures,
    handler: Mutex<Option<Handler>>,
    /// The factory preset chosen last, by the host or the editor, by index; `NO_PROGRAM` before one is chosen or a
    /// state restored.
    program: AtomicUsize,
}

/// What `Shared::program` holds before a factory preset is chosen or a state restored: the program change parameter is
/// at the first preset, and choosing that one applies it.
const NO_PROGRAM: usize = usize::MAX;

/// The key input's bus, for a plugin with one: its channels, and whether the host turned it on.
pub(crate) struct KeyBus {
    pub(crate) channels: AtomicUsize,
    pub(crate) active: AtomicBool,
}

impl Default for KeyBus {
    /// Stereo, off until the host turns it on.
    fn default() -> Self {
        Self {
            channels: AtomicUsize::new(2),
            active: AtomicBool::new(false),
        }
    }
}

/// The index of the key input's bus among the input buses.
pub(crate) const KEY_BUS: i32 = 1;

pub(crate) struct Component<P: Vst3Plugin> {
    pub(crate) shared: Arc<Shared<P>>,
    /// The audio thread's side while processing is active.
    pub(crate) audio: AudioSlot<<P as Plugin>::Processor>,
    /// The key input's bus, for a plugin with one.
    pub(crate) key: KeyBus,
    /// The editor, made as the host first asks for a view and kept while the instance lives; on the host's UI thread
    /// alone, as the SDK makes and closes views.
    pub(crate) editor: RefCell<Option<KeptEditor>>,
}

impl<P: Vst3Plugin> Class for Component<P> {
    type Interfaces = (
        IComponent,
        IAudioProcessor,
        IProcessContextRequirements,
        IEditController,
        IUnitInfo,
    );
}

impl<P: Vst3Plugin> Component<P> {
    pub(crate) fn new() -> Self {
        const { programs::check(P::PARAMETERS) };
        let instance = Instance::new();
        Self {
            shared: Arc::new(Shared {
                gestures: Gestures::new(instance.parameters.count()),
                instance,
                handler: Mutex::new(None),
                program: AtomicUsize::new(NO_PROGRAM),
            }),
            audio: AudioSlot::default(),
            key: KeyBus::default(),
            editor: RefCell::new(None),
        }
    }
}

impl<P: Vst3Plugin> Shared<P> {
    pub(crate) fn set_handler(&self, handler: Option<Handler>) {
        *self.handler.lock().expect(errors::HANDLER_LOCK) = handler;
    }

    /// The host's handler, if it gave one, taken out of its lock so that the host may call back while it is used.
    pub(crate) fn handler(&self) -> Option<ComPtr<IComponentHandler>> {
        self.handler
            .lock()
            .expect(errors::HANDLER_LOCK)
            .as_ref()
            .map(|handler| handler.0.clone())
    }

    /// Tells the host, on its UI thread, to read again what `flags` name.
    pub(crate) fn restart(&self, flags: i32) {
        if let Some(handler) = self.handler() {
            // SAFETY: the host's handler is alive while it is held, and is called on the UI thread.
            unsafe { handler.restartComponent(flags) };
        }
    }

    /// The factory preset chosen last, by index; none before one is chosen or a state restored.
    pub(crate) fn program(&self) -> Option<usize> {
        let program = self.program.load(Ordering::Relaxed);
        (program != NO_PROGRAM).then_some(program)
    }

    /// On the host's UI thread: sets the parameters to the factory preset at `index`, if there is one and it is not the
    /// one chosen last, and tells the host to read their values and the latency again. A host that sends the program
    /// change parameter's value back, as it syncs its values, leaves the parameters as the user or a restored state left
    /// them.
    pub(crate) fn choose_program(&self, index: usize) {
        if self.program() == Some(index) || !self.instance.apply_preset(index) {
            return;
        }
        self.program.store(index, Ordering::Relaxed);
        let latency = if self.instance.update_latency() {
            kLatencyChanged
        } else {
            0
        };
        self.restart(kParamValuesChanged | latency);
    }

    /// On the host's UI thread, after the editor set the parameters to the factory preset `preset`: the program change
    /// parameter takes it, and the host reads it again.
    pub(crate) fn preset_applied(&self, preset: &Preset) {
        let Some(index) = P::PRESETS
            .iter()
            .position(|factory| factory.name == preset.name)
        else {
            return;
        };
        if self.program.swap(index, Ordering::Relaxed) != index {
            self.restart(kParamValuesChanged);
        }
    }

    /// After a state is restored: the program change parameter's value, the first preset if none was chosen, counts as
    /// chosen, so that a host sending it back as it syncs its values leaves the restored parameters as they are.
    fn keep_program(&self) {
        let _ = self
            .program
            .compare_exchange(NO_PROGRAM, 0, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// On the host's UI thread, after a parameter that changes the latency changed: tells the host if it did.
    pub(crate) fn latency_may_have_changed(&self) {
        if self.instance.update_latency() {
            self.restart(kLatencyChanged);
        }
    }
}

impl<P: Vst3Plugin> Component<P> {
    /// Whether the bus `index` of `media_type` in `dir` is the key input's.
    pub(crate) fn is_key_bus(&self, media_type: MediaType, dir: BusDirection, index: i32) -> bool {
        P::SIDECHAIN
            && media_type == MediaTypes_::kAudio as MediaType
            && dir == BusDirections_::kInput as BusDirection
            && index == KEY_BUS
    }
}

impl<P: Vst3Plugin> IPluginBaseTrait for Component<P> {
    unsafe fn initialize(&self, _context: *mut FUnknown) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn terminate(&self) -> tresult {
        panics::caught(kInternalError, || {
            self.shared.set_handler(None);
            kResultOk
        })
    }
}

impl<P: Vst3Plugin> IComponentTrait for Component<P> {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        panics::caught(kInternalError, || {
            // The component is its own controller.
            kNotImplemented
        })
    }

    unsafe fn setIoMode(&self, _mode: IoMode) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn getBusCount(&self, media_type: MediaType, dir: BusDirection) -> i32 {
        panics::caught(0, || {
            if media_type != MediaTypes_::kAudio as MediaType {
                0
            } else if P::SIDECHAIN && dir == BusDirections_::kInput as BusDirection {
                2
            } else {
                1
            }
        })
    }

    unsafe fn getBusInfo(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
        bus: *mut BusInfo,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let key = self.is_key_bus(media_type, dir, index);
            if media_type != MediaTypes_::kAudio as MediaType
                || !(index == 0 || key)
                || bus.is_null()
            {
                return kInvalidArgument;
            }
            // SAFETY: the host passes a valid, writable `BusInfo`, checked not null above.
            let bus = unsafe { &mut *bus };
            bus.mediaType = media_type;
            bus.direction = dir;
            if key {
                // Off until the user picks a key.
                bus.channelCount = self.key.channels.load(Ordering::Relaxed) as i32;
                strings::copy_utf16("Sidechain", &mut bus.name);
                bus.busType = enums::as_i32(BusTypes_::kAux);
                bus.flags = 0;
                return kResultOk;
            }
            bus.channelCount = self.shared.instance.prepared().bus.channels as i32;
            let name = if dir == BusDirections_::kInput as BusDirection {
                "Input"
            } else {
                "Output"
            };
            strings::copy_utf16(name, &mut bus.name);
            bus.busType = enums::as_i32(BusTypes_::kMain);
            bus.flags = enums::as_u32(BusInfo_::BusFlags_::kDefaultActive);
            kResultOk
        })
    }

    unsafe fn getRoutingInfo(
        &self,
        _in_info: *mut RoutingInfo,
        _out_info: *mut RoutingInfo,
    ) -> tresult {
        panics::caught(kInternalError, || kNotImplemented)
    }

    /// The host turns a bus on or off: the key input's is off until the user picks a key, and the processor gets none
    /// while it is.
    unsafe fn activateBus(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
        state: TBool,
    ) -> tresult {
        panics::caught(kInternalError, || {
            if self.is_key_bus(media_type, dir, index) {
                self.key.active.store(state != 0, Ordering::Relaxed);
            }
            kResultOk
        })
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        panics::caught(kInternalError, || {
            self.audio.set(None);
            if state == 0 {
                return kResultOk;
            }
            match self.shared.instance.activate() {
                Ok((active, _latency)) => {
                    self.audio.set(Some(active));
                    kResultOk
                }
                Err(error) => {
                    log::error!("{error}");
                    kResultFalse
                }
            }
        })
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid stream or null.
            let Some(state) = (unsafe { ComRef::from_raw(state) }) else {
                return kInvalidArgument;
            };
            let bytes = stream::read_all(state);
            if self
                .shared
                .instance
                .restore(&bytes, stream::kind(state))
                .is_err()
            {
                return kResultFalse;
            }
            self.shared.keep_program();
            let latency = if self.shared.instance.update_latency() {
                kLatencyChanged
            } else {
                0
            };
            self.shared.restart(kParamValuesChanged | latency);
            kResultOk
        })
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid stream or null.
            let Some(state) = (unsafe { ComRef::from_raw(state) }) else {
                return kInvalidArgument;
            };
            stream::write_all(state, &self.shared.instance.save(stream::kind(state)))
        })
    }
}
