//! AudioToolbox's C interface, as much of it as the tests use, and the tests.

use std::cell::Cell;
use std::ffi::{CStr, c_void};
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::sync::Mutex;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use plugframe::{Layout, Param, Plugin};
use plugframe_probe::{
    DRIVE_KIND, ECHO, FINE, FINE_STEPS, FREQUENCY, GAIN, LOOKAHEAD, LOOKAHEAD_SAMPLES, LOW_LATENCY,
    MACRO, OFFLINE_FAIL, OLD_STATE_MARK, PEAK, PHASE, Probe, SEEN_MARK, SeenRecord, THRESHOLD,
    echo_samples, seen_in,
};
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioUnit,
    AudioUnitAddPropertyListener, AudioUnitGetParameter, AudioUnitGetProperty, AudioUnitInitialize,
    AudioUnitSetParameter, AudioUnitSetProperty, AudioUnitUninitialize, CFStringCreateWithCString,
    CLASS_INFO, CLASS_INFO_FROM_DOCUMENT, CfStringRef, Component, GLOBAL_SCOPE, OsStatus,
    StereoBuffers, Test, UTF8, Unit, class_info, pthread_main_np, run_main_until, set_class_info,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe",
    clap_id: "dev.plugframe.probe",
    au_unit: "aufx:PfPr:Pfrm",
};

type Observer =
    unsafe extern "C" fn(*const c_void, *mut c_void, CfStringRef, *const c_void, *const c_void);

/// An `AudioUnitParameterEvent` of the immediate kind: its union's first two fields, the offset and the value, then
/// the rest of the union, unused.
#[repr(C)]
struct ParameterEvent {
    scope: u32,
    element: u32,
    parameter: u32,
    event_type: u32,
    buffer_offset: u32,
    value: f32,
    unused: [u32; 2],
}

const INPUT_SCOPE: u32 = 1;
const OUTPUT_SCOPE: u32 = 2;
const HOST_IDENTIFIER: u32 = 46;
const SET_RENDER_CALLBACK: u32 = 23;
const SEEN: &str = "the AU's class info keeps what the probe saw";
const ELEMENT_NAME: u32 = 30;
const LATENCY: u32 = 12;
const FREQUENCY_RESPONSE: u32 = 52;
/// `kNumberOfResponseFrequencies`.
const RESPONSE_BINS: usize = 1_024;
const TAIL_TIME: u32 = 20;
const IMMEDIATE: u32 = 1;
const STREAM_FORMAT: u32 = 8;
const CHANNEL_LAYOUT: u32 = 19;
const SUPPORTED_LAYOUT_TAGS: u32 = 32;
/// `kAudioChannelLayoutTag_UseChannelDescriptions`.
const USE_DESCRIPTIONS: u32 = 0;
/// `kAudioChannelLayoutTag_UseChannelBitmap`.
const USE_BITMAP: u32 = 1 << 16;
const PARAMETER_INFO: u32 = 4;
const PARAMETER_ID_NAME: u32 = 34;
const PARAMETER_CLUMP_NAME: u32 = 35;
/// `kAudioUnitParameterName_Full`.
const FULL_NAME: i32 = -1;
const INVALID_PARAMETER: OsStatus = -10878;
const INVALID_PROPERTY: OsStatus = -10879;
const DEPENDENT_PARAMETERS: u32 = 45;
const PARAMETERS_FOR_OVERVIEW: u32 = 57;
const ICON_LOCATION: u32 = 39;
const CONTEXT_NAME: u32 = 25;
const NICK_NAME: u32 = 54;
/// `kAudioUnitParameterUnit_Decibels` and `kAudioUnitParameterUnit_CustomUnit`.
const DECIBELS: u32 = 13;
const CUSTOM_UNIT: u32 = 26;
/// `kAudioUnitParameterFlag_*`.
const OMIT_FROM_PRESETS: u32 = 1 << 13;
const VALUES_HAVE_STRINGS: u32 = 1 << 21;
const DISPLAY_LOGARITHMIC: u32 = 1 << 22;
const HIGH_RESOLUTION: u32 = 1 << 23;
const CAN_RAMP: u32 = 1 << 25;
const EXPERT_MODE: u32 = 1 << 26;
const GLOBAL_META: u32 = 1 << 28;

/// `kAudioUnitMigrateProperty_FromPlugin` and `kAudioUnitMigrateProperty_OldAutomation`.
const MIGRATE_FROM_PLUGIN: u32 = 4000;
const MIGRATE_OLD_AUTOMATION: u32 = 4001;
const INVALID_PROPERTY_VALUE: OsStatus = -10851;
/// `kOtherPluginFormat_kVST` and `kOtherPluginFormat_AU`.
const VST: u32 = 2;
const AU: u32 = 3;

/// An `AudioUnitOtherPluginDesc`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OtherPlugin {
    format: u32,
    unit_type: u32,
    subtype: u32,
    manufacturer: u32,
}

impl OtherPlugin {
    const fn new(format: u32, subtype: [u8; 4]) -> Self {
        Self {
            format,
            unit_type: u32::from_be_bytes(*b"aufx"),
            subtype: u32::from_be_bytes(subtype),
            manufacturer: u32::from_be_bytes(*b"PfOM"),
        }
    }
}

/// The older plugins the probe's manifest lists.
const OLD_UNIT: OtherPlugin = OtherPlugin::new(AU, *b"PfOP");
const OLD_VST: OtherPlugin = OtherPlugin::new(VST, *b"PfOV");

/// An `AudioUnitParameterValueTranslation`.
#[repr(C)]
struct Translation {
    plugin: OtherPlugin,
    old_parameter: u32,
    old_value: f32,
    parameter: u32,
    value: f32,
}

/// An `AudioUnitParameterInfo`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ParameterInfo {
    name: [u8; 52],
    unit_name: CfStringRef,
    clump: u32,
    cf_name: CfStringRef,
    unit: u32,
    min: f32,
    max: f32,
    default: f32,
    flags: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioUnitScheduleParameters(
        unit: AudioUnit,
        events: *const ParameterEvent,
        count: u32,
    ) -> OsStatus;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryCreateMutable(
        allocator: *const c_void,
        capacity: isize,
        keys: *const c_void,
        values: *const c_void,
    ) -> *mut c_void;
    fn CFDictionaryCreateMutableCopy(
        allocator: *const c_void,
        capacity: isize,
        dictionary: *const c_void,
    ) -> *mut c_void;
    fn CFDictionarySetValue(dictionary: *mut c_void, key: *const c_void, value: *const c_void);
    fn CFNumberCreate(allocator: *const c_void, kind: isize, value: *const c_void)
    -> *const c_void;
    fn CFEqual(first: *const c_void, second: *const c_void) -> u8;
    fn CFDictionaryRemoveValue(dictionary: *mut c_void, key: *const c_void);
    fn CFDictionaryGetValue(dictionary: *const c_void, key: *const c_void) -> *const c_void;
    fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    fn CFArrayGetCount(array: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(array: *const c_void, index: isize) -> *const c_void;
    fn CFDataGetLength(data: *const c_void) -> isize;
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFPropertyListCreateWithData(
        allocator: *const c_void,
        data: *const c_void,
        options: usize,
        format: *mut isize,
        error: *mut *const c_void,
    ) -> *const c_void;
    fn CFRelease(object: *const c_void);
    fn CFURLGetFileSystemRepresentation(
        url: *const c_void,
        resolve_against_base: u8,
        buffer: *mut u8,
        size: isize,
    ) -> u8;
    fn CFStringGetCString(
        string: CfStringRef,
        buffer: *mut std::ffi::c_char,
        size: isize,
        encoding: u32,
    ) -> u8;
    fn CFNotificationCenterGetLocalCenter() -> *const c_void;
    fn CFNotificationCenterAddObserver(
        center: *const c_void,
        observer: *const c_void,
        callback: Observer,
        name: CfStringRef,
        object: *const c_void,
        suspension: isize,
    );
    fn CFNotificationCenterRemoveObserver(
        center: *const c_void,
        observer: *const c_void,
        name: CfStringRef,
        object: *const c_void,
    );
}

/// The notification the probe posts as an instance drops, on the thread that drops it.
const DROPPED: &std::ffi::CStr = c"plugframe Probe dropped";
/// `kCFNumberSInt32Type`.
const SINT32: isize = 3;
/// `CFNotificationSuspensionBehaviorDeliverImmediately`.
const DELIVER_IMMEDIATELY: isize = 4;

/// Whether each instance the observer was told of dropped on the main thread.
static DROPS: Mutex<Vec<bool>> = Mutex::new(Vec::new());

/// Notes on which thread an instance dropped: this one, which posted the notification.
unsafe extern "C" fn note_drop(
    _center: *const c_void,
    _observer: *mut c_void,
    _name: CfStringRef,
    _object: *const c_void,
    _user_info: *const c_void,
) {
    // SAFETY: a plain query of the calling thread.
    let on_main = unsafe { pthread_main_np() } != 0;
    if let Ok(mut drops) = DROPS.lock() {
        drops.push(on_main);
    }
}

