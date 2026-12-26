//! The C ABI that the Audio Unit and AAX C++ glue links against, and that glue's sources, which build a plugin of every
//! kind (an effect, a MIDI-controlled effect, an instrument or a MIDI effect) as an AU v2 unit of the kind's type, with
//! Apple's AudioUnitSDK, and as an AAX plugin: an effect's with an AudioSuite plugin where its manifest gives
//! AudioSuite or analysis ids, which analyses too for a plugin with an `Analysis`. `cargo plugframe au` and `aax` build
//! a plugin's bundles from them, of the kind its manifest names.
//!
//! The plugin's crate builds as a static library too, and exports the one function that knows its type with
//! `plugframe_glue::export!(MyPlugin);`. The AAX SDK is not part of this crate: an AAX build takes the path of an SDK
//! the developer downloads from Avid.

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

// A VST3 or CLAP bundle's build leaves the C ABI unexported, and nothing in it calls the ABI's functions, nor the
// messages only they give.
#[cfg_attr(plugframe_bundle, allow(dead_code))]
mod abi;
#[cfg(target_os = "macos")]
#[cfg_attr(plugframe_bundle, allow(dead_code))]
mod au_view;
#[cfg_attr(plugframe_bundle, allow(dead_code))]
mod glued;
#[cfg_attr(plugframe_bundle, allow(dead_code))]
mod midi_maps;
#[cfg_attr(plugframe_bundle, allow(dead_code))]
mod note_ids;

/// Counts the allocations of the tests' calls on the audio thread, which the mappings' tests find none of.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;

pub use abi::{
    PF_KIND_EFFECT, PF_KIND_INSTRUMENT, PF_KIND_MIDI_CONTROLLED_EFFECT, PF_KIND_MIDI_EFFECT,
    PF_LABEL_ID, PF_LABEL_NAME, PF_LABEL_SHORT_NAME, PF_LABEL_UNIT, PF_PARAMETER_DYNAMICS_BYPASS,
    PF_PARAMETER_EQUALIZER_BYPASS, PF_PARAMETER_FOR_EXPERTS, PF_PARAMETER_HAS_DEPENDENTS,
    PF_PARAMETER_HIDDEN, PF_PARAMETER_RAMPS, PF_PARAMETER_READ_ONLY, PF_PARAMETER_REVERSED,
    PF_PARAMETER_WRAPPING, PF_RING_BOOST_CUT, PF_RING_DOT, PF_RING_SPREAD, PF_RING_WRAP,
    PF_SHAPE_INPUT, PF_SHAPE_MIDI_INPUT, PF_SHAPE_MIDI_OUTPUT, PF_SHAPE_MPE, PF_SHAPE_OUTPUT,
    PF_UNIT_CUSTOM, PF_UNIT_DECIBELS, PF_UNIT_HERTZ, PF_UNIT_MILLISECONDS, PF_UNIT_PERCENT,
    PF_UNIT_SECONDS, PfBytes, PfClipReader, PfEditor, PfEditorHost, PfEdits, PfMidiSender,
    PfPacketSender, PfParameterInfo, PfPlugin, PfSize, PfTransport,
};
#[cfg(target_os = "macos")]
pub use au_view::{PfCocoaView, plugframe_au_cocoa_view};
// What `export!` expands to calls this, which is no API of its own: it changes as the macro does.
#[doc(hidden)]
pub use abi::new;

/// Whether `P` shows the host its gain reduction (`Plugin::GAIN_REDUCTION_METER`), for `export!`.
#[doc(hidden)]
pub fn gain_reduction_meter<P: plugframe::Plugin>() -> bool {
    P::GAIN_REDUCTION_METER
}

/// How many meters `P` shows the host besides the gain reduction's (`Plugin::METERS`), for `export!`.
#[doc(hidden)]
pub fn meter_count<P: plugframe::Plugin>() -> u32 {
    P::METERS.len() as u32
}

