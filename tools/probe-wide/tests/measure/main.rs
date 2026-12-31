//! What many parameters cost: the wide probe measured in each format through plughost, and in plugframe's own
//! `TestHost`, in this process, each time after a warm-up run and then `RUNS` times, printed as the least and the
//! median. It judges none of them, as times depend on the machine.
//!
//! It measures the probe as this build makes it, of as many bands as `PROBE_WIDE_BANDS` gave it: built with 0 bands,
//! bundles and test alike, it measures the probe without them, its baseline. Its own runner, which gives the plugins a
//! home folder of their own.

use std::io::Write;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use plugframe::testing::TestHost;
use plugframe::{Buses, Layout, Plugin, ProcessMode, Transport};
use plugframe_probe_wide::ProbeWide;

use plugframe_test_host::plughost::{Layout as HostLayout, StatePurpose};
use plugframe_test_host::{ALL_FORMATS, BLOCK, Bundle, Format, Play, Plugin as Hosted, reference};

const WIDE: Bundle = Bundle {
    name: "plugframe Probe Wide",
    clap_id: "dev.plugframe.probe.wide",
    au_unit: "aumf:PfWi:Pfrm",
};

/// How many times each time is measured, after a warm-up run.
const RUNS: usize = 9;
/// How many blocks a block's time is measured over.
const BLOCKS: usize = 200;

fn report(line: &str) {
    writeln!(std::io::stdout(), "  {line}").expect("the test's output can be written");
}

/// How long `what` takes, run once to warm up and then `RUNS` times: each run's time, the least first.
fn measured(mut what: impl FnMut()) -> Vec<Duration> {
    what();
    let mut times: Vec<Duration> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            what();
            start.elapsed()
        })
        .collect();
    times.sort();
    times
}

/// The least and the median of `times`, sorted, each divided by `per` and in `unit`s of a second.
fn spread(times: &[Duration], per: usize, unit: f64, suffix: &str) -> String {
    let scaled = |time: Duration| time.as_secs_f64() * unit / per as f64;
    format!(
        "least {:.1} {suffix}, median {:.1} {suffix} ({RUNS} runs)",
        scaled(times[0]),
        scaled(times[times.len() / 2]),
    )
}

fn milliseconds(times: &[Duration]) -> String {
    spread(times, 1, 1e3, "ms")
}

fn per_block(times: &[Duration]) -> String {
    spread(times, BLOCKS, 1e6, "µs a block")
}

/// Each parameter changed once in each block, at a frame of its own, to 1.
fn every_parameter() -> Vec<(u32, usize, f64)> {
    (0..BLOCKS)
        .flat_map(|block| {
            ProbeWide::PARAMETERS
                .iter()
                .enumerate()
                .map(move |(index, parameter)| {
                    (parameter.numeric_id(), block * BLOCK + index % BLOCK, 1.0)
                })
        })
        .collect()
}

fn wide(format: Format) -> Hosted {
    Hosted::with_buses(&WIDE, format, HostLayout::Stereo, HostLayout::Stereo)
}

fn in_format(format: Format) {
    let mut plugin = wide(format);
    let parameters = plugin
        .chain
        .parameters(0)
        .expect("plughost loads the plugin");
    let hidden = parameters
        .iter()
        .filter(|(info, _)| info.flags.hidden)
        .count();
    // The plugin's, and the bypass, which an AU has as a property of its own rather than a parameter.
    #[cfg(target_os = "macos")]
    let bypass = usize::from(!matches!(format, Format::Au));
    #[cfg(not(target_os = "macos"))]
    let bypass = 1;
    assert_eq!(
        parameters.len() - hidden,
        ProbeWide::PARAMETERS.len() + bypass,
        "the wide probe's bundles have the bands of this build: build them and run this with the same PROBE_WIDE_BANDS"
    );
    report(&format!(
        "{} parameters listed, {hidden} of them hidden",
        parameters.len()
    ));
    report(&format!(
        "found: {}",
        milliseconds(&measured(|| {
            reference(&WIDE, format);
        }))
    ));
    report(&format!(
        "found, loaded and prepared: {}",
        milliseconds(&measured(|| {
            wide(format);
        }))
    ));
    report(&format!(
        "parameters listed: {}",
        milliseconds(&measured(|| {
            plugin
                .chain
                .parameters(0)
                .expect("plughost loads the plugin");
        }))
    ));
    let state = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect("the plugin saves its state");
    report(&format!(
        "state: {} bytes as plughost writes it",
        state.to_bytes().len()
    ));
    report(&format!(
        "state saved: {}",
        milliseconds(&measured(|| {
            plugin
                .chain
                .save_state(0, StatePurpose::Project)
                .expect("the plugin saves its state");
        }))
    ));
    report(&format!(
        "state restored: {}",
        milliseconds(&measured(|| {
            plugin
                .chain
                .restore_state(0, &state, StatePurpose::Project)
                .expect("the plugin restores its state");
        }))
    ));
    let silence = vec![vec![0.0; BLOCKS * BLOCK]; 2];
    report(&format!(
        "blocks of {BLOCK}: {}",
        per_block(&measured(|| {
            plugin.play_with(Play::new(BLOCKS * BLOCK).input(&silence));
        }))
    ));
    let automation = every_parameter();
    report(&format!(
        "blocks of {BLOCK}, each parameter changed at a frame of its own in each: {}",
        per_block(&measured(|| {
            plugin.play_with(
                Play::new(BLOCKS * BLOCK)
                    .input(&silence)
                    .automation(&automation),
            );
        }))
    ));
}

/// `BLOCKS` blocks of stereo through `host`, split `splits` times each by changes at its first frames.
fn blocks(host: &TestHost<ProbeWide>, splits: usize) {
    let mut left = vec![0.0; BLOCK];
    let mut right = vec![0.0; BLOCK];
    for block in 0..BLOCKS {
        for split in 0..splits {
            host.change_at(
                split % ProbeWide::PARAMETERS.len(),
                split + 1,
                (block % 2) as f64,
            );
        }
        host.process(&mut [&mut left, &mut right], Transport::default());
    }
}

fn in_process() {
    let host = TestHost::<ProbeWide>::new().with_buses(Buses::effect(Layout::Stereo));
    host.activate(48_000.0, BLOCK, ProcessMode::Realtime)
        .expect("the plugin makes its processor");
    report(&format!(
        "TestHost, blocks of {BLOCK}: {}",
        per_block(&measured(|| blocks(&host, 0)))
    ));
    report(&format!(
        "TestHost, blocks of {BLOCK} split 32 times by changes at their first frames: {}",
        per_block(&measured(|| blocks(&host, 32)))
    ));
}

fn measure(format: Format) {
    let out = "the test's output can be written";
    writeln!(
        std::io::stdout(),
        "{format:?}, the probe of {} parameters:",
        ProbeWide::PARAMETERS.len()
    )
    .expect(out);
    in_format(format);
    if matches!(format, Format::Vst3) {
        writeln!(std::io::stdout(), "in process:").expect(out);
        in_process();
    }
}

fn main() -> ExitCode {
    // SAFETY: `main` has started no thread.
    unsafe { plugframe_test_host::run(&[("measure", measure)], ALL_FORMATS) }
}
