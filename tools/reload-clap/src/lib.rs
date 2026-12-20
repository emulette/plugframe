//! An experimental CLAP shell for development: it loads the CLAP entry of a plugframe plugin's library, named at build
//! time by `PLUGFRAME_RELOAD_DYLIB`, and loads it again each time the library changes, swapping every live instance
//! for one of the new image that takes the old one's state, activation, processing and editor.
//!
//! The host holds the shell's plugin and the shell's extension tables, never the image's, so that what it keeps stays
//! valid across a swap. A swap happens on the main thread, from the shell's timer. The descriptors are the first
//! image's: the host scanned them. An image is never unloaded.

#![allow(clippy::missing_safety_doc, clippy::not_unsafe_ptr_arg_deref)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::io::Write;
use std::ptr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime};

use clap_sys::entry::clap_plugin_entry;
use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_host_gui, clap_plugin_gui, clap_window};
use clap_sys::ext::latency::clap_plugin_latency;
use clap_sys::ext::params::{
    CLAP_EXT_PARAMS, CLAP_PARAM_RESCAN_TEXT, CLAP_PARAM_RESCAN_VALUES, clap_host_params,
    clap_param_info, clap_plugin_params,
};
use clap_sys::ext::state::clap_plugin_state;
use clap_sys::ext::timer_support::{
    CLAP_EXT_TIMER_SUPPORT, clap_host_timer_support, clap_plugin_timer_support,
};
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::host::clap_host;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{CLAP_PROCESS_ERROR, clap_process, clap_process_status};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;

mod extensions;

use extensions::{EXTENSION_COUNT, IDS};

/// The library to load, as `cargo build` writes it.
/// Empty where it was not named, which loads nothing.
const SOURCE: &str = match option_env!("PLUGFRAME_RELOAD_DYLIB") {
    Some(path) => path,
    None => "",
};
/// The extensions' indices the shell itself uses.
const PARAMS: usize = 1;
const STATE: usize = 2;
const LATENCY: usize = 5;
const GUI: usize = 7;
/// How often the shell looks for a new library, in milliseconds.
const CHECK_PERIOD_MS: u32 = 300;

fn log(message: &str) {
    let path = std::env::temp_dir().join("plugframe-reload.log");
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "[clap {}] {message}", std::process::id());
    }
}

/// A loaded copy of the library.
struct Image {
    generation: u32,
    factory: *const clap_plugin_factory,
}

// SAFETY: the factory is the image's static, which lives while the image is loaded: always.
unsafe impl Sync for Image {}
unsafe impl Send for Image {}

static IMAGES: Mutex<Vec<&'static Image>> = Mutex::new(Vec::new());
static FIRST: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
static CURRENT: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
static BUNDLE: Mutex<Option<CString>> = Mutex::new(None);
static LOADED: Mutex<Option<(SystemTime, u64)>> = Mutex::new(None);
static PROXIES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn load(generation: u32) -> Option<&'static Image> {
    let metadata = fs::metadata(SOURCE).ok()?;
    let copy = std::env::temp_dir().join(format!(
        "plugframe-reload-clap-{}-{generation}.dylib",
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
    // SAFETY: `clap_entry` is the library's CLAP entry, a static of this type.
    let entry: *const clap_plugin_entry =
        match unsafe { library.get::<*const clap_plugin_entry>(b"clap_entry\0") } {
            Ok(symbol) => *symbol,
            Err(error) => {
                log(&format!("no clap_entry: {error}"));
                return None;
            }
        };
    // The image is never unloaded.
    std::mem::forget(library);
    // SAFETY: the entry is the library's, alive while it is loaded.
    let entry = unsafe { &*entry };
    let bundle = BUNDLE.lock().unwrap().clone().unwrap_or_default();
    // SAFETY: the entry's own functions, called as CLAP says: init once, before the factory.
    let factory = unsafe {
        if !entry.init.is_some_and(|init| init(bundle.as_ptr())) {
            log("the image's entry did not initialize");
            return None;
        }
        entry
            .get_factory
            .map_or(ptr::null(), |get| get(CLAP_PLUGIN_FACTORY_ID.as_ptr()))
    }
    .cast::<clap_plugin_factory>();
    if factory.is_null() {
        log("the image has no plugin factory");
        return None;
    }
    *LOADED.lock().unwrap() = Some((metadata.modified().ok()?, metadata.len()));
    log(&format!("loaded generation {generation}"));
    Some(Box::leak(Box::new(Image {
        generation,
        factory,
    })))
}

fn current() -> Option<&'static Image> {
    let image = CURRENT.load(Ordering::Acquire);
    // SAFETY: images are leaked.
    unsafe { image.as_ref() }
}

