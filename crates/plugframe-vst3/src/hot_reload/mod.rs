//! The VST3 side of a hot reload shell, the development build `cargo plugframe bundle --hot-reload` makes: a VST3
//! factory that forwards every call to the plugin's own library, as `cargo build` writes it, and loads that again as it
//! changes, swapping every live instance for one of the new library, which takes the old one's state, set-up,
//! activation, processing, editor and what else the host told it. It is no part of the crate's API.
//!
//! The host holds the shell's objects, never the library's: a component with every interface plugframe's has, views,
//! and a frame the library's view resizes through, so that what the host keeps stays valid across a swap. A swap
//! happens on the main thread, from a run loop or thread timer. The class infos are the first library's, which the host
//! scanned. A swap that would change what the host keeps of an instance, its parameters, buses and interfaces, or whose
//! new instance does not take the old one's state, is refused: loading the plugin again takes it. A swap is not
//! seamless: the old instance's output stops at a block and the new one's starts, and what the host sends the old one
//! while the new one is made is lost.

#![expect(non_snake_case, reason = "the methods have the C++ interfaces' names")]

use std::cell::RefCell;
use std::ffi::{CStr, c_void};
use std::fs;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Instant, SystemTime};

use plugframe::wrapper::MainTimer;
use plugframe::wrapper::hot_reload::{
    HOT_RELOAD_PERIOD, Held, Library, NOTICE_SYMBOL, Notice, Retired, Slot,
};
use vst3::Steinberg::Vst::ChannelContext::IInfoListenerTrait;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::com_scrape_types::{Guid, InterfaceList, MakeHeader, Wrapper};
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

use crate::errors::SwapError;
use crate::transport_control::{ITransportControl, ITransportControlTrait};

mod forwarding;

use forwarding::{All, Instance, OPTIONAL};

pub use plugframe::wrapper::hot_reload::Shell;

/// Exports the VST3 entry points of a hot reload shell of the library at `$library`, a plugin named `$name` of
/// `$version`, from the crate `cargo plugframe` writes.
#[doc(hidden)]
#[macro_export]
macro_rules! __hot_reload_shell {
    ($library:expr, $name:expr, $version:expr) => {
        /// The shell's names.
        static VST3_SHELL: $crate::hot_reload::Shell = $crate::hot_reload::Shell {
            library: $library,
            name: $name,
            version: $version,
        };

        #[unsafe(no_mangle)]
        pub extern "system" fn GetPluginFactory() -> *mut ::std::ffi::c_void {
            // SAFETY: the shell `cargo plugframe` writes names the plugin's own library.
            unsafe { $crate::hot_reload::factory(&VST3_SHELL) }
        }

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        pub extern "system" fn bundleEntry(_bundle: *mut ::std::ffi::c_void) -> bool {
            // SAFETY: as above.
            unsafe { $crate::hot_reload::enter(&VST3_SHELL) }
        }

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        pub extern "system" fn bundleExit() -> bool {
            $crate::hot_reload::exit()
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        pub extern "system" fn InitDll() -> bool {
            // SAFETY: as above.
            unsafe { $crate::hot_reload::enter(&VST3_SHELL) }
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        pub extern "system" fn ExitDll() -> bool {
            $crate::hot_reload::exit()
        }
    };
}

/// Locks `mutex`, whatever a panic left in it: what the shell keeps stays whole between its statements.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A loaded copy of the library, never unloaded.
struct Image {
    generation: u32,
    factory: ComPtr<IPluginFactory>,
    /// The library's function that takes its status.
    notice: Notice,
}

impl Image {
    /// Tells the library its status: its generation, or why `generation` was not swapped in for it.
    fn tell(&self, generation: u32, refusal: Option<&str>) {
        // SAFETY: the library's function, loaded always.
        unsafe { plugframe::wrapper::hot_reload::tell(self.notice, generation, refusal) };
    }
}

// SAFETY: plugframe's factory, which keeps no state, and which hosts call from any thread.
unsafe impl Send for Image {}
// SAFETY: as above.
unsafe impl Sync for Image {}

/// What the shell keeps of the library: its copies as loaded, and the file they come from.
struct Loaded {
    library: Library,
    images: Vec<&'static Image>,
}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
/// The first image, whose class infos the host scanned.
static FIRST: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
/// The image new instances come from.
static CURRENT: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
/// The components the host initialized and has not terminated.
static PROXIES: Mutex<Vec<ProxyPointer>> = Mutex::new(Vec::new());
/// The timer that looks for a new library, from the first component the host initializes until the module is let go.
static TIMER: Mutex<Option<Timer>> = Mutex::new(None);
/// When the library was last looked at.
static LAST_LOOK: Mutex<Option<Instant>> = Mutex::new(None);
/// The interfaces of the first instance, which every component offers: `Optional`'s bits.
static OFFERED: AtomicU32 = AtomicU32::new(0);

/// The timer, kept where the module's exit finds it.
struct Timer(
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "held for its drop, which stops the timer")
    )]
    MainTimer,
);

// SAFETY: the timer is made on the main thread and dropped as the module is let go, on whatever thread the host does
// that; one dropped on another thread stops, as `MainTimer` has it, its callback freed on its own thread or never.
unsafe impl Send for Timer {}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ProxyPointer(*const Proxy);

// SAFETY: a component the host has not terminated, which the main thread alone swaps and terminates.
unsafe impl Send for ProxyPointer {}

fn image(pointer: &AtomicPtr<Image>) -> Option<&'static Image> {
    // SAFETY: images are never freed.
    unsafe { pointer.load(Ordering::Acquire).as_ref() }
}

type GetFactory = unsafe extern "system" fn() -> *mut c_void;
#[cfg(target_os = "macos")]
type BundleEntry = unsafe extern "system" fn(*mut c_void) -> bool;
#[cfg(windows)]
type InitDll = unsafe extern "system" fn() -> bool;

/// Loads the next copy of `loaded`'s library; none where it does not load.
fn load(loaded: &mut Loaded) -> Option<&'static Image> {
    let generation = loaded.library.generations();
    let copy = loaded
        .library
        .copy()
        .inspect_err(|error| {
            log::warn!(
                "hot reload: could not copy {}: {error}",
                loaded.library.path().display()
            );
        })
        .ok()?;
    // SAFETY: the plugin's own library, whose initializers are plugframe's and its dependencies'.
    let library = unsafe { libloading::Library::new(&copy) };
    // Loaded, the copy is not needed on disk; Windows keeps it while loaded, and a later shell removes it.
    let _ = fs::remove_file(&copy);
    let library = library
        .inspect_err(|error| log::warn!("hot reload: could not load {}: {error}", copy.display()))
        .ok()?;
    // SAFETY: a plugframe library's function of this name has this type.
    let notice = match unsafe { library.get::<Notice>(NOTICE_SYMBOL) } {
        Ok(symbol) => *symbol,
        Err(error) => {
            log::warn!("hot reload: the library takes no status from the shell: {error}");
            return None;
        }
    };
    // SAFETY: a plugframe plugin's VST3 entry points, of these types, called as VST3 has it: the module's entry first.
    let factory = unsafe {
        #[cfg(target_os = "macos")]
        let entered = library
            .get::<BundleEntry>(b"bundleEntry\0")
            .is_ok_and(|entry| entry(ptr::null_mut()));
        #[cfg(windows)]
        let entered = library
            .get::<InitDll>(b"InitDll\0")
            .is_ok_and(|entry| entry());
        #[cfg(not(any(target_os = "macos", windows)))]
        let entered = true;
        if !entered {
            log::warn!("hot reload: the library's module entry failed");
            return None;
        }
        let Ok(get) = library.get::<GetFactory>(b"GetPluginFactory\0") else {
            log::warn!("hot reload: the library has no VST3 factory");
            return None;
        };
        ComPtr::from_raw(get().cast::<IPluginFactory>())
    };
    // Never unloaded: see `Library`.
    std::mem::forget(library);
    let Some(factory) = factory else {
        log::warn!("hot reload: the library gave no factory");
        return None;
    };
    let image: &'static Image = Box::leak(Box::new(Image {
        generation,
        factory,
        notice,
    }));
    image.tell(generation, None);
    loaded.images.push(image);
    log::info!(
        "hot reload: loaded generation {generation} of {}",
        loaded.library.path().display()
    );
    Some(image)
}

