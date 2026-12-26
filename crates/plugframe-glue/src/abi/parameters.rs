//! The parameters as the glue describes them to its host and its host sets them. Parameters are by index, the
//! plugin's in its order, without the host bypass, which the glue sets from its format's own; values are plain, as AU
//! and AAX hosts take them, or normalized where a host's own taper gives them so.

use std::borrow::Cow;
use std::ffi::{CStr, c_char};
use std::mem::offset_of;
use std::slice;

use plugframe::{Function, Parameter, Parameters, Range, Ring, panics, wrapper};

use super::plugin::{PfPlugin, glued};
use crate::glued::Glued;

/// `plugframe_parameter_label` writes the parameter's name.
pub const PF_LABEL_NAME: u32 = 0;
/// The unit shown after the value.
pub const PF_LABEL_UNIT: u32 = 1;
/// The id sessions save it by.
pub const PF_LABEL_ID: u32 = 2;
/// The short name a host shows where space is tight.
pub const PF_LABEL_SHORT_NAME: u32 = 3;

/// A bit of `PfParameterInfo::flags`: hosts only read it. A format whose hosts have no such parameter leaves it out.
pub const PF_PARAMETER_READ_ONLY: u32 = 1;
/// A bit of `PfParameterInfo::flags`: the plugin's own, which the glue leaves out of its host's parameters.
pub const PF_PARAMETER_HIDDEN: u32 = 2;
/// A bit of `PfParameterInfo::flags`: its most value lies next to its least.
pub const PF_PARAMETER_WRAPPING: u32 = 4;
/// A bit of `PfParameterInfo::flags`: normalized 0 is its most value.
pub const PF_PARAMETER_REVERSED: u32 = 8;
/// A bit of `PfParameterInfo::flags`: set apart for expert users.
pub const PF_PARAMETER_FOR_EXPERTS: u32 = 16;
/// A bit of `PfParameterInfo::flags`: others change as it does, which `plugframe_parameter_dependents` gives.
pub const PF_PARAMETER_HAS_DEPENDENTS: u32 = 32;
/// A bit of `PfParameterInfo::flags`: continuous and automatable, so that a host's ramp passes through its values.
pub const PF_PARAMETER_RAMPS: u32 = 64;
/// A bit of `PfParameterInfo::flags`: the switch that takes the plugin's equalizer out.
pub const PF_PARAMETER_EQUALIZER_BYPASS: u32 = 128;
/// A bit of `PfParameterInfo::flags`: the switch that takes the plugin's dynamics out.
pub const PF_PARAMETER_DYNAMICS_BYPASS: u32 = 256;

/// `PfParameterInfo::ring`: the lights around a control surface's knob show a dot at the value, as where the plugin says
/// nothing of them.
pub const PF_RING_DOT: u32 = 0;
/// They light from the centre out to the value.
pub const PF_RING_BOOST_CUT: u32 = 1;
/// They light from the start of the knob's travel up to the value.
pub const PF_RING_WRAP: u32 = 2;
/// They light from the centre to both sides alike.
pub const PF_RING_SPREAD: u32 = 3;

/// `PfParameterInfo::unit`: a unit the glue shows as the parameter's label gives it, or none.
pub const PF_UNIT_CUSTOM: u32 = 0;
/// Hertz, as a host that knows the unit may write the values itself; so for each of the units below.
pub const PF_UNIT_HERTZ: u32 = 1;
/// Decibels.
pub const PF_UNIT_DECIBELS: u32 = 2;
/// Milliseconds.
pub const PF_UNIT_MILLISECONDS: u32 = 3;
/// Seconds.
pub const PF_UNIT_SECONDS: u32 = 4;
/// Percent, 100 for the whole.
pub const PF_UNIT_PERCENT: u32 = 5;

/// A parameter as the glue describes it to its host.
#[repr(C)]
pub struct PfParameterInfo {
    /// The numeric id sessions save it by.
    pub id: u32,
    /// How many steps from the least value to the most: 0 for a continuous one.
    pub steps: u32,
    /// The least plain value.
    pub min: f64,
    /// The most plain value.
    pub max: f64,
    /// The plain value a new instance starts at.
    pub default_value: f64,
    /// Hosts may automate it.
    pub automatable: bool,
    /// Off (0) or on (1).
    pub toggle: bool,
    /// How many steps a control surface's knob takes over the whole range.
    pub surface_steps: u32,
    /// A preset holds it: it is not excluded from presets.
    pub in_presets: bool,
    /// How many labelled choices it is one of, by index from 0; 0 for any other range. A slotted choice has fewer than
    /// its steps, and a format whose hosts save plain values lists these alone.
    pub choices: u32,
    /// What else it is: `PF_PARAMETER_*`, a bit each.
    pub flags: u32,
    /// How a control surface's ring of lights shows it: one of `PF_RING_*`.
    pub ring: u32,
    /// The unit hosts may know by themselves: one of `PF_UNIT_*`.
    pub unit: u32,
    /// The curve an AU host draws it along, one of AudioToolbox's `kAudioUnitParameterFlag_Display*`; 0 for a line.
    pub au_display: u32,
}