// The shell's entry.

#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry {
    clap_version: CLAP_VERSION,
    init: Some(entry_init),
    deinit: Some(entry_deinit),
    get_factory: Some(entry_get_factory),
};

unsafe extern "C" fn entry_init(path: *const c_char) -> bool {
    if !path.is_null() {
        // SAFETY: the host passes a nul-terminated path.
        *BUNDLE.lock().unwrap() = Some(unsafe { CStr::from_ptr(path) }.to_owned());
    }
    let mut images = IMAGES.lock().unwrap();
    if images.is_empty() {
        let Some(image) = load(0) else {
            return false;
        };
        images.push(image);
        let image = ptr::from_ref(image).cast_mut();
        FIRST.store(image, Ordering::Release);
        CURRENT.store(image, Ordering::Release);
    }
    true
}

unsafe extern "C" fn entry_deinit() {}

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(factory_count),
    get_plugin_descriptor: Some(factory_descriptor),
    create_plugin: Some(factory_create),
};

unsafe extern "C" fn entry_get_factory(id: *const c_char) -> *const c_void {
    // SAFETY: the host passes a nul-terminated id.
    if !id.is_null() && unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID {
        return (&raw const FACTORY).cast();
    }
    ptr::null()
}

fn first_factory() -> Option<&'static clap_plugin_factory> {
    // SAFETY: images are leaked, and their factories live while they are loaded.
    unsafe { FIRST.load(Ordering::Acquire).as_ref()?.factory.as_ref() }
}

unsafe extern "C" fn factory_count(_factory: *const clap_plugin_factory) -> u32 {
    let Some(factory) = first_factory() else {
        return 0;
    };
    // SAFETY: the image's own factory.
    unsafe { factory.get_plugin_count.map_or(0, |count| count(factory)) }
}

unsafe extern "C" fn factory_descriptor(
    _factory: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    let Some(factory) = first_factory() else {
        return ptr::null();
    };
    // SAFETY: the image's own factory.
    unsafe {
        factory
            .get_plugin_descriptor
            .map_or(ptr::null(), |get| get(factory, index))
    }
}

unsafe extern "C" fn factory_create(
    _factory: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    let Some(image) = current() else {
        return ptr::null();
    };
    // SAFETY: the host passes a nul-terminated id.
    let id = unsafe { CStr::from_ptr(id) }.to_owned();
    // SAFETY: the image's factory, with the host's arguments.
    let inner = unsafe { create(image, host, &id) };
    if inner.is_null() {
        return ptr::null();
    }
    let proxy = Box::new(Proxy {
        plugin: clap_plugin {
            // SAFETY: the inner plugin's descriptor, its image's static.
            desc: unsafe { (*inner).desc },
            plugin_data: ptr::null_mut(),
            init: Some(plugin_init),
            destroy: Some(plugin_destroy),
            activate: Some(plugin_activate),
            deactivate: Some(plugin_deactivate),
            start_processing: Some(plugin_start_processing),
            stop_processing: Some(plugin_stop_processing),
            reset: Some(plugin_reset),
            process: Some(plugin_process),
            get_extension: Some(plugin_get_extension),
            on_main_thread: Some(plugin_on_main_thread),
        },
        host,
        id,
        bound: AtomicPtr::new(Box::into_raw(Box::new(Bound::new(image, inner)))),
        inflight: AtomicI32::new(0),
        told: Mutex::new(Told::default()),
        processing: AtomicBool::new(false),
        pending_start: AtomicBool::new(false),
        retire: AtomicPtr::new(ptr::null_mut()),
        retired: AtomicBool::new(false),
        timer: AtomicU32::new(CLAP_INVALID_ID),
    });
    let proxy = Box::into_raw(proxy);
    // SAFETY: just made.
    unsafe { (*proxy).plugin.plugin_data = proxy.cast() };
    // SAFETY: as above.
    unsafe { &raw const (*proxy).plugin }
}