/// A property the unit told a listener of: which, its value then, in seconds, and whether on the main thread.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Told {
    property: u32,
    seconds: f64,
    on_main: bool,
}

static TOLD: Mutex<Vec<Told>> = Mutex::new(Vec::new());

/// Notes the property the unit tells of, with its value as the listener reads it.
unsafe extern "C" fn listen(
    _context: *mut c_void,
    unit: AudioUnit,
    property: u32,
    scope: u32,
    element: u32,
) {
    let mut seconds = 0.0f64;
    let mut size = size_of::<f64>() as u32;
    // SAFETY: the unit is alive while it calls its listener, and the property is a `Float64`.
    let status = unsafe {
        AudioUnitGetProperty(
            unit,
            property,
            scope,
            element,
            (&raw mut seconds).cast(),
            &raw mut size,
        )
    };
    // SAFETY: a plain query of the calling thread.
    let on_main = unsafe { pthread_main_np() } != 0;
    if status == 0
        && let Ok(mut told) = TOLD.lock()
    {
        told.push(Told {
            property,
            seconds,
            on_main,
        });
    }
}

/// Whether each waiting listener's call had its other thread read the property, in the order of the calls.
static ANSWERED: Mutex<Vec<bool>> = Mutex::new(Vec::new());

/// The waiting listeners' other threads, joined before their unit is disposed of.
static READERS: Mutex<Vec<thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// How long a waiting listener waits for its other thread: a unit that holds a lock the read takes keeps it longer.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// Waits, as a host's listener may, for another thread that reads the property the unit tells of.
unsafe extern "C" fn wait_for_a_reader(
    _context: *mut c_void,
    unit: AudioUnit,
    property: u32,
    scope: u32,
    element: u32,
) {
    let sent = Sent(unit);
    let (answer, answered) = mpsc::channel();
    let reader = thread::spawn(move || {
        let sent = sent;
        let mut seconds = 0.0f64;
        let mut size = size_of::<f64>() as u32;
        // SAFETY: the unit outlives the reader, which the test joins before it disposes of the unit.
        let status = unsafe {
            AudioUnitGetProperty(
                sent.0,
                property,
                scope,
                element,
                (&raw mut seconds).cast(),
                &raw mut size,
            )
        };
        let _ = answer.send(status);
    });
    if let Ok(mut readers) = READERS.lock() {
        readers.push(reader);
    }
    let read = answered.recv_timeout(ANSWER_WAIT) == Ok(0);
    if let Ok(mut answers) = ANSWERED.lock() {
        answers.push(read);
    }
}

/// Opens the probe's AU, uninitialized.
fn open(component: Component) -> AudioUnit {
    let mut unit: AudioUnit = std::ptr::null_mut();
    // SAFETY: the component is registered; the caller disposes of the unit.
    let status = unsafe { AudioComponentInstanceNew(component.raw(), &raw mut unit) };
    assert_eq!(
        status, 0,
        "AudioToolbox opens and initializes the probe's AU"
    );
    unit
}

/// Adds the waiting listener to `property` of `unit`.
fn wait_on(unit: AudioUnit, property: u32) {
    // SAFETY: the unit is alive; the listener goes with it.
    let status = unsafe {
        AudioUnitAddPropertyListener(unit, property, wait_for_a_reader, std::ptr::null_mut())
    };
    assert_eq!(status, 0, "the AU takes the property listener");
}

/// The waiting listeners' answers once one is in, running the main thread's run loop for 10 s at the most; none after
/// that. Their other threads are joined.
fn answers() -> Vec<bool> {
    let answers = answered();
    let readers = READERS
        .lock()
        .map(|mut readers| std::mem::take(&mut *readers))
        .unwrap_or_default();
    for reader in readers {
        let _ = reader.join();
    }
    answers
}

fn answered() -> Vec<bool> {
    run_main_until(|| {
        let answers = ANSWERED
            .lock()
            .map(|answers| answers.clone())
            .unwrap_or_default();
        (!answers.is_empty()).then_some(answers)
    })
    .unwrap_or_default()
}

/// An initialized instance of the probe's AU, its listeners on the latency and the tail.
fn listened(component: Component) -> Unit {
    let unit = Unit::new(component);
    for property in [LATENCY, TAIL_TIME] {
        // SAFETY: the unit is alive; the listener goes with it.
        let status = unsafe {
            AudioUnitAddPropertyListener(unit.raw(), property, listen, std::ptr::null_mut())
        };
        assert_eq!(status, 0, "the AU takes the property listener");
    }
    unit
}

/// The unit, to hand to another thread, as a host's render thread has it.
struct Sent(AudioUnit);

// SAFETY: AudioToolbox takes a unit's calls on any thread; the unit outlives the thread it is sent to.
unsafe impl Send for Sent {}

/// Runs the main thread's run loop, where the unit's timer tells the listeners, until a listener was told `property`
/// at `seconds`, within 10 s; whether on the main thread.
fn told_on_main(property: u32, seconds: f64) -> bool {
    run_main_until(|| {
        let told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
        told.iter()
            .find(|told| told.property == property && (told.seconds - seconds).abs() < 1e-9)
            .map(|told| told.on_main)
    })
    .unwrap_or_else(|| panic!("the AU told its listeners of the property within 10 s: property {property} at {seconds} s"))
}

/// A CFString of `text`, which the caller releases.
fn cf_string(text: &std::ffi::CStr) -> CfStringRef {
    // SAFETY: the text is nul-terminated.
    unsafe { CFStringCreateWithCString(std::ptr::null(), text.as_ptr(), UTF8) }
}

/// The name of the element `element` of `scope` of `unit`, if it has one, which the caller releases.
fn element_name(unit: AudioUnit, scope: u32, element: u32) -> Option<CfStringRef> {
    let mut name: CfStringRef = std::ptr::null();
    let mut size = size_of::<CfStringRef>() as u32;
    // SAFETY: the unit is alive; the property is a CFString reference, of the size given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit,
            ELEMENT_NAME,
            scope,
            element,
            (&raw mut name).cast(),
            &raw mut size,
        )
    };
    (status == 0 && !name.is_null()).then_some(name)
}

fn a_state_s_element_names_keyed_other_than_by_text_are_left_out(component: Component) {
    let unit = listened(component);
    // SAFETY: the unit is alive; each CF object is released once, after its last use.
    unsafe {
        let mut info: *const c_void = std::ptr::null();
        let mut size = size_of::<*const c_void>() as u32;
        let status = AudioUnitGetProperty(
            unit.raw(),
            CLASS_INFO,
            GLOBAL_SCOPE,
            0,
            (&raw mut info).cast(),
            &raw mut size,
        );
        assert_eq!(status, 0, "the AU gives its class info");
        let state = CFDictionaryCreateMutableCopy(std::ptr::null(), 0, info);
        CFRelease(info);
        let new_names = || {
            CFDictionaryCreateMutable(
                std::ptr::null(),
                0,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            )
        };
        // The input's element named by its number as text, as a property list file holds it; the output's by a
        // CFNumber, which only a dictionary made in memory can hold.
        let (zero, main, wrong) = (cf_string(c"0"), cf_string(c"Main"), cf_string(c"Wrong"));
        let input = new_names();
        CFDictionarySetValue(input, zero, main);
        let number = 0i32;
        // `kCFNumberSInt32Type`.
        let number = CFNumberCreate(std::ptr::null(), SINT32, (&raw const number).cast());
        let output = new_names();
        CFDictionarySetValue(output, number, wrong);
        let scopes = new_names();
        let (input_key, output_key) = (cf_string(c"1"), cf_string(c"2"));
        CFDictionarySetValue(scopes, input_key, input);
        CFDictionarySetValue(scopes, output_key, output);
        let names_key = cf_string(c"element-name");
        CFDictionarySetValue(state, names_key, scopes);
        let status = AudioUnitSetProperty(
            unit.raw(),
            CLASS_INFO,
            GLOBAL_SCOPE,
            0,
            (&raw const state).cast(),
            size_of::<*const c_void>() as u32,
        );
        assert_eq!(
            status, 0,
            "the AU takes back its class info with element names"
        );
        let named = element_name(unit.raw(), INPUT_SCOPE, 0);
        assert!(named.is_some_and(|name| CFEqual(name, main) != 0));
        let unnamed = element_name(unit.raw(), OUTPUT_SCOPE, 0);
        assert!(unnamed.is_none_or(|name| CFEqual(name, wrong) == 0));
        for object in [named, unnamed].into_iter().flatten() {
            CFRelease(object);
        }
        for object in [
            zero,
            main,
            wrong,
            number,
            input_key,
            output_key,
            names_key,
            input.cast_const(),
            output.cast_const(),
            scopes.cast_const(),
            state.cast_const(),
        ] {
            CFRelease(object);
        }
    }
}

/// Whether the probe's `toggle` is on, on `unit`.
fn is_on(unit: AudioUnit, toggle: Param<bool>) -> bool {
    let parameter = &Probe::PARAMETERS[toggle.index()];
    let mut value = f32::NAN;
    // SAFETY: the unit is alive; the value is written to a live f32.
    let status = unsafe {
        AudioUnitGetParameter(
            unit,
            parameter.numeric_id(),
            GLOBAL_SCOPE,
            0,
            &raw mut value,
        )
    };
    assert_eq!(status, 0, "the AU gives the parameter");
    value == 1.0
}

