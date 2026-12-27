// Written by gen_extensions.py beside it, from clap-sys and the extensions plugframe-clap
// declares; edit that, not this.

// Every extension has its index named, which mod.rs uses where it needs one.
#![allow(
    unused_imports,
    dead_code,
    clippy::all,
    reason = "written for every extension alike, used or not"
)]

use std::ffi::{c_char, c_void};

use clap_sys::events::{clap_input_events, clap_output_events};
use clap_sys::ext::{
    ambisonic::*, audio_ports::*, audio_ports_activation::*, audio_ports_config::*,
    configurable_audio_ports::*, gui::*, latency::*, note_ports::*, params::*, preset_load::*,
    remote_controls::*, render::*, state::*, state_context::*, surround::*, tail::*, track_info::*,
    voice_info::*,
};
use clap_sys::factory::preset_discovery::clap_preset_discovery_location_kind;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};
use clap_sys::plugin::clap_plugin;
use clap_sys::stream::{clap_istream, clap_ostream};

use super::Proxy;
use crate::gain_reduction::*;
use crate::mini_curve_display::*;
use crate::octave_number::*;
use crate::project_location::*;

pub(super) const EXTENSION_COUNT: usize = 23;

pub(super) const AUDIO_PORTS: usize = 0;
pub(super) const PARAMS: usize = 1;
pub(super) const STATE: usize = 2;
pub(super) const STATE_CONTEXT: usize = 3;
pub(super) const RENDER: usize = 4;
pub(super) const LATENCY: usize = 5;
pub(super) const TAIL: usize = 6;
pub(super) const GUI: usize = 7;
pub(super) const PRESET_LOAD: usize = 8;
pub(super) const SURROUND: usize = 9;
pub(super) const AMBISONIC: usize = 10;
pub(super) const CONFIGURABLE_AUDIO_PORTS: usize = 11;
pub(super) const AUDIO_PORTS_CONFIG: usize = 12;
pub(super) const AUDIO_PORTS_CONFIG_INFO: usize = 13;
pub(super) const AUDIO_PORTS_ACTIVATION: usize = 14;
pub(super) const NOTE_PORTS: usize = 15;
pub(super) const VOICE_INFO: usize = 16;
pub(super) const TRACK_INFO: usize = 17;
pub(super) const REMOTE_CONTROLS: usize = 18;
pub(super) const GAIN_ADJUSTMENT_METERING: usize = 19;
pub(super) const MINI_CURVE_DISPLAY: usize = 20;
pub(super) const PROJECT_LOCATION: usize = 21;
pub(super) const OCTAVE_NUMBER: usize = 22;