// The C header asserts the same layout, so that a field changed on one side only stops the build.
const _: () = assert!(
    size_of::<PfParameterInfo>() == 64
        && offset_of!(PfParameterInfo, steps) == 4
        && offset_of!(PfParameterInfo, min) == 8
        && offset_of!(PfParameterInfo, max) == 16
        && offset_of!(PfParameterInfo, default_value) == 24
        && offset_of!(PfParameterInfo, automatable) == 32
        && offset_of!(PfParameterInfo, toggle) == 33
        && offset_of!(PfParameterInfo, surface_steps) == 36
        && offset_of!(PfParameterInfo, in_presets) == 40
        && offset_of!(PfParameterInfo, choices) == 44
        && offset_of!(PfParameterInfo, flags) == 48
        && offset_of!(PfParameterInfo, ring) == 52
        && offset_of!(PfParameterInfo, unit) == 56
        && offset_of!(PfParameterInfo, au_display) == 60
);

/// How many parameters the plugin has, without the bypass.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_count(plugin: *const PfPlugin) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        parameters.bypass_index() as u32
    })
}

/// The parameter at `index`; an empty toggle past the last.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_info(
    plugin: *const PfPlugin,
    index: u32,
) -> PfParameterInfo {
    panics::caught(missing(), || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        let Some(parameter) = plugin_parameter(parameters, index) else {
            return missing();
        };
        let (min, max) = parameter.bounds();
        let shape = wrapper::range_shape(&parameter.range());
        PfParameterInfo {
            id: parameter.numeric_id(),
            steps: parameter.step_count(),
            min,
            max,
            default_value: wrapper::host_plain(parameter, parameter.default()),
            automatable: parameter.automatable(),
            toggle: shape.toggle,
            surface_steps: parameter.surface_steps(),
            in_presets: parameter.in_presets(),
            choices: match parameter.range() {
                Range::Choice(labels) | Range::SlottedChoice { labels, .. } => labels.len() as u32,
                _ => 0,
            },
            flags: flags(parameter),
            ring: ring(parameter),
            unit: unit(parameter),
            au_display: au_display(parameter),
        }
    })
}

/// `PfParameterInfo::flags` of `parameter`.
fn flags(parameter: &Parameter) -> u32 {
    [
        (parameter.is_read_only(), PF_PARAMETER_READ_ONLY),
        (parameter.is_hidden(), PF_PARAMETER_HIDDEN),
        (parameter.is_wrapping(), PF_PARAMETER_WRAPPING),
        (parameter.is_reversed(), PF_PARAMETER_REVERSED),
        (parameter.is_for_experts(), PF_PARAMETER_FOR_EXPERTS),
        (
            !parameter.dependents().is_empty(),
            PF_PARAMETER_HAS_DEPENDENTS,
        ),
        (
            parameter.automatable() && parameter.step_count() == 0,
            PF_PARAMETER_RAMPS,
        ),
        (
            parameter.function() == Some(Function::EqualizerBypass),
            PF_PARAMETER_EQUALIZER_BYPASS,
        ),
        (
            parameter.function() == Some(Function::DynamicsBypass),
            PF_PARAMETER_DYNAMICS_BYPASS,
        ),
    ]
    .into_iter()
    .filter(|&(is, _)| is)
    .fold(0, |flags, (_, flag)| flags | flag)
}

/// `PfParameterInfo::ring` of `parameter`.
fn ring(parameter: &Parameter) -> u32 {
    match parameter.ring() {
        Some(Ring::BoostCut) => PF_RING_BOOST_CUT,
        Some(Ring::Wrap) => PF_RING_WRAP,
        Some(Ring::Spread) => PF_RING_SPREAD,
        // `Ring` may gain a kind this format has no word for.
        Some(_) | None => PF_RING_DOT,
    }
}

/// `PfParameterInfo::unit` of `parameter`.
fn unit(parameter: &Parameter) -> u32 {
    if !wrapper::host_may_write(parameter) {
        return PF_UNIT_CUSTOM;
    }
    match parameter.unit() {
        "Hz" => PF_UNIT_HERTZ,
        "dB" => PF_UNIT_DECIBELS,
        "ms" => PF_UNIT_MILLISECONDS,
        "s" => PF_UNIT_SECONDS,
        "%" => PF_UNIT_PERCENT,
        _ => PF_UNIT_CUSTOM,
    }
}

/// `PfParameterInfo::au_display` of `parameter`: the curve of AudioToolbox's that is its range's. A reversed parameter
/// has none, as an AU host always draws from the least value.
fn au_display(parameter: &Parameter) -> u32 {
    /// `kAudioUnitParameterFlag_DisplaySquareRoot` and its like, by the power each takes the value's place between the
    /// least and the most to.
    const POWERS: [(f64, u32); 4] = [
        (1.0 / 2.0, 1 << 16),
        (2.0, 2 << 16),
        (3.0, 3 << 16),
        (1.0 / 3.0, 4 << 16),
    ];
    /// `kAudioUnitParameterFlag_DisplayLogarithmic`.
    const LOGARITHMIC: u32 = 1 << 22;
    /// How far a factor may be from a power, as a third written in a few digits is: too little to see in a curve.
    const TOLERANCE: f64 = 0.005;
    match parameter.range() {
        _ if parameter.is_reversed() => 0,
        Range::Logarithmic { .. } => LOGARITHMIC,
        Range::Skewed { factor, .. } => POWERS
            .iter()
            .find(|(power, _)| (factor - power).abs() < TOLERANCE)
            .map_or(0, |&(_, flag)| flag),
        _ => 0,
    }
}

