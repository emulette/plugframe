//! plugframe's tone probe: an instrument that takes no notes and MIDI, whose AU is a generator, to check that in hosts
//! and in its bundle tests, not to learn from. It plays a sine of `FREQUENCY` at its Level on every channel, from phase
//! 0 where it starts over.

use std::f64::consts::TAU;

use plugframe::{
    Block, Buses, Layout, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range,
    Setup, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

const PARAMETERS: &[Parameter] = &[Parameter::new(
    "level",
    "Level",
    Range::Linear {
        min: -60.0,
        max: 0.0,
    },
    -20.0,
)
.with_unit("dB")];

/// The sine's peak, in dB.
pub const LEVEL: Param<f64> = Param::new(PARAMETERS, 0);
/// The sine's frequency, in Hz.
pub const FREQUENCY: f64 = 1_000.0;

pub struct ProbeTone;

impl Plugin for ProbeTone {
    const NAME: &'static str = "plugframe Probe Tone";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = PARAMETERS;
    const BUSES: &'static [Buses] = &[
        Buses::instrument(Layout::Stereo),
        Buses::instrument(Layout::Mono),
    ];

    type Processor = ToneProcessor;

    fn new() -> Self {
        ProbeTone
    }

    fn processor(
        &self,
        setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<ToneProcessor, PluginError> {
        Ok(ToneProcessor {
            step: FREQUENCY / setup.sample_rate,
            phase: 0.0,
        })
    }
}

impl Vst3Plugin for ProbeTone {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0006, 0xA3D7_1E58, 0x5B90_C64F];
    const SUBCATEGORIES: &'static str = "Fx|Generator";
}

impl ClapPlugin for ProbeTone {
    const ID: &'static str = "dev.plugframe.probe.tone";
    const DESCRIPTION: &'static str = "Plays a sine of 1 kHz, without notes";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

pub struct ToneProcessor {
    /// How far the sine goes in a sample, in turns.
    step: f64,
    /// Where the sine is, in turns.
    phase: f64,
}

impl Processor for ToneProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let level = units::db_to_gain(block.value(LEVEL));
        for frame in 0..block.frames() {
            let sample = (level * (self.phase * TAU).sin()) as f32;
            self.phase = (self.phase + self.step).fract();
            for channel in block.channels().iter_mut() {
                channel[frame] = sample;
            }
        }
    }

    fn reset(&mut self) {
        self.phase = 0.0;
    }
}

plugframe_vst3::export!(ProbeTone);
plugframe_clap::export!(ProbeTone);
plugframe_glue::export!(ProbeTone);
