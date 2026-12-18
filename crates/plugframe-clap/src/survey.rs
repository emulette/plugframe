//! The host survey's CLAP lines: what the host gives the plugin, raw. On the temporary `host-survey` branch only.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use clack_extensions::track_info::TrackInfo;
use clack_plugin::events::UnknownEvent;
use clack_plugin::events::event_types::TransportEvent;
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::host::HostSharedHandle;
use clack_plugin::prelude::InputEvents;

/// Logs a CLAP survey line for the instance at `instance`.
macro_rules! line {
    ($instance:expr, $($what:tt)*) => {
        plugframe::survey::line("CLAP", $instance, format_args!($($what)*))
    };
}
pub(crate) use line;

/// Logs a CLAP survey line with no log installed too, for the factories a host's scanner calls.
macro_rules! line_without_log {
    ($instance:expr, $($what:tt)*) => {
        plugframe::survey::line_without_log("CLAP", $instance, format_args!($($what)*))
    };
}
pub(crate) use line_without_log;

/// Every extension id clap-sys 0.6.0 names, the drafts' and the compatibility ids among them, and REAPER's.
const EXTENSIONS: [&CStr; 57] = [
    c"clap.ambisonic/3",
    c"clap.ambisonic.draft/3",
    c"clap.audio-ports",
    c"clap.audio-ports-activation/2",
    c"clap.audio-ports-config",
    c"clap.audio-ports-config-info/1",
    c"clap.background-activation/1",
    c"clap.background-progress/1",
    c"clap.background-state-context/1",
    c"clap.configurable-audio-ports/1",
    c"clap.context-menu/1",
    c"clap.context-menu.draft/0",
    c"clap.event-registry",
    c"clap.extensible-audio-ports/1",
    c"clap.flush-events/1",
    c"clap.gain-adjustment-metering/0",
    c"clap.gui",
    c"clap.latency",
    c"clap.log",
    c"clap.mini-curve-display/3",
    c"clap.note-name",
    c"clap.note-ports",
    c"clap.octave-number/1",
    c"clap.params",
    c"clap.params-origin/1",
    c"clap.param-hovered/1",
    c"clap.param-indication/4",
    c"clap.param-indication.draft/4",
    c"clap.posix-fd-support",
    c"clap.preset-load/2",
    c"clap.preset-load.draft/2",
    c"clap.project-location/2",
    c"clap.remote-controls/2",
    c"clap.remote-controls.draft/2",
    c"clap.render",
    c"clap.resource-directory/1",
    c"clap.scratch-memory/1",
    c"clap.state",
    c"clap.state-context/2",
    c"clap.surround/4",
    c"clap.surround.draft/4",
    c"clap.tail",
    c"clap.thread-check",
    c"clap.thread-pool",
    c"clap.timer-support",
    c"clap.track-info/1",
    c"clap.track-info.draft/1",
    c"clap.transport-control/2",
    c"clap.triggers/1",
    c"clap.tuning/2",
    c"clap.undo/4",
    c"clap.undo_context/4",
    c"clap.undo_delta/4",
    c"clap.voice-info",
    c"clap.webview/3",
    c"clap.preset-discovery",
    REAPER_EXTENSION,
];

const REAPER_EXTENSION: &CStr = c"cockos.reaper_extension";

/// The extension `id` the host gives, as a pointer; null for none.
fn extension(host: HostSharedHandle<'_>, id: &CStr) -> *const c_void {
    let raw = host.as_raw();
    match raw.get_extension {
        // SAFETY: the host's function, called with the host it belongs to and a nul-terminated id.
        Some(get_extension) => unsafe { get_extension(raw, id.as_ptr()) },
        None => std::ptr::null(),
    }
}

/// The host's strings and the extensions it gives, as the plugin is made.
pub(crate) fn host(instance: usize, host: HostSharedHandle<'_>) {
    let version = host.clap_version();
    line!(
        instance,
        "host: name {:?}, vendor {:?}, url {:?}, version {:?}, clap {}.{}.{}",
        host.name(),
        host.vendor(),
        host.url(),
        host.version(),
        version.major,
        version.minor,
        version.revision
    );
    let mut given = String::new();
    let mut not = String::new();
    for id in EXTENSIONS {
        let list = if extension(host, id).is_null() {
            &mut not
        } else {
            &mut given
        };
        let _ = write!(list, " {}", id.to_string_lossy());
    }
    line!(instance, "host extensions given:{given}");
    line!(instance, "host extensions not given:{not}");
}

