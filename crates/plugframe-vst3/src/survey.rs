//! The host survey's VST3 lines: what the host gives the component, raw. On the temporary `host-survey` branch only.

use std::ffi::{CStr, c_char, c_void};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

use vst3::Steinberg::Vst::ChannelContext::{
    kChannelColorKey, kChannelImageKey, kChannelIndexKey, kChannelIndexNamespaceKey,
    kChannelIndexNamespaceLengthKey, kChannelIndexNamespaceOrderKey, kChannelNameKey,
    kChannelNameLengthKey, kChannelPluginLocationKey, kChannelRuntimeIDKey, kChannelUIDKey,
    kChannelUIDLengthKey,
};
use vst3::Steinberg::Vst::PresetAttributes::{
    kFileName, kFilePathStringType, kName, kPlugInName, kStateType,
};
use vst3::Steinberg::Vst::{
    IAttributeList, IAttributeListTrait, IAudioPresentationLatency, IAutomationState,
    IComponentHandler2, IComponentHandler3, IComponentHandlerBusActivation,
    IComponentHandlerSystemTime, IDataExchangeHandler, IHostApplication, IHostApplicationTrait,
    IPlugInterfaceSupport, IPlugInterfaceSupportTrait, IPrefetchableSupport, IProgress,
    IStreamAttributes, IStreamAttributesTrait, ProcessContext, String128,
};
use vst3::Steinberg::{FUnknown, IBStream, TUID, kResultOk, kResultTrue};
use vst3::{ComRef, Interface};

use crate::strings;

/// Logs a VST3 survey line for the instance at `instance`.
macro_rules! line {
    ($instance:expr, $($what:tt)*) => {
        plugframe::survey::line("VST3", $instance, format_args!($($what)*))
    };
}
pub(crate) use line;

/// The interfaces whose support the plugin asks the host's `IPlugInterfaceSupport` about.
const ASKED: [(&str, [u8; 16]); 9] = [
    ("IComponentHandler2", IComponentHandler2::IID),
    ("IComponentHandler3", IComponentHandler3::IID),
    (
        "IComponentHandlerBusActivation",
        IComponentHandlerBusActivation::IID,
    ),
    (
        "IComponentHandlerSystemTime",
        IComponentHandlerSystemTime::IID,
    ),
    ("IProgress", IProgress::IID),
    ("IAudioPresentationLatency", IAudioPresentationLatency::IID),
    ("IPrefetchableSupport", IPrefetchableSupport::IID),
    ("IAutomationState", IAutomationState::IID),
    ("IDataExchangeHandler", IDataExchangeHandler::IID),
];

/// The host's name and the interfaces it says it supports, from the context `initialize` gives.
pub(crate) fn host(instance: usize, context: *mut FUnknown) {
    // SAFETY: the host passes a live context for the call, or null.
    let Some(context) = (unsafe { ComRef::from_raw(context) }) else {
        line!(instance, "initialize: no context");
        return;
    };
    let name = context.cast::<IHostApplication>().map(|application| {
        let mut name: String128 = [0; 128];
        // SAFETY: `name` is writable for the String128 the call takes.
        let result = unsafe { application.getName(&mut name) };
        format!("{:?} (result {result})", strings::read_utf16(&name))
    });
    let name = name.unwrap_or_else(|| "none: no IHostApplication".to_owned());
    line!(instance, "initialize: host name {name}");
    let Some(support) = context.cast::<IPlugInterfaceSupport>() else {
        line!(instance, "initialize: no IPlugInterfaceSupport");
        return;
    };
    let mut answers = String::new();
    for (interface, iid) in ASKED {
        let iid: TUID = iid.map(|byte| byte as c_char);
        // SAFETY: `iid` is a 16-byte id that outlives the call.
        let result = unsafe { support.isPlugInterfaceSupported(&iid) };
        let _ = write!(
            answers,
            " {interface}={}",
            result == kResultTrue || result == kResultOk
        );
    }
    line!(instance, "initialize: interface support{answers}");
}

/// What `list` holds under `key`, tried as each kind an attribute list keeps; none for a key it does not hold.
fn attribute(list: &ComRef<'_, IAttributeList>, key: *const c_char) -> Option<String> {
    let mut text = [0u16; 1024];
    // SAFETY: the key is nul-terminated, and the buffer is writable for the bytes passed.
    let result = unsafe { list.getString(key, text.as_mut_ptr(), size_of_val(&text) as u32) };
    if result == kResultOk || result == kResultTrue {
        return Some(format!("string {:?}", strings::read_utf16(&text)));
    }
    let mut int = 0i64;
    // SAFETY: as above, the value writable.
    let result = unsafe { list.getInt(key, &mut int) };
    if result == kResultOk || result == kResultTrue {
        return Some(format!("int {int} ({int:#x})"));
    }
    let mut float = 0f64;
    // SAFETY: as above.
    let result = unsafe { list.getFloat(key, &mut float) };
    if result == kResultOk || result == kResultTrue {
        return Some(format!("float {float}"));
    }
    let mut data: *const c_void = std::ptr::null();
    let mut size = 0u32;
    // SAFETY: as above, both writable.
    let result = unsafe { list.getBinary(key, &mut data, &mut size) };
    if result == kResultOk || result == kResultTrue {
        return Some(format!("binary of {size} bytes"));
    }
    None
}

