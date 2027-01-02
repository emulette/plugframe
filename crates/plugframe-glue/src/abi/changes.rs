//! The last change the host made to each parameter that has yet to reach the audio it belongs to. The AAX SDK hands an
//! insert its parameters' changes with the audio through queues of a fixed length, which leave the newest out once they
//! are full, as they fill while the host does not render. What is kept here holds one change for each parameter however
//! many come, so the last always arrives. The host has them set already, so a state saved or compared before they
//! arrive has them too, and leaves them for the audio.

use std::sync::atomic::{AtomicU64, Ordering};

use plugframe::{Parameter, Parameters, StateKind, panics, wrapper};

use super::plugin::{PfPlugin, glued};

/// A change for the audio thread to take without waiting, in one word so that its value and its state are never of two
/// changes: from the highest bit, 32 bits of the value, 31 of the state and one that is set while there is a change.
#[derive(Default)]
struct Pending(AtomicU64);

const PRESENT: u64 = 1;

/// The low 31 bits of `state`, above the bit `PRESENT` takes.
fn tag(state: i64) -> u32 {
    (state as u32) << 1
}

impl Pending {
    fn put(&self, value: u32, state: i64) {
        let word = (u64::from(value) << 32) | u64::from(tag(state)) | PRESENT;
        self.0.store(word, Ordering::Release);
    }

    /// The change, once, where the audio has come to its state. One put as this looks stays for the next call.
    fn take(&self, state: i64) -> Option<u32> {
        let word = self.0.load(Ordering::Acquire);
        // The states count up and wrap at 31 bits: the nearer way round says which comes first.
        let behind = tag(state).wrapping_sub(word as u32 & !(PRESENT as u32)) as i32;
        if word & PRESENT == 0 || behind < 0 {
            return None;
        }
        self.0
            .compare_exchange(word, 0, Ordering::AcqRel, Ordering::Relaxed)
            .ok()
            .map(|word| (word >> 32) as u32)
    }

    /// The change, whatever its state, which stays.
    fn look(&self) -> Option<u32> {
        let word = self.0.load(Ordering::Acquire);
        (word & PRESENT != 0).then_some((word >> 32) as u32)
    }
}

/// The last change of each of an instance's parameters, by index, the host bypass's after the plugin's.
pub(super) struct PendingChanges(Box<[Pending]>);

impl PendingChanges {
    pub(super) fn new(parameters: &Parameters) -> Self {
        Self(
            (0..=parameters.bypass_index())
                .map(|_| Pending::default())
                .collect(),
        )
    }

    /// The index of each parameter with a change the audio has yet to take, and the plain value `parameters` will have
    /// once it does. One of the value it has already, at the host's own precision, is none.
    fn waiting(&self, parameters: &Parameters) -> Vec<(usize, f64)> {
        self.0
            .iter()
            .enumerate()
            .filter_map(|(index, pending)| {
                let parameter = parameters.info(index)?;
                let bits = pending.look()?;
                let now = wrapper::host_plain(parameter, parameters.plain(index));
                (bits != to_bits(parameter, now))
                    .then(|| (index, settled(parameter, from_bits(parameter, bits))))
            })
            .collect()
    }
}

/// The plain value `parameter` has once set to `value`.
fn settled(parameter: &Parameter, value: f64) -> f64 {
    let kept = parameter.plain(parameter.normalized(value));
    parameter.plain(parameter.normalized(kept))
}

/// The plain value of each parameter of `plugin` by its index, the changes yet to reach the audio taken for made. They
/// are looked at once, before the values: a change the audio takes meanwhile is in the one or the other.
fn plain(plugin: &PfPlugin) -> impl Fn(usize) -> f64 {
    let parameters = plugin.glued().parameters();
    let waiting = plugin.pending_changes.waiting(parameters);
    move |index| {
        waiting
            .iter()
            .find(|&&(changed, _)| changed == index)
            .map_or_else(|| parameters.plain(index), |&(_, value)| value)
    }
}

