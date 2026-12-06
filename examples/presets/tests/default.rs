//! The user's default: a new instance starts from the Default.preset in the plugin's folder, and from the declared
//! defaults where there is none. This is the only test of its binary, as it sets the process's home folder, which
//! tests that run in threads of one process would share.

use std::fs;

use plugframe::testing::TestHost;
use plugframe::{Plugin, Settings};
use plugframe_example_presets::errors;
use plugframe_example_presets::{CURVE, DRIVE, MIX, OUTPUT, Saturator, TONE, save_default};
use plugframe_test_host::errors as host_errors;

/// Whether `actual` is `expected`, within the rounding of a range's mapping.
fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() < 1e-6
}

#[test]
fn a_new_instance_starts_from_the_users_default() {
    let home = std::env::temp_dir().join(format!("plugframe-presets-home-{}", std::process::id()));
    fs::create_dir_all(&home).expect(host_errors::HOME_MADE);
    // SAFETY: this is the only test of the binary, so no other thread reads the environment while it changes.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("APPDATA", &home);
    }

    let declared = TestHost::<Saturator>::new();
    for (index, parameter) in Saturator::PARAMETERS.iter().enumerate() {
        let plain = declared.parameters().plain(index);
        assert!(
            close(plain, parameter.default),
            "without a file {} starts at {plain}",
            parameter.id
        );
    }

    // A file that names the drive and the tone, and the view setting, which presets leave out.
    let saved = Settings {
        values: vec![
            ("drive".to_owned(), 20.0),
            ("tone".to_owned(), 1_000.0),
            ("curve".to_owned(), 1.0),
        ],
    };
    save_default(&saved).expect(errors::TEST_DEFAULT_SAVES);

    let started = TestHost::<Saturator>::new();
    let parameters = started.parameters();
    assert!(close(parameters.value(DRIVE), 20.0));
    assert!(close(parameters.value(TONE), 1_000.0));
    let mix = &Saturator::PARAMETERS[MIX.index()];
    let output = &Saturator::PARAMETERS[OUTPUT.index()];
    assert!(
        close(parameters.value(MIX), mix.default),
        "a setting the file does not name starts at its default"
    );
    assert!(close(parameters.value(OUTPUT), output.default));
    assert!(
        !parameters.value(CURVE),
        "the view setting is not the default's"
    );

    fs::remove_dir_all(&home).expect(errors::TEST_HOME_REMOVED);
}
