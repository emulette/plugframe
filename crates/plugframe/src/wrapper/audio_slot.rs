//! The audio thread's side as a format adapter holds it between the host's calls: put in when the host activates
//! processing, taken out when it deactivates it, and run for each block in between.

use std::ops::Range;
use std::{ptr, slice, thread};

use atomic_refcell::AtomicRefCell;

use crate::block::Transport;
use crate::event::{Event, Events};
use crate::layout::MAX_CHANNELS;
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

use crate::bypass::{Bypassable, spans};

/// A host block's audio by the pointers to its channels, as VST3 hosts and the C++ glue give it.
#[derive(Clone, Copy, Default)]
pub struct HostBuffers<'a> {
    /// The main input's channels. Where the input is apart from the outputs (`apart`), the processor reads them, up to
    /// the first null one; otherwise each is copied to the output of its index, unless it is that output, and an
    /// output without one, or with a null one, starts silent.
    pub inputs: &'a [*const f32],
    /// The channels processed in place, up to the first null one and no more than a layout's.
    pub outputs: &'a [*mut f32],
    /// The key input's channels, up to the first null one; none for a block without a key.
    pub key: &'a [*const f32],
    /// Whether the main input is apart from the outputs: of another layout than theirs, or none, as an instrument's.
    pub apart: bool,
}

/// The channels of `pointers` up to the first null one, and no more than a layout's: each `range` of its samples, in
/// `slices`; how many.
///
/// # Safety
///
/// Each pointer up to the first null one points to `range.end` readable samples, which nothing writes while the
/// slices live.
unsafe fn read_channels(
    pointers: &[*const f32],
    range: Range<usize>,
    slices: &mut [&[f32]; MAX_CHANNELS],
) -> usize {
    let mut count = 0;
    for (slot, &pointer) in slices.iter_mut().zip(pointers) {
        if pointer.is_null() {
            break;
        }
        // SAFETY: the caller passes `range.end` readable samples, which nothing writes while the slice lives.
        *slot = unsafe { slice::from_raw_parts(pointer.add(range.start), range.len()) };
        count += 1;
    }
    count
}

/// Writes the `range` of each output of `buffers` as it starts, before it is processed: silence where the input is
/// apart, and otherwise the input of its index copied, unless it is the output, or silence where there is none; each
/// output's `range` in `slices`. How many outputs there are.
///
/// # Safety
///
/// As `process_host`'s, for `range.end` frames.
unsafe fn start_outputs(
    buffers: &HostBuffers<'_>,
    range: Range<usize>,
    slices: &mut [&mut [f32]; MAX_CHANNELS],
) -> usize {
    let mut count = 0;
    for (index, (slot, &to)) in slices.iter_mut().zip(buffers.outputs).enumerate() {
        if to.is_null() {
            break;
        }
        let from = if buffers.apart {
            ptr::null()
        } else {
            buffers.inputs.get(index).copied().unwrap_or(ptr::null())
        };
        if range.is_empty() {
            // A call of no frames may give buffers that are none.
            *slot = &mut [];
            count += 1;
            continue;
        }
        // SAFETY: the caller passes `range.end` writable samples, which nothing else refers to while the slice lives.
        let output = unsafe { slice::from_raw_parts_mut(to.add(range.start), range.len()) };
        if from.is_null() {
            output.fill(0.0);
        } else if from != to.cast_const() {
            // SAFETY: the input holds `range.end` readable samples, and overlaps no output other than its own, which it
            // is not.
            unsafe {
                ptr::copy_nonoverlapping(from.add(range.start), output.as_mut_ptr(), range.len())
            };
        }
        *slot = output;
        count += 1;
    }
    count
}

/// Fills the outputs of `buffers` with `frames` of silence.
///
/// # Safety
///
/// As `process_host`'s.
unsafe fn silence(buffers: &HostBuffers<'_>, frames: usize) {
    for &to in buffers.outputs.iter().take(MAX_CHANNELS) {
        if to.is_null() {
            break;
        }
        // SAFETY: the caller passes `frames` writable samples.
        unsafe { ptr::write_bytes(to, 0, frames) };
    }
}