/// The state of `kind` of `plugin`, with the values the changes yet to reach the audio give its parameters.
pub(super) fn save(plugin: &PfPlugin, kind: StateKind) -> Vec<u8> {
    plugin.glued().save(kind, &plain(plugin))
}

/// `Glued::matches_as_preset`, with the values the changes yet to reach the audio give the parameters.
pub(super) fn matches_as_preset(plugin: &PfPlugin, state: &[u8]) -> bool {
    plugin.glued().matches_as_preset(state, &plain(plugin))
}

/// `value` in the 32 bits an AAX host's parameter has: a step's whole number, or a continuous one's `f32`.
fn to_bits(parameter: &Parameter, value: f64) -> u32 {
    if parameter.step_count() > 0 {
        (value as i32).cast_unsigned()
    } else {
        (value as f32).to_bits()
    }
}

/// The value `to_bits` gave `bits` for.
fn from_bits(parameter: &Parameter, bits: u32) -> f64 {
    if parameter.step_count() > 0 {
        f64::from(bits.cast_signed())
    } else {
        f64::from(f32::from_bits(bits))
    }
}

/// Keeps the plain `value` the host gave the parameter at `index`, the host bypass's being the plugin's parameter
/// count, for `plugframe_take_change` to give with the audio of `state` or later, in place of the change kept before.
/// States count up from one change of the audio's parameters to the next.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_keep_change(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
    state: i64,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let (parameters, changes) =
            unsafe { (glued(plugin).parameters(), &(*plugin).pending_changes) };
        let index = index as usize;
        if let (Some(parameter), Some(pending)) = (parameters.info(index), changes.0.get(index)) {
            pending.put(to_bits(parameter, value), state);
        }
    });
}

/// Writes into `value` the plain value `plugframe_keep_change` last kept for the parameter at `index`, where the audio
/// at `state` has come to its state; whether there was one, which is given once. On the audio thread; it neither waits
/// nor allocates.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `value` may be written.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_take_change(
    plugin: *const PfPlugin,
    index: u32,
    state: i64,
    value: *mut f64,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let (parameters, changes) =
            unsafe { (glued(plugin).parameters(), &(*plugin).pending_changes) };
        let index = index as usize;
        let (Some(parameter), Some(pending)) = (parameters.info(index), changes.0.get(index))
        else {
            return false;
        };
        let Some(bits) = pending.take(state) else {
            return false;
        };
        // SAFETY: the caller passes a `value` that may be written.
        unsafe { value.write(from_bits(parameter, bits)) };
        true
    })
}

#[cfg(test)]
mod tests {
    use plugframe::{Plugin, PluginError, Range, Setup, state};

    use super::*;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{
        PF_KIND_EFFECT, new, plugframe_bytes_free, plugframe_free, plugframe_matches_as_preset,
        plugframe_save,
    };

    const RANGE: u32 = 0;
    const COUNT: u32 = 1;
    const BYPASS: u32 = 2;

    struct Ranged;

    impl Plugin for Ranged {
        const NAME: &'static str = "Ranged";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[
            Parameter::new(
                "range",
                "Range",
                Range::Linear {
                    min: 0.0,
                    max: 24.0,
                },
                12.0,
            ),
            Parameter::new(
                "count",
                "Count",
                Range::Steps {
                    min: i32::MIN,
                    max: i32::MAX,
                },
                0.0,
            ),
        ];
        const STATE_VERSION: u32 = 1;
        type Processor = Passing;