/// The module's entry: loads the library, once; whether it is loaded.
///
/// # Safety
///
/// `shell.library` names a plugframe plugin's library, whose VST3 entry points the shell calls as VST3 has them.
pub unsafe fn enter(shell: &'static Shell) -> bool {
    plugframe::logging::start(
        shell.name,
        shell.version,
        "plugframe_vst3",
        "VST3 hot reload",
    );
    let mut loaded = lock(&LOADED);
    if loaded.is_some() {
        return true;
    }
    let mut first = Loaded {
        library: Library::new(
            PathBuf::from(shell.library),
            ptr::from_ref(&LOADED) as usize,
        ),
        images: Vec::new(),
    };
    let Some(image) = load(&mut first) else {
        return false;
    };
    let image = ptr::from_ref(image).cast_mut();
    FIRST.store(image, Ordering::Release);
    CURRENT.store(image, Ordering::Release);
    *loaded = Some(first);
    true
}

/// The module's exit: stops looking for builds. The library stays loaded.
pub fn exit() -> bool {
    *lock(&TIMER) = None;
    true
}

/// The shell's factory, with the library loaded; null where it does not load.
///
/// # Safety
///
/// As `enter`'s.
pub unsafe fn factory(shell: &'static Shell) -> *mut c_void {
    // SAFETY: as the caller says.
    if !unsafe { enter(shell) } {
        return ptr::null_mut();
    }
    ComWrapper::new(Factory)
        .to_com_ptr::<IPluginFactory3>()
        .map_or(ptr::null_mut(), |factory| factory.into_raw().cast())
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory3,);
}

