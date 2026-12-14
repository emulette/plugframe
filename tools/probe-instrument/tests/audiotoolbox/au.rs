//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::ffi::c_void;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use plugframe_probe_instrument::QUIET_CONTROLLER;
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnit, AudioUnitAddPropertyListener, CFRunLoopRunInMode, Component, GLOBAL_SCOPE,
    MusicDeviceMIDIEvent, OsStatus, Test, Unit, kCFRunLoopDefaultMode,
};

use super::errors;

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Instrument",
    clap_id: "dev.plugframe.probe.instrument",
    au_unit: "aumu:PfIn:Pfrm",
};

/// AudioToolbox's `kAudioUnitProperty_ClassInfo`.
const CLASS_INFO: u32 = 0;
/// AudioToolbox's `kAudioUnitProperty_CocoaUI`.
const COCOA_UI: u32 = 31;
/// AudioToolbox's `kAudioUnitProperty_PresentPreset`.
const PRESENT_PRESET: u32 = 36;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
const CONTROL_CHANGE: u32 = 0xB0;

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

fn a_unit_without_an_editor_names_no_cocoa_view(component: Component) {
    let unit = Unit::new(component);
    let mut size = 0u32;
    let mut writable = 0u8;
    // SAFETY: the unit is alive, and the size and the flag are locals.
    let status = unsafe {
        AudioUnitGetPropertyInfo(
            unit.raw(),
            COCOA_UI,
            GLOBAL_SCOPE,
            0,
            &raw mut size,
            &raw mut writable,
        )
    };
    assert_eq!(status, INVALID_PROPERTY);
}

fn a_changed_state_is_told_as_the_class_info_and_the_present_preset_changing(component: Component) {
    let unit = Unit::new(component);
    for property in [CLASS_INFO, PRESENT_PRESET] {
        // SAFETY: the unit is alive; the listener goes with it.
        let status = unsafe {
            AudioUnitAddPropertyListener(unit.raw(), property, listen, std::ptr::null_mut())
        };
        assert_eq!(status, 0, "{}", errors::LISTENER_ADDS);
    }
    // The quiet controller, turned on, changes the state and tells the host so.
    // SAFETY: the unit is alive.
    let status = unsafe {
        MusicDeviceMIDIEvent(
            unit.raw(),
            CONTROL_CHANGE,
            u32::from(QUIET_CONTROLLER),
            127,
            0,
        )
    };
    assert_eq!(status, 0, "{}", errors::MIDI_TAKEN);
    assert_eq!(unit.render(), 0, "{}", errors::RENDERS);
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut told = Vec::new();
    while Instant::now() < deadline && !told.contains(&PRESENT_PRESET) {
        // SAFETY: on the main thread, whose run loop this is.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.02, 0) };
        told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
    }
    assert_eq!(told, [CLASS_INFO, PRESENT_PRESET]);
}

const TESTS: &[Test] = &[
    (
        "a_unit_without_an_editor_names_no_cocoa_view",
        a_unit_without_an_editor_names_no_cocoa_view,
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
    })
}
