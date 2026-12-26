//! Room on the stack for a block's slices and pointers. A bus has up to `MAX_CHANNELS` channels and a plugin up to
//! `MAX_AUX` buses more each way, and arrays of so many, written whole for each part of each block, would cost a stereo
//! plugin more than its own processing: here only what is pushed is written.

use std::mem::{self, MaybeUninit};
use std::ops::{Deref, DerefMut};
use std::slice;

use crate::layout::{MAX_AUX, MAX_CHANNELS};

/// Up to `N` values on the stack, of which only those pushed are written; it is the slice of them. Of a type without
/// drop glue, as slices and pointers are, which it does not build for otherwise.
pub struct OnStack<T, const N: usize> {
    /// The first `len` are initialized.
    slots: [MaybeUninit<T>; N],
    /// At most `N`.
    len: usize,
}

impl<T, const N: usize> OnStack<T, N> {
    /// Room for `N` values, none pushed.
    #[inline]
    pub const fn new() -> Self {
        const {
            assert!(
                !mem::needs_drop::<T>(),
                "OnStack drops nothing: its values are of a type without drop glue"
            );
        }
        Self {
            slots: [const { MaybeUninit::uninit() }; N],
            len: 0,
        }
    }

    /// Puts `value` after the others; whether there was room for it, without which it is left out.
    #[inline]
    pub fn push(&mut self, value: T) -> bool {
        let Some(slot) = self.slots.get_mut(self.len) else {
            return false;
        };
        slot.write(value);
        self.len += 1;
        true
    }

    /// Keeps the first `len` values, or as many as there are.
    #[inline]
    pub fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }
}

impl<T, const N: usize> Default for OnStack<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> Deref for OnStack<T, N> {
    type Target = [T];

    #[inline]
    fn deref(&self) -> &[T] {
        // SAFETY: the first `len` slots, at most `N`, are initialized, and a `MaybeUninit<T>` is laid out as a `T`.
        unsafe { slice::from_raw_parts(self.slots.as_ptr().cast(), self.len) }
    }
}

impl<T, const N: usize> DerefMut for OnStack<T, N> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        // SAFETY: as in `deref`, borrowed for as long as the slice lives, through which no slot becomes uninitialized.
        unsafe { slice::from_raw_parts_mut(self.slots.as_mut_ptr().cast(), self.len) }
    }
}

/// The most channels a plugin's auxiliary inputs have together, and its auxiliary outputs.
pub(crate) const AUX_CHANNELS: usize = MAX_AUX * MAX_CHANNELS;

/// The pointers to the channels of a block's auxiliary inputs, or of its auxiliary outputs, as `HostBuffers` takes them:
/// one bus after the other, so that a plugin without any has nothing written.
pub struct AuxPointers<T> {
    pointers: OnStack<T, AUX_CHANNELS>,
    /// How many of `pointers` each bus has.
    channels: OnStack<usize, MAX_AUX>,
}

impl<T> AuxPointers<T> {
    /// No bus.
    #[inline]
    pub const fn new() -> Self {
        Self {
            pointers: OnStack::new(),
            channels: OnStack::new(),
        }
    }

    /// Adds the next bus, of a layout of `channels` channels: the first `channels` of `pointers`, or none where it gives
    /// fewer; how many it has. A bus past the most a plugin has is left out.
    pub fn push(&mut self, channels: usize, pointers: impl IntoIterator<Item = T>) -> usize {
        let before = self.pointers.len();
        for pointer in pointers.into_iter().take(channels) {
            self.pointers.push(pointer);
        }
        let whole = self.pointers.len() - before == channels;
        let taken = if whole { channels } else { 0 };
        if self.channels.push(taken) && whole {
            return taken;
        }
        self.pointers.truncate(before);
        0
    }

    /// Each bus's pointers, by its index.
    #[inline]
    pub fn buses(&self) -> OnStack<&[T], MAX_AUX> {
        let mut buses = OnStack::new();
        let mut rest = &self.pointers[..];
        for &channels in self.channels.iter() {
            let (bus, after) = rest.split_at(channels);
            buses.push(bus);
            rest = after;
        }
        buses
    }
}

impl<T> Default for AuxPointers<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_slice_of_what_was_pushed_and_takes_no_more_than_its_room() {
        let mut held = OnStack::<u32, 3>::new();
        assert!(held.is_empty());
        assert!(held.push(1) && held.push(2) && held.push(3));
        assert!(!held.push(4), "it is full");
        assert_eq!(held[..], [1, 2, 3]);
        held.truncate(5);
        assert_eq!(held.len(), 3);
        held.truncate(1);
        assert!(held.push(5));
        assert_eq!(held[..], [1, 5]);
        assert!(!OnStack::<u32, 0>::new().push(1));
    }

    #[test]
    fn it_holds_mutable_slices_which_are_written_through_it() {
        let (mut left, mut right) = ([0.0f32; 2], [0.0f32; 2]);
        let mut channels = OnStack::<&mut [f32], 4>::new();
        channels.push(&mut left);
        channels.push(&mut right);
        channels.swap(0, 1);
        for (channel, value) in channels.iter_mut().zip([1.0, 2.0]) {
            channel.fill(value);
        }
        assert_eq!((left, right), ([2.0; 2], [1.0; 2]));
    }

    #[test]
    fn a_bus_has_its_layout_s_pointers_or_none_where_the_host_gives_fewer() {
        let mut aux = AuxPointers::new();
        assert!(aux.buses().is_empty());
        assert_eq!(aux.push(2, [1, 2, 3]), 2);
        assert_eq!(aux.push(2, [4]), 0);
        assert_eq!(aux.push(1, [5]), 1);
        assert_eq!(aux.buses()[..], [&[1, 2][..], &[], &[5]]);
        for _ in 3..MAX_AUX {
            aux.push(MAX_CHANNELS, 0..);
        }
        assert_eq!(aux.push(1, [6]), 0, "a plugin has no more buses");
        assert_eq!(aux.buses().len(), MAX_AUX);
    }
}
