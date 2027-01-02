//! The CLAP side of a hot reload shell, the development build `cargo plugframe bundle --hot-reload` makes: a CLAP
//! entry that forwards every call to the plugin's own library, as `cargo build` writes it, and loads that again as it
//! changes, swapping every live instance for one of the new library, which takes the old one's state, activation,
//! processing, editor and what else the host told it. It is no part of the crate's API.
//!
//! The host holds the shell's plugin and extension tables, never the library's, so that what it keeps stays valid across
//! a swap. A swap happens on the main thread, on a timer: the host's where it has timer support, a run loop or thread
//! timer where not. The descriptors are the first library's, which the host scanned. A swap that would change what the
//! host keeps of an instance, its parameters, ports and extensions, or whose new instance does not take the old one's
//! state, is refused: loading the plugin again takes it. A swap is not seamless: the old instance's output stops at a
//! block and the new one's starts, and what the host sends the old one while the new one is made is lost.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError, TryLockError};
use std::time::{Instant, SystemTime};

use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::{
    CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_PARAM_GESTURE_BEGIN, CLAP_EVENT_PARAM_GESTURE_END,
    clap_event_header, clap_event_param_gesture, clap_input_events, clap_output_events,
};
use clap_sys::ext::ambisonic::{CLAP_PORT_AMBISONIC, clap_ambisonic_config};
use clap_sys::ext::audio_ports::{
    CLAP_AUDIO_PORTS_RESCAN_NAMES, CLAP_EXT_AUDIO_PORTS, clap_audio_port_info,
    clap_host_audio_ports, clap_plugin_audio_ports,
};
use clap_sys::ext::audio_ports_activation::clap_plugin_audio_ports_activation;
use clap_sys::ext::audio_ports_config::{clap_audio_ports_config, clap_plugin_audio_ports_config};
use clap_sys::ext::configurable_audio_ports::{
    clap_audio_port_configuration_request, clap_plugin_configurable_audio_ports,
};
use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_host_gui, clap_plugin_gui, clap_window};
use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_host_latency, clap_plugin_latency};
use clap_sys::ext::note_ports::{
    CLAP_EXT_NOTE_PORTS, CLAP_NOTE_PORTS_RESCAN_NAMES, clap_host_note_ports, clap_note_port_info,
    clap_plugin_note_ports,
};
use clap_sys::ext::params::{
    CLAP_EXT_PARAMS, CLAP_PARAM_IS_HIDDEN, CLAP_PARAM_IS_PERIODIC, CLAP_PARAM_RESCAN_INFO,
    CLAP_PARAM_RESCAN_TEXT, CLAP_PARAM_RESCAN_VALUES, clap_host_params, clap_param_info,
    clap_plugin_params,
};
use clap_sys::ext::remote_controls::{
    CLAP_EXT_REMOTE_CONTROLS, clap_host_remote_controls, clap_plugin_remote_controls,
    clap_remote_controls_page,
};
use clap_sys::ext::render::{clap_plugin_render, clap_plugin_render_mode};
use clap_sys::ext::state::clap_plugin_state;
use clap_sys::ext::surround::CLAP_PORT_SURROUND;
use clap_sys::ext::tail::{CLAP_EXT_TAIL, clap_host_tail, clap_plugin_tail};
use clap_sys::ext::timer_support::{
    CLAP_EXT_TIMER_SUPPORT, clap_host_timer_support, clap_plugin_timer_support,
};
use clap_sys::ext::voice_info::{
    CLAP_EXT_VOICE_INFO, clap_host_voice_info, clap_plugin_voice_info, clap_voice_info,
};
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::factory::preset_discovery::{
    CLAP_PRESET_DISCOVERY_FACTORY_ID, CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT,
};
use clap_sys::host::clap_host;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{CLAP_PROCESS_ERROR, clap_process, clap_process_status};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;
use plugframe::wrapper::MainTimer;
use plugframe::wrapper::hot_reload::{
    HOT_RELOAD_PERIOD, Held, Library, NOTICE_SYMBOL, Notice, Retired, Slot,
};

use crate::errors::SwapError;
use crate::mini_curve_display::{
    CLAP_EXT_MINI_CURVE_DISPLAY, CLAP_MINI_CURVE_DISPLAY_AXIS_NAME_CHANGED,
    CLAP_MINI_CURVE_DISPLAY_CURVE_CHANGED, clap_host_mini_curve_display,
    clap_plugin_mini_curve_display,
};
use crate::octave_number::clap_plugin_octave_number;
use crate::project_location::{
    clap_plugin_project_location, clap_project_location_element, elements,
};
use crate::swap_activation::{SWAP_ACTIVATION, SwapActivationTable};

mod extensions;

use extensions::{
    AUDIO_PORTS, AUDIO_PORTS_ACTIVATION, AUDIO_PORTS_CONFIG, CONFIGURABLE_AUDIO_PORTS,
    EXTENSION_COUNT, GUI, IDS, LATENCY, MINI_CURVE_DISPLAY, NOTE_PORTS, OCTAVE_NUMBER, PARAMS,
    PROJECT_LOCATION, REMOTE_CONTROLS, RENDER, STATE, TAIL, VOICE_INFO,
};

pub use plugframe::wrapper::hot_reload::Shell;

/// Exports the CLAP entry of a hot reload shell of the library at `$library`, a plugin named `$name` of `$version`,
/// from the crate `cargo plugframe` writes.
#[doc(hidden)]
#[macro_export]
macro_rules! __hot_reload_shell {
    ($library:expr, $name:expr, $version:expr) => {
        #[unsafe(no_mangle)]
        #[allow(non_upper_case_globals)]
        static clap_entry: $crate::hot_reload::Entry = $crate::hot_reload::entry({
            /// The entry's `init`, with the shell's names.
            ///
            /// # Safety
            ///
            /// `path` is null or a nul-terminated path valid for the call. The shell names a library with a
            /// CLAP entry that follows the CLAP ABI.
            unsafe extern "C" fn init(path: *const ::std::ffi::c_char) -> bool {
                static SHELL: $crate::hot_reload::Shell = $crate::hot_reload::Shell {
                    library: $library,
                    name: $name,
                    version: $version,
                };
                // SAFETY: the host's call, with its argument.
                unsafe { $crate::hot_reload::init(path, &SHELL) }
            }
            init
        });
    };
}

/// The CLAP entry, as the shell's crate exports it.
pub type Entry = clap_plugin_entry;

/// The shell's entry, whose `init` names the shell.
pub const fn entry(init: unsafe extern "C" fn(*const c_char) -> bool) -> Entry {
    clap_plugin_entry {
        clap_version: CLAP_VERSION,
        init: Some(init),
        deinit: Some(entry_deinit),
        get_factory: Some(entry_get_factory),
    }
}

/// Locks `mutex`, whatever a panic left in it: what the shell keeps stays whole between its statements.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A loaded copy of the library, never unloaded.
struct Image {
    generation: u32,
    entry: *const clap_plugin_entry,
    factory: *const clap_plugin_factory,
    /// The library's function that takes its status.
    notice: Notice,
}

// SAFETY: the entry and the factory are the library's statics, which CLAP has called from any thread.
unsafe impl Send for Image {}
// SAFETY: as above.
unsafe impl Sync for Image {}

impl Image {
    fn factory(&self) -> &clap_plugin_factory {
        // SAFETY: the library's static, alive while it is loaded: always.
        unsafe { &*self.factory }
    }

    /// Tells the library its status: its generation, or why `generation` was not swapped in for it.
    fn tell(&self, generation: u32, refusal: Option<&str>) {
        // SAFETY: the library's function, loaded always.
        unsafe { plugframe::wrapper::hot_reload::tell(self.notice, generation, refusal) };
    }
}

/// What the shell keeps of the library: its copies as loaded, and the file they come from.
struct Loaded {
    library: Library,
    images: Vec<&'static Image>,
    /// The path the host passed `init`, which each copy's entry is passed too.
    bundle: CString,
    /// How many `init` calls the host has not yet balanced with `deinit`, as CLAP lets it make several.
    inits: usize,
}

static SHELL: OnceLock<&'static Shell> = OnceLock::new();
static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
/// The first image, whose descriptors the host scanned.
static FIRST: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
/// The image new instances come from.
static CURRENT: AtomicPtr<Image> = AtomicPtr::new(ptr::null_mut());
/// The proxies the host made and has not destroyed.
static PROXIES: Mutex<Vec<ProxyPointer>> = Mutex::new(Vec::new());
/// The timer that looks for a new library where a host has no timer support, from the first such instance until the
/// entry is let go.
static FALLBACK_TIMER: Mutex<Option<FallbackTimer>> = Mutex::new(None);
/// When the library was last looked at; held while it is.
static LAST_LOOK: Mutex<Option<Instant>> = Mutex::new(None);

/// The fallback timer, kept where the entry's `deinit` finds it.
struct FallbackTimer(
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "held for its drop, which stops the timer")
    )]
    MainTimer,
);

// SAFETY: the timer is made on the main thread and dropped as the entry is let go, on whatever thread the host does
// that; one dropped on another thread stops, as `MainTimer` has it, its callback freed on its own thread or never.
unsafe impl Send for FallbackTimer {}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ProxyPointer(*const Proxy);

// SAFETY: a proxy the host has not destroyed, which the main thread alone swaps and destroys.
unsafe impl Send for ProxyPointer {}

fn current_image() -> Option<&'static Image> {
    // SAFETY: images are never freed.
    unsafe { CURRENT.load(Ordering::Acquire).as_ref() }
}

fn first_factory() -> Option<&'static clap_plugin_factory> {
    // SAFETY: images are never freed.
    unsafe { FIRST.load(Ordering::Acquire).as_ref() }.map(Image::factory)
}

/// Loads the next copy of `loaded`'s library, as generation `generation`; none where it does not load.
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
    // SAFETY: a plugframe plugin's `clap_entry` is its CLAP entry, a static of this type.
    let entry = match unsafe { library.get::<*const clap_plugin_entry>(b"clap_entry\0") } {
        Ok(symbol) => *symbol,
        Err(error) => {
            log::warn!("hot reload: the library has no CLAP entry: {error}");
            return None;
        }
    };
    // SAFETY: a plugframe library's function of this name has this type.
    let notice = match unsafe { library.get::<Notice>(NOTICE_SYMBOL) } {
        Ok(symbol) => *symbol,
        Err(error) => {
            log::warn!("hot reload: the library takes no status from the shell: {error}");
            return None;
        }
    };
    // Never unloaded: see `Library`.
    std::mem::forget(library);
    // SAFETY: the library's entry, called as CLAP has it: `init` once, before its factory, with the bundle's path.
    let factory = unsafe {
        let entry = &*entry;
        if !entry.init.is_some_and(|init| init(loaded.bundle.as_ptr())) {
            log::warn!("hot reload: the library's entry did not initialize");
            return None;
        }
        entry
            .get_factory
            .map_or(ptr::null(), |get| get(CLAP_PLUGIN_FACTORY_ID.as_ptr()))
            .cast::<clap_plugin_factory>()
    };
    if factory.is_null() {
        log::warn!("hot reload: the library has no plugin factory");
        return None;
    }
    let image: &'static Image = Box::leak(Box::new(Image {
        generation,
        entry,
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