fn turn(unit: AudioUnit, toggle: Param<bool>, on: bool) {
    let parameter = &Probe::PARAMETERS[toggle.index()];
    // SAFETY: the unit is alive.
    let status = unsafe {
        AudioUnitSetParameter(
            unit,
            parameter.numeric_id(),
            GLOBAL_SCOPE,
            0,
            f32::from(u8::from(on)),
            0,
        )
    };
    assert_eq!(status, 0, "the AU takes the parameter");
}

/// An `AudioUnitFrequencyResponseBin`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ResponseBin {
    frequency: f64,
    magnitude: f64,
}

/// The unit's frequency response at `frequencies`, each magnitude NaN before, the bins after them marked unused.
fn response(unit: &Unit, frequencies: &[f64]) -> Vec<ResponseBin> {
    let unused = ResponseBin {
        frequency: -1.0,
        magnitude: f64::NAN,
    };
    let mut bins = vec![unused; RESPONSE_BINS];
    for (bin, &frequency) in bins.iter_mut().zip(frequencies) {
        bin.frequency = frequency;
    }
    let mut size = size_of_val(&bins[..]) as u32;
    let whole = size;
    // SAFETY: the unit is alive, and the property writes no more than the bins, whose size it is given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            FREQUENCY_RESPONSE,
            GLOBAL_SCOPE,
            0,
            bins.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    assert_eq!((status, size), (0, whole), "the AU gives its response");
    bins
}

/// The equalizer's curve, a bell of the gain at the frequency, as the parameters are as the host asks, with no render
/// between.
fn the_frequency_response_is_the_equalizer_s_curve_for_the_parameters_set(component: Component) {
    let unit = Unit::new(component);
    let set = |parameter: Param<f64>, value: f32| {
        let id = Probe::PARAMETERS[parameter.index()].numeric_id();
        // SAFETY: the unit is alive.
        let status = unsafe { AudioUnitSetParameter(unit.raw(), id, GLOBAL_SCOPE, 0, value, 0) };
        assert_eq!(status, 0, "the AU takes the parameter");
    };
    let frequencies = [500.0, 1_000.0, 2_000.0, 20_000.0];
    let flat = response(&unit, &frequencies);
    assert!(flat[..4].iter().all(|bin| bin.magnitude.abs() < 1e-6));
    for (gain, frequency, expected) in [
        (12.0, 1_000.0, [6.0, 12.0, 6.0]),
        (-6.0, 2_000.0, [-0.375, -3.0, -6.0]),
    ] {
        set(GAIN, gain);
        set(FREQUENCY, frequency);
        let bins = response(&unit, &frequencies);
        for ((bin, &asked), expected) in bins.iter().zip(&frequencies).zip(expected) {
            assert_eq!(bin.frequency, asked, "the host's own");
            assert!(
                (bin.magnitude - expected).abs() < 0.01,
                "{} dB at {asked} Hz, not {expected}",
                bin.magnitude
            );
        }
        assert!(
            bins[4..]
                .iter()
                .all(|bin| bin.frequency == -1.0 && bin.magnitude.is_nan()),
            "the bins unused are left"
        );
    }
}

/// The bytes of plugframe's state that the class info `info` holds.
fn state_of(info: *const c_void) -> Vec<u8> {
    // SAFETY: the class info is alive, and holds the data while its bytes are read.
    unsafe {
        let key = cf_string(c"PlugframeState");
        let data = CFDictionaryGetValue(info, key);
        CFRelease(key);
        assert!(!data.is_null(), "{SEEN}");
        let length = usize::try_from(CFDataGetLength(data)).expect(SEEN);
        std::slice::from_raw_parts(CFDataGetBytePtr(data), length).to_vec()
    }
}

/// Where the probe's own bytes start in plugframe's `state`: at the zoom, four bytes before the mark.
fn zoom_at(state: &[u8]) -> usize {
    state
        .windows(SEEN_MARK.len())
        .position(|window| window == SEEN_MARK)
        .and_then(|mark| mark.checked_sub(4))
        .expect(SEEN)
}

/// The editor's zoom on `unit`, as its class info keeps it.
fn zoom(unit: &Unit) -> f32 {
    let info = class_info(unit, CLASS_INFO)
        .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"));
    let state = state_of(info);
    // SAFETY: the class info is released once, after its last use.
    unsafe { CFRelease(info) };
    let at = zoom_at(&state);
    f32::from_le_bytes(state[at..at + 4].try_into().expect(SEEN))
}

/// The class info of `unit` with the editor's zoom at `zoom`, which the caller releases.
fn class_info_at_zoom(unit: &Unit, zoom: f32) -> *const c_void {
    let info = class_info(unit, CLASS_INFO)
        .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"));
    let mut state = state_of(info);
    let at = zoom_at(&state);
    state[at..at + 4].copy_from_slice(&zoom.to_le_bytes());
    // SAFETY: each CF object but the one returned is released once, after its last use; the data copies the bytes.
    unsafe {
        let zoomed = CFDictionaryCreateMutableCopy(std::ptr::null(), 0, info);
        let data = CFDataCreate(std::ptr::null(), state.as_ptr(), state.len() as isize);
        let key = cf_string(c"PlugframeState");
        CFDictionarySetValue(zoomed, key, data);
        for object in [info, data, key] {
            CFRelease(object);
        }
        zoomed.cast_const()
    }
}

fn a_class_info_is_a_project_s_until_a_document_s_was_set_and_a_preset_s_after(
    component: Component,
) {
    let unit = Unit::new(component);
    // Echo, which presets hold, Low Latency, which they leave out, and the zoom, which a project alone keeps.
    let holds = |unit: &Unit| {
        (
            is_on(unit.raw(), ECHO),
            is_on(unit.raw(), LOW_LATENCY),
            zoom(unit),
        )
    };
    turn(unit.raw(), ECHO, true);
    turn(unit.raw(), LOW_LATENCY, true);
    let saved = class_info_at_zoom(&unit, 1.5);
    turn(unit.raw(), ECHO, false);
    turn(unit.raw(), LOW_LATENCY, false);
    let changed = class_info_at_zoom(&unit, 2.0);

    // The probe refuses a zoom of 0 in a project, and leaves a preset's unread.
    let refused = class_info_at_zoom(&unit, 0.0);

    // SAFETY: each class info set is one of those above, released at the end.
    let set = |unit: &Unit, property, info| unsafe { set_class_info(unit, property, info) };
    assert_eq!(set(&unit, CLASS_INFO_FROM_DOCUMENT, saved), 0);
    assert_eq!(holds(&unit), (true, true, 1.5), "a document's");
    assert_eq!(set(&unit, CLASS_INFO_FROM_DOCUMENT, changed), 0);
    assert_eq!(holds(&unit), (false, false, 2.0), "a second document's");
    assert_eq!(set(&unit, CLASS_INFO, saved), 0);
    assert_eq!(holds(&unit), (true, false, 2.0), "a preset's");

    // As Logic Pro gives a new insert a copy of another's.
    let copy = Unit::new(component);
    assert_eq!(set(&copy, CLASS_INFO, saved), 0);
    assert_eq!(holds(&copy), (true, true, 1.5), "a new instance's");

    // As a host falls back on the class info with a document's the unit refused.
    assert_ne!(set(&unit, CLASS_INFO_FROM_DOCUMENT, refused), 0);
    assert_ne!(set(&unit, CLASS_INFO, refused), 0, "a project's still");
    // SAFETY: each is released once, after its last use.
    unsafe {
        for info in [saved, changed, refused] {
            CFRelease(info);
        }
    }
}

fn the_older_plugins_the_unit_replaces_are_listed(component: Component) {
    let unit = Unit::new(component);
    let mut listed: *const c_void = std::ptr::null();
    let mut size = size_of::<*const c_void>() as u32;
    // SAFETY: the unit is alive; the property is an array of pointers to structures the unit keeps, released once.
    let plugins: Vec<OtherPlugin> = unsafe {
        let status = AudioUnitGetProperty(
            unit.raw(),
            MIGRATE_FROM_PLUGIN,
            GLOBAL_SCOPE,
            0,
            (&raw mut listed).cast(),
            &raw mut size,
        );
        assert_eq!(status, 0, "the AU lists the older plugins");
        let plugins = (0..CFArrayGetCount(listed))
            .map(|index| *CFArrayGetValueAtIndex(listed, index).cast::<OtherPlugin>())
            .collect();
        CFRelease(listed);
        plugins
    };
    assert_eq!(plugins, [OLD_UNIT, OLD_VST]);
}