/// The ids of each extension, by its index in an instance's extensions.
pub(super) const IDS: [&[&std::ffi::CStr]; EXTENSION_COUNT] = [
    &[CLAP_EXT_AUDIO_PORTS],
    &[CLAP_EXT_PARAMS],
    &[CLAP_EXT_STATE],
    &[CLAP_EXT_STATE_CONTEXT],
    &[CLAP_EXT_RENDER],
    &[CLAP_EXT_LATENCY],
    &[CLAP_EXT_TAIL],
    &[CLAP_EXT_GUI],
    &[CLAP_EXT_PRESET_LOAD, CLAP_EXT_PRESET_LOAD_COMPAT],
    &[CLAP_EXT_SURROUND, CLAP_EXT_SURROUND_COMPAT],
    &[CLAP_EXT_AMBISONIC, CLAP_EXT_AMBISONIC_COMPAT],
    &[
        CLAP_EXT_CONFIGURABLE_AUDIO_PORTS,
        CLAP_EXT_CONFIGURABLE_AUDIO_PORTS_COMPAT,
    ],
    &[CLAP_EXT_AUDIO_PORTS_CONFIG],
    &[
        CLAP_EXT_AUDIO_PORTS_CONFIG_INFO,
        CLAP_EXT_AUDIO_PORTS_CONFIG_INFO_COMPAT,
    ],
    &[
        CLAP_EXT_AUDIO_PORTS_ACTIVATION,
        CLAP_EXT_AUDIO_PORTS_ACTIVATION_COMPAT,
    ],
    &[CLAP_EXT_NOTE_PORTS],
    &[CLAP_EXT_VOICE_INFO],
    &[CLAP_EXT_TRACK_INFO, CLAP_EXT_TRACK_INFO_COMPAT],
    &[CLAP_EXT_REMOTE_CONTROLS, CLAP_EXT_REMOTE_CONTROLS_COMPAT],
    &[CLAP_EXT_GAIN_ADJUSTMENT_METERING],
    &[CLAP_EXT_MINI_CURVE_DISPLAY],
    &[CLAP_EXT_PROJECT_LOCATION],
    &[CLAP_EXT_OCTAVE_NUMBER],
];

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports.count` for the duration of the call.
unsafe extern "C" fn audio_ports_count(plugin: *const clap_plugin, is_input: bool) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(0).cast::<clap_plugin_audio_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.count) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, is_input) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports.get` for the duration of the call.
unsafe extern "C" fn audio_ports_get(
    plugin: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_audio_port_info,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(0).cast::<clap_plugin_audio_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, index, is_input, info) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_params.count` for the duration of the call.
unsafe extern "C" fn params_count(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(1).cast::<clap_plugin_params>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.count) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_params.get_info` for the duration of the call.
unsafe extern "C" fn params_get_info(
    plugin: *const clap_plugin,
    param_index: u32,
    param_info: *mut clap_param_info,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(1).cast::<clap_plugin_params>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get_info)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, param_index, param_info) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_params.get_value` for the duration of the call.
unsafe extern "C" fn params_get_value(
    plugin: *const clap_plugin,
    param_id: clap_id,
    out_value: *mut f64,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(1).cast::<clap_plugin_params>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get_value)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, param_id, out_value) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_params.value_to_text` for the duration of the call.
unsafe extern "C" fn params_value_to_text(
    plugin: *const clap_plugin,
    param_id: clap_id,
    value: f64,
    out_buffer: *mut c_char,
    out_buffer_capacity: u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(1).cast::<clap_plugin_params>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.value_to_text)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe {
        call(
            instance.plugin,
            param_id,
            value,
            out_buffer,
            out_buffer_capacity,
        )
    };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_params.text_to_value` for the duration of the call.
unsafe extern "C" fn params_text_to_value(
    plugin: *const clap_plugin,
    param_id: clap_id,
    param_value_text: *const c_char,
    out_value: *mut f64,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(1).cast::<clap_plugin_params>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.text_to_value)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, param_id, param_value_text, out_value) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_state.save` for the duration of the call.
unsafe extern "C" fn state_save(plugin: *const clap_plugin, stream: *const clap_ostream) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(2).cast::<clap_plugin_state>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.save) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, stream) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_state.load` for the duration of the call.
unsafe extern "C" fn state_load(plugin: *const clap_plugin, stream: *const clap_istream) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(2).cast::<clap_plugin_state>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.load) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, stream) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_state_context.save` for the duration of the call.
unsafe extern "C" fn state_context_save(
    plugin: *const clap_plugin,
    stream: *const clap_ostream,
    context_type: clap_plugin_state_context_type,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(3).cast::<clap_plugin_state_context>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.save) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, stream, context_type) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_state_context.load` for the duration of the call.
unsafe extern "C" fn state_context_load(
    plugin: *const clap_plugin,
    stream: *const clap_istream,
    context_type: clap_plugin_state_context_type,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(3).cast::<clap_plugin_state_context>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.load) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, stream, context_type) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_render.has_hard_realtime_requirement` for the duration of the call.