/// The entry's `init`, with what `__hot_reload_shell!` names.
///
/// # Safety
///
/// `path` is null or nul-terminated, as the host passes it, and `shell.library` names a plugframe plugin's library,
/// whose `clap_entry` the shell calls as a `clap_plugin_entry`.
pub unsafe fn init(path: *const c_char, shell: &'static Shell) -> bool {
    let shell = *SHELL.get_or_init(|| shell);
    plugframe::logging::start(
        shell.name,
        shell.version,
        "plugframe_clap",
        "CLAP hot reload",
    );
    let mut loaded = lock(&LOADED);
    if let Some(loaded) = loaded.as_mut() {
        loaded.inits += 1;
        return true;
    }
    let bundle = if path.is_null() {
        CString::default()
    } else {
        // SAFETY: as the caller says.
        unsafe { CStr::from_ptr(path) }.to_owned()
    };
    let mut first = Loaded {
        library: Library::new(
            PathBuf::from(shell.library),
            ptr::from_ref(&LOADED) as usize,
        ),
        images: Vec::new(),
        bundle,
        inits: 1,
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

/// # Safety
///
/// Pair each call with a successful initialization. Before the last, finish using the shell, including
/// its factories and every instance.
unsafe extern "C" fn entry_deinit() {
    let last = {
        let mut loaded = lock(&LOADED);
        let Some(current) = loaded.as_mut() else {
            return;
        };
        current.inits = current.inits.saturating_sub(1);
        if current.inits > 0 {
            return;
        }
        loaded.take()
    };
    // The timer goes first, so that no tick looks for a build as the images are let go.
    *lock(&FALLBACK_TIMER) = None;
    FIRST.store(ptr::null_mut(), Ordering::Release);
    CURRENT.store(ptr::null_mut(), Ordering::Release);
    for image in last.into_iter().flat_map(|loaded| loaded.images) {
        // SAFETY: each copy's entry, which `load` initialized, let go once as the shell's is.
        if let Some(deinit) = unsafe { (*image.entry).deinit } {
            // SAFETY: as above.
            unsafe { deinit() };
        }
    }
}

static FACTORY: clap_plugin_factory = clap_plugin_factory {
    get_plugin_count: Some(factory_count),
    get_plugin_descriptor: Some(factory_descriptor),
    create_plugin: Some(factory_create),
};

/// # Safety
///
/// The entry is initialized and `id` is null or a nul-terminated string valid for the call.
unsafe extern "C" fn entry_get_factory(id: *const c_char) -> *const c_void {
    if id.is_null() {
        return ptr::null();
    }
    // SAFETY: the host passes a nul-terminated id.
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_PLUGIN_FACTORY_ID {
        return (&raw const FACTORY).cast();
    }
    // The preset-discovery factory is the current library's: its providers are its own, which no swap touches.
    if id == CLAP_PRESET_DISCOVERY_FACTORY_ID || id == CLAP_PRESET_DISCOVERY_FACTORY_ID_COMPAT {
        let Some(image) = current_image() else {
            return ptr::null();
        };
        // SAFETY: the library's entry, initialized, with the host's id.
        return unsafe {
            (*image.entry)
                .get_factory
                .map_or(ptr::null(), |get| get(id.as_ptr()))
        };
    }
    ptr::null()
}

/// # Safety
///
/// Keep the shell initialized while calling its factory.
unsafe extern "C" fn factory_count(_factory: *const clap_plugin_factory) -> u32 {
    let Some(factory) = first_factory() else {
        return 0;
    };
    // SAFETY: the library's own factory.
    unsafe { factory.get_plugin_count.map_or(0, |count| count(factory)) }
}

/// # Safety
///
/// Keep the shell initialized through the last use of the returned descriptor.
unsafe extern "C" fn factory_descriptor(
    _factory: *const clap_plugin_factory,
    index: u32,
) -> *const clap_plugin_descriptor {
    let Some(factory) = first_factory() else {
        return ptr::null();
    };
    // SAFETY: the library's own factory.
    unsafe {
        factory
            .get_plugin_descriptor
            .map_or(ptr::null(), |get| get(factory, index))
    }
}

/// # Safety
///
/// The shell is initialized. The CLAP host outlives the plugin, and `id` is a nul-terminated string
/// valid for the call.
unsafe extern "C" fn factory_create(
    _factory: *const clap_plugin_factory,
    host: *const clap_host,
    id: *const c_char,
) -> *const clap_plugin {
    let Some(image) = current_image() else {
        return ptr::null();
    };
    if id.is_null() || host.is_null() {
        return ptr::null();
    }
    // SAFETY: the host passes a nul-terminated id.
    let id = unsafe { CStr::from_ptr(id) }.to_owned();
    // SAFETY: the library's factory, with the host's arguments.
    let Some(instance) = (unsafe { Instance::create(image, host, &id) }) else {
        return ptr::null();
    };
    // The descriptor is the first library's, as the host scanned it, for the plugin the host asked for.
    let scanned = |descriptor: *const clap_plugin_descriptor| {
        // SAFETY: the first library's descriptors, its statics, each with a nul-terminated id.
        unsafe { descriptor.as_ref() }
            .is_some_and(|d| !d.id.is_null() && unsafe { CStr::from_ptr(d.id) } == id.as_c_str())
    };
    // SAFETY: the first library's factory.
    let descriptor = (0..unsafe { factory_count(ptr::null()) })
        // SAFETY: as above.
        .map(|index| unsafe { factory_descriptor(ptr::null(), index) })
        .find(|&descriptor| scanned(descriptor))
        // SAFETY: the instance's own descriptor, its library's static.
        .unwrap_or(unsafe { (*instance.plugin).desc });
    let proxy = Box::into_raw(Box::new(Proxy {
        plugin: clap_plugin {
            desc: descriptor,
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
        instance: Slot::new(instance),
        told: Mutex::new(Told::default()),
        processing: AtomicBool::new(false),
        retiring: Mutex::new(Vec::new()),
        to_stop: AtomicBool::new(false),
        gestures: Mutex::new(Vec::new()),
        end_gestures: AtomicBool::new(false),
        timer: AtomicU32::new(CLAP_INVALID_ID),
        latency_untold: AtomicBool::new(false),
        swapping: AtomicBool::new(false),
        destroyed: AtomicBool::new(false),
    }));
    // SAFETY: just made, and not yet the host's.
    unsafe {
        (*proxy).plugin.plugin_data = proxy.cast();
        &raw const (*proxy).plugin
    }
}

/// An instance of an image, with the extensions it gives once initialized.
struct Instance {
    /// The copy of the library the instance comes from.
    image: &'static Image,
    plugin: *const clap_plugin,
    extensions: OnceLock<Extensions>,
    /// Whether the instance is activated, which only the main thread changes.
    active: AtomicBool,
    /// Whether the instance is processing, which only the audio thread changes.
    started: AtomicBool,
}

struct Extensions {
    tables: [*const c_void; EXTENSION_COUNT],
    timer: *const clap_plugin_timer_support,
    swap_activation: *const SwapActivationTable,
}

// SAFETY: the instance is a CLAP plugin, which its host calls from the threads CLAP has; the shell calls it as the host
// does, each function from the thread CLAP has it called from.
unsafe impl Send for Instance {}
// SAFETY: as above.
unsafe impl Sync for Instance {}

impl Instance {
    /// An instance of `image`'s plugin `id`, made for `host`, not initialized.
    ///
    /// # Safety
    ///
    /// `host` is the host's, alive while the instance is.
    unsafe fn create(image: &'static Image, host: *const clap_host, id: &CStr) -> Option<Self> {
        let factory = image.factory();
        // SAFETY: the library's factory, with the host's arguments.
        let plugin = unsafe {
            factory
                .create_plugin
                .map_or(ptr::null(), |create| create(factory, host, id.as_ptr()))
        };
        if plugin.is_null() {
            log::warn!("hot reload: {}", SwapError::NoInstance);
            return None;
        }
        Some(Self {
            image,
            plugin,
            extensions: OnceLock::new(),
            active: AtomicBool::new(false),
            started: AtomicBool::new(false),
        })
    }

    fn plugin(&self) -> &clap_plugin {
        // SAFETY: the library's instance, alive until `destroy`.
        unsafe { &*self.plugin }
    }

    /// Initializes the instance and reads its extensions; whether it did.
    fn init(&self) -> bool {
        let plugin = self.plugin();
        // SAFETY: the instance's own function, called once, on the main thread.
        if !unsafe { plugin.init.is_some_and(|init| init(plugin)) } {
            return false;
        }
        let mut tables = [ptr::null(); EXTENSION_COUNT];
        for (table, ids) in tables.iter_mut().zip(IDS) {
            *table = self.query(ids);
        }
        let _ = self.extensions.set(Extensions {
            tables,
            timer: self.query(&[CLAP_EXT_TIMER_SUPPORT]).cast(),
            swap_activation: self.query(&[SWAP_ACTIVATION]).cast(),
        });
        true
    }

    /// The instance's extension of the first of `ids` it has; null for none.
    fn query(&self, ids: &[&CStr]) -> *const c_void {
        let plugin = self.plugin();
        ids.iter()
            .map(|id| {
                // SAFETY: the instance's own function, with a nul-terminated id; CLAP lets a host ask from any thread.
                plugin
                    .get_extension
                    .map_or(ptr::null(), |get| unsafe { get(plugin, id.as_ptr()) })
            })
            .find(|found| !found.is_null())
            .unwrap_or(ptr::null())
    }

    /// The instance's extension of `index`, as `extensions::IDS` has them; null for one it has not. Asked of the
    /// instance where its `init` has not returned yet, as a host asks for the shell's extensions when the instance's
    /// `init` calls it.
    fn extension(&self, index: usize) -> *const c_void {
        match self.extensions.get() {
            Some(extensions) => extensions.tables.get(index).copied().unwrap_or(ptr::null()),
            None => IDS.get(index).map_or(ptr::null(), |ids| self.query(ids)),
        }
    }

    fn extension_ref<T>(&self, index: usize) -> Option<&T> {
        // SAFETY: the instance's extension of this index's type, its library's static.
        unsafe { self.extension(index).cast::<T>().as_ref() }
    }

    fn timer(&self) -> Option<&clap_plugin_timer_support> {
        // SAFETY: as above.
        unsafe { self.extensions.get()?.timer.as_ref() }
    }

    /// On the main thread, not active: marks the instance's next activation as a swap's, which does not tell the host
    /// the latency.
    fn mark_swap_activation(&self) {
        // SAFETY: the instance's extension, its library's static, of the type its id names.
        let table = unsafe {
            self.extensions
                .get()
                .and_then(|extensions| extensions.swap_activation.as_ref())
        };
        if let Some(mark) = table.and_then(|table| table.mark) {
            // SAFETY: the instance's own function, on the main thread, the instance not active.
            unsafe { mark(self.plugin) };
        }
    }

    /// On the main thread: activates the instance as `told`; whether it is.
    fn activate(&self, (rate, min, max): (f64, u32, u32)) -> bool {
        let plugin = self.plugin();
        // SAFETY: the instance's own function, on the main thread.
        let active = unsafe {
            plugin
                .activate
                .is_some_and(|activate| activate(plugin, rate, min, max))
        };
        self.active.store(active, Ordering::Release);
        active
    }

    /// On the main thread: deactivates the instance where it is active.
    fn deactivate(&self) {
        if self.active.swap(false, Ordering::AcqRel) {
            let plugin = self.plugin();
            // SAFETY: the instance's own function, on the main thread.
            unsafe { plugin.deactivate.map(|deactivate| deactivate(plugin)) };
        }
    }

    /// On the audio thread: starts the instance processing where it is not; whether it is.
    fn start(&self) -> bool {
        if self.started.load(Ordering::Acquire) {
            return true;
        }
        let plugin = self.plugin();
        // SAFETY: the instance's own function, on the audio thread.
        let started = unsafe { plugin.start_processing.is_none_or(|start| start(plugin)) };
        self.started.store(started, Ordering::Release);
        started
    }

    /// On the audio thread, or as the host destroys the plugin: stops the instance processing where it is.
    fn stop(&self) {
        if self.started.swap(false, Ordering::AcqRel) {
            let plugin = self.plugin();
            // SAFETY: the instance's own function.
            unsafe { plugin.stop_processing.map(|stop| stop(plugin)) };
        }
    }

    /// On the main thread, with no call under way: ends the instance, stopped and deactivated first where it is not.
    fn destroy(self) {
        self.stop();
        self.deactivate();
        let plugin = self.plugin();
        // SAFETY: the instance's own function, last.
        unsafe { plugin.destroy.map(|destroy| destroy(plugin)) };
    }

    fn latency(&self) -> Option<u32> {
        let latency = self.extension_ref::<clap_plugin_latency>(LATENCY)?;
        // SAFETY: the instance's own function, on the main thread while it is active.
        unsafe { latency.get.map(|get| get(self.plugin)) }
    }

    fn tail(&self) -> Option<u32> {
        let tail = self.extension_ref::<clap_plugin_tail>(TAIL)?;
        // SAFETY: the instance's own function.
        unsafe { tail.get.map(|get| get(self.plugin)) }
    }
}

/// What the host told the instance, which a swap tells the new one.
#[derive(Default, Clone)]
struct Told {
    activated: Option<(f64, u32, u32)>,
    gui: Option<GuiTold>,
    render: Option<clap_plugin_render_mode>,
    /// The ports activated or deactivated, by direction and index: whether active, and the sample size.
    ports: Vec<(bool, u32, bool, u32)>,
    /// The ports' configurations the host applied and selected, the last of each kind, in the order it did.
    configurations: Vec<Configuration>,
    /// The host shows the plugin's curves.
    curves_observed: bool,
    /// Where in its project the host said the plugin is; none before it said.
    location: Option<Vec<clap_project_location_element>>,
    /// The octave number of middle C.
    octave: Option<i8>,
}

/// How the host configured the ports.
#[derive(Clone)]
enum Configuration {
    /// By what it asked of each port.
    Applied(Vec<PortRequest>),
    /// By a configuration of the plugin's list, its id: that leaves what it does not name, as the key's layout.
    Selected(clap_id),
}

impl Told {
    /// Notes `configuration` as the last, in place of the one of its kind before.
    fn configured(&mut self, configuration: Configuration) {
        let kind = std::mem::discriminant(&configuration);
        self.configurations
            .retain(|each| std::mem::discriminant(each) != kind);
        self.configurations.push(configuration);
    }
}

#[derive(Clone)]
struct GuiTold {
    api: CString,
    floating: bool,
    scale: Option<f64>,
    size: Option<(u32, u32)>,
    parent: Option<Window>,
    transient: Option<Window>,
    title: Option<CString>,
    shown: bool,
}

/// A window the host passed, by its handle, which outlives the editor.
#[derive(Clone, Copy)]
struct Window(clap_window);

// SAFETY: a window's handle, which the shell passes on only on the main thread.
unsafe impl Send for Window {}

/// A port configuration the host applied, copied out of the host's request.
#[derive(Clone)]
struct PortRequest {
    is_input: bool,
    port_index: u32,
    channel_count: u32,
    port_type: Option<CString>,
    details: PortDetails,
}

#[derive(Clone)]
enum PortDetails {
    None,
    ChannelMap(Vec<u8>),
    Ambisonic(clap_ambisonic_config),
}

impl PortRequest {
    /// The host's request, copied.
    ///
    /// # Safety
    ///
    /// `request` is a request the host passes, its type and details as CLAP has them.
    unsafe fn copy(request: &clap_audio_port_configuration_request) -> Self {
        // SAFETY: as the caller says.
        let port_type = unsafe { request.port_type.as_ref() }
            .map(|port_type| unsafe { CStr::from_ptr(port_type) }.to_owned());
        let details = match (&port_type, request.port_details.is_null()) {
            (_, true) | (None, _) => PortDetails::None,
            (Some(kind), false) if kind.as_c_str() == CLAP_PORT_SURROUND => {
                // SAFETY: a surround port's details are its channel map, a byte a channel.
                PortDetails::ChannelMap(
                    unsafe {
                        std::slice::from_raw_parts(
                            request.port_details.cast::<u8>(),
                            request.channel_count as usize,
                        )
                    }
                    .to_vec(),
                )
            }
            (Some(kind), false) if kind.as_c_str() == CLAP_PORT_AMBISONIC => {
                // SAFETY: an ambisonic port's details are its configuration.
                PortDetails::Ambisonic(unsafe {
                    *request.port_details.cast::<clap_ambisonic_config>()
                })
            }
            (Some(_), false) => PortDetails::None,
        };
        Self {
            is_input: request.is_input,
            port_index: request.port_index,
            channel_count: request.channel_count,
            port_type,
            details,
        }
    }

    /// The request again, borrowing the copy.
    fn request(&self) -> clap_audio_port_configuration_request {
        clap_audio_port_configuration_request {
            is_input: self.is_input,
            port_index: self.port_index,
            channel_count: self.channel_count,
            port_type: self.port_type.as_ref().map_or(ptr::null(), |t| t.as_ptr()),
            port_details: match &self.details {
                PortDetails::None => ptr::null(),
                PortDetails::ChannelMap(map) => map.as_ptr().cast(),
                PortDetails::Ambisonic(config) => ptr::from_ref(config).cast(),
            },
        }
    }
}

/// The plugin the host holds.
#[repr(C)]
struct Proxy {
    plugin: clap_plugin,
    host: *const clap_host,
    id: CString,
    instance: Slot<Instance>,
    told: Mutex<Told>,
    /// Whether the host started processing, which only the audio thread changes.
    processing: AtomicBool,
    /// Instances swapped out, which the main thread ends once no call holds them and they stopped processing.
    retiring: Mutex<Vec<Retired<Instance>>>,
    /// Whether one of those is processing, to be stopped on the audio thread.
    to_stop: AtomicBool,
    /// The parameters in a gesture the host was told of, which only the thread the host processes on changes.
    gestures: Mutex<Vec<clap_id>>,
    /// Whether to tell the host those gestures ended, as a swap closed the editor they were in.
    end_gestures: AtomicBool,
    /// The host's timer that looks for a new library; `CLAP_INVALID_ID` for none.
    timer: AtomicU32,
    /// A swap changed the latency since the host last activated the plugin, which the host is told as it activates it
    /// again; only the main thread changes it.
    latency_untold: AtomicBool,
    /// Whether a swap of the instance is under way, on the main thread.
    swapping: AtomicBool,
    /// Whether the host destroyed the plugin within that swap, as an event loop the plugin runs lets it: the swap then
    /// calls the host no more, and the look frees the proxy after it.
    destroyed: AtomicBool,
}

impl Proxy {
    /// The shell's proxy of `plugin`.
    ///
    /// # Safety
    ///
    /// `plugin` is null or a plugin the shell made, not destroyed.
    unsafe fn of(plugin: *const clap_plugin) -> Option<&'static Proxy> {
        // SAFETY: as the caller says: a shell's plugin's data is its proxy, alive until destroyed.
        unsafe { plugin.as_ref()?.plugin_data.cast::<Proxy>().as_ref() }
    }

    /// The instance now, held for a call.
    fn hold(&self) -> Held<'_, Instance> {
        self.instance.hold()
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        lock(&self.told)
    }

    fn host(&self) -> &clap_host {
        // SAFETY: the host outlives its plugins.
        unsafe { &*self.host }
    }

    fn destroyed(&self) -> bool {
        self.destroyed.load(Ordering::Relaxed)
    }

    /// The host's extension of `id`, of type `T`; none once the host destroyed the plugin, as it may be gone too.
    ///
    /// # Safety
    ///
    /// `T` is the type of the extension `id` names.
    unsafe fn host_extension<T>(&self, id: &CStr) -> Option<&T> {
        if self.destroyed() {
            return None;
        }
        let host = self.host();
        // SAFETY: the host's own function; the extension is of the id's type, as the caller says.
        unsafe { host.get_extension?(host, id.as_ptr()).cast::<T>().as_ref() }
    }

    /// On the audio thread: stops the swapped-out instances that are processing.
    fn stop_retired(&self) {
        if !self.to_stop.load(Ordering::Acquire) {
            return;
        }
        // The main thread holds it only to add or end one; a block that finds it held leaves the stop to the next.
        if let Ok(retiring) = self.retiring.try_lock() {
            for retired in retiring.iter() {
                retired.get().stop();
            }
            self.to_stop.store(false, Ordering::Release);
        }
    }

    /// On the main thread: ends the swapped-out instances no call holds and none processes; every one where `all`, as
    /// the host destroys the plugin.
    fn end_retired(&self, all: bool) {
        // Taken out under the lock and ended outside it, which the audio thread's stop takes. One not started is not
        // started again: only the instance in the slot is.
        let ending: Vec<_> = {
            let mut retiring = lock(&self.retiring);
            let (ending, kept) = retiring
                .drain(..)
                .partition(|retired| all || !retired.get().started.load(Ordering::Acquire));
            *retiring = kept;
            ending
        };
        let mut held = Vec::new();
        for retired in ending {
            match retired.take() {
                Ok(instance) => instance.destroy(),
                // A call holds it: not as the host destroys the plugin, which it does with no call under way.
                Err(retired) => held.push(retired),
            }
        }
        if !held.is_empty() {
            lock(&self.retiring).extend(held);
            // A block that held one may have started it while it was out of the list, where the stop did not find it.
            self.to_stop.store(true, Ordering::Release);
        }
    }
}

/// Calls a function of a CLAP table where the table has it.
macro_rules! call {
    ($function:expr, $($argument:expr),*) => {
        if let Some(function) = $function {
            function($($argument),*);
        }
    };
}

macro_rules! proxy_or {
    ($plugin:expr) => {
        proxy_or!($plugin, ())
    };
    ($plugin:expr, $default:expr) => {
        // SAFETY: the host passes the shell's plugin.
        match unsafe { Proxy::of($plugin) } {
            Some(proxy) => proxy,
            None => return $default,
        }
    };
}

/// # Safety
///
/// Initialize a newly created shell plugin once on the main thread, with its host still alive.
unsafe extern "C" fn plugin_init(plugin: *const clap_plugin) -> bool {
    let proxy = proxy_or!(plugin, false);
    let instance = proxy.hold();
    if !instance.init() {
        return false;
    }
    // The gestures a host has open at once are each a parameter's: space for all of them, so that the audio thread
    // keeps them without allocating.
    let parameters = instance
        .extension_ref::<clap_plugin_params>(PARAMS)
        // SAFETY: the instance's own function, initialized.
        .and_then(|params| unsafe { params.count.map(|count| count(instance.plugin)) })
        .unwrap_or(0);
    lock(&proxy.gestures).reserve(parameters as usize);
    drop(instance);
    // SAFETY: the host's timer support, if it has it.
    let timers = unsafe { proxy.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT) };
    let mut id = CLAP_INVALID_ID;
    // SAFETY: the host's own function, on the main thread.
    let registered = timers.is_some_and(|timers| unsafe {
        timers.register_timer.is_some_and(|register| {
            register(
                proxy.host,
                HOT_RELOAD_PERIOD.as_millis().try_into().unwrap_or(u32::MAX),
                &mut id,
            )
        })
    });
    if registered {
        proxy.timer.store(id, Ordering::Relaxed);
    } else {
        let mut fallback = lock(&FALLBACK_TIMER);
        if fallback.is_none() {
            log::info!(
                "hot reload: the host has no timer for the plugin; a timer of the shell looks for builds"
            );
            *fallback = MainTimer::start(HOT_RELOAD_PERIOD, Box::new(tick)).map(FallbackTimer);
        }
    }
    lock(&PROXIES).push(ProxyPointer(ptr::from_ref(proxy)));
    true
}