fn first<I: Interface>() -> Option<ComPtr<I>> {
    image(&FIRST)?.factory.cast::<I>()
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        // SAFETY: the first library's factory, with the host's argument.
        first::<IPluginFactory>().map_or(kInternalError, |factory| unsafe {
            factory.getFactoryInfo(info)
        })
    }

    unsafe fn countClasses(&self) -> int32 {
        // SAFETY: as above.
        first::<IPluginFactory>().map_or(0, |factory| unsafe { factory.countClasses() })
    }

    unsafe fn getClassInfo(&self, index: int32, info: *mut PClassInfo) -> tresult {
        // SAFETY: as above.
        first::<IPluginFactory>().map_or(kInternalError, |factory| unsafe {
            factory.getClassInfo(index, info)
        })
    }

    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        if cid.is_null() || iid.is_null() || obj.is_null() {
            return kInvalidArgument;
        }
        let Some(image) = image(&CURRENT) else {
            return kInternalError;
        };
        // SAFETY: a class id is 16 bytes, checked not null above.
        let class = unsafe { *cid.cast::<TUID>() };
        // The plugin's class is the factory's first. Another, which lists the classes the plugin takes the place of, is
        // the first library's own, as the class infos are: no swap replaces it.
        // SAFETY: zeroed, a class's info is all numbers and arrays of them.
        let mut plugin: PClassInfo = unsafe { std::mem::zeroed() };
        if let Some(factory) = first::<IPluginFactory>()
            // SAFETY: the first library's factory, with a writable info.
            && unsafe { factory.getClassInfo(0, &mut plugin) } == kResultOk
            && plugin.cid != class
        {
            // SAFETY: the first library's factory, with the host's arguments, checked not null above.
            return unsafe { factory.createInstance(cid, iid, obj) };
        }
        // SAFETY: the library's factory, with the host's class.
        let Some(instance) = (unsafe { Instance::create(image, &class) }) else {
            return kInvalidArgument;
        };
        // The interfaces every component offers are the first instance's.
        let _ = OFFERED.compare_exchange(
            0,
            instance.offered() | OFFERS_NOTED,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let proxy = ComWrapper::new(Proxy {
            class,
            instance: Slot::new(instance),
            told: Mutex::new(Told::default()),
            views: Mutex::new(Vec::new()),
            registered: AtomicBool::new(false),
            retiring: Mutex::new(Vec::new()),
            handler: OnceLock::new(),
            this: OnceLock::new(),
        });
        let Some(unknown) = proxy.to_com_ptr::<FUnknown>() else {
            return kInternalError;
        };
        let pointer = unknown.as_ptr();
        // The component's own pointer, without a reference of its own: its views take one from it.
        let _ = proxy.this.set(ObjectPointer(pointer.cast()));
        // SAFETY: a live object; `queryInterface` takes its own reference for the host.
        unsafe { ((*(*pointer).vtbl).queryInterface)(pointer, iid.cast::<TUID>(), obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: int32, info: *mut PClassInfo2) -> tresult {
        // SAFETY: as above.
        first::<IPluginFactory2>().map_or(kNotImplemented, |factory| unsafe {
            factory.getClassInfo2(index, info)
        })
    }
}

impl IPluginFactory3Trait for Factory {
    unsafe fn getClassInfoUnicode(&self, index: int32, info: *mut PClassInfoW) -> tresult {
        // SAFETY: as above.
        first::<IPluginFactory3>().map_or(kNotImplemented, |factory| unsafe {
            factory.getClassInfoUnicode(index, info)
        })
    }

    unsafe fn setHostContext(&self, _context: *mut FUnknown) -> tresult {
        // plugframe's factory keeps no host context.
        kResultOk
    }
}

/// The bit of `OFFERED` that says it was noted, as a component without an optional interface would leave it 0.
const OFFERS_NOTED: u32 = 1 << 31;

/// The component's interfaces as hosts find them: the first instance's, so that the shell is the class the plugin is.
struct Interfaces(PhantomData<()>);

// SAFETY: the header is `All`'s, and `query` gives `All`'s offsets within it, or none.
unsafe impl InterfaceList for Interfaces {
    type Header = <All as InterfaceList>::Header;

    fn query(iid: &Guid) -> Option<isize> {
        let offered = OFFERED.load(Ordering::Acquire);
        if let Some(bit) = OPTIONAL.iter().position(|optional| optional == iid)
            && offered & (1 << bit) == 0
        {
            return None;
        }
        All::query(iid)
    }
}

// SAFETY: the header is `All`'s for the same class and wrapper, which `query` gives the offsets of.
unsafe impl<C, W> MakeHeader<C, W> for Interfaces
where
    C: Class,
    W: Wrapper<C>,
    All: MakeHeader<C, W>,
{
    const HEADER: Self::Header = <All as MakeHeader<C, W>>::HEADER;
}

// SAFETY: plugframe's component, which VST3 has its host call from the threads it calls a component from; the shell
// calls it as the host does.
unsafe impl Send for Instance {}
// SAFETY: as above.
unsafe impl Sync for Instance {}

impl Instance {
    /// An instance of `image`'s class `class`, not initialized.
    ///
    /// # Safety
    ///
    /// None beyond the factory's own.
    unsafe fn create(image: &'static Image, class: &TUID) -> Option<Self> {
        let mut object: *mut c_void = ptr::null_mut();
        // SAFETY: the library's factory, with a class id and an interface id of 16 bytes each.
        let result = unsafe {
            image.factory.createInstance(
                class.as_ptr(),
                IComponent::IID.as_ptr().cast(),
                &mut object,
            )
        };
        if result != kResultOk {
            log::warn!("hot reload: {}", SwapError::NoInstance);
            return None;
        }
        // SAFETY: the reference the factory took for us.
        let component = unsafe { ComPtr::from_raw(object.cast::<IComponent>()) }?;
        Some(Self::of(image, component))
    }

    fn component(&self) -> &ComPtr<IComponent> {
        self.component
            .as_ref()
            .expect("an instance has its component")
    }

    fn latency(&self) -> Option<u32> {
        // SAFETY: the instance's own function.
        self.processor
            .as_ref()
            .map(|processor| unsafe { processor.getLatencySamples() })
    }

    /// On the main thread, with no call under way: ends the instance, as the host left it.
    fn end(self, told: &Told) {
        // SAFETY: the instance's own functions, in the order VST3 has.
        unsafe {
            if told.processing
                && let Some(processor) = self.processor.as_ref()
            {
                processor.setProcessing(0);
            }
            if told.active {
                self.component().setActive(0);
            }
            if let Some(controller) = self.controller.as_ref() {
                controller.setComponentHandler(ptr::null_mut());
            }
            self.component().terminate();
        }
    }
}

/// What the host told the instance, which a swap tells the new one.
#[derive(Default, Clone)]
struct Told {
    context: Option<ComPtr<FUnknown>>,
    io_mode: Option<IoMode>,
    buses: Vec<(MediaType, BusDirection, int32, TBool)>,
    /// The arrangements of the audio input and output buses, as the instance had them once the host last set them.
    arrangements: Option<(Vec<SpeakerArrangement>, Vec<SpeakerArrangement>)>,
    setup: Option<ProcessSetup>,
    active: bool,
    processing: bool,
    handler: Option<ComPtr<IComponentHandler>>,
    /// The host's track, as `IInfoListener` was last given it.
    channel: Option<ComPtr<IAttributeList>>,
}

// SAFETY: the host's objects, which VST3 has it call from the threads it calls the plugin from.
unsafe impl Send for Told {}

/// A COM object's pointer, without a reference of its own.
#[derive(Clone, Copy)]
struct ObjectPointer(*mut c_void);

// SAFETY: a pointer the shell takes a reference from only while the object lives.
unsafe impl Send for ObjectPointer {}
// SAFETY: as above.
unsafe impl Sync for ObjectPointer {}

/// The component the host holds.
struct Proxy {
    class: TUID,
    instance: Slot<Instance>,
    told: Mutex<Told>,
    /// The views the host holds, each the shell's.
    views: Mutex<Vec<ViewPointer>>,
    registered: AtomicBool,
    /// Instances swapped out, which the main thread ends once no call holds them.
    retiring: Mutex<Vec<(Retired<Instance>, Told)>>,
    /// The handler the instances are given in place of the host's.
    handler: OnceLock<ComWrapper<Handler>>,
    /// The component's own `FUnknown`, without a reference of its own.
    this: OnceLock<ObjectPointer>,
}

// SAFETY: the instance is plugframe's component, which VST3 has called from the host's threads.
unsafe impl Send for Proxy {}
// SAFETY: as above.
unsafe impl Sync for Proxy {}

impl Class for Proxy {
    type Interfaces = Interfaces;
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ViewPointer(*const ViewProxy);

// SAFETY: a view the host holds, which only the main thread touches.
unsafe impl Send for ViewPointer {}

impl Proxy {
    /// The instance now, held for a call.
    pub(crate) fn hold(&self) -> Held<'_, Instance> {
        self.instance.hold()
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        lock(&self.told)
    }

    /// The handler the instances are given: the shell's, over the host's.
    fn handler(&self) -> &ComWrapper<Handler> {
        self.handler.get_or_init(|| {
            ComWrapper::new(Handler {
                proxy: ptr::from_ref(self),
                host: Mutex::new(None),
                gestures: Mutex::new(Vec::new()),
            })
        })
    }

    /// On the main thread: ends the swapped-out instances no call holds.
    fn end_retired(&self) {
        let mut retiring = lock(&self.retiring);
        let mut kept = Vec::new();
        for (retired, told) in retiring.drain(..) {
            match retired.take() {
                Ok(instance) => instance.end(&told),
                Err(retired) => kept.push((retired, told)),
            }
        }
        *retiring = kept;
    }

    unsafe fn special_setChannelContextInfos(&self, list: *mut IAttributeList) -> tresult {
        let instance = self.hold();
        let Some(listener) = instance.info_listener.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own function, with the host's list.
        let result = unsafe { listener.setChannelContextInfos(list) };
        // SAFETY: the host passes a valid list or null; the proxy keeps a reference of its own.
        self.told().channel = unsafe { ComRef::from_raw(list) }.map(|list| list.to_com_ptr());
        result
    }

    unsafe fn special_setIoMode(&self, mode: IoMode) -> tresult {
        // SAFETY: the instance's own function.
        let result = unsafe { self.hold().component().setIoMode(mode) };
        if result == kResultOk {
            self.told().io_mode = Some(mode);
        }
        result
    }

    unsafe fn special_activateBus(
        &self,
        r#type: MediaType,
        dir: BusDirection,
        index: int32,
        state: TBool,
    ) -> tresult {
        // SAFETY: as above.
        let result = unsafe {
            self.hold()
                .component()
                .activateBus(r#type, dir, index, state)
        };
        if result == kResultOk {
            let mut told = self.told();
            told.buses
                .retain(|&(t, d, i, _)| (t, d, i) != (r#type, dir, index));
            told.buses.push((r#type, dir, index, state));
        }
        result
    }

    unsafe fn special_setActive(&self, state: TBool) -> tresult {
        // Under what it is told, so that a swap finds the instance and what it was told together; plugframe's
        // component calls nothing of the host back here.
        let mut told = self.told();
        // SAFETY: as above.
        let result = unsafe { self.hold().component().setActive(state) };
        if result == kResultOk {
            told.active = state != 0;
        }
        result
    }

    unsafe fn special_setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        numIns: int32,
        outputs: *mut SpeakerArrangement,
        numOuts: int32,
    ) -> tresult {
        let instance = self.hold();
        let Some(processor) = instance.processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own function, with the host's arrangements.
        let result = unsafe { processor.setBusArrangements(inputs, numIns, outputs, numOuts) };
        // What the buses are now rather than what the host gave: the instance takes those it can of the arrangements it
        // answers `kResultFalse` for, and arranges by itself a bus the host gave none for.
        let taken = |direction: BusDirection| {
            let audio = MediaTypes_::kAudio as MediaType;
            // SAFETY: the instance's own functions, the arrangement living for the call.
            unsafe {
                (0..instance.component().getBusCount(audio, direction))
                    .map(|index| {
                        let mut arrangement = 0;
                        processor.getBusArrangement(direction, index, &mut arrangement);
                        arrangement
                    })
                    .collect()
            }
        };
        self.told().arrangements = Some((
            taken(BusDirections_::kInput as BusDirection),
            taken(BusDirections_::kOutput as BusDirection),
        ));
        result
    }

    unsafe fn special_setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let instance = self.hold();
        let Some(processor) = instance.processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own function, with the host's setup.
        let result = unsafe { processor.setupProcessing(setup) };
        if result == kResultOk {
            // SAFETY: as above, checked for null.
            self.told().setup = unsafe { setup.as_ref() }.copied();
        }
        result
    }

    unsafe fn special_setProcessing(&self, state: TBool) -> tresult {
        // As `setActive`, under what it is told; a swap holds it only to put the new instance in place.
        let mut told = self.told();
        let instance = self.hold();
        let Some(processor) = instance.processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the instance's own function.
        let result = unsafe { processor.setProcessing(state) };
        told.processing = state != 0 && result == kResultOk;
        result
    }

    unsafe fn special_setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let instance = self.hold();
        let Some(controller) = instance.controller.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the host passes a valid handler or null; the shell keeps a reference of its own.
        let host = unsafe { ComRef::from_raw(handler) }.map(|handler| handler.to_com_ptr());
        let before = self.handler().host();
        if before.is_some()
            && before.as_ref().map(ComPtr::as_ptr) != host.as_ref().map(ComPtr::as_ptr)
        {
            // The instance ends the progresses the host before shows while the shell's handler still reaches it.
            // SAFETY: the instance's own function.
            unsafe { controller.setComponentHandler(ptr::null_mut()) };
        }
        *lock(&self.handler().host) = host.clone();
        self.told().handler = host.clone();
        let shell = host
            .and_then(|_| self.handler().to_com_ptr::<IComponentHandler>())
            .map_or(ptr::null_mut(), |shell| shell.as_ptr());
        // SAFETY: the instance's own function, with the shell's handler over the host's, which the proxy keeps.
        unsafe { controller.setComponentHandler(shell) }
    }

    unsafe fn special_createView(&self, name: FIDString) -> *mut IPlugView {
        let instance = self.hold();
        let Some(controller) = instance.controller.as_ref() else {
            return ptr::null_mut();
        };
        // SAFETY: the instance's own function, with the host's name.
        let Some(inner) = (unsafe { ComPtr::from_raw(controller.createView(name)) }) else {
            return ptr::null_mut();
        };
        let Some(&ObjectPointer(this)) = self.this.get() else {
            return ptr::null_mut();
        };
        // SAFETY: the component's own pointer, alive as the host calls it; the view takes a reference to keep it.
        let Some(component) =
            (unsafe { ComRef::from_raw(this.cast::<FUnknown>()) }).map(|this| this.to_com_ptr())
        else {
            return ptr::null_mut();
        };
        let view = ComWrapper::new(ViewProxy {
            component,
            proxy: ptr::from_ref(self),
            inner: RefCell::new(Some(inner)),
            told: RefCell::new(ViewTold::default()),
            frame: RefCell::new(None),
            this: OnceLock::new(),
        });
        let Some(host_view) = view.to_com_ptr::<IPlugView>() else {
            return ptr::null_mut();
        };
        let _ = view.this.set(ObjectPointer(host_view.as_ptr().cast()));
        lock(&self.views).push(ViewPointer(ptr::from_ref(&*view)));
        host_view.into_raw()
    }
}

impl IPluginBaseTrait for Proxy {
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        // SAFETY: the instance's own function, with the host's context.
        let result = unsafe { self.hold().component().initialize(context) };
        if result == kResultOk {
            // SAFETY: the host passes a valid context or null; the proxy keeps a reference of its own.
            self.told().context =
                unsafe { ComRef::from_raw(context) }.map(|context| context.to_com_ptr());
            if !self.registered.swap(true, Ordering::AcqRel) {
                lock(&PROXIES).push(ProxyPointer(ptr::from_ref(self)));
            }
            let mut timer = lock(&TIMER);
            if timer.is_none() {
                *timer = MainTimer::start(HOT_RELOAD_PERIOD, Box::new(tick)).map(Timer);
            }
        }
        result
    }

    unsafe fn terminate(&self) -> tresult {
        lock(&PROXIES).retain(|&kept| kept != ProxyPointer(ptr::from_ref(self)));
        self.registered.store(false, Ordering::Release);
        self.end_retired();
        // SAFETY: the instance's own function.
        let result = unsafe { self.hold().component().terminate() };
        let mut told = self.told();
        told.context = None;
        told.handler = None;
        told.channel = None;
        *lock(&self.handler().host) = None;
        result
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        lock(&PROXIES).retain(|&kept| kept != ProxyPointer(ptr::from_ref(self)));
        self.end_retired();
    }
}

/// The handler the instances report edits through: the host's, seeing the gestures they begin and end, so that a swap
/// can end those its old editor left open.
struct Handler {
    /// The component, whose instances alone hold the handler and which they do not outlive.
    proxy: *const Proxy,
    host: Mutex<Option<ComPtr<IComponentHandler>>>,
    /// The parameters in a gesture the host was told of.
    gestures: Mutex<Vec<ParamID>>,
}

impl Class for Handler {
    type Interfaces = (
        IComponentHandler,
        IComponentHandler2,
        IComponentHandler3,
        IComponentHandlerBusActivation,
        IProgress,
        ITransportControl,
    );
}

impl Handler {
    fn host(&self) -> Option<ComPtr<IComponentHandler>> {
        lock(&self.host).clone()
    }

    /// Tells the host the gestures under way ended, as a swap closed the editor they were in.
    fn end_gestures(&self) {
        let open = std::mem::take(&mut *lock(&self.gestures));
        if let Some(host) = self.host() {
            for id in open {
                // SAFETY: the host's handler, on the main thread.
                unsafe { host.endEdit(id) };
            }
        }
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        let Some(host) = self.host() else {
            return kResultFalse;
        };
        // SAFETY: the host's handler, with the instance's argument, on the main thread.
        let result = unsafe { host.beginEdit(id) };
        let mut open = lock(&self.gestures);
        if !open.contains(&id) {
            open.push(id);
        }
        result
    }

    unsafe fn performEdit(&self, id: ParamID, valueNormalized: ParamValue) -> tresult {
        // SAFETY: as above.
        self.host().map_or(kResultFalse, |host| unsafe {
            host.performEdit(id, valueNormalized)
        })
    }

    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        lock(&self.gestures).retain(|&open| open != id);
        // SAFETY: as above.
        self.host()
            .map_or(kResultFalse, |host| unsafe { host.endEdit(id) })
    }

    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        // SAFETY: as above.
        self.host()
            .map_or(kResultFalse, |host| unsafe { host.restartComponent(flags) })
    }
}

