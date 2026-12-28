//! The processing plugframe runs for every format allocates nothing on the audio thread: blocks of every length up to
//! the most, of the most channels, seventh-order ambisonics', with a key of as many, with a parameter moving, within the
//! block too, and the bypass switching on and off, more changes than a block splits at, and a reset after each, and the
//! gain reduction and the meters read after each block. The plugin is a gain behind a lookahead, which allocates
//! nothing itself, so that what is counted is plugframe's. Nor do the edits a plugin makes through its
//! `ParameterEdits`, from any thread, and their telling on the main thread, nor the audio thread's end of a `handover`.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use plugframe::handover::{Handed, handover};
use plugframe::wrapper::{AudioSlot, Instance, Processing};
use plugframe::{
    Automation, Block, Layout, Meter, MeterKind, NoHost, Param, Parameter, ParameterEdits,
    Parameters, Plugin, PluginError, ProcessMode, Processor, Range, Setup, Smoothed, Transport,
    audit,
};

#[global_allocator]
static ALLOCATOR: audit::CountingAllocator = audit::CountingAllocator;

const MAX_FRAMES: usize = 512;
const CHANNELS: usize = Layout::Ambisonics7.channels();
const LOOKAHEAD_SAMPLES: u32 = 64;
const ACTIVATES: &str = "the gain activates";
const KEEPS_EDITS: &str = "the plugin keeps its edits";

const PARAMETERS: [Parameter; 2] = [
    Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    ),
    Parameter::new("lookahead", "Lookahead", Range::Toggle, 0.0)
        .with_automation(Automation::ChangesLatency),
];
const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
const LOOKAHEAD: Param<bool> = Param::new(&PARAMETERS, 1);

struct Gain;

impl Plugin for Gain {
    const NAME: &'static str = "Gain";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const SIDECHAIN: bool = true;
    const LAYOUTS: &'static [Layout] = &[Layout::Stereo, Layout::Ambisonics7];
    const METERS: &'static [Meter] = &[Meter::new("Reduction", MeterKind::CompressorReduction)];
    type Processor = Delayed;

    fn new() -> Self {
        Gain
    }

    fn processor(&self, setup: &Setup, parameters: &Parameters) -> Result<Delayed, PluginError> {
        let latency = self.latency(setup, parameters) as usize;
        Ok(Delayed {
            gain: Smoothed::new(1.0, 0.01, setup.sample_rate),
            lines: vec![vec![0.0; latency + 1]; setup.layout.channels()],
            position: 0,
            reduction: 0.0,
        })
    }

    fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
        if parameters.value(LOOKAHEAD) {
            LOOKAHEAD_SAMPLES
        } else {
            0
        }
    }
}

/// The gain, ramped, through a delay line as long as the lookahead, with the key added in.
struct Delayed {
    gain: Smoothed,
    lines: Vec<Vec<f32>>,
    position: usize,
    reduction: f32,
}

impl Processor for Delayed {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        self.gain
            .set_target(10f64.powf(block.plain(GAIN) / 20.0) as f32);
        let slots = self.lines.first().map_or(1, Vec::len);
        let key = block.key().unwrap_or(&[]);
        let mut lowest = 1.0f32;
        for frame in 0..block.frames() {
            let gain = self.gain.advance();
            lowest = lowest.min(gain);
            let next = (self.position + 1) % slots;
            for (index, (line, channel)) in self
                .lines
                .iter_mut()
                .zip(block.channels().iter_mut())
                .enumerate()
            {
                let keyed = key.get(index).map_or(0.0, |key| key[frame]);
                line[self.position] = channel[frame] + keyed;
                channel[frame] = line[next] * gain;
            }
            self.position = next;
        }
        self.reduction = -20.0 * lowest.log10();
    }

    fn gain_reduction(&self) -> f32 {
        self.reduction
    }

    fn meters(&self, values: &mut [f32]) {
        values[0] = self.reduction;
    }

    fn reset(&mut self) {
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.position = 0;
    }
}