unsafe extern "C" fn render_has_hard_realtime_requirement(plugin: *const clap_plugin) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(4).cast::<clap_plugin_render>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() })
        .and_then(|extension| extension.has_hard_realtime_requirement)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_render.set` for the duration of the call.
unsafe extern "C" fn render_set(plugin: *const clap_plugin, mode: clap_plugin_render_mode) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(4).cast::<clap_plugin_render>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, mode) };
    drop(instance);
    super::render_set(proxy, mode, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_latency.get` for the duration of the call.
unsafe extern "C" fn latency_get(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(5).cast::<clap_plugin_latency>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_tail.get` for the duration of the call.
unsafe extern "C" fn tail_get(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(6).cast::<clap_plugin_tail>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.is_api_supported` for the duration of the call.
unsafe extern "C" fn gui_is_api_supported(
    plugin: *const clap_plugin,
    api: *const c_char,
    is_floating: bool,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.is_api_supported)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, api, is_floating) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.get_preferred_api` for the duration of the call.
unsafe extern "C" fn gui_get_preferred_api(
    plugin: *const clap_plugin,
    api: *mut *const c_char,
    is_floating: *mut bool,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.get_preferred_api)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, api, is_floating) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.create` for the duration of the call.
unsafe extern "C" fn gui_create(
    plugin: *const clap_plugin,
    api: *const c_char,
    is_floating: bool,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.create) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, api, is_floating) };
    drop(instance);
    super::gui_create(proxy, api, is_floating, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.destroy` for the duration of the call.
unsafe extern "C" fn gui_destroy(plugin: *const clap_plugin) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.destroy) else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    super::gui_destroy(proxy);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.set_scale` for the duration of the call.
unsafe extern "C" fn gui_set_scale(plugin: *const clap_plugin, scale: f64) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_scale)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, scale) };
    drop(instance);
    super::gui_set_scale(proxy, scale, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.get_size` for the duration of the call.
unsafe extern "C" fn gui_get_size(
    plugin: *const clap_plugin,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get_size)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, width, height) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.can_resize` for the duration of the call.
unsafe extern "C" fn gui_can_resize(plugin: *const clap_plugin) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.can_resize)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.get_resize_hints` for the duration of the call.
unsafe extern "C" fn gui_get_resize_hints(
    plugin: *const clap_plugin,
    hints: *mut clap_gui_resize_hints,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.get_resize_hints)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, hints) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.adjust_size` for the duration of the call.
unsafe extern "C" fn gui_adjust_size(
    plugin: *const clap_plugin,
    width: *mut u32,
    height: *mut u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.adjust_size)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, width, height) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.set_size` for the duration of the call.
unsafe extern "C" fn gui_set_size(plugin: *const clap_plugin, width: u32, height: u32) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_size)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, width, height) };
    drop(instance);
    super::gui_set_size(proxy, width, height, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.set_parent` for the duration of the call.
unsafe extern "C" fn gui_set_parent(
    plugin: *const clap_plugin,
    window: *const clap_window,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_parent)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, window) };
    drop(instance);
    super::gui_set_parent(proxy, window, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.set_transient` for the duration of the call.
unsafe extern "C" fn gui_set_transient(
    plugin: *const clap_plugin,
    window: *const clap_window,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_transient)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, window) };
    drop(instance);
    super::gui_set_transient(proxy, window, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.suggest_title` for the duration of the call.
unsafe extern "C" fn gui_suggest_title(plugin: *const clap_plugin, title: *const c_char) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.suggest_title)
    else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, title) };
    drop(instance);
    super::gui_suggest_title(proxy, title);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.show` for the duration of the call.
unsafe extern "C" fn gui_show(plugin: *const clap_plugin) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.show) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    super::gui_show(proxy, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gui.hide` for the duration of the call.
unsafe extern "C" fn gui_hide(plugin: *const clap_plugin) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(7).cast::<clap_plugin_gui>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.hide) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    super::gui_hide(proxy, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_preset_load.from_location` for the duration of the call.
unsafe extern "C" fn preset_load_from_location(
    plugin: *const clap_plugin,
    location_kind: clap_preset_discovery_location_kind,
    location: *const c_char,
    load_key: *const c_char,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(8).cast::<clap_plugin_preset_load>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.from_location)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, location_kind, location, load_key) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_surround.is_channel_mask_supported` for the duration of the call.
unsafe extern "C" fn surround_is_channel_mask_supported(
    plugin: *const clap_plugin,
    channel_mask: u64,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(9).cast::<clap_plugin_surround>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.is_channel_mask_supported)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, channel_mask) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_surround.get_channel_map` for the duration of the call.
unsafe extern "C" fn surround_get_channel_map(
    plugin: *const clap_plugin,
    is_input: bool,
    port_index: u32,
    channel_map: *mut u8,
    channel_map_capacity: u32,
) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(9).cast::<clap_plugin_surround>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.get_channel_map)
    else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe {
        call(
            instance.plugin,
            is_input,
            port_index,
            channel_map,
            channel_map_capacity,
        )
    };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_ambisonic.is_config_supported` for the duration of the call.
