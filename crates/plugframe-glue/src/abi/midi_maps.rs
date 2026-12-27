//! The MIDI messages an Audio Unit's host maps to the plugin's parameters.

use std::slice;

use plugframe::panics;

use super::plugin::{PfPlugin, glued};
use crate::midi_maps::{Change, PfMidiMapping};

/// `plugframe_au_change_midi_mappings` puts the mappings given in place of all there.
pub(super) const PF_MAPPINGS_REPLACE: u32 = 0;
/// It puts each in place of its parameter's.
pub(super) const PF_MAPPINGS_ADD: u32 = 1;
/// It takes away the mapping of each one's parameter.
pub(super) const PF_MAPPINGS_REMOVE: u32 = 2;
/// Replaces the table only where every entry is usable.
pub(super) const PF_MAPPINGS_SET_ALL: u32 = 3;

/// Writes the mappings to `mappings`, in the parameters' order, up to `capacity`; how many there are, which a message
/// learned meanwhile may change from a call to the next. Off the audio thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `mappings` is null or holds `capacity` writable ones, at any
/// address.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_midi_mappings(
    plugin: *const PfPlugin,
    mappings: *mut PfMidiMapping,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        let mut count = 0;
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.midi_maps().mappings(|mapping| {
            if !mappings.is_null() && count < capacity {
                // SAFETY: the caller passes `capacity` writable ones, and `count` is below it.
                unsafe { mappings.add(count as usize).write_unaligned(mapping) };
            }
            count += 1;
        });
        count
    })
}

/// Changes the mappings by the `count` at `mappings`, as `how` says (`PF_MAPPINGS_*`). For `PF_MAPPINGS_SET_ALL`,
/// whether the whole table was accepted. For the others, whether any mapping changed, ignoring unusable entries.
/// Off the audio thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `mappings` is null or holds `count` readable ones, at any address.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_change_midi_mappings(
    plugin: *const PfPlugin,
    how: u32,
    mappings: *const PfMidiMapping,
    count: usize,
) -> bool {
    panics::caught(false, || {
        let how = match how {
            PF_MAPPINGS_REPLACE => Change::Replace,
            PF_MAPPINGS_SET_ALL => Change::SetAll,
            PF_MAPPINGS_ADD => Change::Add,
            PF_MAPPINGS_REMOVE => Change::Remove,
            _ => return false,
        };
        let count = if mappings.is_null() { 0 } else { count };
        let given = (0..count).map(|index| {
            // SAFETY: the caller passes `count` readable ones, and any bits are a mapping.
            unsafe { mappings.add(index).read_unaligned() }
        });
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        glued.midi_maps().change(how, given, glued.parameters())
    })
}

/// Has the next message that can be mapped become the one of the mapping at `mapping`, whose own is not read, in place
/// of its parameter's mapping; null learns nothing. Either forgets the mapping learned before and the one that was to
/// be. Whether a mapping is to be learned: not one `plugframe_au_change_midi_mappings` leaves out. Off the audio
/// thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `mapping` is null or a readable one, at any address.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_learn_midi_mapping(
    plugin: *const PfPlugin,
    mapping: *const PfMidiMapping,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a readable one or null, and any bits are a mapping.
        let mapping = (!mapping.is_null()).then(|| unsafe { mapping.read_unaligned() });
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        glued.midi_maps().learn(mapping, glued.parameters())
    })
}

/// Writes the mapping learned to `mapping`; whether there is one since `plugframe_au_learn_midi_mapping` last asked.
/// Off the audio thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `mapping` is null or a writable one, at any address.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_learned_midi_mapping(
    plugin: *const PfPlugin,
    mapping: *mut PfMidiMapping,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let learned = unsafe { glued(plugin) }.midi_maps().learned();
        if let Some(learned) = learned
            && !mapping.is_null()
        {
            // SAFETY: the caller passes a writable one.
            unsafe { mapping.write_unaligned(learned) };
        }
        learned.is_some()
    })
}

/// On the host's main thread: whether a mapping was learned since the last call, for the host to be told.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_take_learned(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.midi_maps().take_untold()
    })
}

/// On the host's main thread: writes to `indices` those of the parameters mapped messages moved since the last call,
/// each once and only once the parameter has its value, up to `capacity`, the rest left for the next call; how many it
/// wrote.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `indices` is null or holds `capacity` writable numbers.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_au_take_moved(
    plugin: *const PfPlugin,
    indices: *mut u32,
    capacity: u32,
) -> u32 {
    panics::caught(0, || {
        if indices.is_null() {
            return 0;
        }
        // SAFETY: the caller passes `capacity` writable numbers.
        let indices = unsafe { slice::from_raw_parts_mut(indices, capacity as usize) };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.midi_maps().take_moved(indices) as u32
    })
}
