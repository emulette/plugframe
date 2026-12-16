//! Spike: a plugin whose AudioSuite render starts ahead of the selection. Its latency, 100 ms, is a lookahead: the
//! output is the input delayed by it, and with Pre-echo on, the input undelayed at half its level besides, so that each
//! sound is heard 100 ms early at half its level, its head. With Echo on, the output repeats 50 ms later at half its
//! level, its tail. Not to be merged: it checks in Pro Tools what `Plugin::head` would need.

use plugframe::{
    Block, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup, Tail,
};

/// The lookahead, which is the latency and, with Pre-echo on, the head, in ms.
const LOOKAHEAD_MS: f64 = 100.0;
/// How much later the echo comes, which is the tail, in ms.
const ECHO_MS: f64 = 50.0;

const PARAMETERS: [Parameter; 2] = [
    Parameter::new("pre_echo", "Pre-echo", Range::Toggle, 1.0),
    Parameter::new("echo", "Echo", Range::Toggle, 0.0),
];

/// Whether each sound is heard a lookahead early at half its level.
const PRE_ECHO: Param<bool> = Param::new(&PARAMETERS, 0);
/// Whether the output repeats `ECHO_MS` later at half its level.
const ECHO: Param<bool> = Param::new(&PARAMETERS, 1);

/// `milliseconds` as samples at `sample_rate`.
fn samples(milliseconds: f64, sample_rate: f64) -> u32 {
    (milliseconds * 0.001 * sample_rate).round() as u32
}

/// The spike's plugin.
pub struct SpikeHead;

impl Plugin for SpikeHead {
    const NAME: &'static str = "plugframe Spike Head";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;

    type Processor = SpikeProcessor;

    fn new() -> Self {
        SpikeHead
    }

    fn processor(
        &self,
        setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<SpikeProcessor, PluginError> {
        let echo = samples(ECHO_MS, setup.sample_rate).max(1) as usize;
        Ok(SpikeProcessor {
            echoes: vec![vec![0.0; echo]; setup.layout.channels()],
            position: 0,
        })
    }

    fn latency(&self, setup: &Setup, _parameters: &Parameters) -> u32 {
        samples(LOOKAHEAD_MS, setup.sample_rate)
    }

    fn tail(&self, setup: &Setup, parameters: &Parameters) -> Tail {
        if parameters.value(ECHO) {
            Tail::Samples(samples(ECHO_MS, setup.sample_rate))
        } else {
            Tail::None
        }
    }

    fn head(&self, setup: &Setup, parameters: &Parameters) -> u32 {
        if parameters.value(PRE_ECHO) {
            self.latency(setup, parameters)
        } else {
            0
        }
    }
}

/// The spike's processing: the delayed input, the undelayed input at half its level with Pre-echo on, and the echo of
/// the two.
pub struct SpikeProcessor {
    /// For each channel, the output of the last `ECHO_MS`.
    echoes: Vec<Vec<f32>>,
    position: usize,
}

impl Processor for SpikeProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        if block.starts_over() {
            self.reset();
        }
        let pre_echo = block.value(PRE_ECHO);
        let echo = block.value(ECHO);
        let slots = self.echoes.first().map_or(1, Vec::len);
        let channels = block.channels().len().min(self.echoes.len());
        for frame in 0..block.frames() {
            for channel in 0..channels {
                let input = block.channels()[channel][frame];
                let mut output = block.delayed_input(channel)[frame];
                if pre_echo {
                    output += 0.5 * input;
                }
                let repeat = &mut self.echoes[channel][self.position];
                if echo {
                    output += 0.5 * *repeat;
                }
                *repeat = output;
                block.channels()[channel][frame] = output;
            }
            self.position = (self.position + 1) % slots;
        }
    }

    fn reset(&mut self) {
        self.echoes.iter_mut().for_each(|echo| echo.fill(0.0));
        self.position = 0;
    }
}

plugframe_glue::export!(SpikeHead);
