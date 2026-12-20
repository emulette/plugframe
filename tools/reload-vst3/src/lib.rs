//! An experimental VST3 shell for development (macOS): it loads the VST3 factory of a plugframe plugin's library, named
//! at build time by `PLUGFRAME_RELOAD_DYLIB`, and loads it again each time the library changes, swapping every live
//! instance for one of the new image that takes the old one's state, setup, activation, processing and editor.
//!
//! The host holds the shell's objects, never the image's: a component proxy with every interface plugframe's component
//! has, view proxies, and a frame proxy the image's view resizes through. A swap happens on the main thread, from a
//! run loop timer. The class infos are the first image's: the host scanned them. An image is never unloaded.

#![allow(non_snake_case, clippy::missing_safety_doc)]

use std::ffi::{CStr, c_void};
use std::fs;
use std::io::Write;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, Ordering};
use std::time::{Duration, Instant, SystemTime};

use vst3::Steinberg::Vst::ChannelContext::IInfoListener;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface};

mod forwarding;

/// The library to load, as `cargo build` writes it.
/// Empty where it was not named, which loads nothing.
const SOURCE: &str = match option_env!("PLUGFRAME_RELOAD_DYLIB") {
    Some(path) => path,
    None => "",
};
/// How often the shell looks for a new library, in seconds.
const CHECK_PERIOD_S: f64 = 0.3;

fn log(message: &str) {
    let path = std::env::temp_dir().join("plugframe-reload.log");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[vst3 {}] {message}", std::process::id());
    }
}

/// A loaded copy of the library.
struct Image {
    generation: u32,
    factory: ComPtr<IPluginFactory>,
}

// SAFETY: the factory is the image's, alive while the image is loaded: always; plugframe's factory is stateless.
unsafe impl Send for Image {}
unsafe impl Sync for Image {}

static IMAGES: Mutex<Vec<&'static Image>> = Mutex::new(Vec::new());
static FIRST: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
static CURRENT: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
static LOADED: Mutex<Option<(SystemTime, u64)>> = Mutex::new(None);
static PROXIES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

type BundleEntry = unsafe extern "system" fn(*mut c_void) -> bool;
type GetFactory = unsafe extern "system" fn() -> *mut c_void;

fn load(generation: u32) -> Option<&'static Image> {
    let metadata = fs::metadata(SOURCE).ok()?;
    let copy = std::env::temp_dir().join(format!(
        "plugframe-reload-vst3-{}-{generation}.dylib",
        std::process::id()
    ));
    if let Err(error) = fs::copy(SOURCE, &copy) {
        log(&format!("could not copy {SOURCE}: {error}"));
        return None;
    }
    // SAFETY: the plugin's own library, whose initializers are plugframe's.
    let library = unsafe { libloading::Library::new(&copy) };
    let _ = fs::remove_file(&copy);
    let library = match library {
        Ok(library) => library,
        Err(error) => {
            log(&format!("could not load {}: {error}", copy.display()));
            return None;
        }
    };
    // SAFETY: the library's VST3 entry points, of these types.
    let factory = unsafe {
        if let Ok(entry) = library.get::<BundleEntry>(b"bundleEntry\0") {
            if !entry(ptr::null_mut()) {
                log("the image's bundleEntry failed");
                return None;
            }
        }
        let Ok(get) = library.get::<GetFactory>(b"GetPluginFactory\0") else {
            log("the image has no GetPluginFactory");
            return None;
        };
        ComPtr::from_raw(get().cast::<IPluginFactory>())
    };
    // The image is never unloaded.
    std::mem::forget(library);
    let Some(factory) = factory else {
        log("the image gave no factory");
        return None;
    };
    *LOADED.lock().unwrap() = Some((metadata.modified().ok()?, metadata.len()));
    log(&format!("loaded generation {generation}"));
    Some(Box::leak(Box::new(Image {
        generation,
        factory,
    })))
}

fn image(pointer: &AtomicPtr<Image>) -> Option<&'static Image> {
    // SAFETY: images are leaked.
    unsafe { pointer.load(Ordering::Acquire).as_ref() }
}