unsafe fn create(image: &Image, host: *const clap_host, id: &CStr) -> *const clap_plugin {
    // SAFETY: the image's own factory, with the host's arguments.
    unsafe {
        let factory = &*image.factory;
        factory
            .create_plugin
            .map_or(ptr::null(), |create| create(factory, host, id.as_ptr()))
    }
}

/// An instance of an image, with its extensions as it gave them once initialized.
pub(crate) struct Bound {
    image: &'static Image,
    pub(crate) plugin: *const clap_plugin,
    pub(crate) extensions: [*const c_void; EXTENSION_COUNT],
    timer: *const clap_plugin_timer_support,
}

impl Bound {
    fn new(image: &'static Image, plugin: *const clap_plugin) -> Self {
        Self {
            image,
            plugin,
            extensions: [ptr::null(); EXTENSION_COUNT],
            timer: ptr::null(),
        }
    }

    /// Reads the instance's extensions, once it is initialized.
    unsafe fn read_extensions(&mut self) {
        // SAFETY: the caller's instance, initialized.
        let plugin = unsafe { &*self.plugin };
        let Some(get) = plugin.get_extension else {
            return;
        };
        for (slot, ids) in self.extensions.iter_mut().zip(IDS) {
            // SAFETY: the instance's own function, with ids that are nul-terminated.
            *slot = ids
                .iter()
                .map(|id| unsafe { get(plugin, id.as_ptr()) })
                .find(|found| !found.is_null())
                .unwrap_or(ptr::null());
        }
        // SAFETY: as above.
        self.timer = unsafe { get(plugin, CLAP_EXT_TIMER_SUPPORT.as_ptr()) }.cast();
    }

    fn extension<T>(&self, index: usize) -> Option<&T> {
        // SAFETY: the instance's extension of this index's type, its image's static.
        unsafe { self.extensions[index].cast::<T>().as_ref() }
    }

    fn plugin(&self) -> &clap_plugin {
        // SAFETY: alive while bound.
        unsafe { &*self.plugin }
    }
}

/// What the host told the instance, which a swap tells the new one.
#[derive(Default, Clone)]
struct Told {
    activated: Option<(f64, u32, u32)>,
    gui: Option<GuiTold>,
}

#[derive(Clone)]
struct GuiTold {
    api: CString,
    floating: bool,
    scale: Option<f64>,
    size: Option<(u32, u32)>,
    parent: Option<clap_window>,
    transient: Option<clap_window>,
    title: Option<CString>,
    shown: bool,
}

/// The plugin the host holds.
#[repr(C)]
pub(crate) struct Proxy {
    plugin: clap_plugin,
    host: *const clap_host,
    id: CString,
    bound: AtomicPtr<Bound>,
    /// Calls under way that may use the bound instance.
    inflight: AtomicI32,
    told: Mutex<Told>,
    processing: AtomicBool,
    /// Whether the audio thread is to start the bound instance processing before its next block.
    pending_start: AtomicBool,
    /// The instance the audio thread is to stop processing before its next block, swapped out.
    retire: AtomicPtr<Bound>,
    retired: AtomicBool,
    timer: AtomicU32,
}

impl Proxy {
    pub(crate) unsafe fn of(plugin: *const clap_plugin) -> Option<&'static Proxy> {
        // SAFETY: the shell's plugins' data is their proxy, alive until destroyed.
        unsafe { plugin.as_ref()?.plugin_data.cast::<Proxy>().as_ref() }
    }

    fn host(&self) -> &clap_host {
        // SAFETY: the host outlives its plugins.
        unsafe { &*self.host }
    }

    unsafe fn host_extension<T>(&self, id: &CStr) -> Option<&T> {
        let host = self.host();
        // SAFETY: the host's own function; the extension is of the id's type.
        unsafe { host.get_extension?(host, id.as_ptr()).cast::<T>().as_ref() }
    }
}