/// Every key of `list` the SDK names, as `what` gives them.
fn keys_of(list: &ComRef<'_, IAttributeList>, keys: &[*const c_char]) -> String {
    let mut text = String::new();
    for &key in keys {
        // SAFETY: the keys are the SDK's nul-terminated constants.
        let name = unsafe { CStr::from_ptr(key) }.to_string_lossy();
        match attribute(list, key) {
            Some(value) => {
                let _ = write!(text, "; {name}: {value}");
            }
            None => {
                let _ = write!(text, "; {name}: -");
            }
        }
    }
    text
}

/// Every channel context key the host gives in `setChannelContextInfos`.
pub(crate) fn channel_context(instance: usize, list: &ComRef<'_, IAttributeList>) {
    let keys = [
        kChannelUIDKey,
        kChannelUIDLengthKey,
        kChannelRuntimeIDKey,
        kChannelNameKey,
        kChannelNameLengthKey,
        kChannelColorKey,
        kChannelIndexKey,
        kChannelIndexNamespaceOrderKey,
        kChannelIndexNamespaceKey,
        kChannelIndexNamespaceLengthKey,
        kChannelImageKey,
        kChannelPluginLocationKey,
    ];
    line!(instance, "setChannelContextInfos{}", keys_of(list, &keys));
}

/// What the host says of a state stream: its file name and the preset attributes, for `call`.
pub(crate) fn stream(instance: usize, call: &str, stream: ComRef<'_, IBStream>, bytes: usize) {
    let Some(attributes) = stream.cast::<IStreamAttributes>() else {
        line!(instance, "{call} ({bytes} bytes): no IStreamAttributes");
        return;
    };
    let mut file: String128 = [0; 128];
    // SAFETY: `file` is writable for the String128 the call takes.
    let result = unsafe { attributes.getFileName(&mut file) };
    let file = (result == kResultOk || result == kResultTrue).then(|| strings::read_utf16(&file));
    // SAFETY: the stream's attributes live while the stream does, which is for the host's call.
    let keys = match unsafe { ComRef::from_raw(attributes.getAttributes()) } {
        Some(list) => keys_of(
            &list,
            &[
                kStateType,
                kFilePathStringType,
                kName,
                kFileName,
                kPlugInName,
            ],
        ),
        None => "; no attribute list".to_owned(),
    };
    line!(instance, "{call} ({bytes} bytes): file name {file:?}{keys}");
}

/// The bits of `ProcessContext::state` as their names.
fn flags(state: u32) -> String {
    const NAMES: [(u32, &str); 16] = [
        (1 << 1, "playing"),
        (1 << 2, "cycleActive"),
        (1 << 3, "recording"),
        (1 << 8, "systemTimeValid"),
        (1 << 9, "projectTimeMusicValid"),
        (1 << 10, "tempoValid"),
        (1 << 11, "barPositionValid"),
        (1 << 12, "cycleValid"),
        (1 << 13, "timeSigValid"),
        (1 << 14, "smpteValid"),
        (1 << 15, "clockValid"),
        (1 << 17, "contTimeValid"),
        (1 << 18, "chordValid"),
        (1 << 4, "bit4"),
        (1 << 5, "bit5"),
        (1 << 16, "bit16"),
    ];
    let names: Vec<&str> = NAMES
        .iter()
        .filter(|(bit, _)| state & bit != 0)
        .map(|&(_, name)| name)
        .collect();
    names.join("|")
}

/// What the processor last logged of the host's calls, so that the audio thread logs only a change.
#[derive(Default)]
pub(crate) struct Seen {
    /// The process mode, the context's flags and whether the call had frames, packed; `u64::MAX` before a call.
    last: AtomicU64,
}

impl Seen {
    pub(crate) fn new() -> Self {
        Seen {
            last: AtomicU64::new(u64::MAX),
        }
    }

    /// Logs the call's process mode and context where they differ from the last call's: the first call, a change of
    /// mode or of the context's flags, and a call of no frames after one with frames or back.
    pub(crate) fn process(
        &self,
        instance: usize,
        mode: i32,
        frames: i32,
        context: Option<&ProcessContext>,
    ) {
        if !plugframe::survey::enabled() {
            return;
        }
        let state = context.map_or(u32::MAX, |context| context.state);
        let packed = (u64::from(mode as u32 & 0xff) << 40)
            | (u64::from(frames > 0) << 32)
            | u64::from(state);
        if self.last.swap(packed, Ordering::Relaxed) == packed {
            return;
        }
        match context {
            None => line!(
                instance,
                "process: mode {mode}, {frames} frames, no context"
            ),
            Some(context) => line!(
                instance,
                "process: mode {mode}, {frames} frames, flags {}, rate {}, projectTimeSamples {}, systemTime {}, \
                 continousTimeSamples {}, projectTimeMusic {}, barPositionMusic {}, cycle {}..{}, tempo {}, \
                 signature {}/{}, smpteOffsetSubframes {}, frameRate {}/{:#x}, samplesToNextClock {}",
                flags(context.state),
                context.sampleRate,
                context.projectTimeSamples,
                context.systemTime,
                context.continousTimeSamples,
                context.projectTimeMusic,
                context.barPositionMusic,
                context.cycleStartMusic,
                context.cycleEndMusic,
                context.tempo,
                context.timeSigNumerator,
                context.timeSigDenominator,
                context.smpteOffsetSubframes,
                context.frameRate.framesPerSecond,
                context.frameRate.flags,
                context.samplesToNextClock,
            ),
        }
    }

    /// The next call logs whatever it shows, as after processing starts again.
    pub(crate) fn forget(&self) {
        self.last.store(u64::MAX, Ordering::Relaxed);
    }
}