fn ensure_loaded() -> bool {
    let mut images = IMAGES.lock().unwrap();
    if images.is_empty() {
        let Some(image) = load(0) else { return false };
        images.push(image);
        let pointer = ptr::from_ref(image).cast_mut();
        FIRST.store(pointer, Ordering::Release);
        CURRENT.store(pointer, Ordering::Release);
        start_timer();
    }
    true
}

// The shell's entry points.

#[unsafe(no_mangle)]
pub extern "system" fn bundleEntry(_bundle: *mut c_void) -> bool {
    ensure_loaded()
}

#[unsafe(no_mangle)]
pub extern "system" fn bundleExit() -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut c_void {
    if !ensure_loaded() {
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
        // SAFETY: the first image's factory, with the host's argument.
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
        // SAFETY: the image's factory, with the host's class.
        let Some(bound) = (unsafe { Bound::create(image, &class) }) else {
            return kInvalidArgument;
        };
        let proxy = ComWrapper::new(Proxy {
            class,
            bound: AtomicPtr::new(Box::into_raw(Box::new(bound))),
            inflight: AtomicI32::new(0),
            told: Mutex::new(Told::default()),
            views: Mutex::new(Vec::new()),
            registered: AtomicBool::new(false),
        });
        let Some(unknown) = proxy.to_com_ptr::<FUnknown>() else {
            return kInternalError;
        };
        let pointer = unknown.as_ptr();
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

    unsafe fn setHostContext(&self, context: *mut FUnknown) -> tresult {
        // SAFETY: as above.
        first::<IPluginFactory3>().map_or(kNotImplemented, |factory| unsafe {
            factory.setHostContext(context)
        })
    }
}

/// An instance of an image, with each of its interfaces.
pub(crate) struct Bound {
    image: &'static Image,
    pub(crate) component: Option<ComPtr<IComponent>>,
    pub(crate) processor: Option<ComPtr<IAudioProcessor>>,
    pub(crate) context_requirements: Option<ComPtr<IProcessContextRequirements>>,
    pub(crate) controller: Option<ComPtr<IEditController>>,
    pub(crate) unit_info: Option<ComPtr<IUnitInfo>>,
    pub(crate) function_name: Option<ComPtr<IParameterFunctionName>>,
    pub(crate) info_listener: Option<ComPtr<IInfoListener>>,
    pub(crate) midi_mapping: Option<ComPtr<IMidiMapping>>,
    pub(crate) note_expression: Option<ComPtr<INoteExpressionController>>,
    pub(crate) note_expression_mapping: Option<ComPtr<INoteExpressionPhysicalUIMapping>>,
}

impl Bound {
    unsafe fn create(image: &'static Image, class: &TUID) -> Option<Self> {
        let mut object: *mut c_void = ptr::null_mut();
        // SAFETY: the image's factory, with a class id and an interface id of 16 bytes each.
        let result = unsafe {
            image.factory.createInstance(
                class.as_ptr(),
                IComponent::IID.as_ptr().cast(),
                &mut object,
            )
        };
        if result != kResultOk {
            return None;
        }
        // SAFETY: the reference the factory took for us.
        let component = unsafe { ComPtr::from_raw(object.cast::<IComponent>()) }?;
        Some(Self {
            image,
            processor: component.cast(),
            context_requirements: component.cast(),
            controller: component.cast(),
            unit_info: component.cast(),
            function_name: component.cast(),
            info_listener: component.cast(),
            midi_mapping: component.cast(),
            note_expression: component.cast(),
            note_expression_mapping: component.cast(),
            component: Some(component),
        })
    }

    fn component(&self) -> &ComPtr<IComponent> {
        self.component
            .as_ref()
            .expect("a bound instance has its component")
    }
}

/// What the host told the instance, which a swap tells the new one.
#[derive(Default, Clone)]
struct Told {
    context: Option<ComPtr<FUnknown>>,
    io_mode: Option<IoMode>,
    buses: Vec<(MediaType, BusDirection, int32, TBool)>,
    arrangements: Option<(Vec<SpeakerArrangement>, Vec<SpeakerArrangement>)>,
    setup: Option<ProcessSetup>,
    active: bool,
    processing: bool,
    handler: Option<ComPtr<IComponentHandler>>,
}

// SAFETY: the host's objects, which VST3 has it call from the threads it calls the plugin from.
unsafe impl Send for Told {}

/// The plugin the host holds.
pub(crate) struct Proxy {
    class: TUID,
    bound: AtomicPtr<Bound>,
    /// Calls under way that may use the bound instance.
    inflight: AtomicI32,
    told: Mutex<Told>,
    views: Mutex<Vec<usize>>,
    registered: AtomicBool,
}

// SAFETY: the bound instance is plugframe's component, which VST3 has called from the host's threads.
unsafe impl Send for Proxy {}
unsafe impl Sync for Proxy {}

impl Class for Proxy {
    type Interfaces = (
        IComponent,
        IAudioProcessor,
        IProcessContextRequirements,
        IEditController,
        IUnitInfo,
        IParameterFunctionName,
        IInfoListener,
        IMidiMapping,
        INoteExpressionController,
        INoteExpressionPhysicalUIMapping,
    );
}

/// Holds the proxy's bound instance for one call: a swap releases the old instance only once no guard holds it.
pub(crate) struct Guard<'a> {
    proxy: &'a Proxy,
    bound: *const Bound,
}

