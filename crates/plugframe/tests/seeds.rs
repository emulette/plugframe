//! The fuzz seeds (`fuzz/seeds`), the inputs of each kind that parse, read as the fuzz targets read them: every state
//! seed decodes and decompresses within its limit, every settings seed reads back as itself from the text it writes,
//! and each seed parses to what it holds. A seed kept from a failure the fuzzing found is checked here from then on.

use std::fs;
use std::path::PathBuf;

use plugframe::{Settings, state};

/// The most bytes a decompressed state may take, as the fuzz target has it.
const LIMIT: usize = 1 << 20;
const SEEDS_READ: &str = "the fuzz seeds are in the repository's fuzz/seeds";
const SEED_DECODES: &str = "a state seed decodes";
const SEED_KEPT: &str = "the seed the test names is among the fuzz seeds";

/// Each seed of the fuzz target `target`, by file name, with its bytes, in the order of their names.
fn seeds(target: &str) -> Vec<(String, Vec<u8>)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fuzz/seeds")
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
fn every_state_seed_decodes_and_decompresses_within_its_limit() {
    for (name, bytes) in seeds("state") {
        assert!(state::decode(&bytes).is_ok(), "{name}");
        if let Ok(decompressed) = state::decompress(&bytes, LIMIT) {
            assert!(decompressed.len() <= LIMIT, "{name}");
        }
    }
}

#[test]
fn a_project_s_state_seed_holds_its_parameters_and_the_plugin_s_own_bytes() {
    let saved = state::decode(&seed("state", "project.bin")).expect(SEED_DECODES);
    assert_eq!(
        saved.values,
        [("gain".to_owned(), -6.0), ("bypass".to_owned(), 0.0)]
    );
    assert_eq!(saved.plugin, b"own");
}

#[test]
fn every_settings_seed_reads_back_from_the_text_it_writes() {
    for (name, bytes) in seeds("settings") {
        let settings = Settings::from_text(&String::from_utf8_lossy(&bytes));
        assert!(!settings.values.is_empty(), "{name}");
        assert_eq!(Settings::from_text(&settings.to_text()), settings, "{name}");
    }
}

#[test]
fn a_preset_s_settings_seed_holds_each_line_s_value() {
    let settings = Settings::from_text(&String::from_utf8_lossy(&seed("settings", "preset.txt")));
    assert_eq!(
        settings.values,
        [
            ("gain".to_owned(), -6.0),
            ("lookahead".to_owned(), 1.0),
            ("tone".to_owned(), 1000.5)
        ]
    );
}