/// What `plugframe_parameter_info` gives past the last parameter.
fn missing() -> PfParameterInfo {
    PfParameterInfo {
        id: 0,
        steps: 1,
        min: 0.0,
        max: 1.0,
        default_value: 0.0,
        automatable: false,
        toggle: true,
        surface_steps: 1,
        in_presets: false,
        choices: 0,
        flags: 0,
        ring: PF_RING_DOT,
        unit: PF_UNIT_CUSTOM,
        au_display: 0,
    }
}

/// The plugin's parameter at `index`, not the bypass.
fn plugin_parameter(parameters: &Parameters, index: u32) -> Option<&Parameter> {
    let index = index as usize;
    (index < parameters.bypass_index())
        .then(|| parameters.info(index))
        .flatten()
}

/// Writes the parameter's name, unit, id or short name, as `kind` says (`PF_LABEL_*`), into `buffer`, `capacity` bytes,
/// nul-terminated; whether it fit. A name or a short name that does not fit, as one the plugin gives may not, is cut
/// between characters to what does; a unit or an id is not written.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_label(
    plugin: *const PfPlugin,
    index: u32,
    kind: u32,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let Some(parameter) = plugin_parameter(glued.parameters(), index) else {
            return false;
        };
        let text = match kind {
            PF_LABEL_UNIT => Cow::Borrowed(parameter.unit()),
            PF_LABEL_ID => Cow::Borrowed(parameter.id()),
            _ => {
                let Some((name, short_name)) = glued.parameter_names(index as usize) else {
                    return false;
                };
                let name = if kind == PF_LABEL_SHORT_NAME {
                    short_name
                } else {
                    name
                };
                // SAFETY: the caller passes `capacity` writable bytes.
                return unsafe { write_cut(&name, buffer, capacity) };
            }
        };
        // SAFETY: the caller passes `capacity` writable bytes.
        unsafe { write(&text, buffer, capacity) }
    })
}

/// The index of the parameter an older plugin's becomes, by `id`, as the manifest gives it: the plugin's parameter count
/// for the host bypass's, and `u32::MAX` for none of the plugin's, which it logs.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `id` is a nul-terminated string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_replaced_parameter(
    plugin: *const PfPlugin,
    id: *const c_char,
) -> u32 {
    panics::caught(u32::MAX, || {
        // SAFETY: the caller passes a nul-terminated string.
        let id = unsafe { CStr::from_ptr(id) }.to_string_lossy();
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        let index = (0..=parameters.bypass_index()).find(|&index| {
            parameters
                .info(index)
                .is_some_and(|parameter| parameter.id() == id)
        });
        index
            .and_then(|index| u32::try_from(index).ok())
            .unwrap_or_else(|| {
                log::warn!(
                    "the manifest moves an older plugin's parameter to one the plugin does not have: {id:?}"
                );
                u32::MAX
            })
    })
}

/// Writes the numeric ids of the parameters that change as the one at `index` does into `ids`, as many as `capacity`
/// holds, in the plugin's order; how many there are.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `ids` holds `capacity` writable numbers, or `capacity` is 0.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_dependents(
    plugin: *const PfPlugin,
    index: u32,
    ids: *mut u32,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        let dependents = plugin_parameter(parameters, index).map_or(&[][..], Parameter::dependents);
        // SAFETY: the caller passes `capacity` writable numbers.
        unsafe { write_ids(parameters, dependents, ids, capacity) }
    })
}

/// Writes the numeric ids of the parameters that say most of the plugin (`Plugin::OVERVIEW`), the first the most, into
/// `ids`, as many as `capacity` holds; how many there are.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `ids` holds `capacity` writable numbers, or `capacity` is 0.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_overview(
    plugin: *const PfPlugin,
    ids: *mut u32,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        // SAFETY: the caller passes `capacity` writable numbers.
        unsafe { write_ids(glued.parameters(), glued.overview(), ids, capacity) }
    })
}

/// Writes the numeric ids of the parameters named `named` into `ids`, as many as `capacity` holds; how many are named.
/// The plugin's build checked that each names a parameter.
///
/// # Safety
///
/// `ids` holds `capacity` writable numbers, or `capacity` is 0.
unsafe fn write_ids(parameters: &Parameters, named: &[&str], ids: *mut u32, capacity: u32) -> u32 {
    let numeric = named
        .iter()
        .filter_map(|id| parameters.info(parameters.index_of_id(id)?))
        .map(Parameter::numeric_id);
    let mut count = 0;
    for id in numeric {
        if count < capacity {
            // SAFETY: `count` is below `capacity`, as many as the caller says `ids` holds.
            unsafe { ids.add(count as usize).write(id) };
        }
        count += 1;
    }
    count
}

/// The number of the group the parameter at `index` is in, from 1 in the order of the first parameter of each group; 0
/// for none.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_group(
    plugin: *const PfPlugin,
    index: u32,
) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        plugin_parameter(parameters, index).map_or(0, |_| parameters.group(index as usize))
    })
}

/// Writes the name of the group numbered `group`, as `plugframe_parameter_group` numbers it, into `buffer`, `capacity`
/// bytes, nul-terminated; whether there is one and it fit.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_group_name(
    plugin: *const PfPlugin,
    group: u32,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let groups = unsafe { glued(plugin) }.parameters().groups();
        let Some(name) = (group as usize)
            .checked_sub(1)
            .and_then(|at| groups.get(at))
        else {
            return false;
        };
        // SAFETY: the caller passes `capacity` writable bytes.
        unsafe { write(name, buffer, capacity) }
    })
}

