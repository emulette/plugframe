//! The audio thread's side as a format adapter holds it between the host's calls: put in when the host activates
//! processing, taken out when it deactivates it, and run for each block in between.

use std::ops::Range;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::{ptr, slice, thread};

use atomic_refcell::AtomicRefCell;

use crate::block::Transport;
use crate::event::{Event, Events};
use crate::layout::{MAX_AUX, MAX_CHANNELS};
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

use crate::bypass::{Bypassable, spans};
use crate::wrapper::set_by_host;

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
    /// Each auxiliary input's channels, by its index, up to the first null one; none for one the host does not give.
    pub aux_inputs: &'a [&'a [*const f32]],
    /// Each auxiliary output's channels, by its index, up to the first null one and no more than its layout's,
    /// written over; none for one the host does not take.
    pub aux_outputs: &'a [&'a [*mut f32]],
    /// Whether the main input is apart from the outputs: of another layout than theirs, or none, as an instrument's.
    pub apart: bool,
}

/// What became of a block the host gave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Processing is not active, or another thread sets it up or resets it.
    NotProcessed,
    /// The processor could not process it, or a part of it (`Block::fail`).
    Failed,
    /// Processed.
    Processed,
}

impl Outcome {
    /// What became of the block `active` processed last.
    fn of<T: Processor>(active: &Bypassable<T>) -> Self {
        if active.failed() {
            Self::Failed
        } else {
            Self::Processed
        }
    }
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

/// Fills `outputs`, up to the first null one, with `frames` of silence.
///
/// # Safety
///
/// Each pointer of `outputs` up to the first null one points to `frames` writable samples.
unsafe fn silence_pointers(outputs: &[*mut f32], frames: usize) {
    for &to in outputs.iter().take(MAX_CHANNELS) {
        if to.is_null() {
            break;
        }
        // SAFETY: the caller passes `frames` writable samples.
        unsafe { ptr::write_bytes(to, 0, frames) };
    }
}

/// Fills the auxiliary outputs of `buffers` with `frames` of silence.
///
/// # Safety
///
/// As `process_host`'s.
unsafe fn silence_aux(buffers: &HostBuffers<'_>, frames: usize) {
    for outputs in buffers.aux_outputs.iter().take(MAX_AUX) {
        // SAFETY: the caller passes `frames` writable samples in each auxiliary output.
        unsafe { silence_pointers(outputs, frames) };
    }
}

/// Fills the outputs of `buffers`, the auxiliary ones among them, with `frames` of silence.
///
/// # Safety
///
/// As `process_host`'s.
unsafe fn silence(buffers: &HostBuffers<'_>, frames: usize) {
    // SAFETY: the caller passes `frames` writable samples in each output.
    unsafe {
        silence_pointers(buffers.outputs, frames);
        silence_aux(buffers, frames);
    }
}

/// Processes a block of `frames` frames of the host's `buffers` with `active`, in spans of up to its `max_frames`: for
/// each, holds the key's, the auxiliary inputs' and, where it is apart, the input's frames from the host's buffers,
/// then starts the outputs' (`HostBuffers`) and processes them in place (`Bypassable::process_span`), the auxiliary
/// outputs' written over, so that a key or an input the host gives in an output's buffer reaches the block's end. The
/// block's changes and events are given before. A block of no frames reads and writes no buffer, which hosts may give
/// none of: its outputs are empty channels, and it has no key, input or auxiliary bus. Allocates nothing.
///
/// # Safety
///
/// For a block of frames, each pointer of `buffers` up to the first null one of its kind points to `frames` samples
/// for the call, readable, and the outputs' and the auxiliary outputs' writable. No output, auxiliary or main,
/// overlaps another, an input that is not apart overlaps no output but its own, as the same buffer, and the key's, the
/// auxiliary inputs' and an input apart's channels overlap an output only as the same buffer.
pub unsafe fn process_host<T: Processor>(
    active: &mut Bypassable<T>,
    frames: usize,
    buffers: HostBuffers<'_>,
    parameters: &Parameters,
    transport: Transport,
    mode: ProcessMode,
) {
    // A block of no frames has no key, input or auxiliary bus: its channels are empty.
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
        for (index, inputs) in buffers.aux_inputs.iter().enumerate().take(MAX_AUX) {
            // SAFETY: as the key's.
            let count = unsafe { read_channels(inputs, span.clone(), &mut held) };
            active.hold_aux_input(index, Some(&held[..count]));
        }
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
        let mut aux_channels: [[&mut [f32]; MAX_CHANNELS]; MAX_AUX] =
            std::array::from_fn(|_| std::array::from_fn(|_| <&mut [f32]>::default()));
        // The channels, then each auxiliary output's.
        let mut buses: [&mut [&mut [f32]]; MAX_AUX + 1] = Default::default();
        let (main, aux) = buses.split_at_mut(1);
        main[0] = &mut outputs[..count];
        for ((slot, channels), pointers) in aux
            .iter_mut()
            .zip(aux_channels.iter_mut())
            .zip(buffers.aux_outputs)
        {
            let mut count = 0;
            for (channel, &pointer) in channels.iter_mut().zip(pointers.iter()) {
                if pointer.is_null() {
                    break;
                }
                // SAFETY: the caller passes the auxiliary outputs' `frames` writable samples, which no other slice
                // refers to.
                *channel =
                    unsafe { slice::from_raw_parts_mut(pointer.add(span.start), span.len()) };
                count += 1;
            }
            *slot = &mut channels[..count];
        }
        let given = 1 + buffers.aux_outputs.len().min(MAX_AUX);
        active.process_span(
            frames,
            span,
            &mut buses[..given],
            parameters,
            transport,
            mode,
        );
    }
}

