//! The meter's measurement and state: blocks go in, and the levels the worker thread keeps and the state a host saves
//! come out.

use std::thread;
use std::time::{Duration, Instant};

use plugframe::state;
use plugframe::testing::TestHost;
use plugframe::{Plugin, PluginError, ProcessMode, StateKind, Transport};
use plugframe_example_meter::{FALLOFF, Levels, Meter};

const SAMPLE_RATE: f64 = 48_000.0;
/// Ten milliseconds of audio.
const BLOCK: usize = 480;
/// How long a test waits for the worker to take what the processor measured.
const WAIT: Duration = Duration::from_secs(5);
/// How close two levels are taken to be the same, in dB.
const TOLERANCE: f32 = 1e-3;

/// An active instance.
fn running() -> Result<TestHost<Meter>, PluginError> {
    let host = TestHost::<Meter>::new();
    host.activate(SAMPLE_RATE, BLOCK, ProcessMode::Realtime)?;
    Ok(host)
}

/// Processes a block of both channels at `sample`, whose peak it is.
fn play(host: &TestHost<Meter>, sample: f32) {
    let mut left = [sample; BLOCK];
    let mut right = [sample; BLOCK];
    host.process(&mut [&mut left, &mut right], Transport::default());
}

/// What the worker keeps.
fn levels(host: &TestHost<Meter>) -> &Levels {
    host.plugin().levels()
}

/// `peak` in dBFS.
fn db(peak: f32) -> f32 {
    20.0 * peak.log10()
}

fn close(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < TOLERANCE
}

fn assert_close(actual: f32, expected: f32) {
    assert!(
        close(actual, expected),
        "{actual} dBFS is not {expected} dBFS"
    );
}

/// Waits for `condition`, which the worker makes true once it has taken the blocks played; the assertion after it
/// says what was wrong if it never was.
fn settle(condition: impl Fn() -> bool) {
    let deadline = Instant::now() + WAIT;
    while !condition() && Instant::now() < deadline {
        #[expect(
            clippy::disallowed_methods,
            reason = "a poll: the worker tells no one that it took a block"
        )]
        thread::sleep(Duration::from_millis(1));
    }
}

/// A running instance whose worker has taken a block of `sample`.
fn measured(sample: f32) -> Result<TestHost<Meter>, PluginError> {
    let host = running()?;
    play(&host, sample);
    settle(|| close(levels(&host).highest(), db(sample)));
    Ok(host)
}

#[test]
fn the_highest_peak_is_the_loudest_block() -> Result<(), PluginError> {
    let host = measured(0.5)?;
    play(&host, 0.25);
    // The quieter block takes the level below the loud one's peak, once the worker has taken it.
    settle(|| levels(&host).level() < db(0.5));
    assert_close(levels(&host).highest(), db(0.5));
    Ok(())
}

#[test]
fn the_level_falls_off_at_the_setting() -> Result<(), PluginError> {
    let host = running()?;
    host.parameters().set_plain(FALLOFF, 40.0);
    play(&host, 1.0);
    for _ in 0..10 {
        play(&host, 0.0);
    }
    // Ten silent blocks of ten milliseconds at 40 dB a second: 4 dB below the peak at 0 dBFS.
    settle(|| close(levels(&host).level(), -4.0));
    assert_close(levels(&host).level(), -4.0);
    assert_close(levels(&host).highest(), 0.0);
    Ok(())
}

#[test]
fn an_infinite_sample_is_no_level() -> Result<(), PluginError> {
    let host = running()?;
    play(&host, f32::INFINITY);
    play(&host, 0.5);
    settle(|| close(levels(&host).level(), db(0.5)));
    assert_close(levels(&host).level(), db(0.5));
    assert_close(levels(&host).highest(), db(0.5));
    Ok(())
}

#[test]
fn clearing_the_highest_peak_starts_it_over() -> Result<(), PluginError> {
    let host = measured(0.5)?;
    levels(&host).clear_highest();
    assert_eq!(levels(&host).highest(), f32::NEG_INFINITY);
    play(&host, 0.25);
    settle(|| close(levels(&host).highest(), db(0.25)));
    assert_close(levels(&host).highest(), db(0.25));
    Ok(())
}

#[test]
fn a_project_s_and_a_duplicate_s_state_keep_the_highest_peak() -> Result<(), PluginError> {
    let saved = measured(0.5)?;
    for kind in [StateKind::Project, StateKind::Duplicate] {
        let state = saved.save(kind);
        let reopened = TestHost::<Meter>::new();
        assert_eq!(levels(&reopened).highest(), f32::NEG_INFINITY);
        reopened.restore(&state, kind)?;
        assert_close(levels(&reopened).highest(), db(0.5));
    }
    Ok(())
}

#[test]
fn a_state_whose_highest_peak_is_nan_is_refused() -> Result<(), PluginError> {
    let host = measured(0.5)?;
    let nan = f32::NAN.to_le_bytes();
    assert!(host.plugin().restore(&nan, StateKind::Project).is_err());
    assert_close(levels(&host).highest(), db(0.5));
    Ok(())
}

#[test]
fn a_preset_state_does_not() -> Result<(), PluginError> {
    let saved = measured(0.5)?;
    let preset = saved.save(StateKind::Preset);
    assert!(state::decode(&preset)?.plugin().is_empty());
    // Taking a preset back leaves the peak the instance has measured as it is.
    let other = measured(0.25)?;
    other.restore(&preset, StateKind::Preset)?;
    assert_close(levels(&other).highest(), db(0.25));
    Ok(())
}
