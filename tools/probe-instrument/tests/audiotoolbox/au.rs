//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::ffi::c_void;
use std::process::ExitCode;
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use plugframe::{Param, Plugin, Value};
use plugframe_probe_instrument::{GAIN, ProbeInstrument, QUIET_CONTROLLER, SHAPE, SHAPE_LEVEL};
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnit, AudioUnitAddPropertyListener, AudioUnitGetParameter, AudioUnitGetProperty,
    AudioUnitSetParameter, AudioUnitSetProperty, CFRunLoopRunInMode, CLASS_INFO,
    CLASS_INFO_FROM_DOCUMENT, CfStringRef, Component, EventList, GLOBAL_SCOPE, MIDI_2_0,
    MusicDeviceMIDIEvent, MusicDeviceMIDIEventList, OsStatus, Test, Unit, class_info,
    kCFRunLoopDefaultMode, run_main_until, set_class_info,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Instrument",
    clap_id: "dev.plugframe.probe.instrument",
    au_unit: "aumu:PfIn:Pfrm",
};

/// AudioToolbox's `kAudioUnitProperty_CocoaUI`.
const COCOA_UI: u32 = 31;
/// AudioToolbox's `kAudioUnitProperty_PresentPreset`.
const PRESENT_PRESET: u32 = 36;
/// AudioToolbox's `kAudioUnitProperty_AllParameterMIDIMappings`.
const ALL_MAPPINGS: u32 = 41;
/// AudioToolbox's `kAudioUnitProperty_AddParameterMIDIMapping`.
const ADD_MAPPING: u32 = 42;
/// AudioToolbox's `kAudioUnitProperty_RemoveParameterMIDIMapping`.
const REMOVE_MAPPING: u32 = 43;
/// AudioToolbox's `kAudioUnitProperty_HotMapParameterMIDIMapping`.
const HOT_MAP: u32 = 44;
/// AudioToolbox's `kAudioUnitProperty_SupportsMPE`.
const SUPPORTS_MPE: u32 = 58;
/// AudioToolbox's `kMusicDeviceProperty_SupportsStartStopNote`.
const SUPPORTS_START_STOP_NOTE: u32 = 1014;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
/// AudioToolbox's `kAudioUnitErr_InvalidPropertyValue`.
const INVALID_PROPERTY_VALUE: OsStatus = -10851;
/// AudioToolbox's `kAudioUnitErr_InvalidParameterValue`.
const INVALID_PARAMETER_VALUE: OsStatus = -66743;
/// AudioToolbox's `kAudioUnitErr_CannotDoInCurrentContext`.
const CANNOT_DO_IN_CURRENT_CONTEXT: OsStatus = -10863;
const NOTE_ON: u32 = 0x90;
const CONTROL_CHANGE: u32 = 0xB0;
const PITCH_BEND: u32 = 0xE0;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioUnitGetPropertyInfo(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        size: *mut u32,
        writable: *mut u8,
    ) -> OsStatus;
    fn AUListenerCreate(
        listener: ParameterListener,
        context: *mut c_void,
        run_loop: *const c_void,
        mode: CfStringRef,
        interval: f32,
        made: *mut *mut c_void,
    ) -> OsStatus;
    fn AUListenerAddParameter(
        listener: *mut c_void,
        object: *mut c_void,
        parameter: *const UnitParameter,
    ) -> OsStatus;
    fn AUListenerDispose(listener: *mut c_void) -> OsStatus;
}

/// AudioToolbox's `AUParameterListenerProc`.
type ParameterListener = unsafe extern "C" fn(*mut c_void, *mut c_void, *const UnitParameter, f32);

/// AudioToolbox's `AudioUnitParameter`.
#[repr(C)]
struct UnitParameter {
    unit: AudioUnit,
    parameter: u32,
    scope: u32,
    element: u32,
}

/// AudioToolbox's `AUParameterMIDIMapping`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Mapping {
    scope: u32,
    element: u32,
    parameter: u32,
    flags: u32,
    sub_range: [f32; 2],
    status: u8,
    data1: u8,
    reserved: [u8; 2],
    reserved3: u32,
}

