//! Values as text, and back: pairs of functions for [`Parameter::with_text`](crate::Parameter::with_text), the first
//! writing a plain value, the second reading what a user types.
//!
//! Both have the unit in the text, so the parameter is given none (`with_unit`). Reading takes any case, spaces, the
//! unit left out and a minus sign for a hyphen, and gives `None` for a text that is no such value or a number that is
//! not finite, but where a function says so. The parameter holds what is read to its range.

use crate::parameter::decimal_text;

/// The names of an octave's keys from C, as `note` writes them.
const NOTES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
/// The octave most hosts show middle C in.
const MIDDLE_C: i32 = 3;
/// How many octaves of keys lie below middle C, key 60.
const OCTAVES_BELOW_MIDDLE_C: i64 = 5;
const KEYS_PER_OCTAVE: i64 = 12;

/// A frequency in hertz with its unit, in three digits or so: "63.5 Hz" below 100 Hz, "440 Hz" below 1 kHz, and
/// "1.20 kHz" from there, by the number as it is rounded, so that 999.6 is "1.00 kHz".
///
/// ```
/// use plugframe::{Parameter, Range, text};
///
/// const CUTOFF: Parameter = Parameter::new(
///     "cutoff",
///     "Cutoff",
///     Range::Logarithmic { min: 20.0, max: 20_000.0 },
///     1_000.0,
/// )
/// .with_text(text::hertz, text::parse_hertz);
///
/// assert_eq!(CUTOFF.text_with_unit(440.0), "440 Hz");
/// assert_eq!(CUTOFF.parse("1.2k").map(f64::round), Some(1_200.0));
/// ```
#[must_use]
pub fn hertz(hz: f64) -> String {
    let below = |text: &str, limit: f64| {
        text.parse::<f64>()
            .is_ok_and(|rounded| rounded.abs() < limit)
    };
    let tenths = decimal_text(hz, 1);
    if below(&tenths, 100.0) {
        return format!("{tenths} Hz");
    }
    let whole = decimal_text(hz, 0);
    if below(&whole, 1_000.0) {
        return format!("{whole} Hz");
    }
    format!("{} kHz", decimal_text(hz / 1_000.0, 2))
}

/// The frequency in hertz of a text as [`hertz`] writes it, or as "440", "1.2k" or "1.2 kHz".
#[must_use]
pub fn parse_hertz(text: &str) -> Option<f64> {
    let typed = typed(text);
    let amount = typed.strip_suffix("hz").unwrap_or(&typed);
    match amount.strip_suffix('k') {
        Some(thousands) => {
            let hz = number(thousands)? * 1_000.0;
            hz.is_finite().then_some(hz)
        }
        None => number(amount),
    }
}

/// A place between left, -1, and right, 1, in whole hundredths: "L50", "C", "R50"; "C" for what rounds to 0.
///
/// ```
/// use plugframe::{Parameter, Range, text};
///
/// const PAN: Parameter =
///     Parameter::new("pan", "Pan", Range::Linear { min: -1.0, max: 1.0 }, 0.0)
///         .with_text(text::pan, text::parse_pan);
///
/// assert_eq!(PAN.text_with_unit(-0.5), "L50");
/// assert_eq!(PAN.parse("50 R"), Some(0.5));
/// ```
#[must_use]
pub fn pan(pan: f64) -> String {
    let hundredths = decimal_text(pan * 100.0, 0);
    match hundredths.strip_prefix('-') {
        Some(left) => format!("L{left}"),
        None if hundredths == "0" => "C".to_owned(),
        None => format!("R{hundredths}"),
    }
}

/// The place from -1 to 1 of a text as [`pan`] writes it, or as "50L", "center", "centre", or hundredths with a sign,
/// "-50" being left.
#[must_use]
pub fn parse_pan(text: &str) -> Option<f64> {
    let typed = typed(text);
    if matches!(typed.as_str(), "c" | "center" | "centre") {
        return Some(0.0);
    }
    let to = |side: char| {
        typed
            .strip_prefix(side)
            .or_else(|| typed.strip_suffix(side))
    };
    let hundredths = match (to('l'), to('r')) {
        (Some(left), _) => 0.0 - unsigned(left)?,
        (None, Some(right)) => unsigned(right)?,
        (None, None) => number(&typed)?,
    };
    Some(hundredths / 100.0)
}

/// A compressor's ratio to 1: "4.0:1", and "inf:1" for ∞.
///
/// ```
/// use plugframe::{Parameter, Range, text};
///
/// const RATIO: Parameter =
///     Parameter::new("ratio", "Ratio", Range::Logarithmic { min: 1.0, max: 20.0 }, 4.0)
///         .with_text(text::ratio, text::parse_ratio);
///
/// assert_eq!(RATIO.text_with_unit(4.0), "4.0:1");
/// // A range is finite: ∞ is its most.
/// assert_eq!(RATIO.parse("inf"), Some(20.0));
/// ```
#[must_use]
pub fn ratio(ratio: f64) -> String {
    format!("{}:1", decimal_text(ratio, 1))
}