unsafe extern "C" fn ambisonic_is_config_supported(
    plugin: *const clap_plugin,
    config: *const clap_ambisonic_config,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(10).cast::<clap_plugin_ambisonic>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.is_config_supported)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, config) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_ambisonic.get_config` for the duration of the call.
unsafe extern "C" fn ambisonic_get_config(
    plugin: *const clap_plugin,
    is_input: bool,
    port_index: u32,
    info: *mut clap_ambisonic_config,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(10).cast::<clap_plugin_ambisonic>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get_config)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, is_input, port_index, info) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_configurable_audio_ports.can_apply_configuration` for the duration of the call.
unsafe extern "C" fn configurable_audio_ports_can_apply_configuration(
    plugin: *const clap_plugin,
    requests: *const clap_audio_port_configuration_request,
    request_count: u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(11)
        .cast::<clap_plugin_configurable_audio_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.can_apply_configuration)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, requests, request_count) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_configurable_audio_ports.apply_configuration` for the duration of the call.
unsafe extern "C" fn configurable_audio_ports_apply_configuration(
    plugin: *const clap_plugin,
    requests: *const clap_audio_port_configuration_request,
    request_count: u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(11)
        .cast::<clap_plugin_configurable_audio_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.apply_configuration)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, requests, request_count) };
    drop(instance);
    super::configurable_audio_ports_apply_configuration(proxy, requests, request_count, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_config.count` for the duration of the call.
unsafe extern "C" fn audio_ports_config_count(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(12)
        .cast::<clap_plugin_audio_ports_config>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.count) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_config.get` for the duration of the call.
unsafe extern "C" fn audio_ports_config_get(
    plugin: *const clap_plugin,
    index: u32,
    config: *mut clap_audio_ports_config,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(12)
        .cast::<clap_plugin_audio_ports_config>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, index, config) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_config.select` for the duration of the call.
unsafe extern "C" fn audio_ports_config_select(
    plugin: *const clap_plugin,
    config_id: clap_id,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(12)
        .cast::<clap_plugin_audio_ports_config>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.select) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, config_id) };
    drop(instance);
    super::audio_ports_config_select(proxy, config_id, result);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_config_info.current_config` for the duration of the call.
unsafe extern "C" fn audio_ports_config_info_current_config(plugin: *const clap_plugin) -> clap_id {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return CLAP_INVALID_ID;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(13)
        .cast::<clap_plugin_audio_ports_config_info>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.current_config)
    else {
        return CLAP_INVALID_ID;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_config_info.get` for the duration of the call.
unsafe extern "C" fn audio_ports_config_info_get(
    plugin: *const clap_plugin,
    config_id: clap_id,
    port_index: u32,
    is_input: bool,
    config: *mut clap_audio_port_info,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(13)
        .cast::<clap_plugin_audio_ports_config_info>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, config_id, port_index, is_input, config) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_activation.can_activate_while_processing` for the duration of the call.
unsafe extern "C" fn audio_ports_activation_can_activate_while_processing(
    plugin: *const clap_plugin,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(14)
        .cast::<clap_plugin_audio_ports_activation>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() })
        .and_then(|extension| extension.can_activate_while_processing)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_audio_ports_activation.set_active` for the duration of the call.