/// The processor while the host processes, with its bypass, which the audio thread runs and the main thread puts in and
/// takes out, or hands over for the audio thread to take between its calls.
pub struct AudioSlot<T: Processor> {
    slot: AtomicRefCell<Option<Bypassable<T>>>,
    /// The processor handed over that the audio thread has yet to take, boxed (`hand_over`); null for none.
    next: AtomicPtr<Option<Bypassable<T>>>,
    /// What the audio thread took the place of as it took a processor handed over, boxed, for the main thread to drop;
    /// null for none.
    retired: AtomicPtr<Option<Bypassable<T>>>,
}

impl<T: Processor> Default for AudioSlot<T> {
    fn default() -> Self {
        Self {
            slot: AtomicRefCell::new(None),
            next: AtomicPtr::new(ptr::null_mut()),
            retired: AtomicPtr::new(ptr::null_mut()),
        }
    }
}

impl<T: Processor> Drop for AudioSlot<T> {
    fn drop(&mut self) {
        self.drop_handed_over();
    }
}

/// Drops the boxed processor `boxed` points to, if any.
///
/// # Safety
///
/// `boxed` is null or a pointer `Box::into_raw` gave that nothing else holds.
unsafe fn drop_boxed<T: Processor>(boxed: *mut Option<Bypassable<T>>) {
    if !boxed.is_null() {
        // SAFETY: the caller passes a pointer from `Box::into_raw` that nothing else holds.
        drop(unsafe { Box::from_raw(boxed) });
    }
}

impl<T: Processor> AudioSlot<T> {
    /// Puts `active` in, or takes it out with `None`, once a process call running now has returned, and drops what was
    /// handed over. Hosts are not to process while they set processing up, but one that does has its call finished
    /// first, rather than a crash. What was taken out is dropped here, off the audio thread.
    pub fn set(&self, active: Option<Bypassable<T>>) {
        self.drop_handed_over();
        self.once_free(|slot| *slot = active);
    }

    /// Puts `active` in place of the processor there once a process call running now has returned, as `set` does, and
    /// ends in its first block the notes the other's output left playing, as a processor handed over does. What was
    /// taken out is dropped here, off the audio thread.
    pub fn replace(&self, mut active: Bypassable<T>) {
        self.drop_handed_over();
        let mut old = None;
        self.once_free(|slot| {
            if let Some(there) = slot.as_mut() {
                active.take_over(there);
            }
            old = slot.replace(active);
        });
        drop(old);
    }

    /// On the main thread, while processing is active: hands `active` over for the audio thread to put in place of the
    /// processor as its next call starts (`take_handed_over`), so that no call runs part with one and part with the
    /// other, and the audio thread neither waits nor frees. One handed over before and not yet taken is dropped, as is
    /// what the audio thread took the place of. A plugin's panic as one drops still leaves `active` handed over, made
    /// with the latency the instance noted as it made it; the one handed over before is then not dropped.
    pub fn hand_over(&self, active: Bypassable<T>) {
        // In before anything is dropped, so that a panic dropping one cannot keep it from the audio thread.
        let replaced = self
            .next
            .swap(Box::into_raw(Box::new(Some(active))), Ordering::AcqRel);
        // The audio thread takes nothing handed over while what it took the place of waits to be dropped; `retired` is
        // swapped out before it drops, and so is null even where the drop panics.
        self.drop_retired();
        // SAFETY: what `next` held came from `Box::into_raw`, and swapping it out left it to this thread alone.
        unsafe { drop_boxed(replaced) };
    }