#[test]
fn processing_allocates_nothing() {
    let instance = Instance::<Gain>::new();
    instance.parameters.set_plain(LOOKAHEAD, 1.0);
    assert!(instance.set_layout(Layout::Ambisonics7));
    assert!(instance.set_key(Layout::Ambisonics7));
    instance.set_up(Processing {
        sample_rate: 48_000.0,
        max_frames: MAX_FRAMES,
        mode: ProcessMode::Realtime,
    });
    let (active, latency) = instance.activate().expect(ACTIVATES);
    assert_eq!(latency, LOOKAHEAD_SAMPLES);
    let slot = AudioSlot::default();
    slot.set(Some(active));
    let mut buffers = vec![vec![0.25; MAX_FRAMES * 2]; CHANNELS];
    let key = vec![vec![-0.25; MAX_FRAMES * 2]; CHANNELS];
    let bypass = instance.parameters.bypass_index();
    let mut most_reduced = 0.0f32;
    let (mut meters, mut most_metered) = ([0.0f32], 0.0f32);
    let calls = audit::allocator_calls(|| {
        for frames in [1, 7, MAX_FRAMES, MAX_FRAMES * 2] {
            for bypassed in [false, true, false] {
                instance.parameters.set_plain(GAIN, frames as f64 / 100.0);
                instance
                    .parameters
                    .set_plain(bypass, f64::from(u8::from(bypassed)));
                // Within the block, past its splits, and past its end.
                for frame in (1..frames * 2).step_by(frames.div_ceil(40).max(1)) {
                    slot.change_at(
                        &instance.parameters,
                        GAIN.into(),
                        frame,
                        frame as f64 / (frames * 2) as f64,
                    );
                }
                let held: [&[f32]; CHANNELS] =
                    std::array::from_fn(|channel| &key[channel][..frames]);
                slot.hold_key(Some(&held));
                let mut audio: [&mut [f32]; CHANNELS] =
                    std::array::from_fn(|_| <&mut [f32]>::default());
                for (samples, buffer) in audio.iter_mut().zip(&mut buffers) {
                    *samples = &mut buffer[..frames];
                }
                slot.process(
                    &mut audio,
                    &instance.parameters,
                    Transport::default(),
                    ProcessMode::Realtime,
                );
                most_reduced = most_reduced.max(slot.gain_reduction());
                slot.meters(&mut meters);
                most_metered = most_metered.max(meters[0]);
                slot.reset();
            }
        }
    });
    assert_eq!(calls, 0);
    assert!(most_reduced > 0.0, "the gain went below 0 dB");
    assert_eq!(most_metered, most_reduced, "the meter read the reduction");
}

/// Keeps the `ParameterEdits` it is given.
struct Remote {
    edits: OnceLock<ParameterEdits>,
}

impl Plugin for Remote {
    const NAME: &'static str = "Remote";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    type Processor = Delayed;

    fn new() -> Self {
        Remote {
            edits: OnceLock::new(),
        }
    }

    fn set_parameter_edits(&self, edits: ParameterEdits) {
        let _ = self.edits.set(edits);
    }

    fn processor(&self, setup: &Setup, parameters: &Parameters) -> Result<Delayed, PluginError> {
        Gain.processor(setup, parameters)
    }
}

/// Edits through a plugin's `ParameterEdits`, and their telling on the main thread, allocate nothing, the adapter woken
/// as each waits.
#[test]
fn parameter_edits_allocate_nothing() {
    let instance = Instance::<Remote>::new();
    let wakes = Arc::new(AtomicU32::new(0));
    let counted = Arc::clone(&wakes);
    instance.wake_on_notice(Box::new(move || {
        counted.fetch_add(1, Ordering::Relaxed);
        true
    }));
    let edits = instance.plugin.edits.get().cloned().expect(KEEPS_EDITS);
    let calls = audit::allocator_calls(|| {
        for step in 0..100 {
            edits.begin(GAIN);
            edits.set(GAIN, f64::from(step) / 100.0);
            edits.set_value(LOOKAHEAD, step % 2 == 0);
            edits.end(GAIN);
            edits.edit(GAIN, 0.5);
            instance.take_edits(&NoHost);
        }
    });
    assert_eq!(calls, 0);
    assert_eq!(wakes.load(Ordering::Relaxed), 100);
}

#[test]
fn taking_a_value_handed_over_and_dropping_it_allocates_and_frees_nothing() {
    let (giver, mut taker) = handover();
    let mut held: [Option<Handed<Vec<f32>>>; 2] = [None, None];
    let calls = |giving: u8| {
        giver.give(vec![f32::from(giving); 64]);
        audit::allocator_calls(|| {
            // Kept beside the one before, which the one before that makes room for.
            held.swap(0, 1);
            held[0] = taker.take();
            assert!(taker.take().is_none());
        })
    };
    assert_eq!([1, 2, 3, 4].map(calls), [0; 4]);
    assert_eq!(audit::allocator_calls(|| held = [None, None]), 0);
}

#[test]
fn another_thread_counting_at_the_same_time_is_not_counted() {
    // The other thread waits to be told to go, allocates while it counts, and says it is done, while this thread
    // counts too: each counts its own calls alone. Waiting allocates nothing.
    static STEP: AtomicU32 = AtomicU32::new(0);
    let other = std::thread::spawn(|| {
        audit::allocator_calls(|| {
            while STEP.load(Ordering::Acquire) == 0 {
                std::hint::spin_loop();
            }
            drop(std::hint::black_box(vec![0u8; 16]));
            STEP.store(2, Ordering::Release);
        })
    });
    let here = audit::allocator_calls(|| {
        STEP.store(1, Ordering::Release);
        while STEP.load(Ordering::Acquire) != 2 {
            std::hint::spin_loop();
        }
    });
    assert_eq!(here, 0);
    assert_eq!(other.join().expect("the other thread counts"), 2);
}