/// How many factory presets the plugin has.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_preset_count(plugin: *const PfPlugin) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.presets().len() as u32
    })
}

/// Writes the name of the factory preset at `index` into `buffer`, `capacity` bytes, nul-terminated; whether there is
/// one and it fit.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_preset_name(
    plugin: *const PfPlugin,
    index: u32,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let presets = unsafe { glued(plugin) }.presets();
        let Some(preset) = presets.get(index as usize) else {
            return false;
        };
        // SAFETY: the caller passes `capacity` writable bytes.
        unsafe { write(preset.name(), buffer, capacity) }
    })
}

/// Sets the parameters to the factory preset at `index`, on the host's main thread; whether it did: not where there is
/// none, or where the plugin's `check_state` refuses the preset's bytes, the parameters left as they were. The glue then
/// gives the host the parameters' values and checks the latency.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_apply_preset(
    plugin: *const PfPlugin,
    index: u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.apply_preset(index as usize)
    })
}

/// Writes the plain `value` of the plugin's parameter at `index` as text, with its unit if `with_unit`, into `buffer`,
/// `capacity` bytes, nul-terminated; whether it did: not one of the parameter's own that does not fit. One the plugin
/// gives (`Plugin::parameter_text`) is cut between characters to what fits.
///
/// # Safety
///
/// `buffer` holds `capacity` writable bytes.
unsafe fn write_value(
    glued: &dyn Glued,
    index: u32,
    value: f64,
    with_unit: bool,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    let Some(value) = plugin_parameter(glued.parameters(), index)
        .and_then(|_| glued.value_text(index as usize, value, with_unit))
    else {
        return false;
    };
    // SAFETY: the caller passes `capacity` writable bytes.
    unsafe {
        if value.given {
            write_cut(&value.text, buffer, capacity);
            !buffer.is_null() && capacity > 0
        } else {
            write(&value.text, buffer, capacity)
        }
    }
}

/// Writes the parameter's plain `value` as text, without its unit, into `buffer`, `capacity` bytes, nul-terminated;
/// whether it did: not a text of the parameter's own that does not fit; one the plugin gives is cut to what does.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_text(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance and `capacity` writable bytes.
        unsafe { write_value(glued(plugin), index, value, false, buffer, capacity) }
    })
}

/// Writes the parameter's plain `value` as text with its unit after a space, but a taper's top label alone, into
/// `buffer`, `capacity` bytes, nul-terminated, and whether it did, as `plugframe_parameter_text` does: the text a host
/// that shows no unit of its own shows, as an AAX host does.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_text_with_unit(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance and `capacity` writable bytes.
        unsafe { write_value(glued(plugin), index, value, true, buffer, capacity) }
    })
}

/// The plain value of `text` typed for the parameter, with or without its unit, into `value`; whether it is one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `text` is nul-terminated; `value` is writable.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_parse(
    plugin: *const PfPlugin,
    index: u32,
    text: *const c_char,
    value: *mut f64,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let Some(parameter) = plugin_parameter(glued.parameters(), index) else {
            return false;
        };
        if text.is_null() || value.is_null() {
            return false;
        }
        // SAFETY: the caller passes a nul-terminated string.
        let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
        match glued.parse_value(index as usize, &text) {
            Some(plain) => {
                // SAFETY: the caller passes a writable value, checked not null above.
                unsafe { *value = wrapper::host_plain(parameter, plain) };
                true
            }
            None => false,
        }
    })
}

/// The parameter's plain value now.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_value(
    plugin: *const PfPlugin,
    index: u32,
) -> f64 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        let index = index as usize;
        parameters.info(index).map_or(0.0, |parameter| {
            wrapper::host_plain(parameter, parameters.plain(index))
        })
    })
}

/// Sets the parameter to the plain `value` from frame `frame` of the next block on, as a host's automation within a
/// block does: at once at frame 0, or while no block is being processed. A parameter that changes the latency changes
/// at once; whether it is one, after which the glue checks the latency on its host's main thread, with
/// `plugframe_update_latency`. On any thread, the audio thread too; it neither waits nor allocates.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_parameter_at(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
    frame: u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let parameters = glued.parameters();
        let Some(parameter) = plugin_parameter(parameters, index) else {
            return false;
        };
        if parameter.changes_latency() {
            parameters.set_plain(index as usize, value);
            return true;
        }
        glued.change_at(index as usize, frame as usize, parameter.normalized(value));
        false
    })
}

/// The parameter's normalized value now.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_normalized(
    plugin: *const PfPlugin,
    index: u32,
) -> f64 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .parameters()
            .normalized(index as usize)
    })
}

/// Pro Tools' step of a normalized value, which it keeps as a whole number up to 2³² − 1.
const PRO_TOOLS_STEP: f64 = 1.0 / 4_294_967_295.0;

/// The normalized value an AAX host's `given` stands for, the parameter's being `current`. Pro Tools gives a value back
/// in its nearest step, and the most a step below 1: a value within a step and a half of the parameter's is that value
/// given back, and any other is taken as `f32` holds it, as a JUCE plugin takes it, which is 1 for Pro Tools' most.
fn from_aax_host(given: f64, current: f64) -> f64 {
    if (given - current).abs() <= 1.5 * PRO_TOOLS_STEP {
        current
    } else {
        f64::from(given as f32)
    }
}