/// Holds the proxy's bound instance for one call: a swap frees the old instance only once no guard holds it.
pub(crate) struct Guard {
    proxy: &'static Proxy,
    bound: *const Bound,
}

impl Guard {
    pub(crate) fn new(proxy: &'static Proxy) -> Self {
        proxy.inflight.fetch_add(1, Ordering::SeqCst);
        let bound = proxy.bound.load(Ordering::SeqCst);
        Self { proxy, bound }
    }

    pub(crate) fn bound(&self) -> &Bound {
        // SAFETY: freed only once no guard holds it.
        unsafe { &*self.bound }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.proxy.inflight.fetch_sub(1, Ordering::Release);
    }
}

macro_rules! proxy_or {
    ($plugin:expr, $default:expr) => {
        // SAFETY: the host passes the shell's plugin.
        match unsafe { Proxy::of($plugin) } {
            Some(proxy) => proxy,
            None => return $default,
        }
    };
}

unsafe extern "C" fn plugin_init(plugin: *const clap_plugin) -> bool {
    let proxy = proxy_or!(plugin, false);
    let bound = proxy.bound.load(Ordering::Acquire);
    // SAFETY: the bound instance, not yet shared.
    let initialized = unsafe {
        let inner = (*bound).plugin();
        inner.init.is_some_and(|init| init(inner))
    };
    if !initialized {
        return false;
    }
    // SAFETY: as above.
    unsafe { (*bound).read_extensions() };
    // SAFETY: the host's timer support, if it has it.
    if let Some(timers) =
        unsafe { proxy.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT) }
    {
        let mut id = CLAP_INVALID_ID;
        // SAFETY: the host's own function.
        if unsafe {
            timers
                .register_timer
                .is_some_and(|register| register(proxy.host, CHECK_PERIOD_MS, &mut id))
        } {
            proxy.timer.store(id, Ordering::Relaxed);
        }
    } else {
        log("the host has no timer support: a main run loop timer looks for reloads");
        start_run_loop_timer();
    }
    PROXIES.lock().unwrap().push(ptr::from_ref(proxy) as usize);
    true
}

unsafe extern "C" fn plugin_destroy(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin, ());
    PROXIES
        .lock()
        .unwrap()
        .retain(|&kept| kept != ptr::from_ref(proxy) as usize);
    let id = proxy.timer.load(Ordering::Relaxed);
    if id != CLAP_INVALID_ID {
        // SAFETY: the host's timer support, which registered it.
        if let Some(timers) =
            unsafe { proxy.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT) }
        {
            // SAFETY: the host's own function.
            unsafe {
                timers
                    .unregister_timer
                    .map(|unregister| unregister(proxy.host, id))
            };
        }
    }
    let bound = proxy.bound.swap(ptr::null_mut(), Ordering::AcqRel);
    // SAFETY: the bound instance, which nothing uses as the host destroys the plugin.
    unsafe {
        let bound = Box::from_raw(bound);
        let inner = bound.plugin();
        if let Some(destroy) = inner.destroy {
            destroy(inner);
        }
        drop(Box::from_raw(ptr::from_ref(proxy).cast_mut()));
    }
}

unsafe extern "C" fn plugin_activate(
    plugin: *const clap_plugin,
    rate: f64,
    min: u32,
    max: u32,
) -> bool {
    let proxy = proxy_or!(plugin, false);
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    let activated = unsafe {
        inner
            .activate
            .is_some_and(|activate| activate(inner, rate, min, max))
    };
    if activated {
        proxy.told.lock().unwrap().activated = Some((rate, min, max));
    }
    activated
}

unsafe extern "C" fn plugin_deactivate(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin, ());
    proxy.told.lock().unwrap().activated = None;
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    unsafe { inner.deactivate.map(|deactivate| deactivate(inner)) };
}