impl IComponentHandler2Trait for Handler {
    unsafe fn setDirty(&self, state: TBool) -> tresult {
        // SAFETY: the host's handler, with the instance's arguments, on the main thread.
        self.host()
            .and_then(|host| host.cast::<IComponentHandler2>())
            .map_or(kNotImplemented, |host| unsafe { host.setDirty(state) })
    }

    unsafe fn requestOpenEditor(&self, name: FIDString) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<IComponentHandler2>())
            .map_or(kNotImplemented, |host| unsafe {
                host.requestOpenEditor(name)
            })
    }

    unsafe fn startGroupEdit(&self) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<IComponentHandler2>())
            .map_or(kNotImplemented, |host| unsafe { host.startGroupEdit() })
    }

    unsafe fn finishGroupEdit(&self) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<IComponentHandler2>())
            .map_or(kNotImplemented, |host| unsafe { host.finishGroupEdit() })
    }
}

impl IComponentHandler3Trait for Handler {
    /// The host's menu, over the view it holds in place of the library's, which the instance gives.
    unsafe fn createContextMenu(
        &self,
        plugView: *mut IPlugView,
        paramID: *const ParamID,
    ) -> *mut IContextMenu {
        let Some(host) = self
            .host()
            .and_then(|host| host.cast::<IComponentHandler3>())
        else {
            return ptr::null_mut();
        };
        // SAFETY: an instance calls its handler while the component lives.
        let views = lock(unsafe { &(*self.proxy).views }).clone();
        let view = views.iter().find_map(|&ViewPointer(view)| {
            // SAFETY: a view the host holds, on the main thread, where it lets views go.
            let view = unsafe { &*view };
            view.inner()
                .is_some_and(|inner| inner.as_ptr() == plugView)
                .then(|| view.host_view())
        });
        // SAFETY: the host's handler, with its own view and the instance's argument, on the main thread.
        view.map_or(ptr::null_mut(), |view| unsafe {
            host.createContextMenu(view, paramID)
        })
    }
}

impl IComponentHandlerBusActivationTrait for Handler {
    unsafe fn requestBusActivation(
        &self,
        r#type: MediaType,
        dir: BusDirection,
        index: int32,
        state: TBool,
    ) -> tresult {
        // SAFETY: the host's handler, with the instance's arguments, on the main thread.
        self.host()
            .and_then(|host| host.cast::<IComponentHandlerBusActivation>())
            .map_or(kNotImplemented, |host| unsafe {
                host.requestBusActivation(r#type, dir, index, state)
            })
    }
}

impl IProgressTrait for Handler {
    unsafe fn start(
        &self,
        r#type: IProgress_::ProgressType,
        optionalDescription: *const tchar,
        outID: *mut IProgress_::ID,
    ) -> tresult {
        // SAFETY: the host's handler, with the instance's arguments, on the main thread.
        self.host()
            .and_then(|host| host.cast::<IProgress>())
            .map_or(kNotImplemented, |host| unsafe {
                host.start(r#type, optionalDescription, outID)
            })
    }

    unsafe fn update(&self, id: IProgress_::ID, normValue: ParamValue) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<IProgress>())
            .map_or(kNotImplemented, |host| unsafe {
                host.update(id, normValue)
            })
    }

    unsafe fn finish(&self, id: IProgress_::ID) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<IProgress>())
            .map_or(kNotImplemented, |host| unsafe { host.finish(id) })
    }
}

impl ITransportControlTrait for Handler {
    unsafe fn requestAction(&self, action: int32, position: *mut c_void) -> tresult {
        // SAFETY: the host's handler, with the instance's arguments, on the main thread.
        self.host()
            .and_then(|host| host.cast::<ITransportControl>())
            .map_or(kNotImplemented, |host| unsafe {
                host.requestAction(action, position)
            })
    }

    unsafe fn isActionSupported(&self, action: int32) -> tresult {
        // SAFETY: as above.
        self.host()
            .and_then(|host| host.cast::<ITransportControl>())
            .map_or(kNotImplemented, |host| unsafe {
                host.isActionSupported(action)
            })
    }
}