unsafe extern "C" fn audio_ports_activation_set_active(
    plugin: *const clap_plugin,
    is_input: bool,
    port_index: u32,
    is_active: bool,
    sample_size: u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(14)
        .cast::<clap_plugin_audio_ports_activation>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_active)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe {
        call(
            instance.plugin,
            is_input,
            port_index,
            is_active,
            sample_size,
        )
    };
    drop(instance);
    super::audio_ports_activation_set_active(
        proxy,
        is_input,
        port_index,
        is_active,
        sample_size,
        result,
    );
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_note_ports.count` for the duration of the call.
unsafe extern "C" fn note_ports_count(plugin: *const clap_plugin, is_input: bool) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(15).cast::<clap_plugin_note_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.count) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, is_input) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_note_ports.get` for the duration of the call.
unsafe extern "C" fn note_ports_get(
    plugin: *const clap_plugin,
    index: u32,
    is_input: bool,
    info: *mut clap_note_port_info,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(15).cast::<clap_plugin_note_ports>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, index, is_input, info) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_voice_info.get` for the duration of the call.
unsafe extern "C" fn voice_info_get(
    plugin: *const clap_plugin,
    info: *mut clap_voice_info,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(16).cast::<clap_plugin_voice_info>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, info) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_track_info.changed` for the duration of the call.
unsafe extern "C" fn track_info_changed(plugin: *const clap_plugin) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance.extension(17).cast::<clap_plugin_track_info>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.changed) else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_remote_controls.count` for the duration of the call.
unsafe extern "C" fn remote_controls_count(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance.extension(18).cast::<clap_plugin_remote_controls>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.count) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_remote_controls.get` for the duration of the call.
unsafe extern "C" fn remote_controls_get(
    plugin: *const clap_plugin,
    page_index: u32,
    page: *mut clap_remote_controls_page,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance.extension(18).cast::<clap_plugin_remote_controls>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, page_index, page) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_gain_adjustment_metering.get` for the duration of the call.
unsafe extern "C" fn gain_adjustment_metering_get(plugin: *const clap_plugin) -> f64 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0.0;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(19)
        .cast::<clap_plugin_gain_adjustment_metering>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get) else {
        return 0.0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_mini_curve_display.get_curve_count` for the duration of the call.
unsafe extern "C" fn mini_curve_display_get_curve_count(plugin: *const clap_plugin) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(20)
        .cast::<clap_plugin_mini_curve_display>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.get_curve_count)
    else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_mini_curve_display.render` for the duration of the call.
unsafe extern "C" fn mini_curve_display_render(
    plugin: *const clap_plugin,
    curves: *mut clap_mini_curve_display_curve_data,
    curves_size: u32,
) -> u32 {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return 0;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(20)
        .cast::<clap_plugin_mini_curve_display>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.render) else {
        return 0;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, curves, curves_size) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_mini_curve_display.set_observed` for the duration of the call.
unsafe extern "C" fn mini_curve_display_set_observed(
    plugin: *const clap_plugin,
    is_observed: bool,
) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(20)
        .cast::<clap_plugin_mini_curve_display>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set_observed)
    else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, is_observed) };
    drop(instance);
    super::mini_curve_display_set_observed(proxy, is_observed);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_mini_curve_display.get_axis_name` for the duration of the call.
unsafe extern "C" fn mini_curve_display_get_axis_name(
    plugin: *const clap_plugin,
    curve_index: u32,
    x_name: *mut c_char,
    y_name: *mut c_char,
    name_capacity: u32,
) -> bool {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return false;
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(20)
        .cast::<clap_plugin_mini_curve_display>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.get_axis_name)
    else {
        return false;
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, curve_index, x_name, y_name, name_capacity) };
    drop(instance);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_project_location.set` for the duration of the call.