        fn new() -> Self {
            Ranged
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            b"its own".to_vec()
        }
    }

    /// Runs `test` on an instance, with what keeps a change and what takes one.
    fn with_changes(test: impl FnOnce(&dyn Fn(u32, f64, i64), &dyn Fn(u32, i64) -> Option<f64>)) {
        // SAFETY: the format is a nul-terminated string.
        let plugin = unsafe { new::<Ranged>(c"test".as_ptr(), PF_KIND_EFFECT) };
        assert!(!plugin.is_null());
        test(
            // SAFETY: the instance lives until it is freed below.
            &|index, value, state| unsafe { plugframe_keep_change(plugin, index, value, state) },
            &|index, state| {
                let mut value = 0.0;
                // SAFETY: the instance lives until it is freed below, and `value` may be written.
                unsafe { plugframe_take_change(plugin, index, state, &raw mut value) }
                    .then_some(value)
            },
        );
        // SAFETY: the instance is freed once, after its last use.
        unsafe { plugframe_free(plugin) };
    }

    #[test]
    fn the_last_change_of_each_parameter_comes_however_many_gathered() {
        with_changes(|keep, take| {
            keep(RANGE, 24.0, 0);
            keep(BYPASS, 1.0, 1);
            // More than the SDK's queues hold: 128 values for a buffer, and 256 states.
            for state in 2..1_000 {
                keep(COUNT, state as f64, state);
            }
            assert_eq!(take(RANGE, 999), Some(24.0));
            assert_eq!(take(COUNT, 999), Some(999.0));
            assert_eq!(take(BYPASS, 999), Some(1.0));
            // Each once: a value the editor sets afterwards stays.
            assert_eq!(take(RANGE, 1_000), None);
        });
    }

    #[test]
    fn a_change_waits_for_the_audio_of_its_state() {
        with_changes(|keep, take| {
            // The last state before the count wraps in the bits a change has for it, and the first after.
            let last = i64::from(i32::MAX);
            for state in [7, last, last + 1] {
                keep(RANGE, 3.0, state);
                assert_eq!(take(RANGE, state - 1), None, "at {state}");
                assert_eq!(take(RANGE, state), Some(3.0), "at {state}");
            }
        });
    }

    #[test]
    fn a_step_past_what_f32_holds_comes_whole() {
        with_changes(|keep, take| {
            for step in [i32::MIN, 16_777_217, i32::MAX] {
                keep(COUNT, f64::from(step), 0);
                assert_eq!(take(COUNT, 0), Some(f64::from(step)));
            }
        });
    }

    #[test]
    fn a_state_saved_before_the_audio_runs_has_the_host_s_changes_and_leaves_them() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before, and the
        // state's bytes after their last use.
        unsafe {
            let plugin = new::<Ranged>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugin.is_null());
            let save = || {
                let bytes = plugframe_save(plugin, false);
                let state = std::slice::from_raw_parts(bytes.data, bytes.len).to_vec();
                plugframe_bytes_free(bytes);
                state
            };
            let matches =
                |state: &[u8]| plugframe_matches_as_preset(plugin, state.as_ptr(), state.len());
            let parameters = (*plugin).glued().parameters();
            // A value no `f32` holds, which the host gives back as one: it stays.
            parameters.set_plain(RANGE as usize, 0.1);
            let before = save();
            plugframe_keep_change(plugin, RANGE, f64::from(0.1_f32), 0);
            assert_eq!(save(), before);

            plugframe_keep_change(plugin, RANGE, 24.0, 1);
            plugframe_keep_change(plugin, COUNT, 7.0, 1);
            plugframe_keep_change(plugin, BYPASS, 1.0, 1);
            let after = save();
            let saved = state::decode(&after).expect("a state");
            let value = |index: u32| {
                let id = parameters.info(index as usize).expect("a parameter").id();
                let values = saved.values().iter();
                values
                    .clone()
                    .find(|(named, _)| named == id)
                    .map(|&(_, value)| value)
            };
            assert_eq!(
                [RANGE, COUNT, BYPASS].map(value),
                [Some(24.0), Some(7.0), Some(1.0)]
            );
            assert_eq!(
                (saved.plugin(), saved.plugin_version()),
                (&b"its own"[..], 1)
            );
            assert!(matches(&after) && !matches(&before));

            // Neither took them: the audio is yet to.
            assert_eq!(parameters.plain(COUNT as usize), 0.0);
            let mut value = 0.0;
            assert!(plugframe_take_change(plugin, RANGE, 1, &raw mut value));
            assert_eq!(value, 24.0);
            plugframe_free(plugin);
        }
    }
}