    /// On the main thread: drops what the audio thread took the place of as it took a processor handed over.
    pub fn drop_retired(&self) {
        // SAFETY: what `retired` held came from `Box::into_raw`, and swapping it out leaves it to this thread alone.
        unsafe { drop_boxed(self.retired.swap(ptr::null_mut(), Ordering::AcqRel)) };
    }

    /// Drops the processor handed over and not taken, and what the audio thread took the place of.
    fn drop_handed_over(&self) {
        // SAFETY: as in `hand_over`.
        unsafe { drop_boxed(self.next.swap(ptr::null_mut(), Ordering::AcqRel)) };
        self.drop_retired();
    }

    /// On the audio thread, as a call starts: puts the processor handed over (`hand_over`) in place of the one there,
    /// which ends in its first block the notes the other's output left playing; whether it did. It leaves it waiting
    /// while the main thread has yet to drop what the last took the place of, or holds the processor, and drops it
    /// while processing is not active. Allocates and frees nothing.
    pub fn take_handed_over(&self) -> bool {
        if !self.retired.load(Ordering::Acquire).is_null()
            || self.next.load(Ordering::Acquire).is_null()
        {
            return false;
        }
        let Ok(mut slot) = self.slot.try_borrow_mut() else {
            return false;
        };
        // Taken while the slot is held: `set`, which drops what is handed over, puts its own in after.
        let next = self.next.swap(ptr::null_mut(), Ordering::AcqRel);
        if next.is_null() {
            return false;
        }
        // SAFETY: `next` came from `Box::into_raw`, and swapping it out of `next` left it to this thread alone.
        let taken = unsafe { &mut *next };
        let swapped = match (slot.as_mut(), taken.as_mut()) {
            (Some(old), Some(new)) => {
                new.take_over(old);
                std::mem::swap(&mut *slot, taken);
                true
            }
            _ => false,
        };
        drop(slot);
        self.retire(next);
        swapped
    }

    /// Leaves the boxed processor `boxed` for the main thread to drop. `retired` is null: none but the audio thread
    /// fills it, after finding it null.
    fn retire(&self, boxed: *mut Option<Bypassable<T>>) {
        self.retired.store(boxed, Ordering::Release);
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

    /// Runs `change` on the slot once no process call holds it: only another thread waits for one. Those of a real-time
    /// audio thread are short; an offline block may wait for as long as the plugin has it (`Processor`'s docs), and
    /// this waits as long.
    fn once_free(&self, change: impl FnOnce(&mut Option<Bypassable<T>>)) {
        loop {
            if let Ok(mut slot) = self.slot.try_borrow_mut() {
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
            set_by_host(parameters, index, normalized);
        } else if let Ok(mut slot) = self.slot.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.change_at(parameters, index, frame, normalized);
        } else {
            set_by_host(parameters, index, normalized);
        }
    }

    /// On the audio thread: sets the parameters as the changes held for the next block say, at once, as
    /// `Bypassable::apply_changes` does, for a call that ends without processing a block. Allocates nothing.
    pub fn apply_changes(&self, parameters: &Parameters) {
        if let Ok(mut slot) = self.slot.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.apply_changes(parameters);
        }
    }

    /// On the audio thread: holds the key input's channels `key` for the next `process`, as `Bypassable::hold_key`
    /// does, copied out of the host's buffers before the output is written; `None` for a block without a key. Nothing
    /// while processing is not active. Allocates nothing.
    pub fn hold_key(&self, key: Option<&[&[f32]]>) {
        if let Ok(mut slot) = self.slot.try_borrow_mut()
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
        match self.slot.try_borrow_mut() {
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
        if let Ok(mut slot) = self.slot.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.hold_input(input);
        }
    }

