//! The parser seeds (`tests/fixtures/seeds`), inputs of each kind that parse: every state seed decodes, every settings
//! seed reads back as itself from the text it writes, and each seed parses to what it holds. A seed kept from a failure
//! is checked here from then on.

use std::fs;
use std::path::PathBuf;

use plugframe::{Parameter, Parameters, Range, Settings, StateKind, state};

const SEEDS_READ: &str = "the parser seeds are in tests/fixtures/seeds";
const SEED_DECODES: &str = "a state seed decodes";
const SEED_KEPT: &str = "the seed the test names is among the parser seeds";

/// Each seed of the parser `target`, by file name, with its bytes, in the order of their names.
fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/seeds")
        .join(target);
    let mut seeds: Vec<(String, Vec<u8>)> = fs::read_dir(folder)
        .expect(SEEDS_READ)
        .map(|entry| {
            let path = entry.expect(SEEDS_READ).path();
            let name = path
                .file_name()
                .expect(SEEDS_READ)
                .to_string_lossy()
                .into_owned();
            (name, fs::read(&path).expect(SEEDS_READ))
        })
        .collect();
    seeds.sort();
    assert!(!seeds.is_empty(), "{SEEDS_READ}");
    seeds
}

/// The bytes of the seed of `target` named `name`.
fn seed(target: &str, name: &str) -> Vec<u8> {
    seeds(target)
        .into_iter()
        .find(|(seed, _)| seed == name)
        .map(|(_, bytes)| bytes)
        .expect(SEED_KEPT)
}

#[test]
fn every_state_seed_decodes() {
    for (name, bytes) in seeds("state") {
        assert!(state::decode(&bytes).is_ok(), "{name}");
    }
}

#[test]
fn a_project_s_state_seed_holds_its_parameters_and_the_plugin_s_own_bytes() {
    let saved = state::decode(&seed("state", "project.bin")).expect(SEED_DECODES);
    assert_eq!(
        saved.values(),
        [("gain".to_owned(), -6.0), ("bypass".to_owned(), 0.0)]
    );
    assert_eq!(saved.plugin(), b"own");
    assert_eq!(saved.plugin_version(), 0);
}

#[test]
fn a_state_without_a_plugin_s_version_is_saved_as_the_project_s_seed_was() {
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
        seed("state", "project.bin")
    );
}

#[test]
fn a_versioned_state_seed_holds_the_version_of_the_plugin_s_own_bytes() {
    let saved = state::decode(&seed("state", "project-versioned.bin")).expect(SEED_DECODES);
    assert_eq!(saved.values().len(), 2);
    assert_eq!(saved.plugin_version(), 3);
    assert_eq!(saved.plugin(), b"own");
}

#[test]
fn every_settings_seed_reads_back_from_the_text_it_writes() {
    for (name, bytes) in seeds("settings") {
        let settings = Settings::from_text(&String::from_utf8_lossy(&bytes));
        assert_ne!(settings.iter().len(), 0, "{name}");
        assert_eq!(Settings::from_text(&settings.to_text()), settings, "{name}");
    }
}

#[test]
fn a_preset_s_settings_seed_holds_each_line_s_value() {
    let settings = Settings::from_text(&String::from_utf8_lossy(&seed("settings", "preset.txt")));
    assert_eq!(
        settings.iter().collect::<Vec<_>>(),
        [("gain", -6.0), ("lookahead", 1.0), ("tone", 1000.5)]
    );
}