impl Guard<'_> {
    pub(crate) fn bound(&self) -> &Bound {
        // SAFETY: released only once no guard holds it.
        unsafe { &*self.bound }
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.proxy.inflight.fetch_sub(1, Ordering::Release);
    }
}

impl Proxy {
    pub(crate) fn guard(&self) -> Guard<'_> {
        self.inflight.fetch_add(1, Ordering::SeqCst);
        Guard {
            proxy: self,
            bound: self.bound.load(Ordering::SeqCst),
        }
    }

    fn told(&self) -> std::sync::MutexGuard<'_, Told> {
        self.told.lock().unwrap()
    }

    unsafe fn special_setIoMode(&self, mode: IoMode) -> tresult {
        // SAFETY: the bound instance's own function.
        let result = unsafe { self.guard().bound().component().setIoMode(mode) };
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
            self.guard()
                .bound()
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
        // SAFETY: as above.
        let result = unsafe { self.guard().bound().component().setActive(state) };
        if result == kResultOk {
            self.told().active = state != 0;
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
        let guard = self.guard();
        let Some(processor) = guard.bound().processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the bound instance's own function, with the host's arrangements.
        let result = unsafe { processor.setBusArrangements(inputs, numIns, outputs, numOuts) };
        if result == kResultOk {
            let copy = |pointer: *mut SpeakerArrangement, count: int32| {
                if pointer.is_null() || count <= 0 {
                    return Vec::new();
                }
                // SAFETY: the host passes `count` arrangements.
                unsafe { std::slice::from_raw_parts(pointer, count as usize) }.to_vec()
            };
            self.told().arrangements = Some((copy(inputs, numIns), copy(outputs, numOuts)));
        }
        result
    }

    unsafe fn special_setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        let guard = self.guard();
        let Some(processor) = guard.bound().processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the bound instance's own function, with the host's setup.
        let result = unsafe { processor.setupProcessing(setup) };
        if result == kResultOk {
            // SAFETY: as above, checked for null.
            self.told().setup = unsafe { setup.as_ref() }.copied();
        }
        result
    }

    unsafe fn special_setProcessing(&self, state: TBool) -> tresult {
        let guard = self.guard();
        let Some(processor) = guard.bound().processor.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the bound instance's own function.
        let result = unsafe { processor.setProcessing(state) };
        self.told().processing = state != 0 && result == kResultOk;
        result
    }

    unsafe fn special_setComponentHandler(&self, handler: *mut IComponentHandler) -> tresult {
        let guard = self.guard();
        let Some(controller) = guard.bound().controller.as_ref() else {
            return kNotImplemented;
        };
        // SAFETY: the bound instance's own function, with the host's handler.
        let result = unsafe { controller.setComponentHandler(handler) };
        // SAFETY: the host passes a valid handler or null; the proxy keeps a reference of its own.
        self.told().handler =
            unsafe { ComRef::from_raw(handler) }.map(|handler| handler.to_com_ptr());
        result
    }

    unsafe fn special_createView(&self, name: FIDString) -> *mut IPlugView {
        let guard = self.guard();
        let Some(controller) = guard.bound().controller.as_ref() else {
            return ptr::null_mut();
        };
        // SAFETY: the bound instance's own function, with the host's name.
        let inner = unsafe { ComPtr::from_raw(controller.createView(name)) };
        let Some(inner) = inner else {
            return ptr::null_mut();
        };
        let view = ComWrapper::new(ViewProxy {
            proxy: ptr::from_ref(self),
            inner: std::cell::RefCell::new(Some(inner)),
            told: std::cell::RefCell::new(ViewTold::default()),
            frame: std::cell::RefCell::new(None),
        });
        let data = ptr::from_ref(&*view) as usize;
        let Some(host_view) = view.to_com_ptr::<IPlugView>() else {
            return ptr::null_mut();
        };
        self.views.lock().unwrap().push(data);
        HOST_VIEWS
            .lock()
            .unwrap()
            .push((data, host_view.as_ptr() as usize));
        host_view.into_raw()
    }
}