    /// On the audio thread: gives the next block the host's `event`, at its offset from the block's first frame, as
    /// `Bypassable::push_event` does; whether it was taken. False while processing is not active. Allocates nothing.
    pub fn push_event(&self, event: Event<'_>) -> bool {
        if let Ok(mut slot) = self.slot.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.push_event(event)
        } else {
            false
        }
    }

    /// On the render's thread: gives the processor the next frames of the clip it is about to render, as
    /// `Processor::scan_clip` takes them; whether it did, which it does not while processing is not active or another
    /// thread sets it up or resets it.
    pub fn scan_clip(&self, channels: &[&[f32]], key: Option<&[&[f32]]>) -> bool {
        match self.slot.try_borrow_mut() {
            Ok(mut slot) => slot.as_mut().is_some_and(|active| {
                active.scan_clip(channels, key);
                true
            }),
            Err(_) => false,
        }
    }

    /// On the audio thread: processes a block of `frames` frames, `channels` in place, as `Bypassable::process_frames`
    /// does, with what `hold_key`, `hold_input` and `push_event` held for it; what became of it. It is not processed
    /// while processing is not active, leaving them as they are, nor while another thread sets it up or resets it, the
    /// processor that holds the latency's delay out of reach, making them silence.
    pub fn process_frames(
        &self,
        frames: usize,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) -> Outcome {
        match self.slot.try_borrow_mut() {
            Ok(mut slot) => match slot.as_mut() {
                Some(active) => {
                    active.process_frames(frames, channels, parameters, transport, mode);
                    Outcome::of(active)
                }
                None => Outcome::NotProcessed,
            },
            Err(_) => {
                silence_channels(channels);
                Outcome::NotProcessed
            }
        }
    }

    /// On the audio thread: processes a block of `frames` frames of the host's `buffers` as `process_host` does, with
    /// the changes and events held for it; what became of it. While processing is not active, the outputs start as
    /// `HostBuffers` says, the auxiliary ones silent, and are not processed; while another thread sets it up or resets
    /// it, the processor that holds the latency's delay out of reach, they are silence. Allocates nothing.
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
    ) -> Outcome {
        match self.slot.try_borrow_mut() {
            Ok(mut slot) => match slot.as_mut() {
                Some(active) => {
                    // SAFETY: the caller passes buffers as `process_host` takes them.
                    unsafe { process_host(active, frames, buffers, parameters, transport, mode) };
                    Outcome::of(active)
                }
                None => {
                    if frames > 0 {
                        let mut outputs: [&mut [f32]; MAX_CHANNELS] =
                            std::array::from_fn(|_| <&mut [f32]>::default());
                        // SAFETY: as above.
                        unsafe {
                            start_outputs(&buffers, 0..frames, &mut outputs);
                            silence_aux(&buffers, frames);
                        }
                    }
                    Outcome::NotProcessed
                }
            },
            Err(_) => {
                if frames > 0 {
                    // SAFETY: as above.
                    unsafe { silence(&buffers, frames) };
                }
                Outcome::NotProcessed
            }
        }
    }

    /// On the audio thread, after `process_frames`: `read` of the events the block sent, at their offsets from its
    /// first frame (`Bypassable::output_events`); of none while processing is not active, or is being set up.
    pub fn output_events<R>(&self, read: impl FnOnce(Events<'_>) -> R) -> R {
        match self.slot.try_borrow() {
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
        self.slot
            .try_borrow()
            .ok()
            .and_then(|slot| slot.as_ref().map(Bypassable::gain_reduction))
            .unwrap_or(0.0)
    }

    /// On the audio thread, after `process`: each of the plugin's meters over the block (`Bypassable::meters`), into
    /// `values`, as many as both have; 0 while processing is not active, or is being set up.
    pub fn meters(&self, values: &mut [f32]) {
        values.fill(0.0);
        if let Ok(slot) = self.slot.try_borrow()
            && let Some(active) = slot.as_ref()
        {
            for (value, &meter) in values.iter_mut().zip(active.meters()) {
                *value = meter;
            }
        }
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
    use crate::event::{Message, Note};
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
                .expect("no test thread panicked while holding the lock")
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
        let held = slot.slot.borrow();
        let mut samples = [0.5; 8];
        slot.process(
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(samples, [0.0; 8]);
        let mut samples = [0.5; 8];
        let outcome = slot.process_frames(
            8,
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(outcome, Outcome::NotProcessed);
        assert_eq!(samples, [0.0; 8]);
        let input = [0.5f32; 8];
        let mut output = [0.25f32; 8];
        let buffers = HostBuffers {
            inputs: &[input.as_ptr()],
            outputs: &[output.as_mut_ptr()],
            ..HostBuffers::default()
        };
        // SAFETY: each buffer holds the block's 8 frames.
        let outcome = unsafe {
            slot.process_host(
                8,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert_eq!(outcome, Outcome::NotProcessed);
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

    /// Sends on each event it takes.
    struct Sending;

    impl Processor for Sending {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let events = block.events();
            for event in events {
                block.send(event);
            }
        }

        fn reset(&mut self) {}
    }

    /// Notes each part, as `Noting` does, and panics as it drops where `panics` says.
    struct Dropping {
        noting: Noting,
        panics: bool,
    }

    impl Processor for Dropping {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.noting.process(block);
        }

        fn reset(&mut self) {}
    }

    impl Drop for Dropping {
        fn drop(&mut self) {
            assert!(!self.panics, "a processor that panics as it drops");
        }
    }

    #[test]
    fn a_processor_handed_over_goes_in_place_though_the_one_it_follows_panics_as_it_drops() {
        let parameters = Parameters::new(&LIST);
        let dropping = |parts: &Parts, panics: bool| {
            let noting = Noting(Arc::clone(parts));
            Bypassable::new(Dropping { noting, panics }, 1, 0, 0, 8, 48_000.0, false)
        };
        let (first, second, third) = (Parts::default(), Parts::default(), Parts::default());
        let slot = AudioSlot::default();
        slot.set(Some(dropping(&first, true)));
        slot.hand_over(dropping(&second, false));
        assert!(slot.take_handed_over());
        let handing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            slot.hand_over(dropping(&third, false));
        }));
        assert!(handing.is_err(), "the first panicked as it dropped");
        assert!(slot.take_handed_over());
        let mut samples = [0.5; 8];
        slot.process(
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(
            third
                .lock()
                .expect("no test thread panicked while holding the lock")
                .len(),
            1
        );
        slot.drop_retired();
    }

    #[test]
    fn a_processor_put_in_place_of_another_first_ends_the_notes_it_left_playing() {
        let parameters = Parameters::new(&LIST);
        let sending =
            || Bypassable::new(Sending, 0, 0, 0, 8, 48_000.0, false).with_events(true, true);
        let slot = AudioSlot::default();
        slot.set(Some(sending()));
        let play = |events: &[Event<'static>]| {
            for &event in events {
                assert!(slot.push_event(event));
            }
            slot.process_frames(
                4,
                &mut [],
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            );
            slot.output_events(|sent| {
                sent.iter()
                    .filter_map(|event| match event.message {
                        Message::NoteOn(note) => Some((event.offset, true, note.key)),
                        Message::NoteOff(note) => Some((event.offset, false, note.key)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            })
        };
        let note_on = Event::new(1, Message::NoteOn(Note::new(0, 60, 1.0)));
        assert_eq!(play(&[note_on]), [(1, true, 60)]);
        slot.replace(sending());
        assert_eq!(play(&[]), [(0, false, 60)]);
    }

    #[test]
    fn a_processor_handed_over_takes_the_place_of_the_one_there_as_a_call_starts() {
        let parameters = Parameters::new(&LIST);
        let noting =
            |parts: &Parts| Bypassable::new(Noting(Arc::clone(parts)), 1, 0, 0, 8, 48_000.0, false);
        let (first, second, third) = (Parts::default(), Parts::default(), Parts::default());
        let slot = slot(noting(&first));
        let play = || {
            let mut samples = [0.5; 8];
            slot.process(
                &mut [&mut samples],
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            );
        };
        let calls = |parts: &Parts| {
            parts
                .lock()
                .expect("no test thread panicked while holding the lock")
                .len()
        };
        assert!(!slot.take_handed_over(), "none handed over");
        slot.hand_over(noting(&second));
        play();
        assert_eq!(
            (calls(&first), calls(&second)),
            (1, 0),
            "not until a call starts"
        );
        assert!(slot.take_handed_over());
        play();
        assert_eq!((calls(&first), calls(&second)), (1, 1));
        // The next waits until the main thread drops the one taken the place of.
        slot.hand_over(noting(&third));
        slot.retire(Box::into_raw(Box::new(None)));
        assert!(!slot.take_handed_over());
        slot.drop_retired();
        assert!(slot.take_handed_over());
        play();
        assert_eq!(calls(&third), 1);
        // One handed over while the main thread holds the processor waits.
        slot.drop_retired();
        slot.hand_over(noting(&second));
        let held = slot.slot.borrow();
        assert!(!slot.take_handed_over());
        drop(held);
        assert!(slot.take_handed_over());
        play();
        slot.drop_retired();
        // Setting processing up drops one handed over.
        slot.hand_over(noting(&second));
        slot.set(Some(noting(&first)));
        assert!(!slot.take_handed_over());
        play();
        assert_eq!((calls(&first), calls(&second), calls(&third)), (2, 2, 1));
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
            ..HostBuffers::default()
        };
        // SAFETY: each buffer holds the block's frames; the key and the input are outputs' same buffers.
        let outcome = unsafe {
            slot.process_host(
                frames,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert_eq!(outcome, Outcome::Processed);
        assert_eq!(
            *parts
                .lock()
                .expect("no test thread panicked while holding the lock"),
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
        let outcome = unsafe {
            slot.process_host(
                6,
                buffers,
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            )
        };
        assert_eq!(outcome, Outcome::NotProcessed, "nothing is active");
        assert_eq!((first, second), ([0.5; 6], [0.0; 6]));
    }
}