/// # Safety
///
/// Destroy the shell plugin once on the main thread, inactive and with no call in flight. Neither
/// the plugin nor its extensions may be used afterward.
unsafe extern "C" fn plugin_destroy(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin);
    lock(&PROXIES).retain(|&kept| kept != ProxyPointer(ptr::from_ref(proxy)));
    let id = proxy.timer.load(Ordering::Relaxed);
    if id != CLAP_INVALID_ID {
        // SAFETY: the host's timer support, which registered it.
        let timers =
            unsafe { proxy.host_extension::<clap_host_timer_support>(CLAP_EXT_TIMER_SUPPORT) };
        if let Some(timers) = timers {
            // SAFETY: the host's own function, on the main thread.
            unsafe {
                timers
                    .unregister_timer
                    .map(|unregister| unregister(proxy.host, id))
            };
        }
    }
    if proxy.swapping.load(Ordering::Relaxed) {
        proxy.destroyed.store(true, Ordering::Relaxed);
        return;
    }
    // SAFETY: the shell's own box, which the host lets go with no call under way, nor a swap.
    unsafe { free(proxy) };
}

/// Frees `proxy` and ends its instances.
///
/// # Safety
///
/// On the main thread, `proxy` is one `factory_create` made, which nothing uses after this call.
unsafe fn free(proxy: *const Proxy) {
    // SAFETY: as the caller says.
    unsafe { (*proxy).end_retired(true) };
    // SAFETY: as above.
    let proxy = unsafe { Box::from_raw(proxy.cast_mut()) };
    if let Some(instance) = proxy.instance.into_inner() {
        instance.destroy();
    }
}