unsafe extern "C" fn plugin_start_processing(plugin: *const clap_plugin) -> bool {
    let proxy = proxy_or!(plugin, false);
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    let started = unsafe { inner.start_processing.is_none_or(|start| start(inner)) };
    proxy.processing.store(started, Ordering::Release);
    started
}

unsafe extern "C" fn plugin_stop_processing(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin, ());
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    unsafe { inner.stop_processing.map(|stop| stop(inner)) };
    proxy.processing.store(false, Ordering::Release);
}

unsafe extern "C" fn plugin_reset(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin, ());
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    unsafe { inner.reset.map(|reset| reset(inner)) };
}

unsafe extern "C" fn plugin_process(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    let proxy = proxy_or!(plugin, CLAP_PROCESS_ERROR);
    // A swapped-out instance stops processing on the audio thread, as CLAP has it, before the new one starts.
    let retire = proxy.retire.swap(ptr::null_mut(), Ordering::AcqRel);
    if !retire.is_null() {
        // SAFETY: the main thread keeps the old instance until it is told it stopped.
        unsafe {
            let old = (*retire).plugin();
            if let Some(stop) = old.stop_processing {
                stop(old);
            }
        }
        proxy.retired.store(true, Ordering::Release);
    }
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    if proxy.pending_start.swap(false, Ordering::AcqRel) {
        // SAFETY: the bound instance's own function, on the audio thread.
        unsafe { inner.start_processing.map(|start| start(inner)) };
    }
    // SAFETY: the bound instance's own function, with the host's block.
    unsafe {
        inner.process.map_or(CLAP_PROCESS_ERROR, |process_block| {
            process_block(inner, process)
        })
    }
}

static TIMER: clap_plugin_timer_support = clap_plugin_timer_support {
    on_timer: Some(plugin_on_timer),
};

unsafe extern "C" fn plugin_get_extension(
    plugin: *const clap_plugin,
    id: *const c_char,
) -> *const c_void {
    let proxy = proxy_or!(plugin, ptr::null());
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: the host passes a nul-terminated id.
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_TIMER_SUPPORT {
        return (&raw const TIMER).cast();
    }
    let guard = Guard::new(proxy);
    for (index, ids) in IDS.iter().enumerate() {
        if ids.contains(&id) && !guard.bound().extensions[index].is_null() {
            return extensions::table(index);
        }
    }
    ptr::null()
}

unsafe extern "C" fn plugin_on_main_thread(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin, ());
    let guard = Guard::new(proxy);
    let inner = guard.bound().plugin();
    // SAFETY: the bound instance's own function.
    unsafe { inner.on_main_thread.map(|call| call(inner)) };
}

unsafe extern "C" fn plugin_on_timer(plugin: *const clap_plugin, id: clap_id) {
    let proxy = proxy_or!(plugin, ());
    if id == proxy.timer.load(Ordering::Relaxed) {
        check_reload();
        return;
    }
    let guard = Guard::new(proxy);
    let bound = guard.bound();
    // SAFETY: the bound instance's timer support, with its own timer.
    if let Some(timer) = unsafe { bound.timer.as_ref() } {
        unsafe { timer.on_timer.map(|on_timer| on_timer(bound.plugin, id)) };
    }
}

// Reloading without the host's timers: a timer on the main run loop, which the host's main thread runs.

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

static RUN_LOOP_TIMER: std::sync::Once = std::sync::Once::new();

fn start_run_loop_timer() {
    RUN_LOOP_TIMER.call_once(|| {
        let period = f64::from(CHECK_PERIOD_MS) / 1000.0;
        // SAFETY: CoreFoundation's functions; the timer stays on the main run loop for the process's life.
        unsafe {
            let timer = CFRunLoopTimerCreate(
                ptr::null(),
                CFAbsoluteTimeGetCurrent() + period,
                period,
                0,
                0,
                on_run_loop_timer,
                ptr::null_mut(),
            );
            CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
        }
    });
}

extern "C" fn on_run_loop_timer(_timer: *mut c_void, _info: *mut c_void) {
    check_reload();
}

