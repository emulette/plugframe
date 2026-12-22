//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::ffi::c_void;
use std::process::ExitCode;
use std::sync::Mutex;
use std::thread::{self, JoinHandle};

use plugframe_probe_instrument::QUIET_CONTROLLER;
use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnit, AudioUnitAddPropertyListener, Component, GLOBAL_SCOPE, MusicDeviceMIDIEvent,
    OsStatus, Test, Unit, run_main_until,
};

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
    assert_eq!(status, 0, "the AU takes the MIDI event");
    assert_eq!(unit.render(), 0, "the AU renders");
    let told = run_main_until(|| {
        let told = TOLD.lock().map(|told| told.clone()).unwrap_or_default();
        told.contains(&PRESENT_PRESET).then_some(told)
    })
    .unwrap_or_else(|| TOLD.lock().map(|told| told.clone()).unwrap_or_default());
    assert_eq!(told, [CLASS_INFO, PRESENT_PRESET]);
}

const TESTS: &[Test] = &[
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
    })
}