/// Sets the parameter to the normalized `value`, as an AAX host gives it (`from_aax_host`), at once; whether that
/// changed the latency, which the glue then tells its host. On any thread; it allocates nothing, and checks the latency
/// only off the audio thread, when `check_latency`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_normalized(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
    check_latency: bool,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let parameters = glued.parameters();
        if plugin_parameter(parameters, index).is_none() {
            return false;
        }
        let current = parameters.normalized(index as usize);
        wrapper::set_by_host(parameters, index as usize, from_aax_host(value, current));
        check_latency && glued.changes_latency(index as usize) && glued.update_latency()
    })
}

/// The normalized value of the parameter's plain `value`, along its taper; 0 past the last parameter.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_to_normalized(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
) -> f64 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        plugin_parameter(parameters, index).map_or(0.0, |parameter| parameter.normalized(value))
    })
}

/// The plain value of the parameter's normalized `value`, as an AAX host gives it (`from_aax_host`), along its taper;
/// 0 past the last parameter.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_parameter_to_plain(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
) -> f64 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        plugin_parameter(parameters, index).map_or(0.0, |parameter| {
            let normalized = from_aax_host(value, parameters.normalized(index as usize));
            wrapper::host_plain(parameter, parameter.plain(normalized))
        })
    })
}

/// Writes `text` into `buffer`, `capacity` bytes, nul-terminated; whether it fit.
///
/// # Safety
///
/// `buffer` holds `capacity` writable bytes.
pub(crate) unsafe fn write(text: &str, buffer: *mut c_char, capacity: usize) -> bool {
    if buffer.is_null() || text.len() >= capacity {
        return false;
    }
    // SAFETY: the caller passes `capacity` writable bytes, more than the text and its nul.
    let out = unsafe { slice::from_raw_parts_mut(buffer.cast::<u8>(), capacity) };
    out[..text.len()].copy_from_slice(text.as_bytes());
    out[text.len()] = 0;
    true
}

/// Writes as much of `text` as fits into `buffer`, `capacity` bytes, cut between characters, nul-terminated; whether
/// all of it fit.
///
/// # Safety
///
/// `buffer` holds `capacity` writable bytes.
pub(super) unsafe fn write_cut(text: &str, buffer: *mut c_char, capacity: usize) -> bool {
    let Some(room) = capacity.checked_sub(1) else {
        return false;
    };
    let cut = &text[..text.floor_char_boundary(room)];
    // SAFETY: the caller passes `capacity` writable bytes, more than the cut text and its nul.
    unsafe { write(cut, buffer, capacity) && cut.len() == text.len() }
}

#[cfg(test)]
mod tests {
    use plugframe::{Plugin, PluginError, Range, Segment, Setup, Taper};