/// How an AAX host shows a meter, by AAX's numbers: its type (`AAX_EMeterType`), its orientation
/// (`AAX_EMeterOrientation`) and its ballistics (`AAX_EMeterBallisticType`), the host's own or, 1, none.
#[doc(hidden)]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PfMeter {
    pub kind: u32,
    pub orientation: u32,
    pub ballistics: u32,
}

// The layout `plugframe.h` gives it.
const _: () = assert!(size_of::<PfMeter>() == 12 && std::mem::offset_of!(PfMeter, ballistics) == 8);

/// Writes how an AAX host shows `P`'s meter at `index` to `shown` and its name into `buffer`, `capacity` bytes,
/// nul-terminated, and gives whether there is one and its name fit, for `export!`.
///
/// # Safety
///
/// `shown` is null or one writable value; `buffer` is null or holds `capacity` writable bytes.
#[doc(hidden)]
pub unsafe fn meter<P: plugframe::Plugin>(
    index: u32,
    shown: *mut PfMeter,
    buffer: *mut std::ffi::c_char,
    capacity: usize,
) -> bool {
    let Some(meter) = P::METERS.get(index as usize) else {
        return false;
    };
    // SAFETY: the caller passes one writable value or null.
    if let Some(shown) = unsafe { shown.as_mut() } {
        *shown = PfMeter {
            kind: plugframe::wrapper::aax_meter_type(meter.kind()),
            orientation: plugframe::wrapper::aax_meter_orientation(meter.kind()),
            ballistics: u32::from(!meter.decays()),
        };
    }
    // SAFETY: the caller passes `capacity` writable bytes or null.
    unsafe { abi::write_text(meter.name(), buffer, capacity) }
}

/// Whether `P` takes a key input (`Plugin::SIDECHAIN`), for `export!`.
#[doc(hidden)]
pub fn sidechain<P: plugframe::Plugin>() -> bool {
    P::SIDECHAIN
}

/// Whether an AU of `P` may process each channel with a processor of its own (`Plugin::PROCESSOR_PER_CHANNEL`), for
/// `export!`.
#[doc(hidden)]
pub fn processor_per_channel<P: plugframe::Plugin>() -> bool {
    P::PROCESSOR_PER_CHANNEL
}

/// Whether `P` asks its host to play and stop (`Plugin::REQUESTS_TRANSPORT`), for `export!`.
#[doc(hidden)]
pub fn requests_transport<P: plugframe::Plugin>() -> bool {
    P::REQUESTS_TRANSPORT
}

/// Writes the numbers of the layouts of `P`'s main output that come with an input of the same layout, or with none, in
/// its order, up to `capacity`, to `layouts`, and gives how many there are, for `export!`: its `LAYOUTS` where it lists
/// no `BUSES`, an instrument's outputs, and none for a MIDI effect.
///
/// # Safety
///
/// `layouts` is null or holds `capacity` writable numbers.
#[doc(hidden)]
pub unsafe fn layouts<P: plugframe::Plugin>(layouts: *mut u32, capacity: u32) -> u32 {
    let mut outputs: Vec<plugframe::Layout> = Vec::new();
    for buses in plugframe::wrapper::buses::<P>() {
        if let Some(output) = buses.output()
            && buses.input().is_none_or(|input| input == output)
            && !outputs.contains(&output)
        {
            outputs.push(output);
        }
    }
    // SAFETY: the caller passes `capacity` numbers or null.
    unsafe { abi::write_numbers(&outputs, layouts, capacity) }
}

/// Writes the numbers of the layouts of each of `P`'s pairs of main input and output (`plugframe::wrapper::buses`),
/// in its order, the input's to `inputs` and the output's to `outputs`, `u32::MAX` for none, up to `capacity` pairs,
/// and gives how many pairs there are, for `export!`.
///
/// # Safety
///
/// `inputs` and `outputs` are each null or hold `capacity` writable numbers.
#[doc(hidden)]
pub unsafe fn buses<P: plugframe::Plugin>(
    inputs: *mut u32,
    outputs: *mut u32,
    capacity: u32,
) -> u32 {
    // SAFETY: the caller passes `capacity` numbers or null, each.
    unsafe { abi::write_buses(&plugframe::wrapper::buses::<P>(), inputs, outputs, capacity) }
}