/// Processes a block of `frames` frames of the host's `buffers` with `active`, in spans of up to its `max_frames`: for
/// each, holds the key's and, where it is apart, the input's frames from the host's buffers, then starts the outputs'
/// (`HostBuffers`) and processes them in place (`Bypassable::process_span`), so that a key or an input the host gives
/// in an output's buffer reaches the block's end. The block's changes and events are given before. A block of no
/// frames reads and writes no buffer, which hosts may give none of: its outputs are empty channels, and it has no key
/// or input. Allocates nothing.
///
/// # Safety
///
/// For a block of frames, each pointer of `buffers` up to the first null one of its kind points to `frames` samples
/// for the call, readable, and the outputs' writable. No output overlaps another, an input that is not apart overlaps
/// no output but its own, as the same buffer, and the key's and an input apart's channels overlap an output only as
/// the same buffer.
pub unsafe fn process_host<T: Processor>(
    active: &mut Bypassable<T>,
    frames: usize,
    buffers: HostBuffers<'_>,
    parameters: &Parameters,
    transport: Transport,
    mode: ProcessMode,
) {
    // A block of no frames has no key or input: its channels are empty.
    let buffers = if frames == 0 {
        HostBuffers {
            outputs: buffers.outputs,
            apart: buffers.apart,
            ..HostBuffers::default()
        }
    } else {
        buffers
    };
    for span in spans(frames, active.max_frames()) {
        let mut held: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
        // SAFETY: the caller passes the key's `frames` readable samples; the slices end before the outputs are
        // written.
        let count = unsafe { read_channels(buffers.key, span.clone(), &mut held) };
        active.hold_key(Some(&held[..count]));
        if buffers.apart {
            // SAFETY: as the key's.
            let count = unsafe { read_channels(buffers.inputs, span.clone(), &mut held) };
            active.hold_input(Some(&held[..count]));
        }
        let mut outputs: [&mut [f32]; MAX_CHANNELS] =
            std::array::from_fn(|_| <&mut [f32]>::default());
        // SAFETY: the caller passes the outputs' `frames` writable samples, which no slice of the key's or the input's
        // refers to any longer.
        let count = unsafe { start_outputs(&buffers, span.clone(), &mut outputs) };
        active.process_span(
            frames,
            span,
            &mut outputs[..count],
            parameters,
            transport,
            mode,
        );
    }
}

/// The processor while the host processes, with its bypass, which the audio thread runs and the main thread puts in and
/// takes out.
pub struct AudioSlot<T: Processor>(AtomicRefCell<Option<Bypassable<T>>>);

impl<T: Processor> Default for AudioSlot<T> {
    fn default() -> Self {
        Self(AtomicRefCell::new(None))
    }
}

impl<T: Processor> AudioSlot<T> {
    /// Puts `active` in, or takes it out with `None`, once a process call running now has returned. Hosts are not to
    /// process while they set processing up, but one that does has its call finished first, rather than a crash. What
    /// was taken out is dropped here, off the audio thread.
    pub fn set(&self, active: Option<Bypassable<T>>) {
        self.once_free(|slot| *slot = active);
    }

    /// Resets what is active, on any thread, once a process call running now on another has returned. Allocates
    /// nothing.
    pub fn reset(&self) {
        self.once_free(|slot| {
            if let Some(active) = slot.as_mut() {
                active.reset();
            }
        });
    }

    /// Runs `change` on the slot once no process call holds it: those of the audio thread are short, and only another
    /// thread waits for one.
    fn once_free(&self, change: impl FnOnce(&mut Option<Bypassable<T>>)) {
        loop {
            if let Ok(mut slot) = self.0.try_borrow_mut() {
                change(&mut slot);
                return;
            }
            thread::yield_now();
        }
    }