impl IPluginBaseTrait for Proxy {
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        // SAFETY: the bound instance's own function, with the host's context.
        let result = unsafe { self.guard().bound().component().initialize(context) };
        if result == kResultOk {
            // SAFETY: the host passes a valid context or null; the proxy keeps a reference of its own.
            self.told().context =
                unsafe { ComRef::from_raw(context) }.map(|context| context.to_com_ptr());
            if !self.registered.swap(true, Ordering::AcqRel) {
                PROXIES.lock().unwrap().push(ptr::from_ref(self) as usize);
            }
        }
        result
    }

    unsafe fn terminate(&self) -> tresult {
        PROXIES
            .lock()
            .unwrap()
            .retain(|&kept| kept != ptr::from_ref(self) as usize);
        self.registered.store(false, Ordering::Release);
        // SAFETY: the bound instance's own function.
        let result = unsafe { self.guard().bound().component().terminate() };
        let mut told = self.told();
        told.context = None;
        told.handler = None;
        result
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        PROXIES
            .lock()
            .unwrap()
            .retain(|&kept| kept != ptr::from_ref(self) as usize);
        let bound = self.bound.swap(ptr::null_mut(), Ordering::AcqRel);
        if !bound.is_null() {
            // SAFETY: the proxy's own box; nothing uses it as the host releases the last reference.
            drop(unsafe { Box::from_raw(bound) });
        }
    }
}

/// What the host told a view, which a swap tells the new one.
#[derive(Default)]
struct ViewTold {
    attached: Option<(*mut c_void, Vec<u8>)>,
    size: Option<ViewRect>,
}

/// A view the host holds: the bound instance's, which a swap replaces.
pub(crate) struct ViewProxy {
    proxy: *const Proxy,
    pub(crate) inner: std::cell::RefCell<Option<ComPtr<IPlugView>>>,
    told: std::cell::RefCell<ViewTold>,
    /// The host's frame, which the image's view resizes through the shell's.
    frame: std::cell::RefCell<Option<ComPtr<IPlugFrame>>>,
}

impl Class for ViewProxy {
    type Interfaces = (IPlugView,);
}

impl Drop for ViewProxy {
    fn drop(&mut self) {
        // SAFETY: the host releases views before the component.
        if let Some(proxy) = unsafe { self.proxy.as_ref() } {
            proxy
                .views
                .lock()
                .unwrap()
                .retain(|&kept| kept != ptr::from_ref(self) as usize);
        }
        HOST_VIEWS
            .lock()
            .unwrap()
            .retain(|&(data, _)| data != ptr::from_ref(self) as usize);
    }
}

impl ViewProxy {
    fn inner(&self) -> Option<ComPtr<IPlugView>> {
        self.inner.borrow().clone()
    }