/// The ratio of a text as [`ratio`] writes it, or as "4"; ∞ for "inf" and "∞", with or without ":1".
#[must_use]
pub fn parse_ratio(text: &str) -> Option<f64> {
    let typed = typed(text);
    match typed.strip_suffix(":1").unwrap_or(&typed) {
        "inf" | "∞" => Some(f64::INFINITY),
        ratio => number(ratio),
    }
}

/// A part of a whole, from 0 to 1, in whole hundredths: "50%".
///
/// ```
/// use plugframe::{Parameter, Range, text};
///
/// const MIX: Parameter =
///     Parameter::new("mix", "Mix", Range::Linear { min: 0.0, max: 1.0 }, 1.0)
///         .with_text(text::percent, text::parse_percent);
///
/// assert_eq!(MIX.text_with_unit(0.5), "50%");
/// assert_eq!(MIX.parse("25"), Some(0.25));
/// ```
#[must_use]
pub fn percent(part: f64) -> String {
    format!("{}%", decimal_text(part * 100.0, 0))
}

/// The part of a whole, 1 for 100, of a text as [`percent`] writes it, or as "50".
#[must_use]
pub fn parse_percent(text: &str) -> Option<f64> {
    let typed = typed(text);
    number(typed.strip_suffix('%').unwrap_or(&typed)).map(|hundredths| hundredths / 100.0)
}

/// The name of the MIDI key nearest to `key`, middle C, 60, being "C3" as most hosts show it, and a black key a sharp:
/// "F#-1".
///
/// ```
/// use plugframe::{Parameter, Range, text};
///
/// const ROOT: Parameter =
///     Parameter::new("root", "Root", Range::Steps { min: 0, max: 127 }, 60.0)
///         .with_text(text::note, text::parse_note);
///
/// assert_eq!(ROOT.text_with_unit(60.0), "C3");
/// assert_eq!(ROOT.parse("Db3"), Some(61.0));
/// ```
#[must_use]
pub fn note(key: f64) -> String {
    note_with_octave(key, MIDDLE_C)
}

/// The key of a text as [`note`] writes it, or with a flat, "Db3", with the signs ♯ and ♭, or as the key's number,
/// which is rounded to a key. A name may be of a key outside MIDI's 0 to 127.
#[must_use]
pub fn parse_note(text: &str) -> Option<f64> {
    parse_note_with_octave(text, MIDDLE_C)
}

/// The name [`note`] gives, middle C being in the octave `middle_c`, as 4 where REAPER shows it by default: for an
/// editor, as a parameter's text is of its value alone.
///
/// ```
/// use plugframe::text;
///
/// assert_eq!(text::note_with_octave(60.0, 4), "C4");
/// assert_eq!(text::parse_note_with_octave("C4", 4), Some(60.0));
/// ```
#[must_use]
pub fn note_with_octave(key: f64, middle_c: i32) -> String {
    let key = key.round() as i64;
    let name = NOTES[key.rem_euclid(KEYS_PER_OCTAVE) as usize];
    let octave = key.div_euclid(KEYS_PER_OCTAVE) - OCTAVES_BELOW_MIDDLE_C + i64::from(middle_c);
    format!("{name}{octave}")
}

/// The key [`parse_note`] reads, middle C being in the octave `middle_c`.
#[must_use]
pub fn parse_note_with_octave(text: &str, middle_c: i32) -> Option<f64> {
    let typed = typed(text);
    if let Some(key) = number(&typed) {
        return Some(key.round());
    }
    let mut rest = typed.chars();
    let natural = match rest.next()? {
        'c' => 0,
        'd' => 2,
        'e' => 4,
        'f' => 5,
        'g' => 7,
        'a' => 9,
        'b' => 11,
        _ => return None,
    };
    let rest = rest.as_str();
    let (accidental, octave) = if let Some(octave) = rest.strip_prefix(['#', '♯']) {
        (1, octave)
    } else if let Some(octave) = rest.strip_prefix(['b', '♭']) {
        (-1, octave)
    } else {
        (0, rest)
    };
    let octave = i64::from(octave.parse::<i32>().ok()?) - i64::from(middle_c);
    Some(((octave + OCTAVES_BELOW_MIDDLE_C) * KEYS_PER_OCTAVE + natural + accidental) as f64)
}

/// `text` as the parses read it: without spaces, in lower case, a minus sign as a hyphen.
fn typed(text: &str) -> String {
    text.split_whitespace()
        .collect::<String>()
        .to_lowercase()
        .replace('\u{2212}', "-")
}

/// The finite number `text` is.
fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|number: &f64| number.is_finite())
}

/// The finite number `text` is, without a sign.
fn unsigned(text: &str) -> Option<f64> {
    number(text).filter(|_| !text.starts_with(['-', '+']))
}

#[cfg(test)]
mod tests {
    use super::*;

    type Pair = (fn(f64) -> String, fn(&str) -> Option<f64>);