unsafe extern "C" fn project_location_set(
    plugin: *const clap_plugin,
    path: *const clap_project_location_element,
    num_elements: u32,
) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance
        .extension(21)
        .cast::<clap_plugin_project_location>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) = (unsafe { extension.as_ref() }).and_then(|extension| extension.set) else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, path, num_elements) };
    drop(instance);
    super::project_location_set(proxy, path, num_elements);
    result
}

/// # Safety
///
/// `plugin` must be a live shell instance. The caller must follow the thread and argument
/// requirements of CLAP's `clap_plugin_octave_number.set_note60_octave` for the duration of the call.
unsafe extern "C" fn octave_number_set_note60_octave(
    plugin: *const clap_plugin,
    octave_number: i8,
) {
    // SAFETY: the host passes the shell's plugin, alive for the call.
    let Some(proxy) = (unsafe { Proxy::of(plugin) }) else {
        return ();
    };
    let instance = proxy.hold();
    let extension = instance.extension(22).cast::<clap_plugin_octave_number>();
    // SAFETY: the instance's extension, which its library keeps while it is loaded: always.
    let Some(call) =
        (unsafe { extension.as_ref() }).and_then(|extension| extension.set_note60_octave)
    else {
        return ();
    };
    // SAFETY: the instance's own function, with its plugin and the host's arguments.
    let result = unsafe { call(instance.plugin, octave_number) };
    drop(instance);
    super::octave_number_set_note60_octave(proxy, octave_number);
    result
}