    /// The shell's frame for the image's view, which gives the host this view where it is resized.
    fn frame_for_inner(&self) -> Option<ComPtr<IPlugFrame>> {
        let host = self.frame.borrow().clone()?;
        ComWrapper::new(FrameProxy {
            host,
            view: ptr::from_ref(self),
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
        // SAFETY: the image's view's own function, with the shell's frame.
        unsafe { inner.setFrame(shell.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr)) }
    }

    unsafe fn special_attached(&self, parent: *mut c_void, r#type: FIDString) -> tresult {
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        // SAFETY: the image's view's own function, with the host's parent.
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
        // SAFETY: the image's view's own function.
        unsafe { inner.removed() }
    }

    unsafe fn special_onSize(&self, newSize: *mut ViewRect) -> tresult {
        let Some(inner) = self.inner() else {
            return kResultFalse;
        };
        // SAFETY: the image's view's own function, with the host's size.
        let result = unsafe { inner.onSize(newSize) };
        // SAFETY: as above, checked for null.
        if let Some(size) = unsafe { newSize.as_ref() } {
            self.told.borrow_mut().size = Some(*size);
        }
        result
    }

    /// Replaces the image's view with one of the bound instance, as the host had the old one.
    unsafe fn rebind(&self, controller: &ComPtr<IEditController>) {
        let old = self.inner.borrow_mut().take();
        let attached = self.told.borrow().attached.clone();
        if let Some(old) = old {
            // SAFETY: the old image's view's own functions, on the main thread.
            unsafe {
                if attached.is_some() {
                    old.removed();
                }
                old.setFrame(ptr::null_mut());
            }
        }
        // SAFETY: the bound instance's own function.
        let new = unsafe { ComPtr::from_raw(controller.createView(ViewType::kEditor)) };
        let Some(new) = new else {
            log("the new instance gave no view");
            return;
        };
        let shell = self.frame_for_inner();
        // SAFETY: the new view's own functions, with what the host told the old one.
        unsafe {
            new.setFrame(shell.as_ref().map_or(ptr::null_mut(), ComPtr::as_ptr));
            if let Some((parent, kind)) = &attached {
                new.attached(*parent, kind.as_ptr().cast());
            }
            let mut size = ViewRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if new.getSize(&mut size) == kResultOk {
                let told = self.told.borrow().size;
                let same = told.is_some_and(|t| {
                    (t.right - t.left, t.bottom - t.top)
                        == (size.right - size.left, size.bottom - size.top)
                });
                if !same {
                    if let Some(frame) = self.frame.borrow().clone() {
                        if let Some(view) = self.as_plug_view() {
                            frame.resizeView(view, &mut size);
                        }
                    } else {
                        new.onSize(&mut size);
                    }
                }
            }
        }
        log(&format!(
            "view rebound: attached {}, frame {}",
            attached.is_some(),
            self.frame.borrow().is_some()
        ));
        *self.inner.borrow_mut() = Some(new);
    }

    /// The host's pointer to this view: the wrapper's `IPlugView` header, found from the class data's address.
    fn as_plug_view(&self) -> Option<*mut IPlugView> {
        HOST_VIEWS
            .lock()
            .unwrap()
            .iter()
            .find(|(data, _)| *data == ptr::from_ref(self) as usize)
            .map(|&(_, view)| view as *mut IPlugView)
    }
}

/// Each live view proxy's class data address, with the `IPlugView` pointer the host has for it.
static HOST_VIEWS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// The frame the image's view resizes through: it gives the host the view proxy the host knows.
struct FrameProxy {
    host: ComPtr<IPlugFrame>,
    view: *const ViewProxy,
}

impl Class for FrameProxy {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for FrameProxy {
    unsafe fn resizeView(&self, _view: *mut IPlugView, newSize: *mut ViewRect) -> tresult {
        // SAFETY: the view proxy outlives the frames it gives the image's views.
        let Some(view) = unsafe { self.view.as_ref() }.and_then(ViewProxy::as_plug_view) else {
            return kResultFalse;
        };
        // SAFETY: the host's frame, with the view it holds.
        unsafe { self.host.resizeView(view, newSize) }
    }
}

/// A stream over memory, which carries the old instance's state to the new one.
struct Memory {
    bytes: std::cell::RefCell<Vec<u8>>,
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
        let n = bytes
            .len()
            .saturating_sub(at)
            .min(usize::try_from(numBytes).unwrap_or(0));
        // SAFETY: the plugin passes `numBytes` writable bytes.
        unsafe { ptr::copy_nonoverlapping(bytes[at..].as_ptr(), buffer.cast::<u8>(), n) };
        self.at.set(at + n);
        // SAFETY: the plugin passes a writable count or null.
        if let Some(read) = unsafe { numBytesRead.as_mut() } {
            *read = n as int32;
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
        // SAFETY: the plugin passes `numBytes` readable bytes.
        let slice = unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), n) };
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
        let len = self.bytes.borrow().len() as int64;
        let base = match mode {
            0 => 0,
            1 => self.at.get() as int64,
            _ => len,
        };
        let to = (base + pos).clamp(0, len);
        self.at.set(to as usize);
        // SAFETY: the plugin passes a writable position or null.
        if let Some(result) = unsafe { result.as_mut() } {
            *result = to;
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut int64) -> tresult {
        // SAFETY: the plugin passes a writable position or null.
        if let Some(pos) = unsafe { pos.as_mut() } {
            *pos = self.at.get() as int64;
        }
        kResultOk
    }
}