    use super::*;
    use crate::abi::plugin::tests::Delaying;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free};

    const LEVEL_SEGMENTS: [Segment; 3] = [
        Segment::linear(0.5, -60.0, -24.0),
        Segment::linear(0.9, -24.0, -0.1),
        Segment::linear(1.0, 0.0, 0.0),
    ];

    const LEVELS: &[Parameter] = &[
        Parameter::new(
            "level",
            "Level",
            Range::Tapered(
                Taper::from_segments(&LEVEL_SEGMENTS)
                    .with_negative_infinity()
                    .with_top_label("Auto"),
            ),
            -24.0,
        )
        .with_unit("dB"),
        Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            0.0,
        )
        .with_unit("dB"),
        Parameter::new("angle", "Angle", Range::Steps { min: 0, max: 8 }, 0.0)
            .reversed()
            .wrapping()
            .with_ring(Ring::BoostCut),
    ];

    /// A level along a taper, −∞ at its least and Auto at its most, a gain, and an angle that says more than its range.
    struct Leveled;

    impl Plugin for Leveled {
        const NAME: &'static str = "Leveled";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = LEVELS;
        type Processor = Delaying;

        fn new() -> Self {
            Leveled
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }
    }

    const DRIVE: [Parameter; 1] =
        [Parameter::new("drive", "Drive", Range::Toggle, 0.0).with_short_name("Drv")];

    /// Its drive named, while on, in more bytes than hosts give a name, in characters of two bytes each, and its on read
    /// as such a text too.
    struct Renamed;

    impl Plugin for Renamed {
        const NAME: &'static str = "Renamed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &DRIVE;
        type Processor = Delaying;

        fn new() -> Self {
            Renamed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn parameter_name(&self, index: usize, parameters: &Parameters) -> Option<String> {
            (parameters.plain(index) > 0.0).then(|| "é".repeat(200))
        }

        fn parameter_text(&self, _: usize, plain: f64, _: &Parameters) -> Option<String> {
            (plain > 0.0).then(|| "é".repeat(200))
        }
    }

    /// The label of `kind` the glue writes into 256 bytes, the most it wrote, and whether all of it fit.
    fn label(plugin: *const PfPlugin, index: u32, kind: u32) -> (String, bool) {
        let mut buffer = [0 as c_char; 256];
        // SAFETY: the test passes a live instance, and `buffer` holds its length in writable bytes.
        let fit = unsafe {
            plugframe_parameter_label(plugin, index, kind, buffer.as_mut_ptr(), buffer.len())
        };
        // SAFETY: the glue wrote a nul-terminated string into `buffer`, or left it zeroed.
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        let text = text
            .to_str()
            .expect("the glue writes a parameter's text as UTF-8")
            .to_owned();
        (text, fit)
    }

    #[test]
    fn an_older_plugin_s_parameter_becomes_the_one_of_the_id_or_the_bypass() {
        // SAFETY: the format and the ids are nul-terminated strings, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Renamed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            let becomes = |id: &CStr| plugframe_replaced_parameter(plugin, id.as_ptr());
            assert_eq!(becomes(c"drive"), 0);
            assert_eq!(becomes(c"bypass"), plugframe_parameter_count(plugin));
            assert_eq!(becomes(c"Drive"), u32::MAX);
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_name_the_plugin_gives_is_its_name_and_short_name_cut_to_what_fits() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Renamed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            assert_eq!(label(plugin, 0, PF_LABEL_NAME), ("Drive".to_owned(), true));
            assert_eq!(
                label(plugin, 0, PF_LABEL_SHORT_NAME),
                ("Drv".to_owned(), true)
            );
            plugframe_set_normalized(plugin, 0, 1.0, false);
            for kind in [PF_LABEL_NAME, PF_LABEL_SHORT_NAME] {
                let (name, fit) = label(plugin, 0, kind);
                assert!(!fit);
                assert_eq!(name, "é".repeat(127), "as many whole characters as fit");
            }
            plugframe_free(plugin);
        }
    }

    #[test]
    fn what_a_parameter_says_beside_its_range_is_in_its_info() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Leveled>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            let info = |index| plugframe_parameter_info(plugin, index);
            assert_eq!(
                (info(0).flags, info(0).ring),
                (PF_PARAMETER_RAMPS, PF_RING_DOT)
            );
            assert_eq!(
                (info(2).flags, info(2).ring),
                (
                    PF_PARAMETER_REVERSED | PF_PARAMETER_WRAPPING,
                    PF_RING_BOOST_CUT
                )
            );
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_host_is_told_a_unit_it_knows_where_it_may_write_the_values_itself() {
        let of = |range| Parameter::new("p", "P", range, 0.0);
        let linear = Range::Linear {
            min: 0.0,
            max: 100.0,
        };
        for (text, expected) in [
            ("Hz", PF_UNIT_HERTZ),
            ("dB", PF_UNIT_DECIBELS),
            ("ms", PF_UNIT_MILLISECONDS),
            ("s", PF_UNIT_SECONDS),
            ("%", PF_UNIT_PERCENT),
            ("", PF_UNIT_CUSTOM),
            ("st", PF_UNIT_CUSTOM),
        ] {
            assert_eq!(unit(&of(linear).with_unit(text)), expected, "{text}");
        }
        const LEVEL: Taper = Taper::from_segments(&[Segment::linear(1.0, -60.0, 0.0)]);
        for known in [
            of(Range::Tapered(LEVEL)),
            of(Range::Steps { min: 0, max: 10 }),
        ] {
            assert_eq!(unit(&known.with_unit("dB")), PF_UNIT_DECIBELS, "{known:?}");
        }
        for own in [
            of(linear).with_text(|plain| plain.to_string(), |text| text.parse().ok()),
            of(linear).with_text_of(|plain, _| plain.to_string(), |text, _| text.parse().ok()),
            of(linear).with_decimals(2),
            of(Range::Tapered(LEVEL.with_negative_infinity())),
            of(Range::Tapered(LEVEL.with_top_label("Auto"))),
            of(Range::Choice(&["12", "24"])),
        ] {
            assert_eq!(unit(&own.with_unit("dB")), PF_UNIT_CUSTOM, "{own:?}");
        }
    }

    /// The first parameter's text with its unit at plain `value`, as the glue writes it.
    fn text_with_unit(plugin: *const PfPlugin, value: f64) -> String {
        let mut buffer = [0 as c_char; 64];
        // SAFETY: the test passes a live instance, and `buffer` holds its length in writable bytes.
        let written = unsafe {
            plugframe_parameter_text_with_unit(plugin, 0, value, buffer.as_mut_ptr(), buffer.len())
        };
        assert!(written, "{value}");
        // SAFETY: the glue wrote a nul-terminated string into `buffer`.
        let text = unsafe { CStr::from_ptr(buffer.as_ptr()) };
        text.to_str()
            .expect("the glue writes a parameter's text as UTF-8")
            .to_owned()
    }

    #[test]
    fn the_text_with_its_unit_is_the_parameter_s_and_too_long_a_text_is_not_written() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Leveled>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            for value in [-60.0, -24.0, -0.1, 0.0] {
                assert_eq!(
                    text_with_unit(plugin, value),
                    LEVELS[0].text_with_unit(value)
                );
            }
            let mut short = [0 as c_char; 4];
            assert!(!plugframe_parameter_text_with_unit(
                plugin,
                0,
                -24.0,
                short.as_mut_ptr(),
                short.len()
            ));
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_text_the_plugin_gives_is_cut_to_what_fits() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Renamed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            assert_eq!(text_with_unit(plugin, 0.0), "Off");
            // Of the 64 bytes the test gives, the last for the nul.
            assert_eq!(text_with_unit(plugin, 1.0), "é".repeat(31));
            plugframe_free(plugin);
        }
    }

    /// `normalized` in Pro Tools' nearest step, as it gives a value back.
    fn in_pro_tools_steps(normalized: f64) -> f64 {
        (normalized / PRO_TOOLS_STEP).round() * PRO_TOOLS_STEP
    }

    #[test]
    fn pro_tools_most_is_the_most_and_its_other_values_are_taken_as_f32_holds_them() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Leveled>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            // The most, as Pro Tools gives it back.
            let most = 1.0 - PRO_TOOLS_STEP;
            assert_eq!(most.to_bits(), 0x3fef_ffff_ffe0_0000);
            plugframe_set_normalized(plugin, 1, most, false);
            assert_eq!(plugframe_parameter_value(plugin, 1), 12.0);
            plugframe_set_normalized(plugin, 1, in_pro_tools_steps(0.5), false);
            assert_eq!(plugframe_parameter_value(plugin, 1), -6.0);
            // The value Pro Tools shows for a step it holds near the most, of a parameter elsewhere.
            assert_eq!(
                plugframe_parameter_to_plain(plugin, 1, 1.0 - 64.0 * PRO_TOOLS_STEP),
                12.0
            );
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_value_pro_tools_gives_back_a_step_off_is_the_parameter_s_own() {
        // SAFETY: the format is a nul-terminated string, and the instance is freed once, after its last use.
        unsafe {
            let plugin = new::<Leveled>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            // The default, 0 dB at 2/3, which `f32` does not hold.
            let default = plugframe_parameter_normalized(plugin, 1);
            assert_ne!(f64::from(default as f32), default);
            plugframe_set_normalized(plugin, 1, in_pro_tools_steps(default), false);
            assert_eq!(plugframe_parameter_value(plugin, 1), 0.0);
            assert_eq!(
                plugframe_parameter_to_plain(plugin, 1, in_pro_tools_steps(default)),
                0.0
            );
            plugframe_free(plugin);
        }
    }
}

