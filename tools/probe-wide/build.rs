//! Writes the wide probe's parameters, `parameters.rs` in `OUT_DIR`: its globals, then `BANDS` bands of an equalizer
//! with dynamics, each a group of `BAND.len()` parameters, 487 in all, as many as a full equalizer with dynamics has.
//! `PROBE_WIDE_BANDS` set to another count as it builds gives it that many bands: 0 for the probe without them, which
//! the measurements compare it with. An environment variable rather than a feature, so that a build of every feature
//! still builds the probe its bundle tests expect.

#[path = "build/errors.rs"]
mod errors;

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

/// How many bands the probe has unless `PROBE_WIDE_BANDS` says otherwise.
const BANDS: usize = 24;

/// Each band's parameters: the id's and the name's ends, the range, the default and the unit.
const BAND: [(&str, &str, &str, &str, &str); 20] = [
    ("on", "On", "Range::Toggle", "0.0", ""),
    (
        "type",
        "Type",
        r#"Range::SlottedChoice { labels: &["Bell", "Low Shelf", "High Shelf", "Low Cut", "High Cut", "Notch"], slots: 24 }"#,
        "0.0",
        "",
    ),
    (
        "freq",
        "Frequency",
        "Range::Logarithmic { min: 20.0, max: 20_000.0 }",
        "1_000.0",
        "Hz",
    ),
    (
        "gain",
        "Gain",
        "Range::Linear { min: -24.0, max: 24.0 }",
        "0.0",
        "dB",
    ),
    (
        "q",
        "Q",
        "Range::Logarithmic { min: 0.1, max: 18.0 }",
        "1.0",
        "",
    ),
    (
        "slope",
        "Slope",
        r#"Range::Choice(&["6", "12", "24", "48"])"#,
        "1.0",
        "",
    ),
    (
        "stereo",
        "Stereo",
        r#"Range::Choice(&["Stereo", "Mid", "Side", "Left", "Right"])"#,
        "0.0",
        "",
    ),
    ("dyn", "Dynamic", "Range::Toggle", "0.0", ""),
    (
        "threshold",
        "Threshold",
        "Range::Linear { min: -60.0, max: 0.0 }",
        "-20.0",
        "dB",
    ),
    (
        "ratio",
        "Ratio",
        "Range::Logarithmic { min: 1.0, max: 20.0 }",
        "2.0",
        "",
    ),
    (
        "attack",
        "Attack",
        "Range::Logarithmic { min: 0.1, max: 200.0 }",
        "10.0",
        "ms",
    ),
    (
        "release",
        "Release",
        "Range::Logarithmic { min: 5.0, max: 2_000.0 }",
        "100.0",
        "ms",
    ),
    (
        "range",
        "Range",
        "Range::Linear { min: -24.0, max: 24.0 }",
        "-6.0",
        "dB",
    ),
    (
        "knee",
        "Knee",
        "Range::Linear { min: 0.0, max: 24.0 }",
        "6.0",
        "dB",
    ),
    (
        "key_freq",
        "Key Frequency",
        "Range::Logarithmic { min: 20.0, max: 20_000.0 }",
        "1_000.0",
        "Hz",
    ),
    (
        "key_q",
        "Key Q",
        "Range::Logarithmic { min: 0.1, max: 18.0 }",
        "1.0",
        "",
    ),
    (
        "mode",
        "Mode",
        r#"Range::Choice(&["Down", "Up"])"#,
        "0.0",
        "",
    ),
    ("solo", "Solo", "Range::Toggle", "0.0", ""),
    ("link", "Link", "Range::Toggle", "0.0", ""),
    (
        "mix",
        "Mix",
        "Range::Linear { min: 0.0, max: 100.0 }",
        "100.0",
        "%",
    ),
];

fn main() {
    println!("cargo::rerun-if-env-changed=PROBE_WIDE_BANDS");
    let bands = env::var("PROBE_WIDE_BANDS")
        .map_or(BANDS, |bands| bands.parse().expect(errors::BANDS_COUNTED));
    let mut code = String::new();
    let count = bands * BAND.len();
    writeln!(
        code,
        "/// The globals, then each band's parameters.\nconst PARAMETERS: &[Parameter] = &{{\n    let mut parameters = [GLOBALS[0]; GLOBALS.len() + {count}];\n    let mut index = 0;\n    while index < GLOBALS.len() {{\n        parameters[index] = GLOBALS[index];\n        index += 1;\n    }}\n    let bands: [Parameter; {count}] = ["
    )
    .unwrap();
    for band in 1..=bands {
        for (id, name, range, default, unit) in BAND {
            let unit = if unit.is_empty() {
                String::new()
            } else {
                format!(".with_unit({unit:?})")
            };
            writeln!(
                code,
                "        Parameter::new(\"b{band}_{id}\", \"Band {band} {name}\", {range}, {default}){unit}.with_group(\"Band {band}\"),"
            )
            .unwrap();
        }
    }
    writeln!(
        code,
        "    ];\n    let mut band = 0;\n    while band < bands.len() {{\n        parameters[GLOBALS.len() + band] = bands[band];\n        band += 1;\n    }}\n    parameters\n}};\n/// How many bands there are.\npub const BANDS: usize = {bands};\n/// How many parameters a band has.\npub const BAND_PARAMETERS: usize = {};",
        BAND.len()
    )
    .unwrap();
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("parameters.rs");
    fs::write(out, code).unwrap();
}