/// # Safety
///
/// Activate an initialized, inactive shell plugin on the main thread with a valid CLAP sample rate
/// and block size range.
unsafe extern "C" fn plugin_activate(
    plugin: *const clap_plugin,
    rate: f64,
    min: u32,
    max: u32,
) -> bool {
    let proxy = proxy_or!(plugin, false);
    let activated = proxy.hold().activate((rate, min, max));
    if activated {
        proxy.told().activated = Some((rate, min, max));
        if proxy.latency_untold.swap(false, Ordering::AcqRel) {
            // SAFETY: the host's own function, on the main thread, as it activates the plugin, when CLAP lets a plugin
            // tell it the latency changed; the extension of the type its id names.
            unsafe {
                if let Some(latency) = proxy.host_extension::<clap_host_latency>(CLAP_EXT_LATENCY) {
                    call!(latency.changed, proxy.host);
                }
            }
        }
    }
    activated
}

/// # Safety
///
/// Deactivate an active shell plugin on the main thread after processing has stopped.
unsafe extern "C" fn plugin_deactivate(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin);
    proxy.told().activated = None;
    proxy.hold().deactivate();
    proxy.end_retired(false);
}

/// # Safety
///
/// On the audio thread, `plugin` is an active shell plugin that has yet to start or has stopped.
unsafe extern "C" fn plugin_start_processing(plugin: *const clap_plugin) -> bool {
    let proxy = proxy_or!(plugin, false);
    let started = proxy.hold().start();
    proxy.processing.store(started, Ordering::Release);
    started
}

/// # Safety
///
/// On the audio thread, `plugin` is a live shell plugin that started processing successfully.
unsafe extern "C" fn plugin_stop_processing(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin);
    proxy.processing.store(false, Ordering::Release);
    proxy.hold().stop();
    // Every instance stops before the host deactivates the plugin, those swapped out too.
    for retired in lock(&proxy.retiring).iter() {
        retired.get().stop();
    }
    proxy.to_stop.store(false, Ordering::Release);
}

/// # Safety
///
/// Reset an active shell plugin on the audio thread outside a process call.
unsafe extern "C" fn plugin_reset(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin);
    let instance = proxy.hold();
    let inner = instance.plugin();
    // SAFETY: the instance's own function.
    unsafe { inner.reset.map(|reset| reset(inner)) };
}

/// The host's output events, through which the shell sees the gestures the plugin begins and ends.
struct Outputs<'a> {
    list: clap_output_events,
    host: *const clap_output_events,
    gestures: Option<MutexGuard<'a, Vec<clap_id>>>,
}

impl<'a> Outputs<'a> {
    /// The host's `host` for `proxy`, through which it is first told of the gestures a swap ended. Its list's context
    /// is set where it stays, by `list`.
    fn new(proxy: &'a Proxy, host: *const clap_output_events) -> Self {
        // Only the thread the host processes on takes it, but for `plugin_init` before.
        let mut gestures = proxy.gestures.try_lock().ok();
        if let Some(open) = gestures.as_deref_mut()
            && proxy.end_gestures.swap(false, Ordering::AcqRel)
        {
            for &param_id in open.iter() {
                let end = clap_event_param_gesture {
                    header: clap_event_header {
                        size: size_of::<clap_event_param_gesture>() as u32,
                        time: 0,
                        space_id: CLAP_CORE_EVENT_SPACE_ID,
                        type_: CLAP_EVENT_PARAM_GESTURE_END,
                        flags: 0,
                    },
                    param_id,
                };
                // SAFETY: the host's list, for the call, with an event of its size.
                unsafe { push(host, &end.header) };
            }
            open.clear();
        }
        Self {
            list: clap_output_events {
                ctx: ptr::null_mut(),
                try_push: Some(outputs_push),
            },
            host,
            gestures,
        }
    }

    /// The list to give the plugin, whose context is this, where it stays for the call.
    fn list(&mut self) -> *const clap_output_events {
        self.list.ctx = ptr::from_mut(self).cast();
        &raw const self.list
    }
}

/// Pushes `event` to `list`; whether it took it.
///
/// # Safety
///
/// `list` is null or the host's, alive for the call, and `event` an event of the size its header says.
unsafe fn push(list: *const clap_output_events, event: *const clap_event_header) -> bool {
    // SAFETY: as the caller says.
    unsafe {
        list.as_ref()
            .and_then(|list| list.try_push)
            .is_some_and(|try_push| try_push(list, event))
    }
}

