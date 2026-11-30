//! The meter's measurement and state, through the instance plugframe's format adapters hold: blocks go in on the audio
//! thread's side, and the levels the worker thread keeps and the state a host saves come out.

use std::thread;
use std::time::{Duration, Instant};

use plugframe::state;
use plugframe::wrapper::{AudioSlot, Instance, Processing};
use plugframe::{PluginError, ProcessMode, StateKind, Transport};
use plugframe_example_meter::{FALLOFF, Levels, Meter, MeterProcessor};

const SAMPLE_RATE: f64 = 48_000.0;
/// Ten milliseconds of audio.
const BLOCK: usize = 480;
/// How long a test waits for the worker to take what the processor measured.
const WAIT: Duration = Duration::from_secs(5);
/// How close two levels are taken to be the same, in dB.
const TOLERANCE: f32 = 1e-3;

/// An instance with its processor running, as a host's audio thread runs it.
struct Running {
    instance: Instance<Meter>,
    slot: AudioSlot<MeterProcessor>,
}

impl Running {
    fn new() -> Result<Self, PluginError> {
        let instance = Instance::<Meter>::new();
        instance.set_up(Processing {
            sample_rate: SAMPLE_RATE,
            max_frames: BLOCK,
            mode: ProcessMode::Realtime,
        });
        let (active, _latency) = instance.activate()?;
        let slot = AudioSlot::default();
        slot.set(Some(active));
        Ok(Self { instance, slot })
    }

    /// Processes a block of both channels at `sample`, whose peak it is.
    fn play(&self, sample: f32) {
        let mut left = [sample; BLOCK];
        let mut right = [sample; BLOCK];
        let mut channels = [&mut left[..], &mut right[..]];
        self.slot.process(
            &mut channels,
            &self.instance.parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
    }

    /// What the worker keeps.
    fn levels(&self) -> &Levels {
        self.instance.plugin.levels()
    }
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
        thread::sleep(Duration::from_millis(1));
    }
}

/// A running instance whose worker has taken a block of `sample`.
fn measured(sample: f32) -> Result<Running, PluginError> {
    let running = Running::new()?;
    running.play(sample);
    settle(|| close(running.levels().highest(), db(sample)));
    Ok(running)
}

#[test]
fn the_highest_peak_is_the_loudest_block() -> Result<(), PluginError> {
    let running = measured(0.5)?;
    running.play(0.25);
    // The quieter block takes the level below the loud one's peak, once the worker has taken it.
    settle(|| running.levels().level() < db(0.5));
    assert_close(running.levels().highest(), db(0.5));
    Ok(())
}

#[test]
fn the_level_falls_off_at_the_setting() -> Result<(), PluginError> {
    let running = Running::new()?;
    running.instance.parameters.set_plain(FALLOFF, 40.0);
    running.play(1.0);
    for _ in 0..10 {
        running.play(0.0);
    }
    // Ten silent blocks of ten milliseconds at 40 dB a second: 4 dB below the peak at 0 dBFS.
    settle(|| close(running.levels().level(), -4.0));
    assert_close(running.levels().level(), -4.0);
    assert_close(running.levels().highest(), 0.0);
    Ok(())
}

#[test]
fn clearing_the_highest_peak_starts_it_over() -> Result<(), PluginError> {
    let running = measured(0.5)?;
    running.levels().clear_highest();
    assert_eq!(running.levels().highest(), f32::NEG_INFINITY);
    running.play(0.25);
    settle(|| close(running.levels().highest(), db(0.25)));
    assert_close(running.levels().highest(), db(0.25));
    Ok(())
}

#[test]
fn a_project_state_keeps_the_highest_peak() -> Result<(), PluginError> {
    let saved = measured(0.5)?;
    let project = saved.instance.save(StateKind::Project);
    let reopened = Instance::<Meter>::new();
    assert_eq!(reopened.plugin.levels().highest(), f32::NEG_INFINITY);
    reopened.restore(&project, StateKind::Project)?;
    assert_close(reopened.plugin.levels().highest(), db(0.5));
    Ok(())
}

#[test]
fn a_preset_state_does_not() -> Result<(), PluginError> {
    let saved = measured(0.5)?;
    let preset = saved.instance.save(StateKind::Preset);
    assert!(state::decode(&preset)?.plugin.is_empty());
    // Taking a preset back leaves the peak the instance has measured as it is.
    let other = measured(0.25)?;
    other.instance.restore(&preset, StateKind::Preset)?;
    assert_close(other.levels().highest(), db(0.25));
    Ok(())
}

#[test]
fn state_matches_ignores_the_measurement_but_not_the_setting() -> Result<(), PluginError> {
    let running = measured(0.25)?;
    let saved = running.instance.save(StateKind::Project);
    let matches = || running.instance.state_matches(&saved, StateKind::Project);
    assert!(matches());
    running.play(0.5);
    settle(|| close(running.levels().highest(), db(0.5)));
    assert_close(running.levels().highest(), db(0.5));
    assert!(matches());
    running.instance.parameters.set_plain(FALLOFF, 40.0);
    assert!(!matches());
    Ok(())
}
