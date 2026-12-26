//! AudioToolbox's C interface, as much more of it as the tests use, and the tests.

use std::process::ExitCode;
use std::thread::{self, JoinHandle};

use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, AudioUnit, Component, GLOBAL_SCOPE, MusicDeviceMIDIEvent, OsStatus, Test, Unit,
    run_main_until,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Tone",
    clap_id: "dev.plugframe.probe.tone",
    au_unit: "augn:PfTn:Pfrm",
};

/// AudioToolbox's `kAudioUnitProperty_CocoaUI`.
const COCOA_UI: u32 = 31;
/// AudioToolbox's `kAudioUnitErr_InvalidProperty`.
const INVALID_PROPERTY: OsStatus = -10879;
/// CoreServices' `badComponentSelector`, of a call a unit's factory does not look up.
const NO_SUCH_CALL: OsStatus = -4;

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

/// The runner finds the unit by the type of `BUNDLE`, a generator's.
fn a_generator_initializes_and_renders_its_tone_without_midi(component: Component) {
    let unit = Unit::new(component);
    // SAFETY: the unit is alive.
    let status = unsafe { MusicDeviceMIDIEvent(unit.raw(), 0x90, 60, 127, 0) };
    assert_eq!(status, NO_SUCH_CALL);
    let [left, right] = unit.outputs();
    let peak = left
        .iter()
        .fold(0f32, |peak, sample| peak.max(sample.abs()));
    // The Level's default, -20 dB.
    assert!((peak - 0.1).abs() < 1e-3, "{peak}");
    assert_eq!(left, right);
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

const TESTS: &[Test] = &[
    (
        "a_generator_initializes_and_renders_its_tone_without_midi",
        a_generator_initializes_and_renders_its_tone_without_midi,
    ),
    (
        "a_unit_without_an_editor_names_no_cocoa_view",
        a_unit_without_an_editor_names_no_cocoa_view,
    ),
    (
        "a_unit_asked_for_its_view_while_the_main_thread_waits_says_it_has_one",
        a_unit_asked_for_its_view_while_the_main_thread_waits_says_it_has_one,
    ),
];

pub fn run() -> ExitCode {
    audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {})
}