fn an_older_plugin_s_automation_becomes_the_plugin_s(component: Component) {
    let unit = Unit::new(component);
    let translated = |plugin, old_parameter, old_value| {
        let mut translation = Translation {
            plugin,
            old_parameter,
            old_value,
            parameter: 0,
            value: 0.0,
        };
        let mut size = size_of::<Translation>() as u32;
        // SAFETY: the unit is alive, and the property is a translation of the size given.
        let status = unsafe {
            AudioUnitGetProperty(
                unit.raw(),
                MIGRATE_OLD_AUTOMATION,
                GLOBAL_SCOPE,
                0,
                (&raw mut translation).cast(),
                &raw mut size,
            )
        };
        if status == 0 {
            Ok((translation.parameter, translation.value))
        } else {
            Err(status)
        }
    };
    let gain = Probe::PARAMETERS[GAIN.index()].numeric_id();
    assert_eq!(translated(OLD_UNIT, 7, -6.0), Ok((gain, -6.0)));
    assert_eq!(
        translated(OLD_UNIT, 7, 100.0),
        Ok((gain, 12.0)),
        "the range's end"
    );
    assert_eq!(translated(OLD_VST, 0, 0.0), Ok((gain, -24.0)));
    assert_eq!(translated(OLD_VST, 0, 0.5), Ok((gain, -6.0)));
    // An unknown number, the bypass, which is no parameter of a unit's, and an unknown plugin.
    assert_eq!(translated(OLD_UNIT, 0, 0.0), Err(INVALID_PARAMETER));
    assert_eq!(translated(OLD_UNIT, 3, 1.0), Err(INVALID_PARAMETER));
    let stranger = OtherPlugin::new(AU, *b"PfOV");
    assert_eq!(translated(stranger, 0, 0.0), Err(INVALID_PARAMETER));

    let mut short = [0u8; 8];
    let mut size = short.len() as u32;
    // SAFETY: the unit is alive, and the buffer holds the bytes its size says.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            MIGRATE_OLD_AUTOMATION,
            GLOBAL_SCOPE,
            0,
            short.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    assert_eq!(status, INVALID_PROPERTY_VALUE, "a buffer too short");
}

/// The class info of `unit` with the ids of `of`, where given, and in place of plugframe's state the data `held`, each
/// under its key, which the caller releases.
fn foreign_class_info(
    unit: &Unit,
    of: Option<OtherPlugin>,
    held: &[(&std::ffi::CStr, &[u8])],
) -> *const c_void {
    let info = class_info(unit, CLASS_INFO)
        .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"));
    // SAFETY: each CF object but the one returned is released once, after its last use; the data copies the bytes.
    unsafe {
        let foreign = CFDictionaryCreateMutableCopy(std::ptr::null(), 0, info);
        CFRelease(info);
        let state = cf_string(c"PlugframeState");
        CFDictionaryRemoveValue(foreign, state);
        CFRelease(state);
        let set = |key: &std::ffi::CStr, value: *const c_void| {
            let key = cf_string(key);
            CFDictionarySetValue(foreign, key, value);
            CFRelease(key);
            CFRelease(value);
        };
        if let Some(of) = of {
            for (key, id) in [
                (c"type", of.unit_type),
                (c"subtype", of.subtype),
                (c"manufacturer", of.manufacturer),
            ] {
                set(
                    key,
                    CFNumberCreate(std::ptr::null(), SINT32, (&raw const id).cast()),
                );
            }
        }
        for (key, bytes) in held {
            set(
                key,
                CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize),
            );
        }
        foreign.cast_const()
    }
}

fn an_older_unit_s_class_info_is_taken_as_the_plugin_reads_it(component: Component) {
    let state = [OLD_STATE_MARK, &(-9.0f64).to_le_bytes()].concat();
    let held: &[(&std::ffi::CStr, &[u8])] = &[(c"Another", b"no state"), (c"OldState", &state)];
    let set = |of, held: &[(&std::ffi::CStr, &[u8])]| {
        let unit = Unit::new(component);
        let info = foreign_class_info(&unit, of, held);
        // SAFETY: the class info is alive until it is released below.
        let status = unsafe { set_class_info(&unit, CLASS_INFO, info) };
        // SAFETY: the class info is released once, after its last use.
        unsafe { CFRelease(info) };
        (status, value(&unit, GAIN))
    };
    assert_eq!(set(Some(OLD_UNIT), held), (0, -9.0), "an older unit's");
    assert_eq!(
        set(None, held),
        (0, -9.0),
        "the unit's own, moved by a host"
    );
    let another_type = OtherPlugin {
        unit_type: u32::from_be_bytes(*b"aumu"),
        ..OLD_UNIT
    };
    for stranger in [OtherPlugin::new(AU, *b"PfOX"), another_type, OLD_VST] {
        assert_eq!(
            set(Some(stranger), held),
            (INVALID_PROPERTY_VALUE, 0.0),
            "a stranger's"
        );
    }
    assert_eq!(
        set(Some(OLD_UNIT), &held[..1]),
        (INVALID_PROPERTY_VALUE, 0.0),
        "no state anyone takes"
    );
}

fn the_class_info_from_a_document_reads_as_the_class_info(component: Component) {
    let unit = Unit::new(component);
    let document = class_info(&unit, CLASS_INFO_FROM_DOCUMENT)
        .unwrap_or_else(|status| panic!("the AU gives its class info from a document: {status}"));
    let info = class_info(&unit, CLASS_INFO)
        .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"));
    // SAFETY: each CF object is released once, after its last use.
    unsafe {
        assert_ne!(CFEqual(document, info), 0);
        CFRelease(document);
        CFRelease(info);
    }
}

/// An `AUHostIdentifier`: the host's name, and its version as an `AUNumVersion`, whose bytes in memory read as this
/// little-endian number.
#[repr(C)]
struct HostIdentifier {
    name: CfStringRef,
    version: u32,
}

/// Tells `unit` its host is the one of the bundle identifier `name`, of version 13.0.1.
fn identify(unit: &Unit, name: &std::ffi::CStr) {
    let name = cf_string(name);
    // Logic 13.0.1's: 13 in binary-coded decimal, then 0 and 1, then the final stage.
    let identifier = HostIdentifier {
        name,
        version: 0x1301_8000,
    };
    // SAFETY: the unit is alive; the identifier is of the size given and outlives the call; the name is released once,
    // after its last use.
    let status = unsafe {
        let status = AudioUnitSetProperty(
            unit.raw(),
            HOST_IDENTIFIER,
            GLOBAL_SCOPE,
            0,
            (&raw const identifier).cast(),
            size_of::<HostIdentifier>() as u32,
        );
        CFRelease(name);
        status
    };
    assert_eq!(status, 0, "the AU takes the host identifier");
}

/// An `AURenderCallbackStruct`.
#[repr(C)]
struct RenderCallback {
    call: unsafe extern "C" fn(
        *mut c_void,
        *mut u32,
        *const c_void,
        u32,
        u32,
        *mut StereoBuffers,
    ) -> OsStatus,
    context: *mut c_void,
}

/// Feeds the unit the level `context` points to, in every frame of the element's two channels.
unsafe extern "C" fn feed(
    context: *mut c_void,
    _flags: *mut u32,
    _time: *const c_void,
    _element: u32,
    frames: u32,
    buffers: *mut StereoBuffers,
) -> OsStatus {
    // SAFETY: the context is the test's level, which outlives the unit; the list is the element's, of two channels, whose
    // memory the unit made for its callback holds `frames` frames.
    unsafe {
        let level = (*context.cast::<Cell<f32>>()).get();
        for buffer in &(*buffers).buffers {
            std::slice::from_raw_parts_mut(buffer.data.cast::<f32>(), frames as usize).fill(level);
        }
    }
    0
}

/// Has the host feed the input element `element` of `unit` `level`, which outlives the unit's renders.
fn feed_with(unit: &Unit, element: u32, level: &Cell<f32>) {
    let callback = RenderCallback {
        call: feed,
        context: std::ptr::from_ref(level).cast_mut().cast(),
    };
    // SAFETY: the unit is alive, the callback is of the size given, and the level outlives the unit's renders.
    let status = unsafe {
        AudioUnitSetProperty(
            unit.raw(),
            SET_RENDER_CALLBACK,
            INPUT_SCOPE,
            element,
            (&raw const callback).cast(),
            size_of::<RenderCallback>() as u32,
        )
    };
    assert_eq!(status, 0, "the AU takes the callback");
}

/// What the probe saw, as the class info of `unit` keeps it.
fn seen(unit: &Unit) -> SeenRecord {
    let info = class_info(unit, CLASS_INFO)
        .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"));
    let state = state_of(info);
    // SAFETY: the class info is released once, after its last use.
    unsafe { CFRelease(info) };
    seen_in(&state[zoom_at(&state)..]).expect(SEEN)
}

/// A block's input level, its key's, and whether the plugin has a key in it.
type KeyedBlock = (f32, f32, bool);