/// The values a parameter listener was told of, in order.
static HEARD: Mutex<Vec<f32>> = Mutex::new(Vec::new());

unsafe extern "C" fn hear(
    _context: *mut c_void,
    _object: *mut c_void,
    _parameter: *const UnitParameter,
    value: f32,
) {
    if let Ok(mut heard) = HEARD.lock() {
        heard.push(value);
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

/// The properties the unit told a listener of, in order.
static TOLD: Mutex<Vec<u32>> = Mutex::new(Vec::new());

unsafe extern "C" fn listen(
    _context: *mut c_void,
    _unit: AudioUnit,
    property: u32,
    _scope: u32,
    _element: u32,
) {
    if let Ok(mut told) = TOLD.lock() {
        told.push(property);
    }
}

/// What the unit at `unit`, alive for the call, answers a host that asks whether it has a Cocoa view.
fn cocoa_view_info(unit: AudioUnit) -> OsStatus {
    let mut size = 0u32;
    let mut writable = 0u8;
    // SAFETY: the unit is alive, and the size and the flag are locals.
    unsafe {
        AudioUnitGetPropertyInfo(
            unit,
            COCOA_UI,
            GLOBAL_SCOPE,
            0,
            &raw mut size,
            &raw mut writable,
        )
    }
}

/// Asks `unit` on another thread, as Logic Pro's hosting process does before its main thread asks.
fn asked_off_the_main_thread(unit: &Unit) -> JoinHandle<OsStatus> {
    let unit = unit.raw() as usize;
    thread::spawn(move || cocoa_view_info(unit as AudioUnit))
}

fn a_unit_without_an_editor_names_no_cocoa_view(component: Component) {
    let unit = Unit::new(component);
    assert_eq!(cocoa_view_info(unit.raw()), INVALID_PROPERTY);

    let unit = Unit::new(component);
    let asked = asked_off_the_main_thread(&unit);
    run_main_until(|| asked.is_finished().then_some(()));
    assert_eq!(
        asked.join().ok(),
        Some(INVALID_PROPERTY),
        "off the main thread"
    );
}

fn a_unit_asked_for_its_view_while_the_main_thread_waits_says_it_has_one(component: Component) {
    let unit = Unit::new(component);
    assert_eq!(asked_off_the_main_thread(&unit).join().ok(), Some(0));
}

fn a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing(component: Component) {
    let unit = Unit::new(component);
    for property in [CLASS_INFO, PRESENT_PRESET] {
        // SAFETY: the unit is alive; the listener goes with it.
        let status = unsafe {
            AudioUnitAddPropertyListener(unit.raw(), property, listen, std::ptr::null_mut())
        };
        assert_eq!(status, 0, "the AU takes the property listener");
    }
    // The quiet controller, turned on, changes the state and tells the host so.
    send(&unit, CONTROL_CHANGE, u32::from(QUIET_CONTROLLER), 127);
    assert_eq!(unit.render(), 0, "the AU renders");
    let told = run_main_until(|| {
        let told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
        told.contains(&PRESENT_PRESET).then_some(told)
    })
    .unwrap_or_else(|| TOLD.lock().map(|told| told.clone()).unwrap_or_default());
    assert_eq!(told, [CLASS_INFO, PRESENT_PRESET]);
}

/// Sends `unit` a MIDI message for its next block's first frame.
fn send(unit: &Unit, status: u32, data1: u32, data2: u32) {
    // SAFETY: the unit is alive.
    let status = unsafe { MusicDeviceMIDIEvent(unit.raw(), status, data1, data2, 0) };
    assert_eq!(status, 0, "the AU takes the MIDI event");
}

fn set<T: Value>(unit: &Unit, param: Param<T>, plain: f32) {
    let parameter = &ProbeInstrument::PARAMETERS[param.index()];
    // SAFETY: the unit is alive.
    let status = unsafe {
        AudioUnitSetParameter(
            unit.raw(),
            parameter.numeric_id(),
            GLOBAL_SCOPE,
            0,
            plain,
            0,
        )
    };
    assert_eq!(status, 0, "the AU takes the parameter");
}

/// Asserts that `unit` plays, throughout its next block, each note of `notes`, a pitch and a velocity, as the levels
/// the probe's Shape at Level plays them as.
fn assert_plays(unit: &Unit, notes: &[(f32, f32)]) {
    let expected: f32 = notes
        .iter()
        .map(|(pitch, velocity)| velocity / 127.0 * (pitch + 1.0) / 128.0)
        .sum();
    let output = unit.output();
    assert!(
        output.iter().all(|sample| (sample - expected).abs() < 1e-5),
        "{:?} is not {expected}, the level of {notes:?}",
        output.first()
    );
}

fn notes_the_host_starts_play_at_their_pitches_and_end_by_ids_of_their_own(component: Component) {
    let unit = Unit::new(component);
    set(&unit, SHAPE, SHAPE_LEVEL as f32);
    set(&unit, GAIN, 0.0);
    let start = |group, pitch, velocity| {
        let note = unit
            .start_note(group, pitch, velocity)
            .unwrap_or_else(|status| panic!("the AU starts the note: {status}"));
        assert!(note != 0 && note != u32::MAX, "{note} is no note's id");
        note
    };
    // Two notes of one key, their pitches either side of it.
    let below = start(0, 59.6, 127.0);
    let above = start(0, 60.4, 50.0);
    assert_ne!(below, above);
    assert_plays(&unit, &[(59.6, 127.0), (60.4, 50.0)]);
    assert_eq!(unit.stop_note(0, below), 0);
    assert_plays(&unit, &[(60.4, 50.0)]);
    // The id names the note, whatever group the host gives with it.
    assert_eq!(unit.stop_note(1, above), 0);
    assert_plays(&unit, &[]);

    let lowest = start(0, 0.0, 127.0);
    assert_plays(&unit, &[(0.0, 127.0)]);
    assert_eq!(unit.stop_note(0, lowest), 0);
    assert_plays(&unit, &[]);

    assert_eq!(unit.stop_note(0, 60), INVALID_PARAMETER_VALUE);
    assert_eq!(
        unit.start_note(0, f32::NAN, 127.0),
        Err(CANNOT_DO_IN_CURRENT_CONTEXT)
    );
}

fn two_members_notes_bend_apart_in_the_zone_the_host_s_message_sets(component: Component) {
    let unit = Unit::new(component);
    set(&unit, SHAPE, SHAPE_LEVEL as f32);
    set(&unit, GAIN, 0.0);
    // MPE's configuration message, 15 members on the lower zone's manager channel.
    for (controller, value) in [(101, 0), (100, 6), (6, 15)] {
        send(&unit, CONTROL_CHANGE, controller, value);
    }
    // A quarter down ahead of its note, 12 of 48 semitones, and half down as its note plays.
    send(&unit, PITCH_BEND | 1, 0, 0x30);
    send(&unit, NOTE_ON | 1, 60, 127);
    send(&unit, NOTE_ON | 2, 60, 127);
    send(&unit, PITCH_BEND | 2, 0, 0x20);
    assert_plays(&unit, &[(48.0, 127.0), (36.0, 127.0)]);
}

fn an_instrument_says_it_supports_mpe_and_the_host_s_starting_and_stopping_notes(
    component: Component,
) {
    let unit = Unit::new(component);
    for property in [SUPPORTS_MPE, SUPPORTS_START_STOP_NOTE] {
        let mut supported = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the unit is alive; the property is a `UInt32`, of the size given.
        let status = unsafe {
            AudioUnitGetProperty(
                unit.raw(),
                property,
                GLOBAL_SCOPE,
                0,
                (&raw mut supported).cast(),
                &raw mut size,
            )
        };
        assert_eq!((status, supported), (0, 1), "{property}");
    }
}

/// The mapping of `param` to messages of `status` and `data1`.
fn mapping<T: Value>(param: Param<T>, status: u8, data1: u8) -> Mapping {
    Mapping {
        parameter: ProbeInstrument::PARAMETERS[param.index()].numeric_id(),
        status,
        data1,
        ..Mapping::default()
    }
}

/// Sets `property`, of mappings, to `mappings`; null for none. The status AudioToolbox returns.
fn set_mappings(unit: &Unit, property: u32, mappings: &[Mapping]) -> OsStatus {
    let data = if mappings.is_empty() {
        std::ptr::null()
    } else {
        mappings.as_ptr().cast()
    };
    // SAFETY: the unit is alive, and the mappings are as many bytes as the size says.
    unsafe {
        AudioUnitSetProperty(
            unit.raw(),
            property,
            GLOBAL_SCOPE,
            0,
            data,
            size_of_val(mappings) as u32,
        )
    }
}

/// The mappings `property` holds, up to eight.
fn mappings(unit: &Unit, property: u32) -> Result<Vec<Mapping>, OsStatus> {
    let mut mappings = vec![Mapping::default(); 8];
    let mut size = size_of_val(&mappings[..]) as u32;
    // SAFETY: the unit is alive, and the mappings are as many bytes as the size says.
    let status = unsafe {
        AudioUnitGetProperty(
            unit.raw(),
            property,
            GLOBAL_SCOPE,
            0,
            mappings.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    mappings.truncate(size as usize / size_of::<Mapping>());
    if status == 0 {
        Ok(mappings)
    } else {
        Err(status)
    }
}

/// Gives `unit` a controller's change at `offset` of the next block.
fn control(unit: &Unit, controller: u8, value: u8, offset: u32) {
    // SAFETY: the unit is alive.
    let status = unsafe {
        MusicDeviceMIDIEvent(
            unit.raw(),
            CONTROL_CHANGE,
            u32::from(controller),
            u32::from(value),
            offset,
        )
    };
    assert_eq!(status, 0, "the AU takes the MIDI event");
}

/// The value of `param` the unit gives its host.
fn value<T: Value>(unit: &Unit, param: Param<T>) -> f32 {
    let mut value = f32::NAN;
    // SAFETY: the unit is alive; the value is written to a live f32.
    let status = unsafe {
        AudioUnitGetParameter(
            unit.raw(),
            ProbeInstrument::PARAMETERS[param.index()].numeric_id(),
            GLOBAL_SCOPE,
            0,
            &raw mut value,
        )
    };
    assert_eq!(status, 0, "the AU gives the parameter");
    value
}

/// Asserts that the next block of `unit`, which plays a level, gets louder at `frame` and nowhere else.
fn assert_rises_at(unit: &Unit, frame: usize) {
    let output = unit.output();
    let rises: Vec<usize> = (1..output.len())
        .filter(|&at| (output[at] - output[at - 1]).abs() > 1e-5)
        .collect();
    assert_eq!(rises, [frame]);
    assert!(output[frame] > output[frame - 1]);
}

fn a_mapped_controller_moves_the_parameter_at_its_frame_and_the_host_hears(component: Component) {
    let unit = Unit::new(component);
    set(&unit, SHAPE, SHAPE_LEVEL as f32);
    set(&unit, GAIN, -24.0);
    assert_eq!(
        set_mappings(&unit, ADD_MAPPING, &[mapping(GAIN, 0xB0, 7)]),
        0
    );
    unit.start_note(0, 60.0, 127.0)
        .unwrap_or_else(|status| panic!("the AU starts the note: {status}"));
    assert_eq!(unit.render(), 0, "the AU renders");

    let gain = UnitParameter {
        unit: unit.raw(),
        parameter: ProbeInstrument::PARAMETERS[GAIN.index()].numeric_id(),
        scope: GLOBAL_SCOPE,
        element: 0,
    };
    let mut listener = std::ptr::null_mut();
    // SAFETY: the unit and the listener are alive; the listener's calls come on this thread's run loop, and it is
    // disposed of below.
    unsafe {
        let made = AUListenerCreate(
            hear,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            0.0,
            &raw mut listener,
        );
        assert_eq!(made, 0, "a listener is made");
        let added = AUListenerAddParameter(listener, std::ptr::null_mut(), &raw const gain);
        assert_eq!(added, 0, "the listener takes the parameter");
        // What it is told as it is added.
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.05, 0);
    }
    let heard = |plain: f32| {
        run_main_until(|| {
            let last = HEARD.lock().ok().and_then(|heard| heard.last().copied());
            last.filter(|last| (last - plain).abs() < 1e-3)
        })
    };

    control(&unit, 7, 64, 100);
    assert_rises_at(&unit, 100);
    // 64 is the middle of MIDI 1.0's values.
    let half = -12.0;
    assert!(heard(half).is_some(), "the host hears of the value");
    assert!((value(&unit, GAIN) - half).abs() < 1e-3);

    // The controller at its most, in MIDI 2.0's 32 bits.
    let mut list = EventList {
        protocol: MIDI_2_0,
        count: 1,
        time: 0,
        words: 2,
        data: [0; 64],
    };
    list.data = std::array::from_fn(|index| match index {
        0 => 0x40B0_0700,
        1 => u32::MAX,
        _ => 0,
    });
    // SAFETY: the unit is alive; the list outlives the call that reads it.
    let status = unsafe { MusicDeviceMIDIEventList(unit.raw(), 200, &raw const list) };
    assert_eq!(status, 0, "the AU takes event lists");
    assert_rises_at(&unit, 200);
    assert!(heard(0.0).is_some(), "the host hears of the value");
    // SAFETY: the listener is alive, and this is its last use.
    unsafe { AUListenerDispose(listener) };

    assert_eq!(
        set_mappings(&unit, REMOVE_MAPPING, &[mapping(GAIN, 0, 0)]),
        0
    );
    assert_eq!(mappings(&unit, ALL_MAPPINGS).unwrap_or_default(), []);
    control(&unit, 7, 0, 0);
    assert_plays(&unit, &[(60.0, 127.0)]);
}

fn a_unit_learns_the_next_message_for_a_parameter_and_tells_the_host(component: Component) {
    let unit = Unit::new(component);
    for property in [HOT_MAP, ALL_MAPPINGS] {
        // SAFETY: the unit is alive; the listener goes with it.
        let status = unsafe {
            AudioUnitAddPropertyListener(unit.raw(), property, listen, std::ptr::null_mut())
        };
        assert_eq!(status, 0, "the AU takes the property listener");
    }
    let refused = Err(INVALID_PROPERTY_VALUE);
    assert_eq!(mappings(&unit, HOT_MAP), refused, "nothing was asked for");
    let request = mapping(GAIN, 0, 0);
    assert_eq!(set_mappings(&unit, HOT_MAP, &[request]), 0);
    assert_eq!(mappings(&unit, HOT_MAP), refused, "nothing came yet");
    if let Ok(mut told) = TOLD.lock() {
        // The host's own request.
        told.clear();
    }
    control(&unit, 21, 100, 0);
    assert_eq!(unit.render(), 0, "the AU renders");
    let told = run_main_until(|| {
        let told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
        told.contains(&ALL_MAPPINGS).then_some(told)
    });
    assert_eq!(told, Some(vec![HOT_MAP, ALL_MAPPINGS]));
    let learned = mapping(GAIN, 0xB0, 21);
    assert_eq!(mappings(&unit, HOT_MAP), Ok(vec![learned]));
    assert_eq!(mappings(&unit, ALL_MAPPINGS), Ok(vec![learned]));

    // Null ends it, whether a message came or not.
    assert_eq!(set_mappings(&unit, HOT_MAP, &[]), 0);
    assert_eq!(mappings(&unit, HOT_MAP), refused, "it is cleared");
    assert_eq!(set_mappings(&unit, HOT_MAP, &[request]), 0);
    assert_eq!(set_mappings(&unit, HOT_MAP, &[]), 0);
    control(&unit, 22, 100, 0);
    assert_eq!(unit.render(), 0, "the AU renders");
    assert_eq!(mappings(&unit, ALL_MAPPINGS), Ok(vec![learned]));

    assert_eq!(set_mappings(&unit, ALL_MAPPINGS, &[]), 0);
    assert_eq!(mappings(&unit, ALL_MAPPINGS).unwrap_or_default(), []);
}

fn a_project_s_class_info_brings_its_mappings_and_a_preset_s_leaves_the_unit_s(
    component: Component,
) {
    let unit = Unit::new(component);
    let info = |unit: &Unit| {
        class_info(unit, CLASS_INFO)
            .unwrap_or_else(|status| panic!("the AU gives its class info: {status}"))
    };
    let set = |unit: &Unit, property, info| assert_eq!(set_class_info(unit, property, info), 0);
    let (kept, other) = (mapping(GAIN, 0xB0, 7), mapping(GAIN, 0xE0, 0));
    let without = info(&unit);
    assert_eq!(set_mappings(&unit, ALL_MAPPINGS, &[kept]), 0);
    let with = info(&unit);

    let opened = Unit::new(component);
    set(&opened, CLASS_INFO_FROM_DOCUMENT, with);
    assert_eq!(mappings(&opened, ALL_MAPPINGS), Ok(vec![kept]));
    assert_eq!(set_mappings(&opened, ALL_MAPPINGS, &[other]), 0);
    // Once a document's is set, a class info is a preset's.
    for preset in [with, without] {
        set(&opened, CLASS_INFO, preset);
        assert_eq!(mappings(&opened, ALL_MAPPINGS), Ok(vec![other]));
    }
    set(&opened, CLASS_INFO_FROM_DOCUMENT, without);
    assert_eq!(mappings(&opened, ALL_MAPPINGS).unwrap_or_default(), []);
    for info in [with, without] {
        // SAFETY: the class info is released once, after its last use.
        unsafe { CFRelease(info) };
    }
}

const TESTS: &[Test] = &[
    (
        "a_mapped_controller_moves_the_parameter_at_its_frame_and_the_host_hears",
        a_mapped_controller_moves_the_parameter_at_its_frame_and_the_host_hears,
    ),
    (
        "a_unit_learns_the_next_message_for_a_parameter_and_tells_the_host",
        a_unit_learns_the_next_message_for_a_parameter_and_tells_the_host,
    ),
    (
        "a_project_s_class_info_brings_its_mappings_and_a_preset_s_leaves_the_unit_s",
        a_project_s_class_info_brings_its_mappings_and_a_preset_s_leaves_the_unit_s,
    ),
    (
        "an_instrument_says_it_supports_mpe_and_the_host_s_starting_and_stopping_notes",
        an_instrument_says_it_supports_mpe_and_the_host_s_starting_and_stopping_notes,
    ),
    (
        "two_members_notes_bend_apart_in_the_zone_the_host_s_message_sets",
        two_members_notes_bend_apart_in_the_zone_the_host_s_message_sets,
    ),
    (
        "notes_the_host_starts_play_at_their_pitches_and_end_by_ids_of_their_own",
        notes_the_host_starts_play_at_their_pitches_and_end_by_ids_of_their_own,
    ),
    (
        "a_unit_without_an_editor_names_no_cocoa_view",
        a_unit_without_an_editor_names_no_cocoa_view,
    ),
    (
        "a_unit_asked_for_its_view_while_the_main_thread_waits_says_it_has_one",
        a_unit_asked_for_its_view_while_the_main_thread_waits_says_it_has_one,
    ),
    (
        "a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing",
        a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing,
    ),
];

pub fn run() -> ExitCode {
    audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {
        if let Ok(mut told) = TOLD.lock() {
            told.clear();
        }
        if let Ok(mut heard) = HEARD.lock() {
            heard.clear();
        }
    })
}