/// What the host told a view, which a swap tells the new one.
#[derive(Default)]
struct ViewTold {
    attached: Option<(*mut c_void, Vec<u8>)>,
    size: Option<ViewRect>,
    #[cfg(windows)]
    scale: Option<f32>,
}

/// A view the host holds: the instance's, which a swap replaces.
struct ViewProxy {
    /// The component, kept while the host holds the view.
    #[expect(dead_code, reason = "held for its reference")]
    component: ComPtr<FUnknown>,
    proxy: *const Proxy,
    inner: RefCell<Option<ComPtr<IPlugView>>>,
    told: RefCell<ViewTold>,
    /// The host's frame, which the library's view resizes through the shell's.
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    /// The view's own `IPlugView`, as the host has it, without a reference of its own.
    this: OnceLock<ObjectPointer>,
}

impl Class for ViewProxy {
    #[cfg(not(windows))]
    type Interfaces = (IPlugView, IParameterFinder);
    #[cfg(windows)]
    type Interfaces = (IPlugView, IParameterFinder, IPlugViewContentScaleSupport);
}

impl Drop for ViewProxy {
    fn drop(&mut self) {
        // SAFETY: the component, which the view keeps.
        let proxy = unsafe { &*self.proxy };
        lock(&proxy.views).retain(|&kept| kept != ViewPointer(ptr::from_ref(self)));
        if let Some(inner) = self.inner.get_mut().take() {
            // SAFETY: the library's view's own function: it resizes through the shell's frame no more.
            unsafe { inner.setFrame(ptr::null_mut()) };
        }
    }
}

impl ViewProxy {
    fn inner(&self) -> Option<ComPtr<IPlugView>> {
        self.inner.borrow().clone()
    }

    /// The host's pointer to this view.
    fn host_view(&self) -> *mut IPlugView {
        self.this
            .get()
            .map_or(ptr::null_mut(), |&ObjectPointer(this)| this.cast())
    }

    /// The shell's frame for the library's view, which gives the host this view where it is resized.
    fn frame_for_inner(&self) -> Option<ComPtr<IPlugFrame>> {
        let host = self.frame.borrow().clone()?;
        ComWrapper::new(FrameProxy {
            host,
            view: ObjectPointer(self.host_view().cast()),
        })
        .to_com_ptr::<IPlugFrame>()
    }

    unsafe fn special_setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        // SAFETY: the host passes a valid frame or null; the view keeps a reference of its own.
        *self.frame.borrow_mut() =
            unsafe { ComRef::from_raw(frame) }.map(|frame| frame.to_com_ptr());
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        let shell = self.frame_for_inner();
        // SAFETY: the library's view's own function, with the shell's frame.
        unsafe { inner.setFrame(shell.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr)) }
    }

    unsafe fn special_attached(&self, parent: *mut c_void, r#type: FIDString) -> tresult {
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        // SAFETY: the library's view's own function, with the host's parent.
        let result = unsafe { inner.attached(parent, r#type) };
        if result == kResultOk && !r#type.is_null() {
            // SAFETY: the host passes a nul-terminated platform type.
            let kind = unsafe { CStr::from_ptr(r#type) }
                .to_bytes_with_nul()
                .to_vec();
            self.told.borrow_mut().attached = Some((parent, kind));
        }
        result
    }

    unsafe fn special_removed(&self) -> tresult {
        self.told.borrow_mut().attached = None;
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        // SAFETY: the library's view's own function.
        unsafe { inner.removed() }
    }

    unsafe fn special_onSize(&self, newSize: *mut ViewRect) -> tresult {
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        // SAFETY: the library's view's own function, with the host's size.
        let result = unsafe { inner.onSize(newSize) };
        // SAFETY: as above, checked for null.
        if let Some(size) = unsafe { newSize.as_ref() } {
            self.told.borrow_mut().size = Some(*size);
        }
        result
    }

    /// Replaces the library's view with one of `controller`, as the host had the old one, on the main thread.
    ///
    /// # Safety
    ///
    /// On the main thread.
    unsafe fn rebind(&self, controller: &ComPtr<IEditController>) {
        let open = self.told.borrow().attached.is_some();
        // Taken out in a statement of its own: the host may call the view back as the old one closes.
        let old = self.inner.borrow_mut().take();
        if let Some(old) = old {
            // SAFETY: the old library's view's own functions: it closes before the new one opens.
            unsafe {
                if open {
                    old.removed();
                }
                old.setFrame(ptr::null_mut());
            }
        }
        // SAFETY: the instance's own function.
        let Some(new) = (unsafe { ComPtr::from_raw(controller.createView(ViewType::kEditor)) })
        else {
            log::warn!("hot reload: the new instance gave no view");
            return;
        };
        let shell = self.frame_for_inner();
        // The new view is the one the host's calls reach before any of them can come, as the frame's resize does.
        *self.inner.borrow_mut() = Some(new.clone());
        // SAFETY: the new view's own functions, told what the host told the old one, on the main thread.
        unsafe {
            new.setFrame(shell.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr));
            #[cfg(windows)]
            {
                // Read in a statement of its own: the host may give the view a size as the scale changes.
                let scale = self.told.borrow().scale;
                if let (Some(scale), Some(support)) =
                    (scale, new.cast::<IPlugViewContentScaleSupport>())
                {
                    support.setContentScaleFactor(scale);
                }
            }
            // As the host has it by now.
            let attached = self.told.borrow().attached.clone();
            if let Some((parent, kind)) = &attached {
                new.attached(*parent, kind.as_ptr().cast());
            }
            let mut size = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            let told = self.told.borrow().size;
            // A size the host gave a resizable view stays, as far as the new view's constraints let it; another view
            // takes its own.
            if let Some(told) = told
                && new.canResize() == kResultTrue
            {
                size = told;
                new.checkSizeConstraint(&mut size);
                if (size.right - size.left, size.bottom - size.top)
                    == (told.right - told.left, told.bottom - told.top)
                {
                    new.onSize(&mut size);
                    return;
                }
            } else if new.getSize(&mut size) != kResultOk {
                return;
            }
            let same = told.is_some_and(|t| {
                (t.right - t.left, t.bottom - t.top)
                    == (size.right - size.left, size.bottom - size.top)
            });
            if same {
                return;
            }
            let frame = self.frame.borrow().clone();
            match frame {
                // The host calls `onSize` back, which reaches the new view.
                Some(frame) => {
                    frame.resizeView(self.host_view(), &mut size);
                }
                None => {
                    new.onSize(&mut size);
                }
            }
        }
    }
}

impl IParameterFinderTrait for ViewProxy {
    unsafe fn findParameter(&self, xPos: int32, yPos: int32, resultTag: *mut ParamID) -> tresult {
        // SAFETY: the library's view's own function, with the host's arguments.
        self.inner()
            .and_then(|inner| inner.cast::<IParameterFinder>())
            .map_or(kResultFalse, |finder| unsafe {
                finder.findParameter(xPos, yPos, resultTag)
            })
    }
}

#[cfg(windows)]
impl IPlugViewContentScaleSupportTrait for ViewProxy {
    unsafe fn setContentScaleFactor(
        &self,
        factor: IPlugViewContentScaleSupport_::ScaleFactor,
    ) -> tresult {
        self.told.borrow_mut().scale = Some(factor);
        let Some(support) = self
            .inner()
            .and_then(|inner| inner.cast::<IPlugViewContentScaleSupport>())
        else {
            return kResultFalse;
        };
        // SAFETY: the library's view's own function, with the host's factor.
        unsafe { support.setContentScaleFactor(factor) }
    }
}

/// The frame the library's view resizes through: it gives the host the view the host knows.
struct FrameProxy {
    host: ComPtr<IPlugFrame>,
    view: ObjectPointer,
}

impl Class for FrameProxy {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for FrameProxy {
    unsafe fn resizeView(&self, _view: *mut IPlugView, newSize: *mut ViewRect) -> tresult {
        // SAFETY: the host's frame, with the view it holds, which cuts this frame off before it goes.
        unsafe { self.host.resizeView(self.view.0.cast(), newSize) }
    }
}

/// A stream over memory, which carries the old instance's state to the new one.
struct Memory {
    bytes: RefCell<Vec<u8>>,
    at: std::cell::Cell<usize>,
}

impl Class for Memory {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Memory {
    unsafe fn read(
        &self,
        buffer: *mut c_void,
        numBytes: int32,
        numBytesRead: *mut int32,
    ) -> tresult {
        let bytes = self.bytes.borrow();
        let at = self.at.get();
        let rest = bytes.get(at..).unwrap_or_default();
        let n = rest.len().min(usize::try_from(numBytes).unwrap_or(0));
        // SAFETY: the plugin passes `numBytes` writable bytes.
        unsafe { ptr::copy_nonoverlapping(rest.as_ptr(), buffer.cast::<u8>(), n) };
        self.at.set(at + n);
        // SAFETY: the plugin passes a writable count or null.
        if let Some(read) = unsafe { numBytesRead.as_mut() } {
            *read = int32::try_from(n).unwrap_or(int32::MAX);
        }
        kResultOk
    }

    unsafe fn write(
        &self,
        buffer: *mut c_void,
        numBytes: int32,
        numBytesWritten: *mut int32,
    ) -> tresult {
        let n = usize::try_from(numBytes).unwrap_or(0);
        if buffer.is_null() && n > 0 {
            return kInvalidArgument;
        }
        let slice = if n == 0 {
            &[][..]
        } else {
            // SAFETY: the plugin passes `numBytes` readable bytes.
            unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), n) }
        };
        let mut bytes = self.bytes.borrow_mut();
        let at = self.at.get();
        bytes.truncate(at);
        bytes.extend_from_slice(slice);
        self.at.set(at + n);
        // SAFETY: the plugin passes a writable count or null.
        if let Some(written) = unsafe { numBytesWritten.as_mut() } {
            *written = numBytes;
        }
        kResultOk
    }

    unsafe fn seek(&self, pos: int64, mode: int32, result: *mut int64) -> tresult {
        let len = int64::try_from(self.bytes.borrow().len()).unwrap_or(int64::MAX);
        let base = match mode {
            0 => 0,
            1 => int64::try_from(self.at.get()).unwrap_or(int64::MAX),
            _ => len,
        };
        let to = base.saturating_add(pos).clamp(0, len);
        self.at.set(usize::try_from(to).unwrap_or(0));
        // SAFETY: the plugin passes a writable position or null.
        if let Some(result) = unsafe { result.as_mut() } {
            *result = to;
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        // SAFETY: the plugin passes a writable position or null.
        if let Some(pos) = unsafe { pos.as_mut() } {
            *pos = int64::try_from(self.at.get()).unwrap_or(int64::MAX);
        }
        kResultOk
    }
}

// Reloading.

/// On the main thread, every period: looks at the library. The timer skips a tick within a tick, as an editor that runs
/// the event loop while it opens lets one come.
fn tick() {
    {
        let mut last = lock(&LAST_LOOK);
        if last.is_some_and(|last| last.elapsed() < HOT_RELOAD_PERIOD) {
            return;
        }
        *last = Some(Instant::now());
    }
    look(new_build);
}

/// The library's new build, loaded, where it changed.
fn new_build() -> Option<&'static Image> {
    let mut loaded = lock(&LOADED);
    let loaded = loaded.as_mut()?;
    if !loaded.library.changed(SystemTime::now()) {
        return None;
    }
    load(loaded)
}