/// # Safety
///
/// `list` is this call's shell output list, with exclusive access to its context. The event is readable
/// and aligned for the CLAP event type and size its header gives.
unsafe extern "C" fn outputs_push(
    list: *const clap_output_events,
    event: *const clap_event_header,
) -> bool {
    // SAFETY: the shell's list, which the plugin passes back for the call, its context the outputs it is of.
    let outputs = unsafe { &mut *(*list).ctx.cast::<Outputs<'_>>() };
    // SAFETY: the plugin passes an event with its header.
    if let (Some(open), Some(header)) = (outputs.gestures.as_deref_mut(), unsafe { event.as_ref() })
        && header.space_id == CLAP_CORE_EVENT_SPACE_ID
        && (header.type_ == CLAP_EVENT_PARAM_GESTURE_BEGIN
            || header.type_ == CLAP_EVENT_PARAM_GESTURE_END)
    {
        // SAFETY: a gesture event, of the gesture's type.
        let param_id = unsafe { (*event.cast::<clap_event_param_gesture>()).param_id };
        if header.type_ == CLAP_EVENT_PARAM_GESTURE_BEGIN {
            // Within the capacity `plugin_init` reserved, for a plugin whose gestures are its parameters'.
            if !open.contains(&param_id) && open.len() < open.capacity() {
                open.push(param_id);
            }
        } else {
            open.retain(|&id| id != param_id);
        }
    }
    // SAFETY: the host's list, for the call.
    unsafe { push(outputs.host, event) }
}

/// # Safety
///
/// On the audio thread, `plugin` is a shell plugin processing audio. The block, buffers and event
/// lists follow CLAP's access and lifetime rules for the call.
unsafe extern "C" fn plugin_process(
    plugin: *const clap_plugin,
    process: *const clap_process,
) -> clap_process_status {
    let proxy = proxy_or!(plugin, CLAP_PROCESS_ERROR);
    // SAFETY: the host passes its block, alive for the call.
    let Some(block) = (unsafe { process.as_ref() }) else {
        return CLAP_PROCESS_ERROR;
    };
    proxy.stop_retired();
    let instance = proxy.hold();
    // An instance swapped in starts processing on the audio thread, as CLAP has it, at its first block.
    if proxy.processing.load(Ordering::Acquire) && !instance.start() {
        return CLAP_PROCESS_ERROR;
    }
    let mut outputs = Outputs::new(proxy, block.out_events);
    let mut block = *block;
    block.out_events = outputs.list();
    let inner = instance.plugin();
    // SAFETY: the instance's own function, with the host's block, its output through the shell's list.
    unsafe {
        inner
            .process
            .map_or(CLAP_PROCESS_ERROR, |process| process(inner, &block))
    }
}

/// # Safety
///
/// `plugin` is a live shell plugin. Pass valid CLAP event lists on the audio thread if active or the
/// main thread otherwise, outside a process call.
unsafe extern "C" fn params_flush(
    plugin: *const clap_plugin,
    input: *const clap_input_events,
    output: *const clap_output_events,
) {
    let proxy = proxy_or!(plugin);
    let instance = proxy.hold();
    let Some(flush) = instance
        .extension_ref::<clap_plugin_params>(PARAMS)
        .and_then(|params| params.flush)
    else {
        return;
    };
    let mut outputs = Outputs::new(proxy, output);
    // SAFETY: the instance's own function, with the host's events, its output through the shell's list.
    unsafe { flush(instance.plugin, input, outputs.list()) };
}

static TIMER: clap_plugin_timer_support = clap_plugin_timer_support {
    on_timer: Some(plugin_on_timer),
};

/// # Safety
///
/// `plugin` is a live shell plugin. `id` is null or a nul-terminated string valid for the call.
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
    let instance = proxy.hold();
    IDS.iter()
        .position(|ids| ids.contains(&id))
        .filter(|&index| !instance.extension(index).is_null())
        .map_or(ptr::null(), extensions::table)
}

/// # Safety
///
/// Call on the main thread with a live, initialized shell plugin.
unsafe extern "C" fn plugin_on_main_thread(plugin: *const clap_plugin) {
    let proxy = proxy_or!(plugin);
    let instance = proxy.hold();
    let inner = instance.plugin();
    // SAFETY: the instance's own function, on the main thread.
    unsafe { inner.on_main_thread.map(|call| call(inner)) };
}

/// # Safety
///
/// Call on the main thread with a live shell plugin and the id of a timer it registered.
unsafe extern "C" fn plugin_on_timer(plugin: *const clap_plugin, id: clap_id) {
    let proxy = proxy_or!(plugin);
    if id == proxy.timer.load(Ordering::Relaxed) {
        tick();
        return;
    }
    let instance = proxy.hold();
    if let Some(on_timer) = instance.timer().and_then(|timer| timer.on_timer) {
        // SAFETY: the instance's own function, for a timer it registered with the host.
        unsafe { on_timer(instance.plugin, id) };
    }
}

// What the host told the instance, which a swap tells the new one.

fn render_set(proxy: &Proxy, mode: clap_plugin_render_mode, set: bool) {
    if set {
        proxy.told().render = Some(mode);
    }
}

fn audio_ports_activation_set_active(
    proxy: &Proxy,
    is_input: bool,
    port_index: u32,
    is_active: bool,
    sample_size: u32,
    set: bool,
) {
    if set {
        let mut told = proxy.told();
        told.ports
            .retain(|&(input, index, _, _)| (input, index) != (is_input, port_index));
        told.ports
            .push((is_input, port_index, is_active, sample_size));
    }
}

fn configurable_audio_ports_apply_configuration(
    proxy: &Proxy,
    requests: *const clap_audio_port_configuration_request,
    count: u32,
    applied: bool,
) {
    if !applied || (requests.is_null() && count > 0) {
        return;
    }
    let requests = if count == 0 {
        &[][..]
    } else {
        // SAFETY: the host passes `count` requests.
        unsafe { std::slice::from_raw_parts(requests, count as usize) }
    };
    // SAFETY: the host's requests, as CLAP has them.
    let copied = requests
        .iter()
        .map(|request| unsafe { PortRequest::copy(request) });
    let copied = copied.collect();
    proxy.told().configured(Configuration::Applied(copied));
}

fn audio_ports_config_select(proxy: &Proxy, id: clap_id, selected: bool) {
    if selected {
        proxy.told().configured(Configuration::Selected(id));
    }
}

fn mini_curve_display_set_observed(proxy: &Proxy, observed: bool) {
    proxy.told().curves_observed = observed;
}

fn project_location_set(
    proxy: &Proxy,
    path: *const clap_project_location_element,
    num_elements: u32,
) {
    // SAFETY: the host passes null or `num_elements` elements, for its call.
    let location = unsafe { elements(path, num_elements) }.to_vec();
    proxy.told().location = Some(location);
}

fn octave_number_set_note60_octave(proxy: &Proxy, octave_number: i8) {
    proxy.told().octave = Some(octave_number);
}

