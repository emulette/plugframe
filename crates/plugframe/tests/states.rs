//! The saved state's format, pinned by the files in `tests/fixtures/states`: a project saved with an earlier version
//! still opens.

use std::fs;
use std::path::Path;

use plugframe::{Parameter, Parameters, Range, StateKind, state};

/// The bytes of the saved state `name`.
fn saved(name: &str) -> Vec<u8> {
    let states = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/states");
    fs::read(states.join(name)).expect("the state is in tests/fixtures/states")
}

#[test]
fn a_project_s_state_holds_its_parameters_and_the_plugin_s_own_bytes() {
    let saved = state::decode(&saved("project.bin")).expect("the state decodes");
    assert_eq!(
        saved.values(),
        [("gain".to_owned(), -6.0), ("bypass".to_owned(), 0.0)]
    );
    assert_eq!(saved.plugin(), b"own");
    assert_eq!(saved.plugin_version(), 0);
}

#[test]
fn a_state_without_a_plugin_s_version_is_saved_as_the_project_s_was() {
    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];
    let parameters = Parameters::new(&GAIN);
    parameters.set_plain(0usize, -6.0);
    assert_eq!(
        state::encode(&parameters, b"own", StateKind::Project),
        saved("project.bin")
    );
}

#[test]
fn a_versioned_state_holds_the_version_of_the_plugin_s_own_bytes() {
    let saved = state::decode(&saved("project-versioned.bin")).expect("the state decodes");
    assert_eq!(saved.values().len(), 2);
    assert_eq!(saved.plugin_version(), 3);
    assert_eq!(saved.plugin(), b"own");
}