/// On the main thread: ends the instances swapped out that are done, and swaps every instance for one of the image
/// `build` gives, if any.
fn look(build: impl FnOnce() -> Option<&'static Image>) {
    let proxies = lock(&PROXIES).clone();
    for &ProxyPointer(proxy) in &proxies {
        // SAFETY: a component the host has not terminated, on the main thread, where it terminates them.
        unsafe { (*proxy).end_retired() };
    }
    let Some(image) = build() else {
        return;
    };
    let began = Instant::now();
    let mut swapped = 0;
    let mut kept = Vec::new();
    // Looked for anew after each swap, within which the host may terminate components and make others, of the old
    // library. Kept through its own swap, within which the host may let it go.
    let next = |kept: &[ProxyPointer]| {
        lock(&PROXIES).iter().copied().find_map(|pointer| {
            // SAFETY: as above.
            let proxy = unsafe { &*pointer.0 };
            if ptr::eq(proxy.hold().image, image) || kept.contains(&pointer) {
                return None;
            }
            let &ObjectPointer(this) = proxy.this.get()?;
            // SAFETY: the component's own pointer, alive as it is listed.
            let component = unsafe { ComRef::from_raw(this.cast::<FUnknown>()) }?.to_com_ptr();
            Some((pointer, component))
        })
    };
    while let Some((pointer, _component)) = next(&kept) {
        // SAFETY: the component, kept.
        let proxy = unsafe { &*pointer.0 };
        // SAFETY: as above.
        match unsafe { swap(proxy, image) } {
            Ok(()) => swapped += 1,
            Err(why) => {
                log::warn!("hot reload: an instance keeps the library it has: {why}");
                // The library the instance runs, whose editor shows it: instances may run different generations, as
                // one that did not take the old one's set-up kept an older one.
                proxy
                    .hold()
                    .image
                    .tell(image.generation, Some(&why.to_string()));
                kept.push(pointer);
            }
        }
    }
    // New instances come from the new library, unless an instance kept the old one: the host's parameters are the old
    // one's.
    if kept.is_empty() {
        CURRENT.store(ptr::from_ref(image).cast_mut(), Ordering::Release);
    }
    log::info!(
        "hot reload: generation {}: {swapped} instances swapped, {} kept, in {} ms",
        image.generation,
        kept.len(),
        began.elapsed().as_millis()
    );
}

/// What of `old` and `new` the host keeps, compared: the restart flags to tell it, or why it cannot take them.
///
/// # Safety
///
/// On the main thread, both instances initialized, `new` told the buses and arrangements `old` was, which its buses'
/// channels follow.
unsafe fn compare(old: &Instance, new: &Instance) -> Result<int32, SwapError> {
    if old.offered() != new.offered() {
        return Err(SwapError::Interfaces);
    }
    let mut flags = 0;
    let (Some(a), Some(b)) = (old.controller.as_ref(), new.controller.as_ref()) else {
        return Err(SwapError::NoController);
    };
    // SAFETY: each instance's own functions, as the caller says.
    unsafe {
        let n = a.getParameterCount();
        if n != b.getParameterCount() {
            return Err(SwapError::ParameterCount);
        }
        for index in 0..n {
            // SAFETY: zeroed, a parameter's info is all numbers and arrays of them.
            let mut p: ParameterInfo = std::mem::zeroed();
            let mut q: ParameterInfo = std::mem::zeroed();
            if a.getParameterInfo(index, &mut p) != b.getParameterInfo(index, &mut q)
                || p.id != q.id
                || p.flags != q.flags
                || p.stepCount != q.stepCount
                || p.defaultNormalizedValue != q.defaultNormalizedValue
                || p.unitId != q.unitId
            {
                return Err(SwapError::Parameter);
            }
            if p.title != q.title || p.shortTitle != q.shortTitle || p.units != q.units {
                flags |= RestartFlags_::kParamTitlesChanged;
            }
        }
        for kind in [MediaTypes_::kAudio, MediaTypes_::kEvent] {
            for direction in [BusDirections_::kInput, BusDirections_::kOutput] {
                let (kind, direction) = (kind as MediaType, direction as BusDirection);
                let count = old.component().getBusCount(kind, direction);
                if count != new.component().getBusCount(kind, direction) {
                    return Err(SwapError::BusCount);
                }
                for index in 0..count {
                    let mut p: BusInfo = std::mem::zeroed();
                    let mut q: BusInfo = std::mem::zeroed();
                    if old.component().getBusInfo(kind, direction, index, &mut p)
                        != new.component().getBusInfo(kind, direction, index, &mut q)
                        || p.channelCount != q.channelCount
                        || p.busType != q.busType
                        || p.flags != q.flags
                    {
                        return Err(SwapError::Bus);
                    }
                    if p.name != q.name {
                        flags |= RestartFlags_::kIoTitlesChanged;
                    }
                }
            }
        }
    }
    // SAFETY: as above.
    if !unsafe { same_note_expressions(old, new) } {
        flags |= RestartFlags_::kNoteExpressionChanged;
    }
    Ok(flags as int32)
}

