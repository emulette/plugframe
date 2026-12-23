//! The last change the host made to each parameter that has yet to reach the audio it belongs to. The AAX SDK hands an
//! insert its parameters' changes with the audio through queues of a fixed length, which leave the newest out once they
//! are full, as they fill while the host does not render. What is kept here holds one change for each parameter however
//! many come, so the last always arrives.

use std::sync::atomic::{AtomicU64, Ordering};

use plugframe::{Parameter, Parameters, panics};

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
    use plugframe::{Plugin, PluginError, Range, Setup};

    use super::*;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free};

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
}