    /// Sets the parameter at `index` of `parameters` to `normalized` from `frame` of the next block on, as
    /// `Bypassable::change_at` does; at once at frame 0, while processing is not active, or while another thread is
    /// processing. A change at frame 0 leaves the slot alone, so that a change on another thread, as a host's main
    /// thread makes, never keeps a block from being processed. Allocates nothing.
    pub fn change_at(&self, parameters: &Parameters, index: usize, frame: usize, normalized: f64) {
        if frame == 0 {
            parameters.set_normalized(index, normalized);
        } else if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.change_at(parameters, index, frame, normalized);
        } else {
            parameters.set_normalized(index, normalized);
        }
    }

    /// On the audio thread: sets the parameters as the changes held for the next block say, at once, as
    /// `Bypassable::apply_changes` does, for a call that ends without processing a block. Allocates nothing.
    pub fn apply_changes(&self, parameters: &Parameters) {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.apply_changes(parameters);
        }
    }

    /// On the audio thread: holds the key input's channels `key` for the next `process`, as `Bypassable::hold_key`
    /// does, copied out of the host's buffers before the output is written; `None` for a block without a key. Nothing
    /// while processing is not active. Allocates nothing.
    pub fn hold_key(&self, key: Option<&[&[f32]]>) {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.hold_key(key);
        }
    }

    /// On the audio thread: processes `channels` in place, with the key `hold_key` held for it, if any. Leaves them as
    /// they are while processing is not active; while another thread sets it up or resets it, the processor that
    /// holds the latency's delay is out of reach, and they are silence.
    pub fn process(
        &self,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        match self.0.try_borrow_mut() {
            Ok(mut slot) => {
                if let Some(active) = slot.as_mut() {
                    active.process(channels, parameters, transport, mode);
                }
            }
            Err(_) => silence_channels(channels),
        }
    }

    /// On the audio thread: holds the main input's channels `input` for the next block, as `Bypassable::hold_input`
    /// does, where the input has another layout than the output, copied out of the host's buffers before the output is
    /// written; `None` for a block without an input. Nothing while processing is not active. Allocates nothing.
    pub fn hold_input(&self, input: Option<&[&[f32]]>) {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.hold_input(input);
        }
    }

    /// On the audio thread: gives the next block the host's `event`, at its offset from the block's first frame, as
    /// `Bypassable::push_event` does; whether it was taken. False while processing is not active. Allocates nothing.
    pub fn push_event(&self, event: Event<'_>) -> bool {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.push_event(event)
        } else {
            false
        }
    }

    /// On the audio thread: processes a block of `frames` frames, `channels` in place, as `Bypassable::process_frames`
    /// does, with what `hold_key`, `hold_input` and `push_event` held for it; whether it did. Gives false while
    /// processing is not active, leaving them as they are, and while another thread sets it up or resets it, the
    /// processor that holds the latency's delay out of reach, making them silence.
    pub fn process_frames(
        &self,
        frames: usize,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) -> bool {
        match self.0.try_borrow_mut() {
            Ok(mut slot) => match slot.as_mut() {
                Some(active) => {
                    active.process_frames(frames, channels, parameters, transport, mode);
                    true
                }
                None => false,
            },
            Err(_) => {
                silence_channels(channels);
                false
            }
        }
    }

    /// On the audio thread: processes a block of `frames` frames of the host's `buffers` as `process_host` does, with
    /// the changes and events held for it; whether it did. While processing is not active, the outputs start as
    /// `HostBuffers` says and are not processed; while another thread sets it up or resets it, the processor that holds
    /// the latency's delay out of reach, they are silence. Allocates nothing.
    ///
    /// # Safety
    ///
    /// As `process_host`'s.
    pub unsafe fn process_host(
        &self,
        frames: usize,
        buffers: HostBuffers<'_>,
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) -> bool {
        match self.0.try_borrow_mut() {
            Ok(mut slot) => match slot.as_mut() {
                Some(active) => {
                    // SAFETY: the caller passes buffers as `process_host` takes them.
                    unsafe { process_host(active, frames, buffers, parameters, transport, mode) };
                    true
                }
                None => {
                    if frames > 0 {
                        let mut outputs: [&mut [f32]; MAX_CHANNELS] =
                            std::array::from_fn(|_| <&mut [f32]>::default());
                        // SAFETY: as above.
                        unsafe { start_outputs(&buffers, 0..frames, &mut outputs) };
                    }
                    false
                }
            },
            Err(_) => {
                if frames > 0 {
                    // SAFETY: as above.
                    unsafe { silence(&buffers, frames) };
                }
                false
            }
        }
    }

    /// On the audio thread, after `process_frames`: `read` of the events the block sent, at their offsets from its
    /// first frame (`Bypassable::output_events`); of none while processing is not active, or is being set up.
    pub fn output_events<R>(&self, read: impl FnOnce(Events<'_>) -> R) -> R {
        match self.0.try_borrow() {
            Ok(slot) => read(
                slot.as_ref()
                    .map_or_else(Events::empty, Bypassable::output_events),
            ),
            Err(_) => read(Events::empty()),
        }
    }

    /// On the audio thread, after `process`: how far the processor lowered the gain over the block, in decibels
    /// (`Bypassable::gain_reduction`); 0 while processing is not active, or is being set up.
    pub fn gain_reduction(&self) -> f32 {
        self.0
            .try_borrow()
            .ok()
            .and_then(|slot| slot.as_ref().map(Bypassable::gain_reduction))
            .unwrap_or(0.0)
    }
}