/// Writes the numbers of the layouts of `P`'s auxiliary inputs where `input`, or of its auxiliary outputs, in its
/// order, up to `capacity`, to `layouts`, and gives how many there are, for `export!`.
///
/// # Safety
///
/// `layouts` is null or holds `capacity` writable numbers.
#[doc(hidden)]
pub unsafe fn aux_buses<P: plugframe::Plugin>(
    input: bool,
    layouts: *mut u32,
    capacity: u32,
) -> u32 {
    let buses = if input { P::AUX_INPUTS } else { P::AUX_OUTPUTS };
    let buses: Vec<plugframe::Layout> = buses.iter().map(|bus| bus.layout()).collect();
    // SAFETY: the caller passes `capacity` numbers or null.
    unsafe { abi::write_numbers(&buses, layouts, capacity) }
}

/// Writes the name of `P`'s auxiliary input at `index` where `input`, or of its auxiliary output, into `buffer`,
/// `capacity` bytes, nul-terminated, and gives whether there is one and it fit, for `export!`.
///
/// # Safety
///
/// `buffer` is null or holds `capacity` writable bytes.
#[doc(hidden)]
pub unsafe fn aux_name<P: plugframe::Plugin>(
    input: bool,
    index: u32,
    buffer: *mut std::ffi::c_char,
    capacity: usize,
) -> bool {
    let buses = if input { P::AUX_INPUTS } else { P::AUX_OUTPUTS };
    let Some(bus) = buses.get(index as usize) else {
        return false;
    };
    // SAFETY: the caller passes `capacity` writable bytes or null.
    unsafe { abi::write_text(bus.name(), buffer, capacity) }
}

/// Takes the `length` bytes at `data`, JSON in UTF-8, which are there for the call alone; `context` is the one given
/// beside it.
#[doc(hidden)]
pub type PfSink =
    unsafe extern "C" fn(context: *mut std::ffi::c_void, data: *const u8, length: usize);

/// Gives `sink`, once, `P`'s factory presets in JSON (`plugframe::wrapper::presets_json`), with `context`; not where the
/// plugin panics or there is no sink. For `export!`.
///
/// # Safety
///
/// `sink` takes `context` and the bytes of its call.
#[doc(hidden)]
pub unsafe fn describe_presets<P: plugframe::Plugin>(
    sink: Option<PfSink>,
    context: *mut std::ffi::c_void,
) {
    plugframe::panics::caught((), || {
        if let Some(sink) = sink {
            let json = plugframe::wrapper::presets_json::<P>();
            // SAFETY: the bytes are there for the call, and the caller gave the context for the sink.
            unsafe { sink(context, json.as_ptr(), json.len()) };
        }
    });
}

/// How many MIDI outputs `P` has, for `export!`.
#[doc(hidden)]
pub fn midi_outputs<P: plugframe::Plugin>() -> u32 {
    plugframe::wrapper::midi_outputs::<P>().len() as u32
}

/// Writes the name `P` gives its MIDI output at `index` into `buffer`, `capacity` bytes, nul-terminated, and gives
/// whether it names one and it fit, for `export!`.
///
/// # Safety
///
/// `buffer` is null or holds `capacity` writable bytes.
#[doc(hidden)]
pub unsafe fn midi_output_name<P: plugframe::Plugin>(
    index: u32,
    buffer: *mut std::ffi::c_char,
    capacity: usize,
) -> bool {
    let Some(name) = P::MIDI_OUTPUTS.get(index as usize) else {
        return false;
    };
    // SAFETY: the caller passes `capacity` writable bytes or null.
    unsafe { abi::write_text(name, buffer, capacity) }
}

