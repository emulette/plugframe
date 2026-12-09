//! What many parameters cost: the wide probe, of 487 parameters, measured beside the instrument probe, of 4, in each
//! format through plughost, and in plugframe's own `TestHost`, in this process. It prints each time it measured and
//! judges none, as times depend on the machine: the package's README records them.
//!
//! Its own runner, which gives the plugins a home folder of their own; the instrument probe's bundles must be built
//! too. Run it alone, in release for times a user meets: `cargo test --release -p plugframe-probe-wide --test measure`.

// plugframe checks the wide probe's parameters as `TestHost` builds it here too, past what the lint allows.
#![allow(long_running_const_eval)]

use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use plugframe::testing::TestHost;
use plugframe::{
    Block, Buses, Layout, Parameter, Parameters, Plugin, PluginError, ProcessMode, Processor,
    Range, Setup, Transport,
};
use plugframe_probe_wide::ProbeWide;

use plugframe_test_host::errors;
use plugframe_test_host::plughost::{Layout as HostLayout, StatePurpose};
use plugframe_test_host::{ALL_FORMATS, BLOCK, Bundle, Format, Play, Plugin as Hosted, reference};

const WIDE: Bundle = Bundle {
    name: "plugframe Probe Wide",
    clap_id: "dev.plugframe.probe.wide",
    au_unit: "aumf:PfWi:Pfrm",
};

const INSTRUMENT: Bundle = Bundle {
    name: "plugframe Probe Instrument",
    clap_id: "dev.plugframe.probe.instrument",
    au_unit: "aumu:PfIn:Pfrm",
};

/// How many blocks a time is measured over.
const BLOCKS: usize = 200;

fn report(line: &str) {
    writeln!(std::io::stdout(), "  {line}").expect(errors::OUTPUT_WRITES);
}

fn timed<T>(what: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let done = what();
    (done, start.elapsed())
}

fn milliseconds(duration: Duration) -> String {
    format!("{:.1} ms", duration.as_secs_f64() * 1_000.0)
}

fn per_block(duration: Duration) -> String {
    format!(
        "{:.1} µs a block",
        duration.as_secs_f64() * 1e6 / BLOCKS as f64
    )
}

/// Plays `BLOCKS` blocks of stereo silence through `plugin`, its input of `inputs` channels, with `automation`.
fn play(plugin: &mut Hosted, inputs: usize, automation: &[(u32, usize, f64)]) -> Duration {
    let input = vec![vec![0.0; BLOCKS * BLOCK]; inputs];
    timed(|| {
        plugin.play_with(
            Play::new(BLOCKS * BLOCK)
                .input(&input)
                .automation(automation),
        )
    })
    .1
}

/// Each of `parameters` changed once in each block, at a frame of its own, to `value`.
fn every_parameter(parameters: &[Parameter], value: f64) -> Vec<(u32, usize, f64)> {
    (0..BLOCKS)
        .flat_map(|block| {
            parameters
                .iter()
                .enumerate()
                .map(move |(index, parameter)| {
                    (parameter.numeric_id(), block * BLOCK + index % BLOCK, value)
                })
        })
        .collect()
}

