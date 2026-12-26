//! The sums between the units parameters are in and those a processor works in: decibels and gains, keys and hertz.
//!
//! Each is a formula, not a table: it neither allocates nor blocks, so the audio thread may use it, once a block or for
//! each step of a [`Smoothed`](crate::Smoothed) value rather than for each sample, where a sum of the plugin's own on
//! `f32` is faster.

/// The key of 440 Hz, the A above middle C.
const A4_KEY: f64 = 69.0;
const A4_HZ: f64 = 440.0;
const KEYS_PER_OCTAVE: f64 = 12.0;

/// The gain of `db` decibels, which multiplies a sample: 1 for 0 dB, and 0 for −∞ dB.
///
/// ```
/// use plugframe::units;
///
/// assert_eq!(units::db_to_gain(0.0), 1.0);
/// assert_eq!(units::db_to_gain(f64::NEG_INFINITY), 0.0);
/// assert!((units::db_to_gain(-6.0) - 0.501).abs() < 0.001);
/// ```
#[must_use]
pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// The decibels of `gain`, of its size alone, so that a sample or a peak is given as it is: 0 for 1 and −1, and −∞
/// for 0.
///
/// ```
/// use plugframe::units;
///
/// assert_eq!(units::gain_to_db(-1.0), 0.0);
/// assert_eq!(units::gain_to_db(0.0), f64::NEG_INFINITY);
/// assert!((units::gain_to_db(0.5) + 6.02).abs() < 0.001);
/// ```
#[must_use]
pub fn gain_to_db(gain: f64) -> f64 {
    20.0 * gain.abs().log10()
}

/// The frequency of the MIDI key `key` in hertz, a fraction between two keys', in equal temperament: 440 Hz for 69.
///
/// ```
/// use plugframe::units;
///
/// assert_eq!(units::key_to_hz(69.0), 440.0);
/// // Middle C, and a quarter tone above it.
/// assert!((units::key_to_hz(60.0) - 261.63).abs() < 0.01);
/// assert!((units::key_to_hz(60.5) - 269.29).abs() < 0.01);
/// ```
#[must_use]
pub fn key_to_hz(key: f64) -> f64 {
    A4_HZ * ((key - A4_KEY) / KEYS_PER_OCTAVE).exp2()
}

/// The MIDI key of `hz` hertz, with the fraction between two keys: 69 for 440 Hz, and −∞ for 0 Hz and below.
///
/// ```
/// use plugframe::units;
///
/// assert_eq!(units::hz_to_key(440.0), 69.0);
/// assert_eq!(units::hz_to_key(880.0), 81.0);
/// assert_eq!(units::hz_to_key(0.0), f64::NEG_INFINITY);
/// ```
#[must_use]
pub fn hz_to_key(hz: f64) -> f64 {
    if hz <= 0.0 {
        f64::NEG_INFINITY
    } else {
        A4_KEY + KEYS_PER_OCTAVE * (hz / A4_HZ).log2()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_sum_is_the_other_s_inverse() {
        for db in [-120.0, -24.0, -0.1, 0.0, 6.0, 24.0] {
            let back = gain_to_db(db_to_gain(db));
            assert!((back - db).abs() < 1e-9, "{db} dB: {back}");
        }
        for key in [0.0, 21.0, 59.75, 69.0, 127.0] {
            let back = hz_to_key(key_to_hz(key));
            assert!((back - key).abs() < 1e-9, "key {key}: {back}");
        }
    }

    #[test]
    fn a_factor_of_ten_is_20_db_and_an_octave_12_keys() {
        assert!((db_to_gain(20.0) - 10.0).abs() < 1e-12);
        assert!((gain_to_db(-0.1) + 20.0).abs() < 1e-12);
        assert_eq!(key_to_hz(57.0), 220.0);
        assert_eq!(hz_to_key(1_760.0), 93.0);
    }

    #[test]
    fn nothing_is_an_infinity_down_and_an_infinity_nothing() {
        assert_eq!(db_to_gain(f64::NEG_INFINITY), 0.0);
        assert_eq!(gain_to_db(-0.0), f64::NEG_INFINITY);
        assert_eq!(key_to_hz(f64::NEG_INFINITY), 0.0);
        for hz in [0.0, -440.0, f64::NEG_INFINITY] {
            assert_eq!(hz_to_key(hz), f64::NEG_INFINITY, "{hz}");
        }
        assert_eq!(db_to_gain(f64::INFINITY), f64::INFINITY);
        assert_eq!(gain_to_db(f64::NEG_INFINITY), f64::INFINITY);
    }
}