// Reloading, from a timer on the main run loop.

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: extern "C" fn(*mut c_void, *mut c_void),
        context: *mut c_void,
    ) -> *mut c_void;
    fn CFRunLoopAddTimer(run_loop: *mut c_void, timer: *mut c_void, mode: *const c_void);
    static kCFRunLoopCommonModes: *const c_void;
}

fn start_timer() {
    // SAFETY: CoreFoundation's functions; the timer stays on the main run loop for the process's life.
    unsafe {
        let timer = CFRunLoopTimerCreate(
            ptr::null(),
            CFAbsoluteTimeGetCurrent() + CHECK_PERIOD_S,
            CHECK_PERIOD_S,
            0,
            0,
            on_timer,
            ptr::null_mut(),
        );
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
    }
}

extern "C" fn on_timer(_timer: *mut c_void, _info: *mut c_void) {
    check_reload();
}

fn check_reload() {
    let Ok(metadata) = fs::metadata(SOURCE) else {
        return;
    };
    let (Ok(modified), len) = (metadata.modified(), metadata.len()) else {
        return;
    };
    if *LOADED.lock().unwrap() == Some((modified, len)) {
        return;
    }
    // A library the linker is still writing: wait until it has not changed for a moment.
    if modified.elapsed().unwrap_or_default() < Duration::from_secs(1) {
        return;
    }
    let generation = IMAGES.lock().unwrap().len() as u32;
    let Some(image) = load(generation) else {
        *LOADED.lock().unwrap() = Some((modified, len));
        return;
    };
    IMAGES.lock().unwrap().push(image);
    let began = Instant::now();
    let proxies = PROXIES.lock().unwrap().clone();
    let (mut swapped, mut kept) = (0, 0);
    for proxy in proxies {
        // SAFETY: the proxies the host has not terminated, on the main thread where it terminates them.
        let proxy = unsafe { &*(proxy as *const Proxy) };
        // SAFETY: on the main thread.
        if unsafe { swap(proxy, image) } {
            swapped += 1;
        } else {
            kept += 1;
        }
    }
    if kept == 0 {
        CURRENT.store(ptr::from_ref(image).cast_mut(), Ordering::Release);
    }
    log(&format!(
        "generation {}: {swapped} instances swapped, {kept} kept, in {} us",
        image.generation,
        began.elapsed().as_micros()
    ));
}

/// Whether the host would take the parameters of two instances as the same.
fn same_parameters(old: &Bound, new: &Bound) -> bool {
    let (Some(a), Some(b)) = (old.controller.as_ref(), new.controller.as_ref()) else {
        return false;
    };
    // SAFETY: each instance's own functions.
    unsafe {
        let n = a.getParameterCount();
        if n != b.getParameterCount() {
            return false;
        }
        for index in 0..n {
            let mut p: ParameterInfo = std::mem::zeroed();
            let mut q: ParameterInfo = std::mem::zeroed();
            if a.getParameterInfo(index, &mut p) != b.getParameterInfo(index, &mut q)
                || p.id != q.id
                || p.flags != q.flags
                || p.stepCount != q.stepCount
                || p.defaultNormalizedValue != q.defaultNormalizedValue
                || p.unitId != q.unitId
                || p.title != q.title
                || p.units != q.units
            {
                return false;
            }
        }
    }
    true
}

