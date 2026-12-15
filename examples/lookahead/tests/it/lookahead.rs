//! The latency each lookahead gives a host, and the tail a CLAP host is told of, through each format.

use std::f64::consts::TAU;

use plugframe::Plugin;
use plugframe_example_lookahead::{CEILING, LOOKAHEAD, LOOKAHEAD_MS, Lookahead, RELEASE};
use plugframe_test_host::plughost::Tail;
use plugframe_test_host::{BLOCK, Bundle, Format, Plugin as Hosted, SAMPLE_RATE, skip};

use crate::skipped;

const BUNDLE: Bundle = Bundle {
    name: "plugframe Lookahead",
    clap_id: "dev.plugframe.example.lookahead",
    au_unit: "aufx:PfLk:Pfrm",
};

/// The ceiling the tests set, in dB.
const CEILING_DB: f64 = -12.0;
/// The longest lookahead's choice: 85 ms.
const LONGEST: usize = LOOKAHEAD_MS.len() - 1;

/// The lookahead of `choice` in samples.
fn samples(choice: usize) -> usize {
    (LOOKAHEAD_MS[choice] * 0.001 * SAMPLE_RATE).round() as usize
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
    (0..BLOCK)
        .map(|frame| (0.1 * (TAU * 1_000.0 * frame as f64 / SAMPLE_RATE).sin()) as f32)
        .collect()
}

pub fn the_host_takes_the_latency_of_each_lookahead(format: Format) {
    for choice in 0..LOOKAHEAD_MS.len() {
        limiter(format, choice);
    }
}

pub fn a_clap_host_is_told_of_the_tail_the_release_it_automates_gives(format: Format) {
    if !matches!(format, Format::Clap) {
        skip(skipped::TAIL_ASKED);
    }
    let mut plugin = limiter(format, LONGEST);
    // The longest release, 1 s, which a CLAP host's plain value, between the least and the most, gives too. The host
    // learns of the new tail from the block that takes the change.
    let release = Lookahead::PARAMETERS[usize::from(RELEASE)].numeric_id();
    plugin.play_automated(&quiet(), &[(release, 0, 1.0)]);
    let release = SAMPLE_RATE as u32;
    assert_eq!(plugin.chain.tail(), Tail::Samples(release));
}
