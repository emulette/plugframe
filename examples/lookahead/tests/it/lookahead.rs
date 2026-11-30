//! The limiter's latency, delay, ceiling, delta and reset through each format.

use std::f64::consts::TAU;

use plugframe::Plugin;
use plugframe_example_lookahead::{CEILING, DELTA, LOOKAHEAD, LOOKAHEAD_MS, Lookahead};
use plugframe_test_host::errors;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Lookahead",
    clap_id: "dev.plugframe.example.lookahead",
    au_unit: "aufx:PfLk:Pfrm",
};

/// The ceiling the tests set, in dB.
const CEILING_DB: f64 = -12.0;
/// The longest lookahead's choice: 85 ms.
const LONGEST: usize = LOOKAHEAD_MS.len() - 1;
/// Long enough for the burst to come out of the longest lookahead.
const LENGTH: usize = 8_000;
/// Where the burst starts in the input, and how many samples it has.
const BURST: usize = 2_000;
const BURST_LENGTH: usize = 100;

/// The lookahead of `choice` in samples.
fn samples(choice: usize) -> usize {
    (LOOKAHEAD_MS[choice] * 0.001 * SAMPLE_RATE).round() as usize
}

/// The ceiling as an amplitude.
fn ceiling() -> f32 {
    10f32.powf(CEILING_DB as f32 / 20.0)
}

/// Sets `param` to `plain` as a host sets it.
fn set(plugin: &mut Hosted, param: impl Into<usize>, plain: f64) {
    let parameter = &Lookahead::PARAMETERS[param.into()];
    plugin.set(parameter.numeric_id(), parameter.normalized(plain));
}

/// A plugin with the ceiling at -12 dB and the lookahead at `choice`, whose latency the host has taken.
fn limiter(format: Format, choice: usize) -> Hosted {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    set(&mut plugin, CEILING, CEILING_DB);
    set(&mut plugin, LOOKAHEAD, choice as f64);
    assert_eq!(plugin.take_restart() as usize, samples(choice));
    plugin
}

/// A 1 kHz sine at 0.1, which stays below the ceiling.
fn quiet() -> Vec<f32> {
    (0..LENGTH)
        .map(|frame| (0.1 * (TAU * 1_000.0 * frame as f64 / SAMPLE_RATE).sin()) as f32)
        .collect()
}

/// The sine with 0.8, above the ceiling, for `BURST_LENGTH` samples.
fn with_burst() -> Vec<f32> {
    let mut input = quiet();
    input[BURST..BURST + BURST_LENGTH].fill(0.8);
    input
}

/// `input` delayed by `latency` samples.
fn delayed(input: &[f32], latency: usize) -> Vec<f32> {
    (0..input.len())
        .map(|frame| frame.checked_sub(latency).map_or(0.0, |at| input[at]))
        .collect()
}

fn assert_close(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (frame, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() < 1e-5,
            "frame {frame}: {actual} is not {expected}"
        );
    }
}

pub fn the_latency_is_the_lookahead_in_samples(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let initial = Lookahead::PARAMETERS[LOOKAHEAD.index()].default as usize;
    assert_eq!(plugin.take_restart() as usize, samples(initial));
    for choice in 0..LOOKAHEAD_MS.len() {
        set(&mut plugin, LOOKAHEAD, choice as f64);
        assert_eq!(plugin.take_restart() as usize, samples(choice));
    }
    // 85 ms at 48 kHz.
    assert_eq!(samples(LONGEST), 4_080);
}

pub fn a_signal_below_the_ceiling_comes_out_delayed_and_unchanged(format: Format) {
    let mut plugin = limiter(format, LONGEST);
    let input = quiet();
    assert_close(&plugin.play(&input), &delayed(&input, samples(LONGEST)));
}

pub fn a_peak_above_the_ceiling_comes_out_no_higher_than_the_ceiling(format: Format) {
    let mut plugin = limiter(format, LONGEST);
    let output = plugin.play(&with_burst());
    // The burst comes out of the delay, brought down to the ceiling and no further.
    let arrives = BURST + samples(LONGEST);
    for (frame, sample) in output.iter().enumerate().skip(arrives).take(BURST_LENGTH) {
        assert!(
            (sample - ceiling()).abs() < 1e-4,
            "frame {frame}: {sample} is not the ceiling {}",
            ceiling()
        );
    }
    for (frame, sample) in output.iter().enumerate() {
        assert!(
            sample.abs() <= ceiling() + 1e-5,
            "frame {frame}: {sample} is above the ceiling {}",
            ceiling()
        );
    }
}

pub fn the_delta_is_what_the_limiter_takes_away(format: Format) {
    let input = with_burst();
    let limited = limiter(format, LONGEST).play(&input);
    let mut plugin = limiter(format, LONGEST);
    set(&mut plugin, DELTA, 1.0);
    let output = plugin.play(&input);
    let taken: Vec<f32> = limited
        .iter()
        .zip(delayed(&input, samples(LONGEST)))
        .map(|(kept, original)| kept - original)
        .collect();
    assert_close(&output, &taken);
    assert!(output.iter().any(|sample| sample.abs() > 0.1));
}

pub fn a_reset_clears_the_delay_and_the_gain(format: Format) {
    let mut plugin = limiter(format, 1);
    // Loud enough to bring the gain down and to fill the delay.
    plugin.play(&[0.8; 2_000]);
    plugin.chain.reset().expect(errors::PLUGIN_RESETS);
    // Silence for the lookahead, then the signal as it was, with no gain reduction left over.
    let input = quiet();
    assert_close(&plugin.play(&input), &delayed(&input, samples(1)));
}