fn logic_s_input_fed_as_the_key_is_no_key(component: Component) {
    let cases: [(&std::ffi::CStr, &[KeyedBlock]); 2] = [
        (
            c"com.apple.logic.pro",
            &[
                (0.5, 0.5, false),
                (0.0, 0.0, false),
                (0.5, 0.25, true),
                (0.0, 0.0, true),
                (0.5, 0.0, true),
                (0.5, 0.5, false),
            ],
        ),
        (c"com.cockos.reaper", &[(0.5, 0.5, true)]),
    ];
    for (host, blocks) in cases {
        let levels = [Cell::new(0.0f32), Cell::new(0.0f32)];
        let unit = Unit::new(component);
        identify(&unit, host);
        for (element, level) in (0..).zip(&levels) {
            feed_with(&unit, element, level);
        }
        for (block, &(input, key, has_key)) in blocks.iter().enumerate() {
            levels[0].set(input);
            levels[1].set(key);
            assert_eq!(unit.render(), 0, "the AU renders");
            assert_eq!(
                seen(&unit).key_channels.is_some(),
                has_key,
                "block {block} in {host:?}"
            );
        }
    }
}

fn the_host_s_identifier_reaches_the_plugin_as_its_bundle_identifier_and_dotted_version(
    component: Component,
) {
    let unit = Unit::new(component);
    identify(&unit, c"com.apple.logic.pro");
    let host = seen(&unit).host.expect(SEEN);
    assert_eq!(
        (host.name.as_deref(), host.version.as_deref()),
        (Some("com.apple.logic.pro"), Some("13.0.1"))
    );
}

fn the_icon_is_a_file_of_the_bundle_s_which_its_property_list_names(component: Component) {
    let unit = Unit::new(component);
    let icon = get(&unit, ICON_LOCATION, 0, std::ptr::null::<c_void>())
        .unwrap_or_else(|status| panic!("the AU gives its icon's place: {status}"));
    let mut path = [0u8; 1024];
    // SAFETY: the unit gave a URL, which the caller releases, and the buffer is a local of the size given.
    let written = unsafe {
        let written =
            CFURLGetFileSystemRepresentation(icon, 1, path.as_mut_ptr(), path.len() as isize);
        CFRelease(icon);
        written
    };
    assert_ne!(written, 0, "the icon's URL is a file's");
    let path = CStr::from_bytes_until_nul(&path).expect("the path is ended by a nul");
    let path = Path::new(path.to_str().expect("the path is UTF-8"));
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    assert!(bytes.starts_with(b"icns"));
    let resources = path.parent().expect("the icon is in a folder");
    assert!(resources.ends_with("plugframe Probe.component/Contents/Resources"));
    let named = Command::new("plutil")
        .args(["-extract", "CFBundleIconFile", "raw", "-o", "-"])
        .arg(resources.with_file_name("Info.plist"))
        .output()
        .expect("plutil runs");
    let file = path.file_name().expect("the icon has a name");
    assert_eq!(
        String::from_utf8_lossy(&named.stdout).trim(),
        file.to_string_lossy()
    );
}

fn the_names_of_the_track_and_of_the_unit_reach_the_plugin_together_and_go_as_the_host_takes_them_back(
    component: Component,
) {
    let unit = Unit::new(component);
    let name = |property, name: Option<&CStr>| {
        let name = name.map_or(std::ptr::null(), cf_string);
        assert_eq!(set(&unit, property, GLOBAL_SCOPE, 0, &[name]), 0);
        if !name.is_null() {
            // SAFETY: released once, after its last use; the unit holds its own.
            unsafe { CFRelease(name) };
        }
        let track = seen(&unit).track.expect(SEEN);
        (track.name, track.instance_name)
    };
    let names =
        |track: Option<&str>, own: Option<&str>| (track.map(str::to_owned), own.map(str::to_owned));
    assert_eq!(name(NICK_NAME, Some(c"Verb")), names(None, Some("Verb")));
    assert_eq!(
        name(CONTEXT_NAME, Some(c"Vocals")),
        names(Some("Vocals"), Some("Verb"))
    );
    assert_eq!(name(NICK_NAME, None), names(Some("Vocals"), None));
    assert_eq!(
        name(NICK_NAME, Some(c"Hall")),
        names(Some("Vocals"), Some("Hall"))
    );
    // SAFETY: the unit is alive; null data of no size removes the property's value.
    let removed = unsafe {
        AudioUnitSetProperty(unit.raw(), NICK_NAME, GLOBAL_SCOPE, 0, std::ptr::null(), 0)
    };
    assert_eq!(removed, 0);
    let track = seen(&unit).track.expect(SEEN);
    assert_eq!(
        (track.name, track.instance_name),
        names(Some("Vocals"), None)
    );
}

/// What the unit gives as `property` of `element` of the global scope, `value` handed to it first; the status
/// AudioToolbox returns where it gives none.
fn get<T>(unit: &Unit, property: u32, element: u32, mut value: T) -> Result<T, OsStatus> {
    let mut size = size_of::<T>() as u32;
    // SAFETY: the unit is alive, and the value is a local of the size given, of the property's type.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            property,
            GLOBAL_SCOPE,
            element,
            (&raw mut value).cast(),
            &raw mut size,
        )
    };
    if status == 0 { Ok(value) } else { Err(status) }
}

/// What the AU says of the probe's parameter at `index`; its strings are never released.
fn parameter_info(unit: &Unit, index: impl Into<usize>) -> ParameterInfo {
    let id = Probe::PARAMETERS[index.into()].numeric_id();
    let empty = ParameterInfo {
        name: [0; 52],
        unit_name: std::ptr::null(),
        clump: 0,
        cf_name: std::ptr::null(),
        unit: 0,
        min: 0.0,
        max: 0.0,
        default: 0.0,
        flags: 0,
    };
    get(unit, PARAMETER_INFO, id, empty)
        .unwrap_or_else(|status| panic!("the AU gives the parameter's info: {status}"))
}

fn a_unit_apple_s_hosts_know_is_theirs_where_they_may_write_the_values(component: Component) {
    let unit = Unit::new(component);
    // The frequency shows no decimals, and the threshold has names for its ends.
    for (parameter, expected) in [
        (GAIN, DECIBELS),
        (FREQUENCY, CUSTOM_UNIT),
        (THRESHOLD, CUSTOM_UNIT),
    ] {
        let info = parameter_info(&unit, parameter);
        assert_eq!(info.unit, expected);
        assert_eq!(info.unit_name.is_null(), expected != CUSTOM_UNIT);
        assert_ne!(info.flags & VALUES_HAVE_STRINGS, 0);
    }
}

/// An `AudioUnitParameterNameInfo`, its name the caller's to release.
#[repr(C)]
#[derive(Clone, Copy)]
struct NameInfo {
    id: u32,
    length: i32,
    name: CfStringRef,
}

/// The name the unit gives as `property` for the parameter or the clump `id`, asked for in `length` characters.
fn name_in(unit: &Unit, property: u32, id: u32, length: i32) -> Result<String, OsStatus> {
    let asked = NameInfo {
        id,
        length,
        name: std::ptr::null(),
    };
    let name = get(unit, property, 0, asked)?.name;
    let mut text = [0 as std::ffi::c_char; 64];
    // SAFETY: the name is a CFString the unit gave, released once, after its last use; the text holds its length.
    let text = unsafe {
        assert_ne!(
            CFStringGetCString(name, text.as_mut_ptr(), text.len() as isize, UTF8),
            0
        );
        CFRelease(name);
        std::ffi::CStr::from_ptr(text.as_ptr())
    };
    Ok(text.to_string_lossy().into_owned())
}

fn a_name_asked_for_in_few_characters_is_the_short_one_or_cut(component: Component) {
    let unit = Unit::new(component);
    let lookahead = Probe::PARAMETERS[LOOKAHEAD.index()].numeric_id();
    let name = |length| name_in(&unit, PARAMETER_ID_NAME, lookahead, length);
    for whole in [FULL_NAME, 0, 9, 64] {
        assert_eq!(name(whole).as_deref(), Ok("Lookahead"), "{whole}");
    }
    assert_eq!(name(8).as_deref(), Ok("Look"));
    assert_eq!(name(4).as_deref(), Ok("Look"));
    assert_eq!(name(3).as_deref(), Ok("Loo"));
    assert_eq!(
        name_in(&unit, PARAMETER_ID_NAME, 1, FULL_NAME),
        Err(INVALID_PARAMETER)
    );

    let phase = Probe::PARAMETERS[PHASE.index()].numeric_id();
    let name = |length| name_in(&unit, PARAMETER_ID_NAME, phase, length);
    assert_eq!(name(4).as_deref(), Ok("Pha\u{302}"));
    assert_eq!(name(3).as_deref(), Ok("Ph"), "a letter is not parted");

    let clump = parameter_info(&unit, LOOKAHEAD).clump;
    let name = |length| name_in(&unit, PARAMETER_CLUMP_NAME, clump, length);
    for whole in [FULL_NAME, 0, 6] {
        assert_eq!(name(whole).as_deref(), Ok("Timing"), "{whole}");
    }
    assert_eq!(name(3).as_deref(), Ok("Tim"));
}