/// The shell's table of each extension, by its index.
pub(super) fn table(index: usize) -> *const c_void {
    match index {
        0 => {
            static TABLE: clap_plugin_audio_ports = clap_plugin_audio_ports {
                count: Some(audio_ports_count),
                get: Some(audio_ports_get),
            };
            (&raw const TABLE).cast()
        }
        1 => {
            static TABLE: clap_plugin_params = clap_plugin_params {
                count: Some(params_count),
                get_info: Some(params_get_info),
                get_value: Some(params_get_value),
                value_to_text: Some(params_value_to_text),
                text_to_value: Some(params_text_to_value),
                flush: Some(super::params_flush),
            };
            (&raw const TABLE).cast()
        }
        2 => {
            static TABLE: clap_plugin_state = clap_plugin_state {
                save: Some(state_save),
                load: Some(state_load),
            };
            (&raw const TABLE).cast()
        }
        3 => {
            static TABLE: clap_plugin_state_context = clap_plugin_state_context {
                save: Some(state_context_save),
                load: Some(state_context_load),
            };
            (&raw const TABLE).cast()
        }
        4 => {
            static TABLE: clap_plugin_render = clap_plugin_render {
                has_hard_realtime_requirement: Some(render_has_hard_realtime_requirement),
                set: Some(render_set),
            };
            (&raw const TABLE).cast()
        }
        5 => {
            static TABLE: clap_plugin_latency = clap_plugin_latency {
                get: Some(latency_get),
            };
            (&raw const TABLE).cast()
        }
        6 => {
            static TABLE: clap_plugin_tail = clap_plugin_tail {
                get: Some(tail_get),
            };
            (&raw const TABLE).cast()
        }
        7 => {
            static TABLE: clap_plugin_gui = clap_plugin_gui {
                is_api_supported: Some(gui_is_api_supported),
                get_preferred_api: Some(gui_get_preferred_api),
                create: Some(gui_create),
                destroy: Some(gui_destroy),
                set_scale: Some(gui_set_scale),
                get_size: Some(gui_get_size),
                can_resize: Some(gui_can_resize),
                get_resize_hints: Some(gui_get_resize_hints),
                adjust_size: Some(gui_adjust_size),
                set_size: Some(gui_set_size),
                set_parent: Some(gui_set_parent),
                set_transient: Some(gui_set_transient),
                suggest_title: Some(gui_suggest_title),
                show: Some(gui_show),
                hide: Some(gui_hide),
            };
            (&raw const TABLE).cast()
        }
        8 => {
            static TABLE: clap_plugin_preset_load = clap_plugin_preset_load {
                from_location: Some(preset_load_from_location),
            };
            (&raw const TABLE).cast()
        }
        9 => {
            static TABLE: clap_plugin_surround = clap_plugin_surround {
                is_channel_mask_supported: Some(surround_is_channel_mask_supported),
                get_channel_map: Some(surround_get_channel_map),
            };
            (&raw const TABLE).cast()
        }
        10 => {
            static TABLE: clap_plugin_ambisonic = clap_plugin_ambisonic {
                is_config_supported: Some(ambisonic_is_config_supported),
                get_config: Some(ambisonic_get_config),
            };
            (&raw const TABLE).cast()
        }
        11 => {
            static TABLE: clap_plugin_configurable_audio_ports =
                clap_plugin_configurable_audio_ports {
                    can_apply_configuration: Some(configurable_audio_ports_can_apply_configuration),
                    apply_configuration: Some(configurable_audio_ports_apply_configuration),
                };
            (&raw const TABLE).cast()
        }
        12 => {
            static TABLE: clap_plugin_audio_ports_config = clap_plugin_audio_ports_config {
                count: Some(audio_ports_config_count),
                get: Some(audio_ports_config_get),
                select: Some(audio_ports_config_select),
            };
            (&raw const TABLE).cast()
        }
        13 => {
            static TABLE: clap_plugin_audio_ports_config_info =
                clap_plugin_audio_ports_config_info {
                    current_config: Some(audio_ports_config_info_current_config),
                    get: Some(audio_ports_config_info_get),
                };
            (&raw const TABLE).cast()
        }
        14 => {
            static TABLE: clap_plugin_audio_ports_activation = clap_plugin_audio_ports_activation {
                can_activate_while_processing: Some(
                    audio_ports_activation_can_activate_while_processing,
                ),
                set_active: Some(audio_ports_activation_set_active),
            };
            (&raw const TABLE).cast()
        }
        15 => {
            static TABLE: clap_plugin_note_ports = clap_plugin_note_ports {
                count: Some(note_ports_count),
                get: Some(note_ports_get),
            };
            (&raw const TABLE).cast()
        }
        16 => {
            static TABLE: clap_plugin_voice_info = clap_plugin_voice_info {
                get: Some(voice_info_get),
            };
            (&raw const TABLE).cast()
        }
        17 => {
            static TABLE: clap_plugin_track_info = clap_plugin_track_info {
                changed: Some(track_info_changed),
            };
            (&raw const TABLE).cast()
        }
        18 => {
            static TABLE: clap_plugin_remote_controls = clap_plugin_remote_controls {
                count: Some(remote_controls_count),
                get: Some(remote_controls_get),
            };
            (&raw const TABLE).cast()
        }
        19 => {
            static TABLE: clap_plugin_gain_adjustment_metering =
                clap_plugin_gain_adjustment_metering {
                    get: Some(gain_adjustment_metering_get),
                };
            (&raw const TABLE).cast()
        }
        20 => {
            static TABLE: clap_plugin_mini_curve_display = clap_plugin_mini_curve_display {
                get_curve_count: Some(mini_curve_display_get_curve_count),
                render: Some(mini_curve_display_render),
                set_observed: Some(mini_curve_display_set_observed),
                get_axis_name: Some(mini_curve_display_get_axis_name),
            };
            (&raw const TABLE).cast()
        }
        21 => {
            static TABLE: clap_plugin_project_location = clap_plugin_project_location {
                set: Some(project_location_set),
            };
            (&raw const TABLE).cast()
        }
        22 => {
            static TABLE: clap_plugin_octave_number = clap_plugin_octave_number {
                set_note60_octave: Some(octave_number_set_note60_octave),
            };
            (&raw const TABLE).cast()
        }
        _ => std::ptr::null(),
    }
}