fn in_format(format: Format) {
    let (_, scanned) = timed(|| reference(&WIDE, format));
    report(&format!("found: {}", milliseconds(scanned)));
    let (mut wide, loaded) =
        timed(|| Hosted::with_buses(&WIDE, format, HostLayout::Stereo, HostLayout::Stereo));
    report(&format!(
        "found, loaded and prepared: {}",
        milliseconds(loaded)
    ));
    let (parameters, listed) = timed(|| wide.chain.parameters(0).expect(errors::PLUGIN_LOADS));
    let hidden = parameters
        .iter()
        .filter(|(info, _)| info.flags.hidden)
        .count();
    report(&format!(
        "parameters listed: {} ({hidden} hidden) in {}",
        parameters.len(),
        milliseconds(listed)
    ));
    let (state, saved) = timed(|| {
        wide.chain
            .save_state(0, StatePurpose::Project)
            .expect(errors::STATE_SAVES)
    });
    let bytes = state.to_bytes().len();
    let (_, restored) = timed(|| {
        wide.chain
            .restore_state(0, &state, StatePurpose::Project)
            .expect(errors::STATE_RESTORES)
    });
    report(&format!(
        "state: {bytes} bytes as plughost writes it, saved in {}, restored in {}",
        milliseconds(saved),
        milliseconds(restored)
    ));
    let (mut instrument, instrument_loaded) =
        timed(|| Hosted::with_buses(&INSTRUMENT, format, HostLayout::None, HostLayout::Stereo));
    report(&format!(
        "the instrument probe (4 parameters) found, loaded and prepared: {}",
        milliseconds(instrument_loaded)
    ));
    report(&format!(
        "blocks of {BLOCK}: instrument probe (4 parameters) {}, wide probe {}",
        per_block(play(&mut instrument, 0, &[])),
        per_block(play(&mut wide, 2, &[]))
    ));
    let automation = every_parameter(ProbeWide::PARAMETERS, 1.0);
    report(&format!(
        "blocks of {BLOCK}, each parameter automated at a frame of its own in each: {}",
        per_block(play(&mut wide, 2, &automation))
    ));
}

/// One parameter, and the wide probe's processing, for what plugframe's work for each parameter costs beside it.
struct Few;

const FEW: [Parameter; 1] = [Parameter::new(
    "output",
    "Output",
    Range::Linear {
        min: -24.0,
        max: 24.0,
    },
    0.0,
)];

impl Plugin for Few {
    const NAME: &'static str = "Few";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &FEW;
    const BUSES: &'static [Buses] = &[Buses::effect(Layout::Stereo)];
    const MIDI_INPUT: bool = true;

    type Processor = Gain;

    fn new() -> Self {
        Few
    }

    fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Gain, PluginError> {
        Ok(Gain)
    }
}

struct Gain;

impl Processor for Gain {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let gain = 10f32.powf(block.plain(0usize) as f32 / 20.0);
        for channel in block.channels() {
            for sample in channel.iter_mut() {
                *sample *= gain;
            }
        }
    }

    fn reset(&mut self) {}
}

/// `BLOCKS` blocks of stereo through `host`, with `automation` of a parameter at each of its frames in each.
fn blocks<P: Plugin>(host: &TestHost<P>, automation: usize) -> Duration {
    host.activate(48_000.0, BLOCK, ProcessMode::Realtime)
        .expect("the plugin makes its processor");
    let mut left = vec![0.0; BLOCK];
    let mut right = vec![0.0; BLOCK];
    timed(|| {
        for block in 0..BLOCKS {
            for index in 0..automation {
                host.change_at(index % P::PARAMETERS.len(), index + 1, (block % 2) as f64);
            }
            host.process(&mut [&mut left, &mut right], Transport::default());
        }
    })
    .1
}

fn in_process() {
    let wide = TestHost::<ProbeWide>::new().with_buses(Buses::effect(Layout::Stereo));
    let few = TestHost::<Few>::new();
    report(&format!(
        "TestHost, blocks of {BLOCK}: 1 parameter {}, 487 parameters {}",
        per_block(blocks(&few, 0)),
        per_block(blocks(&wide, 0))
    ));
    report(&format!(
        "TestHost, blocks of {BLOCK} split 32 times by changes at their first frames: 1 parameter {}, 487 parameters {}",
        per_block(blocks(&few, 32)),
        per_block(blocks(&wide, 32))
    ));
}

fn measure(format: Format) {
    writeln!(std::io::stdout(), "{format:?}:").expect(errors::OUTPUT_WRITES);
    in_format(format);
    if matches!(format, Format::Vst3) {
        writeln!(std::io::stdout(), "in process:").expect(errors::OUTPUT_WRITES);
        in_process();
    }
}

fn main() -> ExitCode {
    plugframe_test_host::run(&[("measure", measure)], ALL_FORMATS)
}