/// REAPER's `reaper_plugin_info_t`, as far as the plugin reads it.
#[repr(C)]
struct ReaperPluginInfo {
    caller_version: c_int,
    hwnd_main: *mut c_void,
    register: Option<unsafe extern "C" fn(*const c_char, *mut c_void) -> c_int>,
    get_func: Option<unsafe extern "C" fn(*const c_char) -> *mut c_void>,
}

/// What REAPER tells of where the plugin is, at `when`: the parent track's and take's name and GUID, the project's
/// name, the track's channels and the index in the chain. Nothing for another host.
pub(crate) fn reaper(instance: usize, host: HostSharedHandle<'_>, when: &str) {
    let info = extension(host, REAPER_EXTENSION).cast::<ReaperPluginInfo>();
    if info.is_null() {
        return;
    }
    // SAFETY: REAPER gives its `reaper_plugin_info_t`, which lives as long as the host.
    let info = unsafe { &*info };
    let Some(get_func) = info.get_func else {
        line!(instance, "reaper {when}: no GetFunc");
        return;
    };
    // SAFETY: REAPER's function, given a nul-terminated name.
    let function = |name: &CStr| unsafe { get_func(name.as_ptr()) };
    let context = function(c"clap_get_reaper_context");
    if context.is_null() {
        line!(instance, "reaper {when}: no clap_get_reaper_context");
        return;
    }
    type Context = unsafe extern "C" fn(*const c_void, c_int) -> *mut c_void;
    // SAFETY: REAPER's `clap_get_reaper_context` has this signature (reaper_plugin.h).
    let context: Context = unsafe { std::mem::transmute(context) };
    let raw = std::ptr::from_ref(host.as_raw()).cast::<c_void>();
    // SAFETY: the host this plugin was made with, and a selector reaper_plugin.h names.
    let sel = |sel: c_int| unsafe { context(raw, sel) };
    let (track, take, project, channels, index) = (sel(1), sel(2), sel(3), sel(5), sel(6));
    let text = |function_name: &CStr, object: *mut c_void, key: &CStr| -> Option<String> {
        if object.is_null() {
            return None;
        }
        let found = function(function_name);
        if found.is_null() {
            return None;
        }
        type GetSet = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_char, bool) -> bool;
        // SAFETY: the `GetSet…_String` functions have this signature (reaper_plugin_functions.h).
        let get_set: GetSet = unsafe { std::mem::transmute(found) };
        let mut buffer = [0 as c_char; 4096];
        // SAFETY: REAPER's object, a nul-terminated key and a buffer as big as "NeedBig" asks, read only.
        let read = unsafe { get_set(object, key.as_ptr(), buffer.as_mut_ptr(), false) };
        read.then(|| {
            // SAFETY: REAPER writes a nul-terminated string within the buffer.
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        })
    };
    // 'u' instantiating via undo, 'U' updating via undo, 'P' loading a preset, 0 otherwise
    // (reaper_plugin_functions.h, get_config_var).
    let load_context = {
        let found = function(c"get_config_var");
        if found.is_null() {
            None
        } else {
            type GetConfigVar = unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void;
            // SAFETY: `get_config_var` has this signature (reaper_plugin_functions.h).
            let get: GetConfigVar = unsafe { std::mem::transmute(found) };
            let mut size: c_int = 0;
            // SAFETY: a nul-terminated name and a place for the size.
            let value = unsafe { get(c"__fx_loadstate_ctx".as_ptr(), &mut size) };
            // SAFETY: REAPER answers with a pointer to `size` bytes, a char here.
            (!value.is_null() && size >= 1).then(|| unsafe { *value.cast::<u8>() })
        }
    };
    line!(
        instance,
        "reaper {when}: load context {:?}, track {:?} {:?}, take {:?} {:?}, project {:?} {:?}, track channels {}, chain index {}",
        load_context.map(char::from),
        text(c"GetSetMediaTrackInfo_String", track, c"P_NAME"),
        text(c"GetSetMediaTrackInfo_String", track, c"GUID"),
        text(c"GetSetMediaItemTakeInfo_String", take, c"P_NAME"),
        text(c"GetSetMediaItemTakeInfo_String", take, c"GUID"),
        text(c"GetSetProjectInfo_String", project, c"PROJECT_NAME"),
        text(c"GetSetProjectInfo_String", project, c"RECORD_PATH"),
        channels as isize,
        index as isize,
    );
}

