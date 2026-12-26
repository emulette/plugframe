//! plugframe's mono probe: an effect of mono in and out alone, whose AU processes each channel of a stream of more
//! channels with a processor of its own (`Plugin::PROCESSOR_PER_CHANNEL`), to check that in hosts and in its bundle
//! tests, not to learn from. Its Hold plays the highest sample its processor has had since it started over, which shows
//! whose samples the processor had; its Gain sets the level.

use plugframe::{
    Block, Layout, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

const PARAMETERS: &[Parameter] = &[
    Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 24.0,
        },
        0.0,
    )
    .with_unit("dB"),
    Parameter::new("hold", "Hold", Range::Toggle, 0.0),
];

/// The level in dB.
pub const GAIN: Param<f64> = Param::new(PARAMETERS, 0);
/// Whether the output is the highest sample so far rather than the input.
pub const HOLD: Param<bool> = Param::new(PARAMETERS, 1);

pub struct ProbeMono;

impl Plugin for ProbeMono {
    const NAME: &'static str = "plugframe Probe Mono";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = PARAMETERS;
    const LAYOUTS: &'static [Layout] = &[Layout::Mono];
    const PROCESSOR_PER_CHANNEL: bool = true;

    type Processor = MonoProcessor;

    fn new() -> Self {
        ProbeMono
    }

    fn processor(
        &self,
        _setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<MonoProcessor, PluginError> {
        Ok(MonoProcessor { highest: 0.0 })
    }
}

impl Vst3Plugin for ProbeMono {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0005, 0x3E95_A8D1, 0x72FC_1B64];
    const SUBCATEGORIES: &'static str = "Fx|Tools";
}

impl ClapPlugin for ProbeMono {
    const ID: &'static str = "dev.plugframe.probe.mono";
    const DESCRIPTION: &'static str = "Mono in and out, a gain and a peak hold";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

/// The gain and the hold of one channel.
pub struct MonoProcessor {
    /// The highest sample since the start, and not below 0.
    highest: f32,
}

impl Processor for MonoProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let gain = 10f32.powf(block.value(GAIN) as f32 / 20.0);
        let hold = block.value(HOLD);
        for channel in block.channels() {
            for sample in channel.iter_mut() {
                self.highest = self.highest.max(*sample);
                *sample = gain * if hold { self.highest } else { *sample };
            }
        }
    }

    fn reset(&mut self) {
        self.highest = 0.0;
    }
}

plugframe_vst3::export!(ProbeMono);
plugframe_clap::export!(ProbeMono);
plugframe_glue::export!(ProbeMono);