fn gui_create(proxy: &Proxy, api: *const c_char, floating: bool, created: bool) {
    if created && !api.is_null() {
        proxy.told().gui = Some(GuiTold {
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

fn gui_destroy(proxy: &Proxy) {
    proxy.told().gui = None;
}

fn with_gui(proxy: &Proxy, change: impl FnOnce(&mut GuiTold)) {
    if let Some(gui) = proxy.told().gui.as_mut() {
        change(gui);
    }
}

fn gui_set_scale(proxy: &Proxy, scale: f64, set: bool) {
    if set {
        with_gui(proxy, |gui| gui.scale = Some(scale));
    }
}

fn gui_set_size(proxy: &Proxy, width: u32, height: u32, set: bool) {
    if set {
        with_gui(proxy, |gui| gui.size = Some((width, height)));
    }
}

fn gui_set_parent(proxy: &Proxy, window: *const clap_window, set: bool) {
    if set {
        // SAFETY: the host's window, passed for the call; its handle outlives the editor.
        let window = unsafe { window.as_ref() }.copied().map(Window);
        with_gui(proxy, |gui| gui.parent = window);
    }
}

fn gui_set_transient(proxy: &Proxy, window: *const clap_window, set: bool) {
    if set {
        // SAFETY: as above.
        let window = unsafe { window.as_ref() }.copied().map(Window);
        with_gui(proxy, |gui| gui.transient = window);
    }
}

fn gui_suggest_title(proxy: &Proxy, title: *const c_char) {
    if !title.is_null() {
        // SAFETY: the host passes a nul-terminated title.
        let title = unsafe { CStr::from_ptr(title) }.to_owned();
        with_gui(proxy, |gui| gui.title = Some(title));
    }
}

fn gui_show(proxy: &Proxy, shown: bool) {
    if shown {
        with_gui(proxy, |gui| gui.shown = true);
    }
}

fn gui_hide(proxy: &Proxy, hidden: bool) {
    if hidden {
        with_gui(proxy, |gui| gui.shown = false);
    }
}

// Reloading.

/// On the main thread, every period: looks at the library.
fn tick() {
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
/// `build` gives, if any; nothing within `HOT_RELOAD_PERIOD` of the last look.
fn look(build: impl FnOnce() -> Option<&'static Image>) {
    // A look within a look, as an editor that runs the event loop while it opens lets another instance's timer tick,
    // leaves the swaps to the one under way.
    let mut last = match LAST_LOOK.try_lock() {
        Ok(last) => last,
        Err(TryLockError::Poisoned(last)) => last.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if last.is_some_and(|last| last.elapsed() < HOT_RELOAD_PERIOD) {
        return;
    }
    *last = Some(Instant::now());
    let proxies = lock(&PROXIES).clone();
    for &ProxyPointer(proxy) in &proxies {
        // SAFETY: a proxy the host has not destroyed, on the main thread, where it destroys them.
        unsafe { (*proxy).end_retired(false) };
    }
    let Some(image) = build() else {
        return;
    };
    let began = Instant::now();
    let mut swapped = 0;
    let mut kept = Vec::new();
    // Looked for anew after each swap, within which the host may destroy plugins and make others, of the old library.
    let next = |kept: &[ProxyPointer]| {
        lock(&PROXIES).iter().copied().find(|pointer| {
            // SAFETY: as above.
            let proxy = unsafe { &*pointer.0 };
            !ptr::eq(proxy.hold().image, image) && !kept.contains(pointer)
        })
    };
    while let Some(pointer) = next(&kept) {
        // SAFETY: as above; one destroyed within its swap is freed after it, below.
        let proxy = unsafe { &*pointer.0 };
        proxy.swapping.store(true, Ordering::Relaxed);
        // SAFETY: as above.
        let result = unsafe { swap(proxy, image) };
        proxy.swapping.store(false, Ordering::Relaxed);
        if proxy.destroyed() {
            // SAFETY: the host destroyed it, and the swap that kept it is over.
            unsafe { free(proxy) };
            continue;
        }
        match result {
            Ok(()) => swapped += 1,
            Err(why) => {
                log::warn!("hot reload: an instance keeps the library it has: {why}");
                // The library the instance runs, whose editor shows it: instances may run different generations, as
                // one that did not activate kept an older one.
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

/// What changed between two instances that the host is to be told of.
#[derive(Default)]
struct Changes {
    parameter_info: bool,
    audio_port_names: bool,
    note_port_names: bool,
    remote_controls: bool,
}

/// What of `old` and `new` the host keeps, compared: the changes to tell it of, or why it cannot take them.
fn compare(old: &Instance, new: &Instance) -> Result<Changes, SwapError> {
    let has = |instance: &Instance| {
        (0..EXTENSION_COUNT)
            .map(|index| !instance.extension(index).is_null())
            .collect::<Vec<_>>()
    };
    if has(old) != has(new) || old.timer().is_some() != new.timer().is_some() {
        return Err(SwapError::Extensions);
    }
    let mut changes = Changes::default();
    // SAFETY: each instance's own functions, on the main thread, initialized.
    unsafe {
        changes.parameter_info = compare_parameters(old, new)?;
        changes.audio_port_names = compare_audio_ports(old, new)?;
        compare_configurations(old, new)?;
        changes.note_port_names = compare_note_ports(old, new)?;
        changes.remote_controls = !same_remote_controls(old, new);
    }
    Ok(changes)
}

/// Whether the parameters' names or the flags CLAP lets change did; an error where what the host keeps changed.
///
/// # Safety
///
/// On the main thread, both instances initialized.
unsafe fn compare_parameters(old: &Instance, new: &Instance) -> Result<bool, SwapError> {
    let (Some(a), Some(b)) = (
        old.extension_ref::<clap_plugin_params>(PARAMS),
        new.extension_ref::<clap_plugin_params>(PARAMS),
    ) else {
        return Ok(false);
    };
    let count = |params: &clap_plugin_params, instance: &Instance| {
        // SAFETY: the instance's own function.
        params
            .count
            .map_or(0, |count| unsafe { count(instance.plugin) })
    };
    let n = count(a, old);
    if n != count(b, new) {
        return Err(SwapError::ParameterCount);
    }
    let info = |params: &clap_plugin_params, instance: &Instance, index| {
        // SAFETY: zeroed, a parameter's info is all numbers, pointers and arrays of them.
        let mut info: clap_param_info = unsafe { std::mem::zeroed() };
        // SAFETY: the instance's own function, writing the info.
        let got = params
            .get_info
            .is_some_and(|get| unsafe { get(instance.plugin, index, &mut info) });
        got.then_some(info)
    };
    // What CLAP lets a plugin change without a restart: the name, the module, periodic and hidden.
    let free = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_PERIODIC;
    let mut renamed = false;
    for index in 0..n {
        match (info(a, old, index), info(b, new, index)) {
            (None, None) => {}
            (Some(p), Some(q))
                if p.id == q.id
                    && p.flags & !free == q.flags & !free
                    && p.min_value == q.min_value
                    && p.max_value == q.max_value
                    && p.default_value == q.default_value =>
            {
                renamed |= p.name != q.name || p.module != q.module || p.flags != q.flags;
            }
            _ => return Err(SwapError::Parameter),
        }
    }
    Ok(renamed)
}

/// Whether the audio ports' names changed; an error where anything else of them did.
///
/// # Safety
///
/// On the main thread, both instances initialized.
unsafe fn compare_audio_ports(old: &Instance, new: &Instance) -> Result<bool, SwapError> {
    let (Some(a), Some(b)) = (
        old.extension_ref::<clap_plugin_audio_ports>(AUDIO_PORTS),
        new.extension_ref::<clap_plugin_audio_ports>(AUDIO_PORTS),
    ) else {
        return Ok(false);
    };
    let mut renamed = false;
    for is_input in [true, false] {
        let count = |ports: &clap_plugin_audio_ports, instance: &Instance| {
            // SAFETY: the instance's own function.
            ports
                .count
                .map_or(0, |count| unsafe { count(instance.plugin, is_input) })
        };
        let n = count(a, old);
        if n != count(b, new) {
            return Err(SwapError::AudioPortCount);
        }
        let info = |ports: &clap_plugin_audio_ports, instance: &Instance, index| {
            // SAFETY: zeroed, a port's info is all numbers, pointers and arrays of them.
            let mut info: clap_audio_port_info = unsafe { std::mem::zeroed() };
            // SAFETY: the instance's own function, writing the info.
            let got = ports
                .get
                .is_some_and(|get| unsafe { get(instance.plugin, index, is_input, &mut info) });
            got.then_some(info)
        };
        let kind = |info: &clap_audio_port_info| {
            // SAFETY: a port's type is null or a nul-terminated string the plugin keeps.
            unsafe { info.port_type.as_ref() }.map(|kind| unsafe { CStr::from_ptr(kind) })
        };
        for index in 0..n {
            match (info(a, old, index), info(b, new, index)) {
                (None, None) => {}
                (Some(p), Some(q))
                    if p.id == q.id
                        && p.flags == q.flags
                        && p.channel_count == q.channel_count
                        && p.in_place_pair == q.in_place_pair
                        && kind(&p) == kind(&q) =>
                {
                    renamed |= p.name != q.name;
                }
                _ => return Err(SwapError::AudioPort),
            }
        }
    }
    Ok(renamed)
}

/// An error where the list of the audio ports' configurations changed, of which the host may select one it read before.
///
/// # Safety
///
/// On the main thread, both instances initialized.
unsafe fn compare_configurations(old: &Instance, new: &Instance) -> Result<(), SwapError> {
    let (Some(a), Some(b)) = (
        old.extension_ref::<clap_plugin_audio_ports_config>(AUDIO_PORTS_CONFIG),
        new.extension_ref::<clap_plugin_audio_ports_config>(AUDIO_PORTS_CONFIG),
    ) else {
        return Ok(());
    };
    let count = |configurations: &clap_plugin_audio_ports_config, instance: &Instance| {
        // SAFETY: the instance's own function.
        configurations
            .count
            .map_or(0, |count| unsafe { count(instance.plugin) })
    };
    let info = |configurations: &clap_plugin_audio_ports_config, instance: &Instance, index| {
        // SAFETY: zeroed, a configuration is all numbers, flags, pointers and arrays of them.
        let mut info: clap_audio_ports_config = unsafe { std::mem::zeroed() };
        // SAFETY: the instance's own function, writing the configuration.
        let got = configurations
            .get
            .is_some_and(|get| unsafe { get(instance.plugin, index, &mut info) });
        got.then_some(info)
    };
    let kind = |kind: *const c_char| {
        // SAFETY: a port's type is null or a nul-terminated string the plugin keeps.
        (!kind.is_null()).then(|| unsafe { CStr::from_ptr(kind) })
    };
    let n = count(a, old);
    let same = n == count(b, new)
        && (0..n).all(|index| match (info(a, old, index), info(b, new, index)) {
            (None, None) => true,
            (Some(p), Some(q)) => {
                p.id == q.id
                    && p.name == q.name
                    && p.input_port_count == q.input_port_count
                    && p.output_port_count == q.output_port_count
                    && p.has_main_input == q.has_main_input
                    && p.main_input_channel_count == q.main_input_channel_count
                    && kind(p.main_input_port_type) == kind(q.main_input_port_type)
                    && p.has_main_output == q.has_main_output
                    && p.main_output_channel_count == q.main_output_channel_count
                    && kind(p.main_output_port_type) == kind(q.main_output_port_type)
            }
            _ => false,
        });
    same.then_some(()).ok_or(SwapError::AudioPortsConfig)
}

/// Whether the note ports' names changed; an error where anything else of them did.
///
/// # Safety
///
/// On the main thread, both instances initialized.
unsafe fn compare_note_ports(old: &Instance, new: &Instance) -> Result<bool, SwapError> {
    let (Some(a), Some(b)) = (
        old.extension_ref::<clap_plugin_note_ports>(NOTE_PORTS),
        new.extension_ref::<clap_plugin_note_ports>(NOTE_PORTS),
    ) else {
        return Ok(false);
    };
    let mut renamed = false;
    for is_input in [true, false] {
        let count = |ports: &clap_plugin_note_ports, instance: &Instance| {
            // SAFETY: the instance's own function.
            ports
                .count
                .map_or(0, |count| unsafe { count(instance.plugin, is_input) })
        };
        let n = count(a, old);
        if n != count(b, new) {
            return Err(SwapError::NotePortCount);
        }
        let info = |ports: &clap_plugin_note_ports, instance: &Instance, index| {
            // SAFETY: zeroed, a port's info is all numbers and arrays of them.
            let mut info: clap_note_port_info = unsafe { std::mem::zeroed() };
            // SAFETY: the instance's own function, writing the info.
            let got = ports
                .get
                .is_some_and(|get| unsafe { get(instance.plugin, index, is_input, &mut info) });
            got.then_some(info)
        };
        for index in 0..n {
            match (info(a, old, index), info(b, new, index)) {
                (None, None) => {}
                (Some(p), Some(q))
                    if p.id == q.id
                        && p.supported_dialects == q.supported_dialects
                        && p.preferred_dialect == q.preferred_dialect =>
                {
                    renamed |= p.name != q.name;
                }
                _ => return Err(SwapError::NotePort),
            }
        }
    }
    Ok(renamed)
}

/// Whether `old` and `new` have the same pages of remote controls.
///
/// # Safety
///
/// On the main thread, both instances initialized.
unsafe fn same_remote_controls(old: &Instance, new: &Instance) -> bool {
    let pages = |instance: &Instance| {
        let controls = instance.extension_ref::<clap_plugin_remote_controls>(REMOTE_CONTROLS)?;
        // SAFETY: the instance's own function.
        let count = controls
            .count
            .map_or(0, |count| unsafe { count(instance.plugin) });
        let page = |index| {
            // SAFETY: zeroed, a page is all numbers, a flag and arrays of them.
            let mut page: clap_remote_controls_page = unsafe { std::mem::zeroed() };
            let got = controls.get.is_some_and(|get| {
                // SAFETY: the instance's own function, writing the page.
                unsafe { get(instance.plugin, index, &mut page) }
            });
            got.then_some((
                page.section_name,
                page.page_id,
                page.page_name,
                page.param_ids,
                page.is_for_preset,
            ))
        };
        Some((0..count).map(page).collect::<Vec<_>>())
    };
    pages(old) == pages(new)
}

fn voice_info(instance: &Instance) -> Option<(u32, u32, u64)> {
    let voices = instance.extension_ref::<clap_plugin_voice_info>(VOICE_INFO)?;
    let mut info = clap_voice_info {
        voice_count: 0,
        voice_capacity: 0,
        flags: 0,
    };
    // SAFETY: the instance's own function, writing the info.
    unsafe { voices.get?(instance.plugin, &mut info) }.then_some((
        info.voice_count,
        info.voice_capacity,
        info.flags,
    ))
}

/// # Safety
///
/// `stream` is the shell's output stream with exclusive access to its vector. For a nonzero write,
/// `buffer` supplies `size` readable bytes outside the vector for the call.
unsafe extern "C" fn write_bytes(
    stream: *const clap_ostream,
    buffer: *const c_void,
    size: u64,
) -> i64 {
    let Ok(len) = usize::try_from(size) else {
        return -1;
    };
    if len == 0 {
        return 0;
    }
    if buffer.is_null() {
        return -1;
    }
    // SAFETY: the shell's stream, over its own vector; the plugin passes `size` readable bytes, not null.
    unsafe {
        let bytes = &mut *(*stream).ctx.cast::<Vec<u8>>();
        bytes.extend_from_slice(std::slice::from_raw_parts(buffer.cast::<u8>(), len));
    }
    i64::try_from(size).unwrap_or(-1)
}

struct Reading<'a> {
    bytes: &'a [u8],
    at: usize,
}

/// # Safety
///
/// `stream` is the shell's input stream with exclusive access to its cursor. `buffer` is non-null and
/// writable for `size` bytes, disjoint from the stream's input.
unsafe extern "C" fn read_bytes(
    stream: *const clap_istream,
    buffer: *mut c_void,
    size: u64,
) -> i64 {
    // SAFETY: the shell's stream, over its own bytes; the plugin passes `size` writable bytes.
    unsafe {
        let reading = &mut *(*stream).ctx.cast::<Reading<'_>>();
        let rest = reading.bytes.get(reading.at..).unwrap_or_default();
        let n = rest.len().min(usize::try_from(size).unwrap_or(usize::MAX));
        ptr::copy_nonoverlapping(rest.as_ptr(), buffer.cast::<u8>(), n);
        reading.at += n;
        i64::try_from(n).unwrap_or(-1)
    }
}

/// Carries `old`'s state to `new`; whether `new` took it.
fn carry_state(old: &Instance, new: &Instance) -> bool {
    let (Some(save), Some(load)) = (
        old.extension_ref::<clap_plugin_state>(STATE)
            .and_then(|state| state.save),
        new.extension_ref::<clap_plugin_state>(STATE)
            .and_then(|state| state.load),
    ) else {
        return true;
    };
    let mut bytes = Vec::<u8>::new();
    let output = clap_ostream {
        ctx: (&raw mut bytes).cast(),
        write: Some(write_bytes),
    };
    // SAFETY: the old instance's own function, with the shell's stream, on the main thread.
    if !unsafe { save(old.plugin, &output) } {
        return false;
    }
    let mut reading = Reading {
        bytes: &bytes,
        at: 0,
    };
    let input = clap_istream {
        ctx: (&raw mut reading).cast(),
        read: Some(read_bytes),
    };
    // SAFETY: the new instance's own function, with the shell's stream, on the main thread.
    unsafe { load(new.plugin, &input) }
}

/// Tells `new` what the host told the instance it replaces, before it is activated: on the main thread, as CLAP has
/// each of these for an instance not active.
fn tell(new: &Instance, told: &Told) {
    // SAFETY: the new instance's own functions, on the main thread, before it is activated.
    unsafe {
        if let (Some(mode), Some(set)) = (
            told.render,
            new.extension_ref::<clap_plugin_render>(RENDER)
                .and_then(|render| render.set),
        ) {
            set(new.plugin, mode);
        }
        let apply = new
            .extension_ref::<clap_plugin_configurable_audio_ports>(CONFIGURABLE_AUDIO_PORTS)
            .and_then(|ports| ports.apply_configuration);
        let select = new
            .extension_ref::<clap_plugin_audio_ports_config>(AUDIO_PORTS_CONFIG)
            .and_then(|configurations| configurations.select);
        if let (true, Some(set_observed)) = (
            told.curves_observed,
            new.extension_ref::<clap_plugin_mini_curve_display>(MINI_CURVE_DISPLAY)
                .and_then(|display| display.set_observed),
        ) {
            set_observed(new.plugin, true);
        }
        for configuration in &told.configurations {
            match (configuration, apply, select) {
                (Configuration::Applied(requests), Some(apply), _) => {
                    let requests: Vec<_> = requests.iter().map(PortRequest::request).collect();
                    apply(new.plugin, requests.as_ptr(), requests.len() as u32);
                }
                (&Configuration::Selected(id), _, Some(select)) => {
                    select(new.plugin, id);
                }
                _ => {}
            }
        }
        if let Some(set_active) = new
            .extension_ref::<clap_plugin_audio_ports_activation>(AUDIO_PORTS_ACTIVATION)
            .and_then(|activation| activation.set_active)
        {
            for &(is_input, index, active, sample_size) in &told.ports {
                set_active(new.plugin, is_input, index, active, sample_size);
            }
        }
        if let (Some(octave), Some(set)) = (
            told.octave,
            new.extension_ref::<clap_plugin_octave_number>(OCTAVE_NUMBER)
                .and_then(|octave| octave.set_note60_octave),
        ) {
            set(new.plugin, octave);
        }
        if let (Some(location), Some(set)) = (
            &told.location,
            new.extension_ref::<clap_plugin_project_location>(PROJECT_LOCATION)
                .and_then(|location| location.set),
        ) {
            set(new.plugin, location.as_ptr(), location.len() as u32);
        }
    }
}

/// Makes `instance`'s editor as the host had the one it replaces.
fn reopen_editor(proxy: &Proxy, instance: &Instance, told: &GuiTold) {
    let Some(gui) = instance.extension_ref::<clap_plugin_gui>(GUI) else {
        return;
    };
    let plugin = instance.plugin;
    // SAFETY: the new instance's own functions, on the main thread, told what the host told the old one, in the order
    // CLAP has.
    unsafe {
        if !gui
            .create
            .is_some_and(|create| create(plugin, told.api.as_ptr(), told.floating))
        {
            log::warn!("hot reload: the new instance's editor did not open");
            proxy.told().gui = None;
            return;
        }
        if let Some(scale) = told.scale {
            call!(gui.set_scale, plugin, scale);
        }
        if let Some(Window(window)) = told.transient {
            call!(gui.set_transient, plugin, &window);
        }
        if let Some(title) = &told.title {
            call!(gui.suggest_title, plugin, title.as_ptr());
        }
        if let Some(Window(window)) = told.parent {
            call!(gui.set_parent, plugin, &window);
        }
        // A size the host gave a resizable editor stays; another editor takes its own.
        if let Some((width, height)) = told.size
            && gui.can_resize.is_some_and(|can| can(plugin))
        {
            call!(gui.set_size, plugin, width, height);
        }
        let (mut width, mut height) = (0, 0);
        if gui
            .get_size
            .is_some_and(|get| get(plugin, &mut width, &mut height))
            && told.size != Some((width, height))
        {
            if let Some(host_gui) = proxy.host_extension::<clap_host_gui>(CLAP_EXT_GUI) {
                call!(host_gui.request_resize, proxy.host, width, height);
            }
            with_gui(proxy, |gui| gui.size = Some((width, height)));
        }
        if told.shown {
            call!(gui.show, plugin);
        }
    }
}

/// Swaps `proxy`'s instance for one of `image`, on the main thread; why not, leaving it as it is, where the new one
/// cannot take its place. One the host destroys within it is the look's to free.
///
/// # Safety
///
/// On the main thread, `proxy` not destroyed.
unsafe fn swap(proxy: &Proxy, image: &'static Image) -> Result<(), SwapError> {
    // SAFETY: the image's factory, with the host the old instance was made with.
    let new =
        unsafe { Instance::create(image, proxy.host, &proxy.id) }.ok_or(SwapError::NoInstance)?;
    if !new.init() {
        new.destroy();
        return Err(SwapError::NotInitialized);
    }
    // Here and below, a new instance whose host is gone goes no further: it tells the host of what it is told.
    if proxy.destroyed() {
        new.destroy();
        return Ok(());
    }
    // Told first what the host told the old one, the ports' configuration among it, which their info follows.
    let told = proxy.told().clone();
    tell(&new, &told);
    let old = proxy.hold();
    let changes = match compare(&old, &new) {
        Ok(changes) => changes,
        Err(why) => {
            new.destroy();
            return Err(why);
        }
    };
    if !carry_state(&old, &new) {
        new.destroy();
        return Err(SwapError::State);
    }
    if proxy.destroyed() {
        new.destroy();
        return Ok(());
    }
    if let Some(activation) = told.activated {
        new.mark_swap_activation();
        if !new.activate(activation) {
            new.destroy();
            return Err(SwapError::NotActivated);
        }
    }
    let latency_changed = told.activated.is_some() && old.latency() != new.latency();
    let tail_changed = old.tail() != new.tail();
    let voices_changed = voice_info(&old) != voice_info(&new);
    if proxy.destroyed() {
        new.destroy();
        return Ok(());
    }
    // The old editor closes before the old instance goes, its gestures with it.
    let gui = proxy.told().gui.clone();
    if gui.is_some()
        && let Some(destroy) = old
            .extension_ref::<clap_plugin_gui>(GUI)
            .and_then(|gui| gui.destroy)
    {
        // SAFETY: the old instance's own function, on the main thread.
        unsafe { destroy(old.plugin) };
    }
    drop(old);

    {
        // The old instance is among the retiring as it leaves the slot, so that a stop of the host's finds it either
        // there or in the slot; a block that started it as it left, it stops at the next, as stop() does nothing to one
        // not started.
        let mut retiring = lock(&proxy.retiring);
        retiring.push(proxy.instance.replace(new));
        proxy.to_stop.store(true, Ordering::Release);
    }
    let gestures_open = !lock(&proxy.gestures).is_empty();
    proxy.end_gestures.store(true, Ordering::Release);
    proxy.end_retired(false);

    let instance = proxy.hold();
    if let Some(gui) = &gui {
        reopen_editor(proxy, &instance, gui);
    }
    drop(instance);
    // SAFETY: the host's own functions, on the main thread, with the extensions of the types their ids name.
    unsafe {
        if let Some(params) = proxy.host_extension::<clap_host_params>(CLAP_EXT_PARAMS) {
            let info = if changes.parameter_info {
                CLAP_PARAM_RESCAN_INFO
            } else {
                0
            };
            let flags = CLAP_PARAM_RESCAN_VALUES | CLAP_PARAM_RESCAN_TEXT | info;
            call!(params.rescan, proxy.host, flags);
            // The gestures' ends go out at the next flush or block, which a host not processing gives on request.
            if gestures_open && !proxy.destroyed() {
                call!(params.request_flush, proxy.host);
            }
        }
        let audio_ports = proxy.host_extension::<clap_host_audio_ports>(CLAP_EXT_AUDIO_PORTS);
        if let (true, Some(ports)) = (changes.audio_port_names, audio_ports) {
            call!(ports.rescan, proxy.host, CLAP_AUDIO_PORTS_RESCAN_NAMES);
        }
        let note_ports = proxy.host_extension::<clap_host_note_ports>(CLAP_EXT_NOTE_PORTS);
        if let (true, Some(ports)) = (changes.note_port_names, note_ports) {
            call!(ports.rescan, proxy.host, CLAP_NOTE_PORTS_RESCAN_NAMES);
        }
        let controls = proxy.host_extension::<clap_host_remote_controls>(CLAP_EXT_REMOTE_CONTROLS);
        if let (true, Some(controls)) = (changes.remote_controls, controls) {
            call!(controls.changed, proxy.host);
        }
        let tail = proxy.host_extension::<clap_host_tail>(CLAP_EXT_TAIL);
        if let (true, Some(tail)) = (tail_changed, tail) {
            call!(tail.changed, proxy.host);
        }
        let voices = proxy.host_extension::<clap_host_voice_info>(CLAP_EXT_VOICE_INFO);
        if let (true, Some(voices)) = (voices_changed, voices) {
            call!(voices.changed, proxy.host);
        }
        let curves =
            proxy.host_extension::<clap_host_mini_curve_display>(CLAP_EXT_MINI_CURVE_DISPLAY);
        if let (true, Some(curves)) = (told.curves_observed, curves) {
            let flags =
                CLAP_MINI_CURVE_DISPLAY_CURVE_CHANGED | CLAP_MINI_CURVE_DISPLAY_AXIS_NAME_CHANGED;
            call!(curves.changed, proxy.host, flags);
        }
        // The host is told the new latency as it activates the plugin again, which it is asked to.
        if latency_changed && !proxy.destroyed() {
            proxy.latency_untold.store(true, Ordering::Release);
            call!(proxy.host().request_restart, proxy.host);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::mem::ManuallyDrop;
    use std::ptr::NonNull;

    use clack_plugin::entry::DefaultPluginFactory as _;
    use clack_plugin::host::HostInfo;
    use clack_plugin::plugin::PluginInstance;
    use plugframe::{Layout, Parameter, Parameters, Plugin, PluginError, Setup, StateKind};

    use super::*;
    use crate::ClapPlugin;
    use crate::plugin::Clap;
    use crate::testing::{GAIN, HOST, Passing};

    const FIRST_BUILD: u8 = 0;
    const NEXT_BUILD: u8 = 1;
    const WITH_ANOTHER_LAYOUT: u8 = 2;
    const REFUSING_THE_STATE: u8 = 3;

    /// A build of one plugin.
    struct Build<const KIND: u8>;

    thread_local! {
        /// The builds of the instances the test made, and how many of the instances live.
        static MADE: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static LIVING: Cell<usize> = const { Cell::new(0) };
        /// What the host does as an instance of the next build is made, and each time it is next told to read the
        /// parameters again, the last first.
        static ON_MADE: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
        static ON_RESCAN: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
        /// Whether the host is gone, and whether it was called since.
        static GONE: Cell<bool> = const { Cell::new(false) };
        static CALLED_GONE: Cell<bool> = const { Cell::new(false) };
    }

    impl<const KIND: u8> Drop for Build<KIND> {
        fn drop(&mut self) {
            LIVING.set(LIVING.get() - 1);
        }
    }

    impl<const KIND: u8> Plugin for Build<KIND> {
        const NAME: &'static str = "Build";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        const LAYOUTS: &'static [Layout] = if KIND == WITH_ANOTHER_LAYOUT {
            &[Layout::Stereo, Layout::Mono, Layout::Quad]
        } else {
            &[Layout::Stereo, Layout::Mono]
        };
        type Processor = Passing;

        fn new() -> Self {
            MADE.with_borrow_mut(|made| made.push(KIND));
            LIVING.set(LIVING.get() + 1);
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
    }

    impl<const KIND: u8> ClapPlugin for Build<KIND> {
        const ID: &'static str = "dev.plugframe.test.build";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    /// # Safety
    ///
    /// `host` is the test's, a static.
    unsafe extern "C" fn create<const KIND: u8>(
        _factory: *const clap_plugin_factory,
        host: *const clap_host,
        _id: *const c_char,
    ) -> *const clap_plugin {
        let host = NonNull::new(host.cast_mut()).expect("the shell gives its host");
        let descriptor = Box::leak(Box::new(Clap::<Build<KIND>>::get_descriptor()));
        // The plugin's `destroy` frees what the instance holds.
        ManuallyDrop::new(PluginInstance::new::<Clap<Build<KIND>>>(
            // SAFETY: as the caller says.
            unsafe { HostInfo::from_raw(host) },
            descriptor,
            Clap::<Build<KIND>>::new_shared,
            Clap::<Build<KIND>>::new_main_thread,
        ))
        .as_raw()
    }

    extern "C" fn untold(_generation: u32, _refusal: *const c_char) {}

    /// The library of a build, as loaded.
    fn image<const KIND: u8>() -> &'static Image {
        Box::leak(Box::new(Image {
            generation: u32::from(KIND),
            entry: ptr::null(),
            factory: Box::leak(Box::new(clap_plugin_factory {
                get_plugin_count: None,
                get_plugin_descriptor: None,
                create_plugin: Some(create::<KIND>),
            })),
            notice: untold,
        }))
    }

    /// # Safety
    ///
    /// `id` is writable.
    unsafe extern "C" fn register(_host: *const clap_host, _period: u32, id: *mut clap_id) -> bool {
        // SAFETY: the shell passes its id to write.
        unsafe { *id = 1 };
        true
    }

    extern "C" fn rescan(_host: *const clap_host, _flags: u32) {
        CALLED_GONE.set(CALLED_GONE.get() || GONE.get());
        let act = ON_RESCAN.with_borrow_mut(Vec::pop);
        if let Some(act) = act {
            act();
        }
    }

    /// # Safety
    ///
    /// `id` is nul-terminated.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        static TIMERS: clap_host_timer_support = clap_host_timer_support {
            register_timer: Some(register),
            unregister_timer: None,
        };
        static PARAMETERS: clap_host_params = clap_host_params {
            rescan: Some(rescan),
            clear: None,
            request_flush: None,
        };
        CALLED_GONE.set(CALLED_GONE.get() || GONE.get());
        // SAFETY: the shell and the plugin ask with a nul-terminated id.
        match unsafe { CStr::from_ptr(id) } {
            id if id == CLAP_EXT_TIMER_SUPPORT => (&raw const TIMERS).cast(),
            id if id == CLAP_EXT_PARAMS => (&raw const PARAMETERS).cast(),
            _ => ptr::null(),
        }
    }

    static READING_HOST: clap_host = clap_host {
        get_extension: Some(extension),
        ..HOST
    };

    /// Loads the first build, for a test that has the shell's statics to itself while it holds the guard.
    fn shell() -> MutexGuard<'static, ()> {
        static ALONE: Mutex<()> = Mutex::new(());
        let alone = lock(&ALONE);
        CURRENT.store(
            ptr::from_ref(image::<FIRST_BUILD>()).cast_mut(),
            Ordering::Release,
        );
        alone
    }

    /// A plugin the host makes of the shell.
    fn plugin() -> *const clap_plugin {
        // SAFETY: the shell's own functions, as a host calls them on the test's thread, its main thread.
        unsafe {
            let plugin = factory_create(
                ptr::null(),
                &READING_HOST,
                c"dev.plugframe.test.build".as_ptr(),
            );
            assert!(!plugin.is_null());
            assert!(plugin_init(plugin));
            plugin
        }
    }

    /// The generation of the library `plugin`'s instance is of.
    fn generation(plugin: *const clap_plugin) -> u8 {
        // SAFETY: a plugin the shell made, not destroyed.
        let proxy = unsafe { Proxy::of(plugin) }.expect("the shell's plugin");
        proxy.hold().image.generation as u8
    }

    /// Looks at the library, whose period is over, as `image` is its new build.
    fn look_at(image: &'static Image) {
        *lock(&LAST_LOOK) = None;
        look(|| Some(image));
    }

    #[test]
    fn a_build_that_does_not_fit_what_the_host_keeps_or_the_state_is_not_swapped_in() {
        let _alone = shell();
        let plugin = plugin();
        for refused in [
            image::<WITH_ANOTHER_LAYOUT>(),
            image::<REFUSING_THE_STATE>(),
        ] {
            look_at(refused);
            assert_eq!(generation(plugin), FIRST_BUILD, "{}", refused.generation);
        }
        look_at(image::<NEXT_BUILD>());
        assert_eq!(generation(plugin), NEXT_BUILD);
        // SAFETY: the shell's plugin, destroyed once.
        unsafe { plugin_destroy(plugin) };
        assert_eq!(LIVING.get(), 0);
    }

    #[test]
    fn a_host_may_destroy_and_make_plugins_and_look_again_within_a_swap() {
        thread_local! {
            static MADE_WITHIN: Cell<*const clap_plugin> = const { Cell::new(ptr::null()) };
            static LOOKED_WITHIN: Cell<bool> = const { Cell::new(false) };
        }
        let _alone = shell();
        // Told by the new instance, as it takes the state, and by the shell, once that is in place.
        for (told_before, running) in [(0, FIRST_BUILD), (1, NEXT_BUILD)] {
            CURRENT.store(
                ptr::from_ref(image::<FIRST_BUILD>()).cast_mut(),
                Ordering::Release,
            );
            let (swapped, waiting) = (plugin(), plugin());
            ON_RESCAN.set(vec![Box::new(move || {
                assert_eq!(generation(swapped), running);
                // The period may be over within a swap.
                if let Ok(mut last) = LAST_LOOK.try_lock() {
                    *last = None;
                }
                look(|| {
                    LOOKED_WITHIN.set(true);
                    None
                });
                for plugin in [waiting, swapped] {
                    // SAFETY: the shell's plugins, each destroyed once.
                    unsafe { plugin_destroy(plugin) };
                }
                MADE_WITHIN.set(plugin());
            })]);
            for _ in 0..told_before {
                ON_RESCAN.with_borrow_mut(|acts| acts.push(Box::new(|| ())));
            }
            look_at(image::<NEXT_BUILD>());
            assert!(!LOOKED_WITHIN.get());
            let made = MADE_WITHIN.get();
            assert_eq!(generation(made), NEXT_BUILD);
            assert_eq!(
                MADE.take(),
                [
                    FIRST_BUILD,
                    FIRST_BUILD,
                    NEXT_BUILD,
                    FIRST_BUILD,
                    NEXT_BUILD
                ],
                "none for the plugin destroyed before its turn"
            );
            // SAFETY: as above.
            unsafe { plugin_destroy(made) };
            assert_eq!(LIVING.get(), 0);
        }
    }

    #[test]
    fn a_host_that_destroyed_the_plugin_within_a_swap_is_called_no_more() {
        let _alone = shell();
        // As the new instance is made, and as the host is told by it and by the shell.
        for told_before in [None, Some(0), Some(1)] {
            let plugin = plugin();
            let destroy = Box::new(move || {
                // SAFETY: the shell's plugin, destroyed once.
                unsafe { plugin_destroy(plugin) };
                GONE.set(told_before.is_some());
            });
            match told_before {
                // The new instance may still ask for the host's extensions, as it is not yet made.
                None => {
                    ON_MADE.set(Some(destroy));
                    ON_RESCAN.set(vec![Box::new(|| CALLED_GONE.set(true))]);
                }
                Some(told_before) => {
                    ON_RESCAN.set(vec![destroy]);
                    for _ in 0..told_before {
                        ON_RESCAN.with_borrow_mut(|acts| acts.push(Box::new(|| ())));
                    }
                }
            }
            look_at(image::<NEXT_BUILD>());
            GONE.set(false);
            assert!(!CALLED_GONE.get(), "{told_before:?}");
            assert_eq!(LIVING.get(), 0, "{told_before:?}");
            CURRENT.store(
                ptr::from_ref(image::<FIRST_BUILD>()).cast_mut(),
                Ordering::Release,
            );
        }
    }
}