/// Every field of the track the host gives.
pub(crate) fn track(instance: usize, info: Option<&TrackInfo<'_, '_>>) {
    match info {
        None => line!(instance, "track-info get: none"),
        Some(info) => line!(
            instance,
            "track-info get: flags {:?}, name {:?}, color {:?}, channels {:?}, port type {:?}",
            info.flags(),
            info.name().map(String::from_utf8_lossy),
            info.color()
                .map(|color| [color.red, color.green, color.blue, color.alpha]),
            info.audio_channel_count(),
            info.audio_port_type()
                .map(|port| port.0.to_string_lossy().into_owned())
        ),
    }
}

/// Every field of a transport.
fn transport(transport: &TransportEvent) -> String {
    format!(
        "flags {:?}, beats {}, seconds {}, tempo {} (+{}), loop beats {}..{}, loop seconds {}..{}, bar start {}, bar \
         {}, signature {}/{}",
        transport.flags,
        transport.song_pos_beats.to_float(),
        transport.song_pos_seconds.to_float(),
        transport.tempo,
        transport.tempo_inc,
        transport.loop_start_beats.to_float(),
        transport.loop_end_beats.to_float(),
        transport.loop_start_seconds.to_float(),
        transport.loop_end_seconds.to_float(),
        transport.bar_start.to_float(),
        transport.bar_number,
        transport.time_signature_numerator,
        transport.time_signature_denominator,
    )
}

/// What the processor last logged of the host's calls, so that the audio thread logs only a change.
pub(crate) struct Seen {
    /// The transport's flags, whether the call had frames and whether the tempo ramps, packed; `u64::MAX` before a call.
    last: AtomicU64,
}

impl Seen {
    pub(crate) fn new() -> Self {
        Seen {
            last: AtomicU64::new(u64::MAX),
        }
    }

    /// Logs the call's transport where its flags or whether it has frames differ from the last call's, and each
    /// transport event inside the block, which the adapter does not read.
    pub(crate) fn process(
        &self,
        instance: usize,
        frames: u32,
        steady_time: Option<u64>,
        block_transport: Option<&TransportEvent>,
        events: &InputEvents<'_>,
    ) {
        if !plugframe::survey::enabled() {
            return;
        }
        let flags = block_transport.map_or(u64::from(u32::MAX), |transport| {
            u64::from(transport.flags.bits())
        });
        // Whether the tempo ramps is packed too, so that a ramp's first block and the first after it are logged.
        let ramping = block_transport.is_some_and(|transport| transport.tempo_inc != 0.0);
        let packed = (u64::from(ramping) << 33) | (u64::from(frames > 0) << 32) | flags;
        if self.last.swap(packed, Ordering::Relaxed) != packed {
            line!(
                instance,
                "process: {frames} frames, steady time {steady_time:?}, transport {}",
                block_transport.map_or_else(|| "none".to_owned(), transport)
            );
        }
        // A host may send one in every frame, as clap-validator does: the block's first is logged, and how many there were.
        let mut inside =
            events
                .into_iter()
                .filter_map(|event| match UnknownEvent::as_core_event(event) {
                    Some(CoreEventSpace::Transport(transport)) => {
                        Some((event.header().time(), transport))
                    }
                    _ => None,
                });
        if let Some((frame, first)) = inside.next() {
            line!(
                instance,
                "{} transport events in a block of {frames}, the first at frame {frame}: {}",
                1 + inside.count(),
                transport(first)
            );
        }
    }

    /// The next call logs whatever it shows, as after processing starts again.
    pub(crate) fn forget(&self) {
        self.last.store(u64::MAX, Ordering::Relaxed);
    }
}