// What the host told the editor, which a swap tells the new one.

pub(crate) fn gui_create(proxy: &Proxy, api: *const c_char, floating: bool, created: bool) {
    if created && !api.is_null() {
        proxy.told.lock().unwrap().gui = Some(GuiTold {
            // SAFETY: the host passes a nul-terminated api.
            api: unsafe { CStr::from_ptr(api) }.to_owned(),
            floating,
            scale: None,
            size: None,
            parent: None,
            transient: None,
            title: None,
            shown: false,
        });
    }
}

pub(crate) fn gui_destroy(proxy: &Proxy) {
    proxy.told.lock().unwrap().gui = None;
}

fn with_gui(proxy: &Proxy, change: impl FnOnce(&mut GuiTold)) {
    if let Some(gui) = proxy.told.lock().unwrap().gui.as_mut() {
        change(gui);
    }
}

pub(crate) fn gui_set_scale(proxy: &Proxy, scale: f64, set: bool) {
    if set {
        with_gui(proxy, |gui| gui.scale = Some(scale));
    }
}

pub(crate) fn gui_set_size(proxy: &Proxy, width: u32, height: u32, set: bool) {
    if set {
        with_gui(proxy, |gui| gui.size = Some((width, height)));
    }
}

pub(crate) fn gui_set_parent(proxy: &Proxy, window: *const clap_window, set: bool) {
    if set {
        // SAFETY: the host's window, which it passes for the call; the handle in it outlives the editor.
        let window = unsafe { window.as_ref() }.copied();
        with_gui(proxy, |gui| gui.parent = window);
    }
}

pub(crate) fn gui_set_transient(proxy: &Proxy, window: *const clap_window, set: bool) {
    if set {
        // SAFETY: as above.
        let window = unsafe { window.as_ref() }.copied();
        with_gui(proxy, |gui| gui.transient = window);
    }
}

pub(crate) fn gui_suggest_title(proxy: &Proxy, title: *const c_char) {
    if !title.is_null() {
        // SAFETY: the host passes a nul-terminated title.
        let title = unsafe { CStr::from_ptr(title) }.to_owned();
        with_gui(proxy, |gui| gui.title = Some(title));
    }
}

pub(crate) fn gui_show(proxy: &Proxy, shown: bool) {
    if shown {
        with_gui(proxy, |gui| gui.shown = true);
    }
}

pub(crate) fn gui_hide(proxy: &Proxy, hidden: bool) {
    if hidden {
        with_gui(proxy, |gui| gui.shown = false);
    }
}

// Reloading.

static LAST_CHECK: Mutex<Option<Instant>> = Mutex::new(None);

/// On the main thread: loads the library again where it changed, and swaps every instance.
fn check_reload() {
    {
        let mut last = LAST_CHECK.lock().unwrap();
        if last
            .is_some_and(|last| last.elapsed() < Duration::from_millis(u64::from(CHECK_PERIOD_MS)))
        {
            return;
        }
        *last = Some(Instant::now());
    }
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
        // SAFETY: the proxies the host has not destroyed, on the main thread where it destroys them.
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
    let (Some(a), Some(b)) = (
        old.extension::<clap_plugin_params>(PARAMS),
        new.extension::<clap_plugin_params>(PARAMS),
    ) else {
        return old.extensions[PARAMS].is_null() == new.extensions[PARAMS].is_null();
    };
    // SAFETY: each instance's own functions.
    unsafe {
        let count = |params: &clap_plugin_params, bound: &Bound| {
            params.count.map_or(0, |count| count(bound.plugin))
        };
        let n = count(a, old);
        if n != count(b, new) {
            return false;
        }
        for index in 0..n {
            let mut p: clap_param_info = std::mem::zeroed();
            let mut q: clap_param_info = std::mem::zeroed();
            let got_p = a.get_info.is_some_and(|get| get(old.plugin, index, &mut p));
            let got_q = b.get_info.is_some_and(|get| get(new.plugin, index, &mut q));
            if got_p != got_q
                || p.id != q.id
                || p.flags != q.flags
                || p.min_value != q.min_value
                || p.max_value != q.max_value
                || p.default_value != q.default_value
            {
                return false;
            }
        }
    }
    true
}