/// Whether `old` and `new` list the same note expressions, on the first channel of the event input bus, as each
/// channel's are the same.
///
/// # Safety
///
/// As `compare`'s.
unsafe fn same_note_expressions(old: &Instance, new: &Instance) -> bool {
    let (Some(a), Some(b)) = (&old.note_expression, &new.note_expression) else {
        return old.note_expression.is_none() && new.note_expression.is_none();
    };
    // SAFETY: each instance's own functions, as the caller says.
    unsafe {
        let count = a.getNoteExpressionCount(0, 0);
        count == b.getNoteExpressionCount(0, 0)
            && (0..count).all(|index| {
                // SAFETY: zeroed, a note expression's info is all numbers and arrays of them.
                let mut p: NoteExpressionTypeInfo = std::mem::zeroed();
                let mut q: NoteExpressionTypeInfo = std::mem::zeroed();
                a.getNoteExpressionInfo(0, 0, index, &mut p)
                    == b.getNoteExpressionInfo(0, 0, index, &mut q)
                    && p.typeId == q.typeId
                    && p.title == q.title
                    && p.shortTitle == q.shortTitle
                    && p.units == q.units
                    && p.valueDesc.defaultValue == q.valueDesc.defaultValue
                    && p.associatedParameterId == q.associatedParameterId
                    && p.flags == q.flags
            })
    }
}

