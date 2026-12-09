//! The audio thread's side as a format adapter holds it between the host's calls: put in when the host activates
//! processing, taken out when it deactivates it, and run for each block in between.

use std::thread;

use atomic_refcell::AtomicRefCell;

use crate::block::Transport;
use crate::event::{Event, Events};
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

use crate::bypass::Bypassable;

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

    /// On the audio thread: processes `channels` in place, with the key `hold_key` held for it, if any. Leaves them as they are while processing is not active, or
    /// is being set up.
    pub fn process(
        &self,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.process(channels, parameters, transport, mode);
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
    /// does, with what `hold_key`, `hold_input` and `push_event` held for it; whether it did. Leaves them as they are,
    /// and gives false, while processing is not active, or is being set up.
    pub fn process_frames(
        &self,
        frames: usize,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) -> bool {
        if let Ok(mut slot) = self.0.try_borrow_mut()
            && let Some(active) = slot.as_mut()
        {
            active.process_frames(frames, channels, parameters, transport, mode);
            true
        } else {
            false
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