/// Swaps the proxy's instance for one of `image`; false, leaving it as it is, when the new one cannot take its place.
unsafe fn swap(proxy: &Proxy, image: &'static Image) -> bool {
    let old_pointer = proxy.bound.load(Ordering::Acquire);
    // SAFETY: the bound instance, which only this thread swaps.
    let old = unsafe { &*old_pointer };
    // SAFETY: the image's factory, with the proxy's class.
    let Some(new) = (unsafe { Bound::create(image, &proxy.class) }) else {
        log("the new image made no instance");
        return false;
    };
    let told = proxy.told().clone();
    let context = told
        .context
        .as_ref()
        .map_or(ptr::null_mut(), ComPtr::as_ptr);
    // SAFETY: the new instance's own functions, told what the host told the old one, in the order VST3 has.
    unsafe {
        if new.component().initialize(context) != kResultOk {
            log("the new instance did not initialize");
            return false;
        }
        if !same_parameters(old, &new) {
            log(
                "the parameters changed, which the host took from the first image: load the plugin again",
            );
            new.component().terminate();
            return false;
        }
        if let (Some(controller), Some(handler)) = (new.controller.as_ref(), told.handler.as_ref())
        {
            controller.setComponentHandler(handler.as_ptr());
        }
        if let Some(mode) = told.io_mode {
            new.component().setIoMode(mode);
        }
        if let (Some(processor), Some((mut inputs, mut outputs))) =
            (new.processor.as_ref(), told.arrangements.clone())
        {
            processor.setBusArrangements(
                inputs.as_mut_ptr(),
                inputs.len() as int32,
                outputs.as_mut_ptr(),
                outputs.len() as int32,
            );
        }
        for &(kind, direction, index, state) in &told.buses {
            new.component().activateBus(kind, direction, index, state);
        }
        // The old instance's state, into the new one.
        let memory = ComWrapper::new(Memory {
            bytes: Default::default(),
            at: Default::default(),
        });
        if let Some(stream) = memory.to_com_ptr::<IBStream>() {
            if old.component().getState(stream.as_ptr()) == kResultOk {
                memory.at.set(0);
                if new.component().setState(stream.as_ptr()) != kResultOk {
                    log("the new instance did not take the old one's state");
                }
                memory.at.set(0);
                if let Some(controller) = new.controller.as_ref() {
                    controller.setComponentState(stream.as_ptr());
                }
            }
        }
        if let (Some(processor), Some(mut setup)) = (new.processor.as_ref(), told.setup) {
            processor.setupProcessing(&mut setup);
        }
        if told.active {
            new.component().setActive(1);
        }
        if told.processing {
            if let Some(processor) = new.processor.as_ref() {
                processor.setProcessing(1);
            }
        }
    }
    let controller = new.controller.clone();
    let new_latency = new
        .processor
        .as_ref()
        .map(|processor| unsafe { processor.getLatencySamples() });
    let old_latency = old
        .processor
        .as_ref()
        .map(|processor| unsafe { processor.getLatencySamples() });

    proxy
        .bound
        .store(Box::into_raw(Box::new(new)), Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_secs(2);
    while proxy.inflight.load(Ordering::Acquire) != 0 && Instant::now() < deadline {
        std::thread::yield_now();
    }
    let views = proxy.views.lock().unwrap().clone();
    // The views go to the new instance before the old one goes, so that the old one's editor closes first.
    if let Some(controller) = controller.as_ref() {
        for view in views {
            // SAFETY: the views the host holds, on the main thread.
            unsafe { (*(view as *const ViewProxy)).rebind(controller) };
        }
    }
    if proxy.inflight.load(Ordering::Acquire) != 0 {
        log("a call kept the old instance; leaving it");
    } else {
        // SAFETY: the old instance's own functions; nothing uses it now.
        unsafe {
            if told.processing {
                if let Some(processor) = old.processor.as_ref() {
                    processor.setProcessing(0);
                }
            }
            if told.active {
                old.component().setActive(0);
            }
            old.component().terminate();
            drop(Box::from_raw(old_pointer));
        }
    }
    if let Some(handler) = told.handler.as_ref() {
        let mut flags = RestartFlags_::kParamValuesChanged | RestartFlags_::kParamTitlesChanged;
        if old_latency != new_latency {
            flags |= RestartFlags_::kLatencyChanged;
        }
        // SAFETY: the host's handler, on the main thread.
        unsafe { handler.restartComponent(flags as int32) };
    }
    true
}