/// Fills `channels` with silence.
fn silence_channels(channels: &mut [&mut [f32]]) {
    for channel in channels {
        channel.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::Block;
    use crate::parameter::Parameter;
    use std::sync::{Arc, Mutex};

    const LIST: [Parameter; 0] = [];

    type Parts = Arc<Mutex<Vec<(usize, Option<f32>, Option<f32>)>>>;

    /// Notes, for each part, its frames and its key's and input's first sample, and writes 9 over its output.
    struct Noting(Parts);

    impl Processor for Noting {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let key = block
                .key()
                .and_then(|key| key.first().map(|channel| channel[0]));
            let input = block.input().first().map(|channel| channel[0]);
            self.0
                .lock()
                .expect(crate::errors::TEST_LOCK)
                .push((block.frames(), key, input));
            for channel in block.channels() {
                channel.fill(9.0);
            }
        }

        fn reset(&mut self) {}
    }

    fn slot(active: Bypassable<Noting>) -> AudioSlot<Noting> {
        let slot = AudioSlot::default();
        slot.set(Some(active));
        slot
    }

    #[test]
    fn a_block_whose_slot_another_thread_holds_is_silence() {
        let parameters = Parameters::new(&LIST);
        // A latency the input would skip if it went out as it came in.
        let slot = slot(Bypassable::new(
            Noting(Parts::default()),
            1,
            0,
            4,
            8,
            48_000.0,
            false,
        ));
        let held = slot.0.borrow();
        let mut samples = [0.5; 8];
        slot.process(
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(samples, [0.0; 8]);
        let mut samples = [0.5; 8];
        let processed = slot.process_frames(
            8,
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert!(!processed);
        assert_eq!(samples, [0.0; 8]);
        let input = [0.5f32; 8];
        let mut output = [0.25f32; 8];
        let buffers = HostBuffers {
            inputs: &[input.as_ptr()],
            outputs: &[output.as_mut_ptr()],
            ..HostBuffers::default()
        };
        // SAFETY: each buffer holds the block's 8 frames.
        let processed = unsafe {
            slot.process_host(
                8,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert!(!processed);
        assert_eq!(output, [0.0; 8]);
        drop(held);
        let mut samples = [0.5; 8];
        slot.process(
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(samples, [9.0; 8], "once free, the block is processed");
    }

    #[test]
    fn a_host_block_longer_than_the_most_keeps_its_key_and_input_given_in_its_outputs() {
        let parameters = Parameters::new(&LIST);
        // Mono in, stereo out, a mono key, in parts of up to 4 frames.
        let parts = Parts::default();
        let slot = slot(
            Bypassable::new(Noting(Arc::clone(&parts)), 2, 1, 0, 4, 48_000.0, false)
                .with_input_channels(1),
        );
        let frames = 12;
        // The host gives the key in the left output's buffer, and the input in the right's.
        let mut left: Vec<f32> = (0..frames).map(|frame| frame as f32).collect();
        let mut right: Vec<f32> = (0..frames).map(|frame| -(frame as f32) - 1.0).collect();
        let (left_pointer, right_pointer) = (left.as_mut_ptr(), right.as_mut_ptr());
        let buffers = HostBuffers {
            inputs: &[right_pointer.cast_const()],
            outputs: &[left_pointer, right_pointer],
            key: &[left_pointer.cast_const()],
            apart: true,
        };
        // SAFETY: each buffer holds the block's frames; the key and the input are outputs' same buffers.
        let processed = unsafe {
            slot.process_host(
                frames,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert!(processed);
        assert_eq!(
            *parts.lock().expect(crate::errors::TEST_LOCK),
            [
                (4, Some(0.0), Some(-1.0)),
                (4, Some(4.0), Some(-5.0)),
                (4, Some(8.0), Some(-9.0)),
            ]
        );
        assert!(left.iter().chain(&right).all(|&sample| sample == 9.0));
    }

    #[test]
    fn a_host_block_in_place_copies_each_input_to_its_output_and_silences_the_rest() {
        let parameters = Parameters::new(&LIST);
        let slot = AudioSlot::<Noting>::default();
        let input = [0.5f32; 6];
        let (mut first, mut second) = ([0.25f32; 6], [0.25f32; 6]);
        let buffers = HostBuffers {
            inputs: &[input.as_ptr()],
            outputs: &[first.as_mut_ptr(), second.as_mut_ptr()],
            ..HostBuffers::default()
        };
        // SAFETY: each buffer holds the block's 6 frames.
        let processed = unsafe {
            slot.process_host(
                6,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert!(!processed, "nothing is active");
        assert_eq!((first, second), ([0.5; 6], [0.0; 6]));
    }
}
