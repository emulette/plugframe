//! The processing allocates nothing on the audio thread: blocks of every length up to the most, of the most channels,
//! 9.1.6's, with a key of as many listened to and one speaker soloed, with the gain moving, within the block too, and
//! the bypass switching on and off, more changes than a block splits at, and a reset after each, through the processor
//! plugframe runs for every format, and the gain reduction read after each block.

use plugframe::audit;
use plugframe::wrapper::{AudioSlot, Instance, Processing};
use plugframe::{Layout, ProcessMode, Speaker, Transport};
use plugframe_probe::{GAIN, KEY, KEY_LISTEN, LOOKAHEAD, Probe, SOLO, SPEAKERS};

#[global_allocator]
static ALLOCATOR: audit::CountingAllocator = audit::CountingAllocator;

const MAX_FRAMES: usize = 512;
const CHANNELS: usize = Layout::Surround916.channels();
const ACTIVATES: &str = "the gain activates";
const SOLO_LISTS: &str = "Solo lists Lw";

#[test]
fn processing_allocates_nothing() {
    let instance = Instance::<Probe>::new();
    instance.parameters.set_plain(LOOKAHEAD, 1.0);
    instance.parameters.set_plain(KEY, KEY_LISTEN as f64);
    let wide_left = SPEAKERS
        .iter()
        .position(|&speaker| speaker == Speaker::WideLeft)
        .expect(SOLO_LISTS);
    instance.parameters.set_plain(SOLO, wide_left as f64 + 1.0);
    assert!(instance.set_layout(Layout::Surround916));
    assert!(instance.set_key(Layout::Surround916));
    instance.set_up(Processing {
        sample_rate: 48_000.0,
        max_frames: MAX_FRAMES,
        mode: ProcessMode::Realtime,
    });
    let (active, latency) = instance.activate().expect(ACTIVATES);
    assert_eq!(latency, 64);
    let slot = AudioSlot::default();
    slot.set(Some(active));
    let mut buffers = vec![vec![0.25; MAX_FRAMES * 2]; CHANNELS];
    let key = vec![vec![-0.25; MAX_FRAMES * 2]; CHANNELS];
    let bypass = instance.parameters.bypass_index();
    let mut most_reduced = 0.0f32;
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
                slot.reset();
            }
        }
    });
    assert_eq!(calls, 0);
    assert!(most_reduced > 0.0, "the gain went below 0 dB");
}