fn the_flags_say_what_a_parameter_is(component: Component) {
    let unit = Unit::new(component);
    let named = |flags: u32| {
        [
            OMIT_FROM_PRESETS,
            HIGH_RESOLUTION,
            CAN_RAMP,
            EXPERT_MODE,
            GLOBAL_META,
        ]
        .map(|flag| flags & flag != 0)
    };
    let of = |index| named(parameter_info(&unit, index).flags);
    assert_eq!(of(GAIN.index()), [false, true, true, false, false]);
    assert_eq!(of(FINE.index()), [false; 5]);
    assert_eq!(of(PEAK.index()), [true, true, false, false, false]);
    assert_eq!(of(LOW_LATENCY.index()), [true, false, false, false, false]);
    assert_eq!(of(OFFLINE_FAIL.index()), [false, false, false, true, false]);
    assert_eq!(of(MACRO.index()), [false, true, true, false, true]);

    let frequency = parameter_info(&unit, FREQUENCY);
    assert_ne!(frequency.flags & DISPLAY_LOGARITHMIC, 0);
    identify(&unit, c"com.apple.logic.pro");
    let logic = parameter_info(&unit, FREQUENCY);
    assert_eq!(logic.flags, frequency.flags & !DISPLAY_LOGARITHMIC);
    assert_eq!(logic.default, frequency.default);
}

fn a_macro_s_dependents_are_listed_and_move_with_it(component: Component) {
    let silence = Cell::new(0.0);
    let unit = Unit::new(component);
    feed_with(&unit, 0, &silence);
    let id = |index: usize| Probe::PARAMETERS[index].numeric_id();
    let (macro_, fine) = (id(MACRO.index()), id(FINE.index()));
    assert_eq!(
        get(&unit, DEPENDENT_PARAMETERS, macro_, [u32::MAX; 2]),
        Ok([GLOBAL_SCOPE, fine])
    );
    assert_eq!(
        get(&unit, DEPENDENT_PARAMETERS, fine, [u32::MAX; 2]),
        Err(INVALID_PROPERTY)
    );

    assert_eq!(unit.render(), 0, "the AU renders");
    // SAFETY: the unit is alive.
    let status = unsafe { AudioUnitSetParameter(unit.raw(), macro_, GLOBAL_SCOPE, 0, 50.0, 0) };
    assert_eq!(status, 0, "the AU takes the parameter");
    assert_eq!(unit.render(), 0, "the AU renders");
    let moved = run_main_until(|| {
        let mut value = 0.0;
        // SAFETY: the unit is alive, and the value is a local.
        let status =
            unsafe { AudioUnitGetParameter(unit.raw(), fine, GLOBAL_SCOPE, 0, &raw mut value) };
        assert_eq!(status, 0, "the AU gives the parameter");
        (value != 0.0).then_some(value)
    });
    assert_eq!(moved, Some(FINE_STEPS as f32 / 2.0));
}

fn the_overview_lists_the_parameters_the_plugin_names_the_first_first(component: Component) {
    /// An `AudioUnitParameter`.
    #[repr(C)]
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct UnitParameter {
        unit: AudioUnit,
        id: u32,
        scope: u32,
        element: u32,
    }
    let unit = Unit::new(component);
    let of = |index: usize| UnitParameter {
        unit: unit.raw(),
        id: Probe::PARAMETERS[index].numeric_id(),
        scope: GLOBAL_SCOPE,
        element: 0,
    };
    let (gain, lookahead) = (of(GAIN.index()), of(LOOKAHEAD.index()));
    let none = UnitParameter {
        unit: std::ptr::null_mut(),
        id: 0,
        scope: 0,
        element: 0,
    };
    assert_eq!(
        get(&unit, PARAMETERS_FOR_OVERVIEW, 0, [none; 3]),
        Ok([gain, lookahead, none])
    );
    assert_eq!(get(&unit, PARAMETERS_FOR_OVERVIEW, 0, [none]), Ok([gain]));
}

/// The sample rate an AU starts at.
const SAMPLE_RATE: f64 = 44_100.0;

/// An `AudioStreamBasicDescription`.
#[repr(C)]
struct StreamFormat {
    sample_rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits_per_channel: u32,
    reserved: u32,
}

/// Sets `property` of the element of `scope` of `unit` to `value`; the status AudioToolbox returns.
fn set<T>(unit: &Unit, property: u32, scope: u32, element: u32, value: &[T]) -> OsStatus {
    // SAFETY: the unit is alive; the value is of the size given and outlives the call.
    unsafe {
        AudioUnitSetProperty(
            unit.raw(),
            property,
            scope,
            element,
            value.as_ptr().cast(),
            size_of_val(value) as u32,
        )
    }
}

/// The words of `property` of the element 0 of `scope` of `unit`, up to 64.
fn words(unit: &Unit, property: u32, scope: u32) -> Vec<u32> {
    let mut words = vec![0u32; 64];
    let mut size = size_of_val(&words[..]) as u32;
    // SAFETY: the unit is alive; the words are of the size given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            property,
            scope,
            0,
            words.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    assert_eq!(status, 0, "the AU gives property {property}");
    words.truncate(size as usize / size_of::<u32>());
    words
}

/// The main input, the main output and the key, by scope and element.
const MAIN: [(u32, u32); 2] = [(INPUT_SCOPE, 0), (OUTPUT_SCOPE, 0)];
const KEY_ELEMENT: (u32, u32) = (INPUT_SCOPE, 1);

/// An uninitialized instance of the probe's AU, `elements` of it of `channels` channels.
fn of_channels(component: Component, channels: u32, elements: &[(u32, u32)]) -> Unit {
    let unit = Unit::open(component);
    for &(scope, element) in elements {
        let format = StreamFormat {
            sample_rate: SAMPLE_RATE,
            format: u32::from_be_bytes(*b"lpcm"),
            // Float, packed, each channel in a buffer of its own.
            flags: 1 | 8 | 32,
            bytes_per_packet: 4,
            frames_per_packet: 1,
            bytes_per_frame: 4,
            channels,
            bits_per_channel: 32,
            reserved: 0,
        };
        let status = set(&unit, STREAM_FORMAT, scope, element, &[format]);
        assert_eq!(status, 0, "the AU takes {channels} channels");
    }
    unit
}

/// The main and the key layout the probe's processor has once `unit` is initialized.
fn initialized_layouts(unit: &Unit) -> (Option<Layout>, Option<Layout>) {
    // SAFETY: the unit is alive.
    let status = unsafe { AudioUnitInitialize(unit.raw()) };
    assert_eq!(status, 0, "the AU initializes");
    let seen = seen(unit);
    (seen.layout, seen.key)
}

/// The words of an `AudioChannelLayout` of channels of `labels`: its tag, its bitmap, how many descriptions it has, and
/// each one's label, flags and three coordinates.
fn described(labels: [u32; 9]) -> Vec<u32> {
    let mut layout = vec![USE_DESCRIPTIONS, 0, labels.len() as u32];
    layout.extend(labels.iter().flat_map(|&label| [label, 0, 0, 0, 0]));
    layout
}

/// The first of the probe's layouts with `channels`.
fn first_of(channels: u32) -> Option<Layout> {
    let mut layouts = Probe::LAYOUTS.iter().copied();
    layouts.find(|layout| layout.channels() == channels as usize)
}

fn a_layout_without_a_tag_is_the_one_whose_speakers_the_host_describes(component: Component) {
    let cases = [
        // L R C Ls Rs (the sides) Rls Rrs Ltm Rtm
        (
            described([1, 2, 3, 5, 6, 33, 34, 49, 51]),
            Layout::Surround702,
        ),
        // L R C Ls Rs Vhl Vhr Ltr Rtr
        (
            described([1, 2, 3, 5, 6, 13, 15, 52, 54]),
            Layout::Surround504,
        ),
        // The same as a bitmap.
        (
            vec![USE_BITMAP, 0b111 | 0b11 << 4 | 0b101 << 12 | 0b101 << 24, 0],
            Layout::Surround504,
        ),
    ];
    for (words_of_layout, layout) in cases {
        let unit = of_channels(component, 9, &MAIN);
        for (scope, element) in MAIN {
            assert!(words(&unit, SUPPORTED_LAYOUT_TAGS, scope).contains(&USE_DESCRIPTIONS));
            let status = set(&unit, CHANNEL_LAYOUT, scope, element, &words_of_layout);
            assert_eq!(status, 0, "the AU takes {layout:?}");
            assert_eq!(words(&unit, CHANNEL_LAYOUT, scope), words_of_layout);
        }
        assert_eq!(initialized_layouts(&unit).0, Some(layout));
    }
}

fn a_channel_layout_of_none_of_the_plugin_s_is_its_channels_alone(component: Component) {
    // A binaural signal by its tag, and nine channels of one label.
    let cases = [(2, vec![106 << 16 | 2, 0, 0]), (9, described([1; 9]))];
    for (channels, words_of_layout) in cases {
        let unit = of_channels(component, channels, &MAIN);
        for (scope, element) in MAIN {
            let status = set(&unit, CHANNEL_LAYOUT, scope, element, &words_of_layout);
            assert_eq!(status, 0, "the AU takes any of as many channels");
        }
        assert_eq!(initialized_layouts(&unit).0, first_of(channels));
    }
}

