//! Settings as a user's preset file holds them: any text reads without panicking, and what it reads writes back as text
//! that reads as the same settings.
#![no_main]

use libfuzzer_sys::fuzz_target;
use plugframe::Settings;

fuzz_target!(|text: &str| {
    let settings = Settings::from_text(text);
    assert_eq!(Settings::from_text(&settings.to_text()), settings);
});