/// `P`'s buses and MIDI as `PF_SHAPE_*` bits: whether it has a main input, an audio output, takes notes and MIDI,
/// sends them, and reads MPE, for `export!`.
#[doc(hidden)]
pub fn shape<P: plugframe::Plugin>() -> u32 {
    abi::shape_bits(plugframe::wrapper::Shape::of::<P>(), P::MPE)
}

/// Exports `$plugin` from the crate's static library for the C++ glue: `plugframe_new`, which makes an instance, and
/// `plugframe_gain_reduction_meter`, `plugframe_meter_count`, `plugframe_meter`, `plugframe_sidechain`,
/// `plugframe_processor_per_channel`, `plugframe_requests_transport`, `plugframe_layouts`, `plugframe_buses`,
/// `plugframe_shape`, `plugframe_aux_buses`, `plugframe_aux_name`, `plugframe_midi_outputs` and
/// `plugframe_midi_output_name`, which say what the plugin shows the host and takes before there is one; and
/// `plugframe_describe_presets`, for `cargo plugframe presets`. Where `cargo plugframe bundle` builds the crate's VST3
/// and CLAP bundles, it exports nothing, as the glue exports none of its C ABI: the bundles export their formats' entry
/// points alone.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        $crate::__export_glue!($plugin);
    };
}