fn ambisonics_the_plugin_does_not_list_are_refused_however_they_are_given(component: Component) {
    // Second-order ambisonics by the components' labels, and by the tag of another normalization.
    let components = std::array::from_fn(|component| 2 << 16 | component as u32);
    let unit = of_channels(component, 9, &MAIN);
    for refused in [described(components), vec![191 << 16 | 9, 0, 0]] {
        for (scope, element) in MAIN {
            assert_ne!(set(&unit, CHANNEL_LAYOUT, scope, element, &refused), 0);
        }
    }
}

fn channels_alone_are_the_first_layout_of_as_many_the_plugin_lists(component: Component) {
    for channels in [7, 9, 13] {
        let unit = of_channels(component, channels, &[MAIN[0], MAIN[1], KEY_ELEMENT]);
        let expected = first_of(channels);
        assert_eq!(initialized_layouts(&unit), (expected, expected));
    }
}

fn a_changed_tail_is_told_on_the_main_thread(component: Component) {
    let unit = listened(component);
    let echo = &Probe::PARAMETERS[ECHO.index()];
    // SAFETY: the unit is alive.
    let status =
        unsafe { AudioUnitSetParameter(unit.raw(), echo.numeric_id(), GLOBAL_SCOPE, 0, 1.0, 0) };
    assert_eq!(status, 0, "the AU takes the parameter");
    let tail = echo_samples(SAMPLE_RATE) as f64 / SAMPLE_RATE;
    assert!(told_on_main(TAIL_TIME, tail));
}

/// The scope and the element of each name the unit told a listener of on the main thread.
static NAMED: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());

unsafe extern "C" fn listen_to_names(
    _context: *mut c_void,
    _unit: AudioUnit,
    _property: u32,
    scope: u32,
    element: u32,
) {
    // SAFETY: a plain query of the calling thread.
    if unsafe { pthread_main_np() } != 0
        && let Ok(mut named) = NAMED.lock()
    {
        named.push((scope, element));
    }
}

/// The probe's control voltage, its second auxiliary output, follows Drive Kind with its name.
fn an_auxiliary_output_s_new_name_is_told_on_the_main_thread(component: Component) {
    const CV: (u32, u32) = (OUTPUT_SCOPE, 2);
    let silence = Cell::new(0.0);
    let unit = Unit::new(component);
    feed_with(&unit, 0, &silence);
    let named = |expected: &std::ffi::CStr| {
        let (name, expected) = (element_name(unit.raw(), CV.0, CV.1), cf_string(expected));
        // SAFETY: each string is alive until it is released, once, after its last use.
        unsafe {
            let same = name.is_some_and(|name| {
                let same = CFEqual(name, expected) != 0;
                CFRelease(name);
                same
            });
            CFRelease(expected);
            same
        }
    };
    assert!(named(c"Gain CV"));
    let kind = &Probe::PARAMETERS[DRIVE_KIND.index()];
    // SAFETY: the unit is alive; the listener goes with it.
    unsafe {
        let status = AudioUnitAddPropertyListener(
            unit.raw(),
            ELEMENT_NAME,
            listen_to_names,
            std::ptr::null_mut(),
        );
        assert_eq!(status, 0, "the AU takes the property listener");
        let status = AudioUnitSetParameter(unit.raw(), kind.numeric_id(), GLOBAL_SCOPE, 0, 1.0, 0);
        assert_eq!(status, 0, "the AU takes the parameter");
    }
    assert_eq!(unit.render(), 0, "the AU renders");
    let told = run_main_until(|| {
        let named = NAMED.lock().map(|named| named.clone()).unwrap_or_default();
        named.contains(&CV).then_some(())
    });
    assert!(told.is_some(), "the AU tells its listeners of the name");
    assert!(named(c"Reduction CV"));
}

/// The name the class info `info` holds for the element of the scope and the number `keys`, which is the class info's.
fn saved_element_name(info: *const c_void, keys: [&CStr; 2]) -> Option<CfStringRef> {
    let mut found = info;
    for key in [c"element-name", keys[0], keys[1]] {
        let key = cf_string(key);
        // SAFETY: the class info is alive, and what it holds under the first two keys is a dictionary; the key is
        // released once, after its last use.
        unsafe {
            found = CFDictionaryGetValue(found, key);
            CFRelease(key);
        }
        if found.is_null() {
            return None;
        }
    }
    Some(found)
}

fn a_class_info_holds_an_element_s_name_the_host_gave_and_none_the_unit_gives(
    component: Component,
) {
    const CV: u32 = 2;
    const KEY: u32 = 1;
    let unit = Unit::new(component);
    let info = class_info(&unit, CLASS_INFO).expect("the AU gives its class info");
    for ((scope, element), keys) in [
        ((INPUT_SCOPE, KEY), [c"1", c"1"]),
        ((OUTPUT_SCOPE, CV), [c"2", c"2"]),
    ] {
        let given = element_name(unit.raw(), scope, element).expect("the unit names the element");
        // SAFETY: the name is released once.
        unsafe { CFRelease(given) };
        assert!(saved_element_name(info, keys).is_none());
    }
    let name = cf_string(c"Print");
    assert_eq!(set(&unit, ELEMENT_NAME, OUTPUT_SCOPE, CV, &[name]), 0);
    let named = class_info(&unit, CLASS_INFO).expect("the AU gives its class info");
    let saved = saved_element_name(named, [c"2", c"2"]).expect("the class info holds the name");
    let other = Unit::new(component);
    // SAFETY: the class info is alive until it is released below.
    assert_eq!(unsafe { set_class_info(&other, CLASS_INFO, named) }, 0);
    let restored = element_name(other.raw(), OUTPUT_SCOPE, CV).expect("the element has a name");
    // SAFETY: each string is alive, the saved one as the class info's, and what the test holds is released once.
    unsafe {
        assert!(CFEqual(saved, name) != 0);
        assert!(CFEqual(restored, name) != 0);
        for object in [info, named, name, restored] {
            CFRelease(object);
        }
    }
}

fn a_latency_scheduled_on_another_thread_is_told_on_the_main_thread(component: Component) {
    let unit = listened(component);
    let lookahead = &Probe::PARAMETERS[LOOKAHEAD.index()];
    let event = ParameterEvent {
        scope: GLOBAL_SCOPE,
        element: 0,
        parameter: lookahead.numeric_id(),
        event_type: IMMEDIATE,
        buffer_offset: 0,
        value: 1.0,
        unused: [0; 2],
    };
    let sent = Sent(unit.raw());
    // As a host's render thread schedules it.
    let status = thread::spawn(move || {
        let sent = sent;
        // SAFETY: the unit outlives the thread, which is joined below.
        unsafe { AudioUnitScheduleParameters(sent.0, &event, 1) }
    })
    .join()
    .expect("the AU takes the parameter");
    assert_eq!(status, 0, "the AU takes the parameter");
    let latency = f64::from(LOOKAHEAD_SAMPLES[1]) / SAMPLE_RATE;
    assert!(told_on_main(LATENCY, latency));
}

fn a_latency_set_up_as_the_unit_initializes_on_another_thread_is_told_on_the_main_thread(
    component: Component,
) {
    // Initialized below.
    let unit = Unit::open(component);
    // SAFETY: the unit is alive; the listener goes with it.
    let status =
        unsafe { AudioUnitAddPropertyListener(unit.raw(), LATENCY, listen, std::ptr::null_mut()) };
    assert_eq!(status, 0, "the AU takes the property listener");
    let sent = Sent(unit.raw());
    // As a host that initializes its units off its main thread.
    let status = thread::spawn(move || {
        let sent = sent;
        // SAFETY: the unit outlives the thread, which is joined below.
        unsafe { AudioUnitInitialize(sent.0) }
    })
    .join()
    .expect("AudioToolbox opens and initializes the probe's AU");
    assert_eq!(
        status, 0,
        "AudioToolbox opens and initializes the probe's AU"
    );
    let latency = f64::from(LOOKAHEAD_SAMPLES[0]) / SAMPLE_RATE;
    assert!(told_on_main(LATENCY, latency));
}

fn a_listener_told_of_the_latency_as_the_unit_initializes_may_wait_for_a_thread_that_reads_it(
    component: Component,
) {
    let unit = open(component);
    wait_on(unit, LATENCY);
    // SAFETY: the unit is alive.
    let status = unsafe { AudioUnitInitialize(unit) };
    let answers = if status == 0 { answers() } else { Vec::new() };
    // SAFETY: the unit is alive and disposed of once.
    unsafe {
        AudioUnitUninitialize(unit);
        AudioComponentInstanceDispose(unit);
    }
    assert_eq!(
        status, 0,
        "AudioToolbox opens and initializes the probe's AU"
    );
    assert_eq!(answers, [true]);
}

fn a_listener_the_timer_tells_of_the_tail_may_wait_for_a_thread_that_reads_it(
    component: Component,
) {
    let unit = listened(component);
    wait_on(unit.raw(), TAIL_TIME);
    let echo = &Probe::PARAMETERS[ECHO.index()];
    // SAFETY: the unit is alive.
    let status =
        unsafe { AudioUnitSetParameter(unit.raw(), echo.numeric_id(), GLOBAL_SCOPE, 0, 1.0, 0) };
    assert_eq!(status, 0, "the AU takes the parameter");
    assert_eq!(answers(), [true]);
}