/// The curves AudioToolbox draws by the flags `au_display` gives, asked of a unit of this process alone.
#[cfg(all(test, target_os = "macos"))]
mod curve_tests {
    use std::ffi::c_void;
    use std::ptr;

    use plugframe::{Parameter, Range};

    use super::au_display;

    type OsStatus = i32;
    type Unit = *mut c_void;

    const INVALID_PROPERTY: OsStatus = -10879;
    const INVALID_PARAMETER: OsStatus = -10878;
    /// `kAudioUnitGetPropertyInfoSelect` and `kAudioUnitGetPropertySelect`.
    const GET_PROPERTY_INFO: i16 = 3;
    const GET_PROPERTY: i16 = 4;
    /// `kAudioUnitProperty_ParameterList`, `_ParameterInfo` and `_ElementCount`.
    const PARAMETER_LIST: u32 = 3;
    const PARAMETER_INFO: u32 = 4;
    const ELEMENT_COUNT: u32 = 11;
    /// `kAudioUnitParameterFlag_IsReadable` and `_IsWritable`.
    const READ_AND_WRITTEN: u32 = (1 << 30) | (1 << 31);

    #[repr(C)]
    struct Description {
        kind: u32,
        subtype: u32,
        manufacturer: u32,
        flags: u32,
        flags_mask: u32,
    }

    #[repr(C)]
    struct Interface {
        open: extern "C" fn(*mut c_void, Unit) -> OsStatus,
        close: extern "C" fn(*mut c_void) -> OsStatus,
        lookup: extern "C" fn(i16) -> *const c_void,
        reserved: *const c_void,
    }

    /// An `AudioUnitParameterInfo`.
    #[repr(C)]
    struct Info {
        name: [u8; 52],
        unit_name: *const c_void,
        clump: u32,
        cf_name: *const c_void,
        unit: u32,
        min: f32,
        max: f32,
        default: f32,
        flags: u32,
    }

    /// An `AudioUnitParameter`.
    #[repr(C)]
    struct UnitParameter {
        unit: Unit,
        id: u32,
        scope: u32,
        element: u32,
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioComponentRegister(
            description: *const Description,
            name: *const c_void,
            version: u32,
            factory: extern "C" fn(*const Description) -> *mut Interface,
        ) -> *mut c_void;
        fn AudioComponentInstanceNew(component: *mut c_void, unit: *mut Unit) -> OsStatus;
        fn AudioComponentInstanceDispose(unit: Unit) -> OsStatus;
        fn AUParameterValueToLinear(value: f32, parameter: *const UnitParameter) -> f32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithCString(
            allocator: *const c_void,
            text: *const std::ffi::c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }

    const MIN: f64 = 20.0;
    const MAX: f64 = 2_000.0;

    const fn skewed(factor: f64) -> Parameter {
        let range = Range::Skewed {
            min: MIN,
            max: MAX,
            factor,
        };
        Parameter::new("skewed", "Skewed", range, MIN)
    }

    const LOGARITHMIC: Parameter = Parameter::new(
        "logarithmic",
        "Logarithmic",
        Range::Logarithmic { min: MIN, max: MAX },
        MIN,
    );

    /// The unit's parameters, by id.
    const DRAWN: [Parameter; 6] = [
        LOGARITHMIC,
        skewed(0.5),
        skewed(2.0),
        skewed(0.333),
        skewed(3.0),
        Parameter::new(
            "linear",
            "Linear",
            Range::Linear { min: MIN, max: MAX },
            MIN,
        ),
    ];