/// What `export!` expands to where the glue's C ABI is exported: the functions it names.
#[doc(hidden)]
#[cfg(not(plugframe_bundle))]
#[macro_export]
macro_rules! __export_glue {
    ($plugin:ty) => {
        /// A new instance for the C++ glue; `format` names the format in the log, and `kind` the kind of plugin the
        /// bundle was built as. Null when the plugin panics as it is made, and when it is another kind.
        ///
        /// # Safety
        ///
        /// `format` is a nul-terminated string.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_new(
            format: *const ::std::ffi::c_char,
            kind: u32,
        ) -> *mut $crate::PfPlugin {
            // SAFETY: the caller passes a nul-terminated string.
            unsafe { $crate::new::<$plugin>(format, kind) }
        }

        /// Whether the plugin shows the host its gain reduction, as the AAX plugin is described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_gain_reduction_meter() -> bool {
            $crate::gain_reduction_meter::<$plugin>()
        }

        /// Whether the plugin takes a key input, as the AU's and the AAX plugin's buses are described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_sidechain() -> bool {
            $crate::sidechain::<$plugin>()
        }

        /// Whether an AU of the plugin may process each channel with a processor of its own.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_processor_per_channel() -> bool {
            $crate::processor_per_channel::<$plugin>()
        }

        /// Whether the plugin asks its host to play and stop, as the AAX plugin is described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_requests_transport() -> bool {
            $crate::requests_transport::<$plugin>()
        }

        /// Writes the numbers of the layouts of the plugin's main output that come with an input of the same
        /// layout, or with none, up to `capacity`, to `layouts`, and gives how many there are, as the AAX plugin's
        /// stems are described.
        ///
        /// # Safety
        ///
        /// `layouts` is null or holds `capacity` writable numbers.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_layouts(layouts: *mut u32, capacity: u32) -> u32 {
            // SAFETY: the caller passes `capacity` numbers or null.
            unsafe { $crate::layouts::<$plugin>(layouts, capacity) }
        }

        /// Writes the numbers of the layouts of each of the plugin's pairs of main input and output, the input's to
        /// `inputs` and the output's to `outputs`, none as `u32::MAX`, up to `capacity` pairs, and gives how many
        /// there are, as the AU's channels are described.
        ///
        /// # Safety
        ///
        /// `inputs` and `outputs` are each null or hold `capacity` writable numbers.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_buses(
            inputs: *mut u32,
            outputs: *mut u32,
            capacity: u32,
        ) -> u32 {
            // SAFETY: the caller passes `capacity` numbers or null, each.
            unsafe { $crate::buses::<$plugin>(inputs, outputs, capacity) }
        }

        /// The plugin's buses and MIDI, as bits: a main input 1, an audio output 2, notes and MIDI in 4 and out 8.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_shape() -> u32 {
            $crate::shape::<$plugin>()
        }

        /// Writes the numbers of the layouts of the plugin's auxiliary inputs where `input`, or of its auxiliary
        /// outputs, up to `capacity`, to `layouts`, and gives how many there are, as the AU's elements and the AAX
        /// plugin's auxiliary output stems are described.
        ///
        /// # Safety
        ///
        /// `layouts` is null or holds `capacity` writable numbers.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_aux_buses(
            input: bool,
            layouts: *mut u32,
            capacity: u32,
        ) -> u32 {
            // SAFETY: the caller passes `capacity` numbers or null.
            unsafe { $crate::aux_buses::<$plugin>(input, layouts, capacity) }
        }

        /// Writes the name of the plugin's auxiliary input at `index` where `input`, or of its auxiliary output, into
        /// `buffer`, `capacity` bytes, nul-terminated, and gives whether there is one and it fit.
        ///
        /// # Safety
        ///
        /// `buffer` is null or holds `capacity` writable bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_aux_name(
            input: bool,
            index: u32,
            buffer: *mut ::std::ffi::c_char,
            capacity: usize,
        ) -> bool {
            // SAFETY: the caller passes `capacity` writable bytes or null.
            unsafe { $crate::aux_name::<$plugin>(input, index, buffer, capacity) }
        }

        /// Gives `sink`, once, the plugin's factory presets in JSON, each with its state, with `context`. The C++ glue
        /// calls it nowhere, nor does its header declare it: `cargo plugframe presets` alone does, in the dynamic
        /// library cargo builds.
        ///
        /// # Safety
        ///
        /// `sink` takes `context` and the bytes of its call.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_describe_presets(
            sink: ::std::option::Option<$crate::PfSink>,
            context: *mut ::std::ffi::c_void,
        ) {
            // SAFETY: the caller passes a sink that takes its context.
            unsafe { $crate::describe_presets::<$plugin>(sink, context) }
        }

        /// How many MIDI outputs the plugin has, 0 for one that sends no notes and MIDI, as the AU's and the AAX
        /// plugin's are described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_midi_outputs() -> u32 {
            $crate::midi_outputs::<$plugin>()
        }

        /// Writes the name the plugin gives its MIDI output at `index` into `buffer`, `capacity` bytes, nul-terminated,
        /// and gives whether it names one and it fit.
        ///
        /// # Safety
        ///
        /// `buffer` is null or holds `capacity` writable bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_midi_output_name(
            index: u32,
            buffer: *mut ::std::ffi::c_char,
            capacity: usize,
        ) -> bool {
            // SAFETY: the caller passes `capacity` writable bytes or null.
            unsafe { $crate::midi_output_name::<$plugin>(index, buffer, capacity) }
        }

        /// How many meters the plugin shows the host besides the gain reduction's, as the AAX plugin is described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_meter_count() -> u32 {
            $crate::meter_count::<$plugin>()
        }

        /// Writes how an AAX host shows the plugin's meter at `index` to `shown` and its name into `buffer`,
        /// `capacity` bytes, nul-terminated, and gives whether there is one and its name fit, as the AAX plugin is
        /// described.
        ///
        /// # Safety
        ///
        /// `shown` is null or one writable value; `buffer` is null or holds `capacity` writable bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_meter(
            index: u32,
            shown: *mut $crate::PfMeter,
            buffer: *mut ::std::ffi::c_char,
            capacity: usize,
        ) -> bool {
            // SAFETY: the caller passes one writable value or null, and `capacity` writable bytes or null.
            unsafe { $crate::meter::<$plugin>(index, shown, buffer, capacity) }
        }
    };
}

/// What `export!` expands to in a VST3 or CLAP bundle's build, which exports no C ABI of the glue's: nothing.
#[doc(hidden)]
#[cfg(plugframe_bundle)]
#[macro_export]
macro_rules! __export_glue {
    ($plugin:ty) => {};
}
