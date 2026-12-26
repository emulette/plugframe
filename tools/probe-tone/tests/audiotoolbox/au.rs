//! The tests.

use std::process::ExitCode;

use plugframe_test_host::Bundle;
use plugframe_test_host::audiotoolbox::{
    self, Component, MusicDeviceMIDIEvent, OsStatus, Test, Unit,
};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Tone",
    clap_id: "dev.plugframe.probe.tone",
    au_unit: "augn:PfTn:Pfrm",
};

/// CoreServices' `badComponentSelector`, of a call a unit's factory does not look up.
const NO_SUCH_CALL: OsStatus = -4;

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

const TESTS: &[Test] = &[(
    "a_generator_initializes_and_renders_its_tone_without_midi",
    a_generator_initializes_and_renders_its_tone_without_midi,
)];

pub fn run() -> ExitCode {
    audiotoolbox::run(&BUNDLE, env!("CARGO_PKG_NAME"), TESTS, || {})
}