    /// Checks that `format` writes each value of `written` as its text, and that `parse` reads the text back to a value
    /// written the same; that it reads each text of `read` as its value, and none of `refused`.
    fn check(
        (format, parse): Pair,
        written: &[(f64, &str)],
        read: &[(&str, f64)],
        refused: &[&str],
    ) {
        for &(value, text) in written {
            assert_eq!(format(value), text, "{value}");
            assert_eq!(parse(text).map(format).as_deref(), Some(text));
        }
        for &(text, value) in read {
            let parsed = parse(text);
            assert!(
                parsed.is_some_and(|parsed| parsed == value || (parsed - value).abs() < 1e-9),
                "{text:?}: {parsed:?}, not {value}"
            );
        }
        for text in refused {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn hertz_change_to_kilohertz_by_the_number_as_rounded() {
        check(
            (hertz, parse_hertz),
            &[
                (-0.01, "0.0 Hz"),
                (63.5, "63.5 Hz"),
                (99.94, "99.9 Hz"),
                (99.96, "100 Hz"),
                (440.0, "440 Hz"),
                (999.4, "999 Hz"),
                (999.6, "1.00 kHz"),
                (1_200.0, "1.20 kHz"),
                (20_000.0, "20.00 kHz"),
            ],
            &[
                ("440", 440.0),
                (" 440hz ", 440.0),
                ("1.2k", 1_200.0),
                ("1.2 KHZ", 1_200.0),
                ("1e307 Hz", 1e307),
                ("\u{2212}3 Hz", -3.0),
            ],
            &[
                "",
                "Hz",
                "k",
                "inf",
                "nan Hz",
                "440 dB",
                "1.2 kk",
                "1e307 kHz",
                "-1e307k",
            ],
        );
    }

    #[test]
    fn a_pan_is_hundredths_to_a_side_or_the_centre() {
        check(
            (pan, parse_pan),
            &[
                (-1.0, "L100"),
                (-0.5, "L50"),
                (-0.004, "C"),
                (0.0, "C"),
                (0.004, "C"),
                (0.5, "R50"),
                (1.0, "R100"),
            ],
            &[
                ("50L", -0.5),
                ("l 50", -0.5),
                ("50 r", 0.5),
                ("c", 0.0),
                ("Center", 0.0),
                ("centre", 0.0),
                ("0", 0.0),
                ("-25", -0.25),
                ("\u{2212}25", -0.25),
                ("+25", 0.25),
            ],
            &["", "L", "L-50", "L50R", "middle", "inf", "R inf"],
        );
    }

    #[test]
    fn a_ratio_is_to_1_and_may_be_infinite() {
        check(
            (ratio, parse_ratio),
            &[
                (1.0, "1.0:1"),
                (4.0, "4.0:1"),
                (2.54, "2.5:1"),
                (f64::INFINITY, "inf:1"),
            ],
            &[
                ("4", 4.0),
                ("4:1", 4.0),
                ("4 : 1", 4.0),
                ("inf", f64::INFINITY),
                ("INF:1", f64::INFINITY),
                ("∞", f64::INFINITY),
                ("∞:1", f64::INFINITY),
            ],
            &["", ":1", "4:2", "-inf", "nan:1", "infinity"],
        );
    }

    #[test]
    fn a_percentage_is_whole_hundredths() {
        check(
            (percent, parse_percent),
            &[
                (0.0, "0%"),
                (-0.001, "0%"),
                (0.5, "50%"),
                (0.996, "100%"),
                (1.0, "100%"),
            ],
            &[("50", 0.5), ("50 %", 0.5), ("12.5%", 0.125)],
            &["", "%", "half", "inf%"],
        );
    }

    #[test]
    fn a_note_is_the_nearest_key_s_name_with_middle_c_as_c3() {
        check(
            (note, parse_note),
            &[
                (0.0, "C-2"),
                (18.0, "F#-1"),
                (59.4, "B2"),
                (59.6, "C3"),
                (60.0, "C3"),
                (69.0, "A3"),
                (127.0, "G8"),
                (-1.0, "B-3"),
            ],
            &[
                ("c3", 60.0),
                ("C 3", 60.0),
                ("Db3", 61.0),
                ("D♭3", 61.0),
                ("F♯2", 54.0),
                ("f#\u{2212}1", 18.0),
                ("Cb3", 59.0),
                ("B3", 71.0),
                ("bb3", 70.0),
                ("61", 61.0),
                ("60.6", 61.0),
            ],
            &["", "C", "H3", "C##3", "C3.5", "3C", "inf", "é3"],
        );
    }

    #[test]
    fn a_note_s_octave_is_counted_from_the_middle_c_given() {
        for (middle_c, name) in [(3, "F#3"), (4, "F#4"), (5, "F#5")] {
            assert_eq!(note_with_octave(66.0, middle_c), name);
            assert_eq!(parse_note_with_octave(name, middle_c), Some(66.0));
        }
        // No number overflows, whatever is given.
        assert!(!note_with_octave(f64::INFINITY, i32::MAX).is_empty());
        assert!(parse_note_with_octave("c-2147483648", i32::MAX).is_some());
        assert_eq!(parse_note_with_octave("c2147483648", 3), None);
    }
}