fn a_unit_disposed_of_on_another_thread_drops_its_plugin_on_the_main_thread(component: Component) {
    let observer = c"a_unit_disposed_of_on_another_thread"
        .as_ptr()
        .cast::<c_void>();
    // SAFETY: the name is nul-terminated; the observer is removed below, and the string lives for the process.
    unsafe {
        let name = CFStringCreateWithCString(std::ptr::null(), DROPPED.as_ptr(), UTF8);
        CFNotificationCenterAddObserver(
            CFNotificationCenterGetLocalCenter(),
            observer,
            note_drop,
            name,
            std::ptr::null(),
            DELIVER_IMMEDIATELY,
        );
    }
    let sent = Sent(open(component));
    // As a host that disposes of its units off its main thread.
    thread::spawn(move || {
        let sent = sent;
        // SAFETY: the unit is alive and disposed of once, here.
        unsafe { AudioComponentInstanceDispose(sent.0) }
    })
    .join()
    .expect("the AU is disposed of on another thread");
    let drops = run_main_until(|| {
        let drops = DROPS.lock().map(|drops| drops.clone()).unwrap_or_default();
        (!drops.is_empty()).then_some(drops)
    })
    .unwrap_or_default();
    // SAFETY: the observer was added above.
    unsafe {
        CFNotificationCenterRemoveObserver(
            CFNotificationCenterGetLocalCenter(),
            observer,
            std::ptr::null(),
            std::ptr::null(),
        );
    }
    assert_eq!(drops, [true]);
}

/// The value of the parameter of `param` on `unit`.
fn value<T: plugframe::Value>(unit: &Unit, param: Param<T>) -> f32 {
    let mut value = f32::NAN;
    // SAFETY: the unit is alive; the value is written to a live f32.
    let status = unsafe {
        AudioUnitGetParameter(
            unit.raw(),
            Probe::PARAMETERS[param.index()].numeric_id(),
            GLOBAL_SCOPE,
            0,
            &raw mut value,
        )
    };
    assert_eq!(status, 0, "the AU gives the parameter's value");
    value
}

fn a_factory_preset_s_file_is_a_class_info_of_its_values(component: Component) {
    let file = plugframe_test_host::path(&BUNDLE, "presets")
        .join(Probe::VENDOR)
        .join(BUNDLE.name)
        .join("Look ahead.aupreset");
    let file = std::fs::read(file).expect("cargo plugframe presets writes the preset's file");
    let unit = Unit::new(component);
    let gain = Probe::PARAMETERS[GAIN.index()].numeric_id();
    // SAFETY: the unit is alive; each CF object is released once, after its last use, and the data copies the bytes.
    unsafe {
        assert_eq!(
            AudioUnitSetParameter(unit.raw(), gain, GLOBAL_SCOPE, 0, -6.0, 0),
            0
        );
        let data = CFDataCreate(std::ptr::null(), file.as_ptr(), file.len() as isize);
        let info = CFPropertyListCreateWithData(
            std::ptr::null(),
            data,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        CFRelease(data);
        assert!(!info.is_null(), "the file is a property list");
        assert_eq!(set_class_info(&unit, CLASS_INFO, info), 0);
        CFRelease(info);
    }
    assert_eq!(value(&unit, GAIN), 0.0);
    assert_eq!(value(&unit, LOOKAHEAD), 2.0);
}

const TESTS: &[Test] = &[
    (
        "the_names_of_the_track_and_of_the_unit_reach_the_plugin_together_and_go_as_the_host_takes_them_back",
        the_names_of_the_track_and_of_the_unit_reach_the_plugin_together_and_go_as_the_host_takes_them_back,
    ),
    (
        "the_icon_is_a_file_of_the_bundle_s_which_its_property_list_names",
        the_icon_is_a_file_of_the_bundle_s_which_its_property_list_names,
    ),
    (
        "the_overview_lists_the_parameters_the_plugin_names_the_first_first",
        the_overview_lists_the_parameters_the_plugin_names_the_first_first,
    ),
    (
        "the_flags_say_what_a_parameter_is",
        the_flags_say_what_a_parameter_is,
    ),
    (
        "a_macro_s_dependents_are_listed_and_move_with_it",
        a_macro_s_dependents_are_listed_and_move_with_it,
    ),
    (
        "a_name_asked_for_in_few_characters_is_the_short_one_or_cut",
        a_name_asked_for_in_few_characters_is_the_short_one_or_cut,
    ),
    (
        "a_unit_apple_s_hosts_know_is_theirs_where_they_may_write_the_values",
        a_unit_apple_s_hosts_know_is_theirs_where_they_may_write_the_values,
    ),
    (
        "the_older_plugins_the_unit_replaces_are_listed",
        the_older_plugins_the_unit_replaces_are_listed,
    ),
    (
        "an_older_plugin_s_automation_becomes_the_plugin_s",
        an_older_plugin_s_automation_becomes_the_plugin_s,
    ),
    (
        "an_older_unit_s_class_info_is_taken_as_the_plugin_reads_it",
        an_older_unit_s_class_info_is_taken_as_the_plugin_reads_it,
    ),
    (
        "an_auxiliary_output_s_new_name_is_told_on_the_main_thread",
        an_auxiliary_output_s_new_name_is_told_on_the_main_thread,
    ),
    (
        "a_class_info_holds_an_element_s_name_the_host_gave_and_none_the_unit_gives",
        a_class_info_holds_an_element_s_name_the_host_gave_and_none_the_unit_gives,
    ),
    (
        "a_changed_tail_is_told_on_the_main_thread",
        a_changed_tail_is_told_on_the_main_thread,
    ),
    (
        "a_latency_scheduled_on_another_thread_is_told_on_the_main_thread",
        a_latency_scheduled_on_another_thread_is_told_on_the_main_thread,
    ),
    (
        "a_latency_set_up_as_the_unit_initializes_on_another_thread_is_told_on_the_main_thread",
        a_latency_set_up_as_the_unit_initializes_on_another_thread_is_told_on_the_main_thread,
    ),
    (
        "a_listener_told_of_the_latency_as_the_unit_initializes_may_wait_for_a_thread_that_reads_it",
        a_listener_told_of_the_latency_as_the_unit_initializes_may_wait_for_a_thread_that_reads_it,
    ),
    (
        "a_listener_the_timer_tells_of_the_tail_may_wait_for_a_thread_that_reads_it",
        a_listener_the_timer_tells_of_the_tail_may_wait_for_a_thread_that_reads_it,
    ),
    (
        "the_class_info_from_a_document_reads_as_the_class_info",
        the_class_info_from_a_document_reads_as_the_class_info,
    ),
    (
        "a_class_info_is_a_project_s_until_a_document_s_was_set_and_a_preset_s_after",
        a_class_info_is_a_project_s_until_a_document_s_was_set_and_a_preset_s_after,
    ),
    (
        "the_host_s_identifier_reaches_the_plugin_as_its_bundle_identifier_and_dotted_version",
        the_host_s_identifier_reaches_the_plugin_as_its_bundle_identifier_and_dotted_version,
    ),
    (
        "logic_s_input_fed_as_the_key_is_no_key",
        logic_s_input_fed_as_the_key_is_no_key,
    ),
    (
        "a_state_s_element_names_keyed_other_than_by_text_are_left_out",
        a_state_s_element_names_keyed_other_than_by_text_are_left_out,
    ),
    (
        "a_layout_without_a_tag_is_the_one_whose_speakers_the_host_describes",
        a_layout_without_a_tag_is_the_one_whose_speakers_the_host_describes,
    ),
    (
        "a_channel_layout_of_none_of_the_plugin_s_is_its_channels_alone",
        a_channel_layout_of_none_of_the_plugin_s_is_its_channels_alone,
    ),
    (
        "ambisonics_the_plugin_does_not_list_are_refused_however_they_are_given",
        ambisonics_the_plugin_does_not_list_are_refused_however_they_are_given,
    ),
    (
        "channels_alone_are_the_first_layout_of_as_many_the_plugin_lists",
        channels_alone_are_the_first_layout_of_as_many_the_plugin_lists,
    ),
    (
        "a_unit_disposed_of_on_another_thread_drops_its_plugin_on_the_main_thread",
        a_unit_disposed_of_on_another_thread_drops_its_plugin_on_the_main_thread,
    ),
    (
        "the_frequency_response_is_the_equalizer_s_curve_for_the_parameters_set",
        the_frequency_response_is_the_equalizer_s_curve_for_the_parameters_set,
    ),
    (
        "a_factory_preset_s_file_is_a_class_info_of_its_values",
        a_factory_preset_s_file_is_a_class_info_of_its_values,
    ),
];

/// # Safety
///
/// As `audiotoolbox::run`'s: no other thread runs as it is called.
pub unsafe fn run() -> ExitCode {
    // SAFETY: the caller's.
    unsafe {
        audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {
            if let Ok(mut told) = TOLD.lock() {
                told.clear();
            }
            if let Ok(mut answers) = ANSWERED.lock() {
                answers.clear();
            }
        })
    }
}