/// Swaps `proxy`'s instance for one of `image`; why not, leaving it as it is, where the new one cannot take its place.
///
/// # Safety
///
/// On the main thread, `proxy` initialized and not terminated, but by the host within the swap; the component is kept.
unsafe fn swap(proxy: &Proxy, image: &'static Image) -> Result<(), SwapError> {
    // SAFETY: the library's factory, with the component's class.
    let new = unsafe { Instance::create(image, &proxy.class) }.ok_or(SwapError::NoInstance)?;
    let told = proxy.told().clone();
    let context = told
        .context
        .as_ref()
        .map_or(ptr::null_mut(), ComPtr::as_ptr);
    let old = proxy.hold();
    // SAFETY: the new instance's own functions, told what the host told the old one, in the order VST3 has.
    let flags = unsafe {
        if new.component().initialize(context) != kResultOk {
            return Err(SwapError::NotInitialized);
        }
        if let (Some(controller), Some(_)) = (new.controller.as_ref(), told.handler.as_ref())
            && let Some(handler) = proxy.handler().to_com_ptr::<IComponentHandler>()
        {
            controller.setComponentHandler(handler.as_ptr());
        }
        if let (Some(listener), Some(list)) = (new.info_listener.as_ref(), told.channel.as_ref()) {
            listener.setChannelContextInfos(list.as_ptr());
        }
        if let Some(mode) = told.io_mode {
            new.component().setIoMode(mode);
        }
        if let (Some(processor), Some((mut inputs, mut outputs))) =
            (new.processor.as_ref(), told.arrangements.clone())
        {
            let mut arrange = || {
                processor.setBusArrangements(
                    inputs.as_mut_ptr(),
                    int32::try_from(inputs.len()).unwrap_or(0),
                    outputs.as_mut_ptr(),
                    int32::try_from(outputs.len()).unwrap_or(0),
                )
            };
            // A key that is not the surround main's is one the host gave again after the instance had brought it to the
            // main's, as the new one does first.
            if arrange() != kResultOk {
                arrange();
            }
        }
        for &(kind, direction, index, state) in &told.buses {
            new.component().activateBus(kind, direction, index, state);
        }
        let mut flags = match compare(&old, &new) {
            Ok(flags) => flags,
            Err(why) => {
                new.end(&Told::default());
                return Err(why);
            }
        };
        // The old instance's state, into the new one.
        let memory = ComWrapper::new(Memory {
            bytes: RefCell::default(),
            at: std::cell::Cell::default(),
        });
        let carried = memory.to_com_ptr::<IBStream>().filter(|stream| {
            let saved = old.component().getState(stream.as_ptr()) == kResultOk;
            memory.at.set(0);
            saved && new.component().setState(stream.as_ptr()) == kResultOk
        });
        let Some(stream) = carried else {
            new.end(&Told::default());
            return Err(SwapError::State);
        };
        memory.at.set(0);
        if let Some(controller) = new.controller.as_ref() {
            controller.setComponentState(stream.as_ptr());
        }
        if let (Some(processor), Some(mut setup)) = (new.processor.as_ref(), told.setup) {
            processor.setupProcessing(&mut setup);
        }
        if told.active && new.component().setActive(1) != kResultOk {
            new.end(&Told::default());
            return Err(SwapError::NotActivated);
        }
        if told.processing
            && let Some(processor) = new.processor.as_ref()
        {
            processor.setProcessing(1);
        }
        // Set up as the old one is, the new one's latency is the one the host would be told.
        if old.latency() != new.latency() {
            flags |= RestartFlags_::kLatencyChanged as int32;
        }
        flags
    };
    let controller = new.controller.clone();
    drop(old);
    // The host may have terminated the component as the plugin ran the event loop.
    if !proxy.registered.load(Ordering::Acquire) {
        new.end(&told);
        return Ok(());
    }

    // The new instance takes the old one's place under what the host told it, which no call of the host's changes
    // meanwhile: what the host told the old one as the new one was made, the new one is told too.
    let (retired, now) = {
        let now = proxy.told();
        let retired = proxy.instance.replace(new);
        let instance = proxy.hold();
        // SAFETY: the new instance's own functions, as the host called the old one's, in the order VST3 has.
        unsafe {
            if let Some(processor) = instance.processor.as_ref()
                && told.processing
                && !now.processing
            {
                processor.setProcessing(0);
            }
            if told.active != now.active {
                if let (Some(processor), Some(mut setup), true) =
                    (instance.processor.as_ref(), now.setup, now.active)
                {
                    processor.setupProcessing(&mut setup);
                }
                instance.component().setActive(TBool::from(now.active));
            }
            if let Some(processor) = instance.processor.as_ref()
                && !told.processing
                && now.processing
            {
                processor.setProcessing(1);
            }
        }
        (retired, now.clone())
    };
    // The views go to the new instance, the old one's editors closing first.
    let views = lock(&proxy.views).clone();
    if let Some(controller) = controller.as_ref() {
        for pointer in views {
            // The host may have let it go as another closed or opened.
            if !lock(&proxy.views).contains(&pointer) {
                continue;
            }
            // SAFETY: a view the host holds, on the main thread, kept while it is rebound, within which the host may let
            // it go.
            unsafe {
                let view = &*pointer.0;
                let _kept = ComRef::from_raw(view.host_view()).map(|view| view.to_com_ptr());
                view.rebind(controller);
            }
        }
    }
    proxy.handler().end_gestures();
    lock(&proxy.retiring).push((retired, now.clone()));
    proxy.end_retired();
    if let Some(handler) = now.handler.as_ref()
        && proxy.registered.load(Ordering::Acquire)
    {
        let flags = flags | RestartFlags_::kParamValuesChanged as int32;
        // SAFETY: the host's handler, on the main thread.
        unsafe { handler.restartComponent(flags) };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use plugframe::{
        Editor, EditorContext, OpenEditor, Parameter, Parameters, ParentWindow, Plugin,
        PluginError, Range, Setup, StateKind,
    };

    use super::*;
    use crate::Vst3Plugin;
    use crate::stream::tests::Passing;

    const FIRST_BUILD: u8 = 0;
    const NEXT_BUILD: u8 = 1;
    const REFUSING_THE_STATE: u8 = 2;

    thread_local! {
        /// The builds of the instances the test made.
        static MADE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        /// What the host does as an instance of the next build is made, as an editor next closes, and each time it is
        /// next told to read the parameters again, the last first.
        static ON_MADE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        static ON_CLOSE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        static ON_RESTART: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    }

    /// A build of one plugin.
    struct Build<const KIND: u8>;

    impl<const KIND: u8> Plugin for Build<KIND> {
        const NAME: &'static str = "Build";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[Parameter::new(
            "gain",
            "Gain",
            Range::Linear { min: 0.0, max: 1.0 },
            0.0,
        )];
        type Processor = Passing;

        fn new() -> Self {
            MADE.with_borrow_mut(|made| made.push(KIND));
            if KIND == NEXT_BUILD
                && let Some(act) = ON_MADE.take()
            {
                act();
            }
            Build
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn check_state(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            if KIND == REFUSING_THE_STATE {
                return Err("the test refuses it".into());
            }
            Ok(())
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Closed))
        }
    }

    impl<const KIND: u8> Vst3Plugin for Build<KIND> {
        const CLASS_ID: [u32; 4] = [21, 22, 23, 24];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    struct Closed;

    impl Editor for Closed {
        fn size(&self) -> (f64, f64) {
            (300.0, 200.0)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            _context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            Ok(Box::new(Shown))
        }
    }

    /// An open editor, whose window tells the host as it closes.
    struct Shown;

    impl Drop for Shown {
        fn drop(&mut self) {
            if let Some(act) = ON_CLOSE.take() {
                act();
            }
        }
    }

    impl OpenEditor for Shown {
        fn set_size(&self, _width: f64, _height: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn set_scale(&self, _scale: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn show(&self) -> Result<(), PluginError> {
            Ok(())
        }

        fn hide(&self) -> Result<(), PluginError> {
            Ok(())
        }
    }

    struct HostHandler;

    impl Class for HostHandler {
        type Interfaces = (IComponentHandler,);
    }

    impl IComponentHandlerTrait for HostHandler {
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
            let act = ON_RESTART.with_borrow_mut(Vec::pop);
            if let Some(act) = act {
                act();
            }
            kResultOk
        }
    }

    extern "C" fn untold(_generation: u32, _refusal: *const std::ffi::c_char) {}

    /// The library of a build, as loaded.
    fn build<const KIND: u8>() -> &'static Image {
        Box::leak(Box::new(Image {
            generation: u32::from(KIND),
            factory: ComWrapper::new(crate::factory::Factory::<Build<KIND>>::new())
                .to_com_ptr::<IPluginFactory>()
                .expect("the library's factory"),
            notice: untold,
        }))
    }

    /// Loads the first build, for a test that has the shell's statics to itself while it holds the guard.
    fn shell() -> MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = lock(&ALONE);
        let first = ptr::from_ref(build::<FIRST_BUILD>()).cast_mut();
        FIRST.store(first, Ordering::Release);
        CURRENT.store(first, Ordering::Release);
        alone
    }

    /// A component the host makes of the shell and initializes, with its handler.
    fn component() -> ComPtr<IComponent> {
        let mut object = ptr::null_mut();
        // SAFETY: the shell's own functions, as a host calls them on the test's thread, its main thread.
        unsafe {
            let class = crate::factory::class_id::<Build<FIRST_BUILD>>();
            let result = Factory.createInstance(
                class.as_ptr(),
                IComponent::IID.as_ptr().cast(),
                &mut object,
            );
            assert_eq!(result, kResultOk);
            let component =
                ComPtr::from_raw(object.cast::<IComponent>()).expect("the shell's component");
            assert_eq!(component.initialize(ptr::null_mut()), kResultOk);
            let handler = ComWrapper::new(HostHandler)
                .to_com_ptr::<IComponentHandler>()
                .expect("the host's handler");
            controller(&component).setComponentHandler(handler.as_ptr());
            component
        }
    }

    fn controller(component: &ComPtr<IComponent>) -> ComPtr<IEditController> {
        component.cast().expect("the component's controller")
    }

    fn end(component: ComPtr<IComponent>) {
        // SAFETY: the shell's component, terminated once.
        unsafe { component.terminate() };
    }

    #[cfg(target_os = "macos")]
    const PLATFORM: FIDString = kPlatformTypeNSView;
    #[cfg(windows)]
    const PLATFORM: FIDString = kPlatformTypeHWND;

    /// A view of `component`, open. On Linux one opens only with the host's run loop, which no test here gives.
    #[cfg(not(target_os = "linux"))]
    fn opened(component: &ComPtr<IComponent>) -> ComPtr<IPlugView> {
        // SAFETY: the shell's own functions; the editor ignores its parent, which only needs to be a pointer.
        unsafe {
            let view = controller(component).createView(ViewType::kEditor);
            let view = ComPtr::from_raw(view).expect("the shell's view");
            let parent = ptr::NonNull::<c_void>::dangling().as_ptr();
            assert_eq!(view.attached(parent, PLATFORM), kResultOk);
            view
        }
    }

    /// The builds the components the host initialized and has not terminated run.
    fn running() -> Vec<u8> {
        lock(&PROXIES)
            .iter()
            // SAFETY: a component the host has not terminated.
            .map(|&ProxyPointer(proxy)| unsafe { (*proxy).hold() }.image.generation as u8)
            .collect()
    }

    #[test]
    fn a_build_that_refuses_the_state_is_not_swapped_in() {
        let _alone = shell();
        let component = component();
        look(|| Some(build::<REFUSING_THE_STATE>()));
        assert_eq!(running(), [FIRST_BUILD]);
        look(|| Some(build::<NEXT_BUILD>()));
        assert_eq!(running(), [NEXT_BUILD]);
        end(component);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn the_host_may_call_a_view_and_let_another_go_as_the_old_editor_closes() {
        thread_local! {
            static SIZED: std::cell::Cell<tresult> = const { std::cell::Cell::new(kResultOk) };
        }
        let _alone = shell();
        let component = component();
        let (first, second) = (opened(&component), opened(&component));
        let closing = first.clone();
        ON_CLOSE.set(Some(Box::new(move || {
            let mut size = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            // SAFETY: the shell's view, alive, with a writable size.
            SIZED.set(unsafe { closing.getSize(&mut size) });
            drop(second);
        })));
        look(|| Some(build::<NEXT_BUILD>()));
        assert_ne!(SIZED.get(), kResultOk, "no view is open meanwhile");
        // SAFETY: as above.
        unsafe {
            assert_eq!(first.isPlatformTypeSupported(PLATFORM), kResultOk);
            assert_eq!(first.removed(), kResultOk);
        }
        drop(first);
        end(component);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_host_that_terminated_the_component_as_the_old_editor_closes_hears_of_no_swap() {
        thread_local! {
            static RESTARTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        let _alone = shell();
        let component = component();
        let view = opened(&component);
        ON_CLOSE.set(Some(Box::new(move || {
            end(component);
            ON_RESTART.set(vec![Box::new(|| RESTARTED.set(true))]);
        })));
        look(|| Some(build::<NEXT_BUILD>()));
        assert!(!RESTARTED.get());
        drop(view);
    }

    #[test]
    fn a_host_may_terminate_and_make_components_within_a_swap() {
        thread_local! {
            static MADE_WITHIN: RefCell<Option<ComPtr<IComponent>>> = const { RefCell::new(None) };
        }
        let _alone = shell();
        // Told by the new instance, as it takes the state, and by the shell, once that is in place.
        for (told_before, build_in_place) in [(0, FIRST_BUILD), (1, NEXT_BUILD)] {
            CURRENT.store(FIRST.load(Ordering::Acquire), Ordering::Release);
            let (swapped, waiting) = (component(), component());
            ON_RESTART.set(vec![Box::new(move || {
                assert_eq!(running(), [build_in_place, FIRST_BUILD]);
                end(waiting);
                end(swapped);
                MADE_WITHIN.set(Some(component()));
            })]);
            for _ in 0..told_before {
                ON_RESTART.with_borrow_mut(|acts| acts.push(Box::new(|| ())));
            }
            look(|| Some(build::<NEXT_BUILD>()));
            assert_eq!(running(), [NEXT_BUILD]);
            assert_eq!(
                MADE.take(),
                [
                    FIRST_BUILD,
                    FIRST_BUILD,
                    NEXT_BUILD,
                    FIRST_BUILD,
                    NEXT_BUILD
                ],
                "none for the component terminated before its turn"
            );
            end(MADE_WITHIN.take().expect("made within the swap"));
        }
    }

    #[test]
    fn a_component_terminated_as_its_new_instance_is_made_keeps_the_old_one() {
        let _alone = shell();
        let component = component();
        let ProxyPointer(proxy) = lock(&PROXIES)[0];
        let ending = component.clone();
        ON_MADE.set(Some(Box::new(move || end(ending))));
        look(|| Some(build::<NEXT_BUILD>()));
        assert_eq!(MADE.take(), [FIRST_BUILD, NEXT_BUILD]);
        // SAFETY: the shell's component, which the test holds.
        let generation = unsafe { (*proxy).hold() }.image.generation;
        assert_eq!(generation, u32::from(FIRST_BUILD));
        drop(component);
    }
}