unsafe extern "C" fn write_bytes(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    // SAFETY: the shell's stream, over its own vector; the plugin passes `size` readable bytes.
    unsafe {
        let bytes = &mut *(*stream).ctx.cast::<Vec<u8>>();
        bytes.extend_from_slice(std::slice::from_raw_parts(
            buffer.cast::<u8>(),
            size as usize,
        ));
    }
    size as i64
}

struct Reading<'a> {
    bytes: &'a [u8],
    at: usize,
}

unsafe extern "C" fn read_bytes(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    // SAFETY: the shell's stream, over its own bytes; the plugin passes `size` writable bytes.
    unsafe {
        let reading = &mut *(*stream).ctx.cast::<Reading<'_>>();
        let rest = &reading.bytes[reading.at..];
        let n = rest.len().min(size as usize);
        ptr::copy_nonoverlapping(rest.as_ptr(), buffer.cast::<u8>(), n);
        reading.at += n;
        n as i64
    }
}

fn latency(bound: &Bound) -> Option<u32> {
    let latency = bound.extension::<clap_plugin_latency>(LATENCY)?;
    // SAFETY: the instance's own function.
    unsafe { latency.get.map(|get| get(bound.plugin)) }
}

/// Swaps the proxy's instance for one of `image`; false, leaving it as it is, when the new one cannot take its place.
unsafe fn swap(proxy: &Proxy, image: &'static Image) -> bool {
    let old_pointer = proxy.bound.load(Ordering::Acquire);
    // SAFETY: the bound instance, which only this thread swaps.
    let old = unsafe { &*old_pointer };
    // SAFETY: the image's factory, with the host the old instance was made with.
    let inner = unsafe { create(image, proxy.host, &proxy.id) };
    if inner.is_null() {
        log("the new image made no instance");
        return false;
    }
    let mut new = Bound::new(image, inner);
    let destroy = |bound: &Bound| {
        let plugin = bound.plugin();
        // SAFETY: the instance's own function.
        unsafe { plugin.destroy.map(|destroy| destroy(plugin)) };
    };
    // SAFETY: the new instance's own function, then its extensions once initialized.
    if !unsafe { new.plugin().init.is_some_and(|init| init(new.plugin)) } {
        log("the new instance did not initialize");
        destroy(&new);
        return false;
    }
    unsafe { new.read_extensions() };
    if !same_parameters(old, &new) {
        log(
            "the parameters changed, which the host took from the first image: load the plugin again",
        );
        destroy(&new);
        return false;
    }
    // The old instance's state, into the new one.
    if let (Some(save), Some(load)) = (
        old.extension::<clap_plugin_state>(STATE),
        new.extension::<clap_plugin_state>(STATE),
    ) {
        let mut bytes = Vec::<u8>::new();
        let out = clap_ostream {
            ctx: (&raw mut bytes).cast(),
            write: Some(write_bytes),
        };
        // SAFETY: each instance's own functions, with the shell's streams.
        unsafe {
            if save.save.is_some_and(|save| save(old.plugin, &out)) {
                let mut reading = Reading {
                    bytes: &bytes,
                    at: 0,
                };
                let input = clap_istream {
                    ctx: (&raw mut reading).cast(),
                    read: Some(read_bytes),
                };
                if !load.load.is_some_and(|load| load(new.plugin, &input)) {
                    log("the new instance did not take the old one's state");
                }
            }
        }
    }
    let told = proxy.told.lock().unwrap().clone();
    if let Some((rate, min, max)) = told.activated {
        // SAFETY: the new instance's own function.
        if !unsafe {
            new.plugin()
                .activate
                .is_some_and(|activate| activate(new.plugin, rate, min, max))
        } {
            log("the new instance did not activate as the old one was");
            destroy(&new);
            return false;
        }
    }
    let old_latency = latency(old);
    let new_latency = latency(&new);
    // The old editor closes before the old instance goes.
    if told.gui.is_some() {
        if let Some(gui) = old.extension::<clap_plugin_gui>(GUI) {
            // SAFETY: the old instance's own function, on the main thread.
            unsafe { gui.destroy.map(|destroy| destroy(old.plugin)) };
        }
    }

    let processing = proxy.processing.load(Ordering::Acquire);
    if processing {
        proxy.retired.store(false, Ordering::Release);
        proxy.pending_start.store(true, Ordering::Release);
    }
    proxy
        .bound
        .store(Box::into_raw(Box::new(new)), Ordering::SeqCst);
    if processing {
        proxy.retire.store(old_pointer, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(1);
        while !proxy.retired.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        if !proxy
            .retire
            .swap(ptr::null_mut(), Ordering::AcqRel)
            .is_null()
        {
            // No block came: the host is not processing now, and the old instance stops here.
            let plugin = old.plugin();
            // SAFETY: the old instance's own function; no block uses it.
            unsafe { plugin.stop_processing.map(|stop| stop(plugin)) };
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while proxy.inflight.load(Ordering::Acquire) != 0 && Instant::now() < deadline {
        std::thread::yield_now();
    }
    if proxy.inflight.load(Ordering::Acquire) != 0 {
        log("a call kept the old instance; leaving it");
    } else {
        let plugin = old.plugin();
        // SAFETY: the old instance's own functions; nothing uses it now.
        unsafe {
            if told.activated.is_some() {
                plugin.deactivate.map(|deactivate| deactivate(plugin));
            }
            plugin.destroy.map(|destroy| destroy(plugin));
            drop(Box::from_raw(old_pointer));
        }
    }

    // SAFETY: the bound instance, just stored.
    let bound = unsafe { &*proxy.bound.load(Ordering::Acquire) };
    if let (Some(gui_told), Some(gui)) = (told.gui, bound.extension::<clap_plugin_gui>(GUI)) {
        // SAFETY: the new instance's own functions, on the main thread, with what the host told the old one.
        unsafe {
            if gui.create.is_some_and(|create| {
                create(bound.plugin, gui_told.api.as_ptr(), gui_told.floating)
            }) {
                if let Some(scale) = gui_told.scale {
                    gui.set_scale.map(|set| set(bound.plugin, scale));
                }
                if let Some(window) = gui_told.transient {
                    gui.set_transient.map(|set| set(bound.plugin, &window));
                }
                if let Some(title) = &gui_told.title {
                    gui.suggest_title
                        .map(|suggest| suggest(bound.plugin, title.as_ptr()));
                }
                if let Some(window) = gui_told.parent {
                    gui.set_parent.map(|set| set(bound.plugin, &window));
                }
                let (mut width, mut height) = (0, 0);
                if gui
                    .get_size
                    .is_some_and(|get| get(bound.plugin, &mut width, &mut height))
                    && gui_told.size != Some((width, height))
                {
                    if let Some(host_gui) = proxy.host_extension::<clap_host_gui>(CLAP_EXT_GUI) {
                        host_gui
                            .request_resize
                            .map(|request| request(proxy.host, width, height));
                    }
                }
                if gui_told.shown {
                    gui.show.map(|show| show(bound.plugin));
                }
                log(&format!(
                    "editor reopened: parent {}, shown {}",
                    gui_told.parent.is_some(),
                    gui_told.shown
                ));
                // The new editor as the host now has it.
                if let Some(kept) = proxy.told.lock().unwrap().gui.as_mut() {
                    kept.size = Some((width, height));
                }
            } else {
                log("the new instance's editor did not open");
            }
        }
    }
    // SAFETY: the host's own functions, on the main thread.
    unsafe {
        if let Some(params) = proxy.host_extension::<clap_host_params>(CLAP_EXT_PARAMS) {
            params.rescan.map(|rescan| {
                rescan(
                    proxy.host,
                    CLAP_PARAM_RESCAN_VALUES | CLAP_PARAM_RESCAN_TEXT,
                )
            });
        }
        if old_latency != new_latency {
            proxy
                .host()
                .request_restart
                .map(|restart| restart(proxy.host));
        }
    }
    true
}
