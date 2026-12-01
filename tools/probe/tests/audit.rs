//! The processing allocates nothing on the audio thread: blocks of every length up to the most, with the gain moving,
//! within the block too, and the bypass switching on and off, more changes than a block splits at, and a reset after
//! each, through the processor plugframe runs for every format, and the gain reduction read after each block.

use plugframe::audit;
use plugframe::wrapper::{AudioSlot, Instance, Processing};
use plugframe::{ProcessMode, Transport};
use plugframe_probe::{GAIN, LOOKAHEAD, Probe};

#[global_allocator]
static ALLOCATOR: audit::CountingAllocator = audit::CountingAllocator;

const MAX_FRAMES: usize = 512;
const ACTIVATES: &str = "the gain activates";

#[test]
fn processing_allocates_nothing() {
    let instance = Instance::<Probe>::new();
    instance.parameters.set_plain(LOOKAHEAD, 1.0);
    instance.set_up(Processing {
        sample_rate: 48_000.0,
        max_frames: MAX_FRAMES,
        mode: ProcessMode::Realtime,
    });
    let (active, latency) = instance.activate().expect(ACTIVATES);
    assert_eq!(latency, 64);
    let slot = AudioSlot::default();
    slot.set(Some(active));
    let mut left = vec![0.25; MAX_FRAMES * 2];
    let mut right = vec![-0.25; MAX_FRAMES * 2];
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
                let mut channels = [&mut left[..frames], &mut right[..frames]];
                slot.process(
                    &mut channels,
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
