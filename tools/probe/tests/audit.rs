//! The probe's processing allocates nothing on the audio thread: what it notes for the editor, the gain, the lookahead,
//! the key listened to and Solo, in blocks of every length up to the most, of 9.1.6's channels with a key of as many,
//! the gain moving within the block too, the bypass switching on and off, and a reset after each.

use plugframe::testing::TestHost;
use plugframe::{Layout, ProcessMode, Speaker, Transport, audit};
use plugframe_probe::{BYPASS, GAIN, KEY, KEY_LISTEN, LOOKAHEAD, Probe, SOLO, SPEAKERS};

#[global_allocator]
static ALLOCATOR: audit::CountingAllocator = audit::CountingAllocator;

const MAX_FRAMES: usize = 512;
const CHANNELS: usize = Layout::Surround916.channels();
const ACTIVATES: &str = "the probe activates";
const SOLO_LISTS: &str = "Solo lists Lw";

#[test]
fn processing_allocates_nothing() {
    let host = TestHost::<Probe>::new()
        .with_layout(Layout::Surround916)
        .with_key(Layout::Surround916);
    let parameters = host.parameters();
    parameters.set_plain(LOOKAHEAD, 1.0);
    parameters.set_plain(KEY, KEY_LISTEN as f64);
    let wide_left = SPEAKERS
        .iter()
        .position(|&speaker| speaker == Speaker::WideLeft)
        .expect(SOLO_LISTS);
    parameters.set_plain(SOLO, wide_left as f64 + 1.0);
    let latency = host
        .activate(48_000.0, MAX_FRAMES, ProcessMode::Realtime)
        .expect(ACTIVATES);
    assert_eq!(latency, 64);
    let mut buffers = vec![vec![0.25; MAX_FRAMES * 2]; CHANNELS];
    let key = vec![vec![-0.25; MAX_FRAMES * 2]; CHANNELS];
    let mut most_reduced = 0.0f32;
    let calls = audit::allocator_calls(|| {
        for frames in [1, 7, MAX_FRAMES, MAX_FRAMES * 2] {
            for bypassed in [false, true, false] {
                parameters.set_plain(GAIN, frames as f64 / 100.0);
                parameters.set_value(BYPASS, bypassed);
                // Within the block, past its splits, and past its end.
                for frame in (1..frames * 2).step_by(frames.div_ceil(40).max(1)) {
                    host.change_at(GAIN, frame, frame as f64 / (frames * 2) as f64);
                }
                let held: [&[f32]; CHANNELS] =
                    std::array::from_fn(|channel| &key[channel][..frames]);
                let mut audio: [&mut [f32]; CHANNELS] =
                    std::array::from_fn(|_| <&mut [f32]>::default());
                for (samples, buffer) in audio.iter_mut().zip(&mut buffers) {
                    *samples = &mut buffer[..frames];
                }
                host.process_keyed(&mut audio, Some(&held), Transport::default());
                most_reduced = most_reduced.max(host.gain_reduction());
                host.reset();
            }
        }
    });
    assert_eq!(calls, 0);
    assert!(most_reduced > 0.0, "the gain went below 0 dB");
}