    extern "C" fn open(_unit: *mut c_void, _instance: Unit) -> OsStatus {
        0
    }

    extern "C" fn close(_unit: *mut c_void) -> OsStatus {
        0
    }

    extern "C" fn factory(_description: *const Description) -> *mut Interface {
        // AudioToolbox may write to it, so each instance has one of its own, never freed.
        Box::into_raw(Box::new(Interface {
            open,
            close,
            lookup,
            reserved: ptr::null(),
        }))
    }

    extern "C" fn lookup(selector: i16) -> *const c_void {
        match selector {
            GET_PROPERTY_INFO => property_info as *const c_void,
            GET_PROPERTY => property as *const c_void,
            _ => ptr::null(),
        }
    }

    /// The size of `property` in `scope`; `None` for one the unit has not.
    fn size(property: u32, scope: u32) -> Option<u32> {
        match (property, scope) {
            (PARAMETER_LIST, 0) => Some(size_of::<[u32; DRAWN.len()]>() as u32),
            (PARAMETER_LIST, _) => Some(0),
            (PARAMETER_INFO, 0) => Some(size_of::<Info>() as u32),
            (ELEMENT_COUNT, _) => Some(size_of::<u32>() as u32),
            _ => None,
        }
    }

    unsafe extern "C" fn property_info(
        _unit: *mut c_void,
        property: u32,
        scope: u32,
        _element: u32,
        out_size: *mut u32,
        out_writable: *mut u8,
    ) -> OsStatus {
        let Some(size) = size(property, scope) else {
            return INVALID_PROPERTY;
        };
        // SAFETY: each pointer is null or AudioToolbox's to be written.
        unsafe {
            if !out_size.is_null() {
                out_size.write(size);
            }
            if !out_writable.is_null() {
                out_writable.write(0);
            }
        }
        0
    }

    unsafe extern "C" fn property(
        _unit: *mut c_void,
        property: u32,
        scope: u32,
        element: u32,
        out: *mut c_void,
        out_size: *mut u32,
    ) -> OsStatus {
        let Some(size) = size(property, scope) else {
            return INVALID_PROPERTY;
        };
        // SAFETY: AudioToolbox asks with the size it was told, of the property's type.
        unsafe {
            out_size.write(size);
            match property {
                PARAMETER_LIST if scope == 0 => out
                    .cast::<[u32; DRAWN.len()]>()
                    .write(std::array::from_fn(|id| id as u32)),
                PARAMETER_INFO => {
                    let Some(parameter) = DRAWN.get(element as usize) else {
                        return INVALID_PARAMETER;
                    };
                    out.cast::<Info>().write(Info {
                        name: [0; 52],
                        unit_name: ptr::null(),
                        clump: 0,
                        cf_name: ptr::null(),
                        unit: 0,
                        min: MIN as f32,
                        max: MAX as f32,
                        default: MIN as f32,
                        flags: READ_AND_WRITTEN | au_display(parameter),
                    });
                }
                ELEMENT_COUNT => out.cast::<u32>().write(u32::from(scope == 0)),
                _ => {}
            }
        }
        0
    }

    #[test]
    fn a_host_s_curve_is_the_range_s() {
        const CODE: u32 = u32::from_be_bytes(*b"PfCv");
        let description = Description {
            kind: u32::from_be_bytes(*b"aufx"),
            subtype: CODE,
            manufacturer: CODE,
            flags: 0,
            flags_mask: 0,
        };
        let mut unit: Unit = ptr::null_mut();
        // SAFETY: the description and the name live for the calls, the factory gives a unit's interface, and the
        // instance is written to a local.
        let status = unsafe {
            const UTF8: u32 = 0x0800_0100;
            let name = CFStringCreateWithCString(ptr::null(), c"plugframe: Curves".as_ptr(), UTF8);
            let component = AudioComponentRegister(&raw const description, name, 1, factory);
            CFRelease(name);
            AudioComponentInstanceNew(component, &raw mut unit)
        };
        assert_eq!(status, 0, "AudioToolbox makes the unit");
        for (id, parameter) in (0..).zip(&DRAWN) {
            let asked = UnitParameter {
                unit,
                id,
                scope: 0,
                element: 0,
            };
            for part in [0.0, 0.1, 0.25, 0.5, 0.8, 1.0] {
                let plain = MIN + (MAX - MIN) * part;
                // SAFETY: the unit is alive, and the parameter asked for a local.
                let drawn = unsafe { AUParameterValueToLinear(plain as f32, &raw const asked) };
                let normalized = parameter.normalized(plain);
                assert!(
                    (f64::from(drawn) - normalized).abs() < 1e-3,
                    "{} {plain}: {drawn}, not {normalized}",
                    parameter.id()
                );
            }
        }
        // SAFETY: the unit is alive and disposed of once, here.
        unsafe { AudioComponentInstanceDispose(unit) };
    }

    #[test]
    fn a_reversed_range_and_a_factor_of_no_curve_are_drawn_as_a_line() {
        for parameter in [LOGARITHMIC.reversed(), skewed(2.0).reversed(), skewed(1.5)] {
            assert_eq!(au_display(&parameter), 0, "{parameter:?}");
        }
    }
}
