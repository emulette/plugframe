//! What changes an instance's parameters from outside its editor and tells the host as the editor's edits do.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Weak};

use crate::editor::HostEdits;
use crate::notifier::HostNotifier;
use crate::param::{Param, Value};
use crate::parameters::Parameters;

/// Changes the instance's parameters from anywhere outside its editor, as a network thread or another instance's link
/// does, and tells the host as a knob turned in the editor would, so that its automation, its undo and Pro Tools'
/// Compare record the change. `Plugin::set_parameter_edits` gives it.
///
/// It is cheap to clone, and any thread may hold it and call it, the audio thread too: a call neither blocks nor
/// allocates. `set` stores the value into the instance's `Parameters` at once, where the processor's next block and the
/// editor read it; a value set on the audio thread during a block applies from the next. An index past the last
/// parameter does nothing.
///
/// The host is told on its main thread, soon after, as the format's adapter tells it the plugin's notices: `begin`,
/// the value the parameter has then, and `end`, as the editor tells them, for each parameter changed. Values set
/// between two such times reach the host as the last of them, never lost; a gesture that changed no value is not
/// told. A value set outside a gesture (`begin` to `end`) reaches the host as an edit of its own, between a begin and
/// an end; gestures begun and ended between two such times may reach the host as one.
///
/// The parameter takes the last value set, through the handle or the editor. While the editor holds a gesture on a
/// parameter (`EditorContext::begin` without its `end` yet), the handle's values join it: the host is told them in
/// the editor's gesture, without a begin and an end of their own.
///
/// After the instance is gone, calls do nothing; one made as the instance goes on another thread may be the one that
/// frees what the instance shared with it. A handle made with `default` reaches no instance, for tests.
#[derive(Clone, Default)]
pub struct ParameterEdits {
    shared: Weak<Shared>,
}

impl fmt::Debug for ParameterEdits {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ParameterEdits")
            .field("reaches_instance", &(self.shared.strong_count() > 0))
            .finish_non_exhaustive()
    }
}

impl ParameterEdits {
    /// The handle of the instance whose edits `shared` holds.
    pub(crate) fn of(shared: &Arc<Shared>) -> Self {
        Self {
            shared: Arc::downgrade(shared),
        }
    }

    /// Starts a change of the parameter at `index`, an index or a `Param`, as a drag does; end it with `end`.
    pub fn begin(&self, index: impl Into<usize>) {
        if let Some(shared) = self.shared.upgrade() {
            shared.begin(index.into());
        }
    }

    /// Sets the parameter at `index`, an index or a `Param`, to `normalized`, clamped from 0 to 1, a stepped one to its
    /// nearest step, as `Parameters::set_normalized` takes it; the host is told if that changed its value.
    pub fn set(&self, index: impl Into<usize>, normalized: f64) {
        if let Some(shared) = self.shared.upgrade() {
            shared.set(index.into(), normalized);
        }
    }

    /// Sets the parameter `param` to `value`, as `set` does.
    pub fn set_value<T: Value>(&self, param: Param<T>, value: T) {
        if let Some(shared) = self.shared.upgrade()
            && let Some(parameter) = shared.parameters.info(param)
        {
            shared.set(param.into(), parameter.normalized(value.to_plain()));
        }
    }

    /// Ends the change of the parameter at `index` that `begin` started. An end without a begin does nothing.
    pub fn end(&self, index: impl Into<usize>) {
        if let Some(shared) = self.shared.upgrade() {
            shared.end(index.into());
        }
    }

    /// Sets the parameter at `index` to `normalized` as one edit of its own, as a click does: `begin`, `set`, then
    /// `end`.
    pub fn edit(&self, index: impl Into<usize>, normalized: f64) {
        if let Some(shared) = self.shared.upgrade() {
            let index = index.into();
            shared.begin(index);
            shared.set(index, normalized);
            shared.end(index);
        }
    }
}

/// A value was set that the host has not been told.
const VALUE: u8 = 1;
/// A gesture began or ended that the host has not been told.
const GESTURE: u8 = 2;

/// What the host has yet to be told of one parameter, and what it was told.
#[derive(Default)]
struct Slot {
    /// `VALUE` and `GESTURE`, set from any thread and taken on the main thread.
    pending: AtomicU8,
    /// The gestures begun through the handles and not yet ended, from any thread.
    open: AtomicU32,
    /// The editor's gestures begun and not yet ended, on the main thread.
    editor: AtomicU32,
    /// Whether the host was told a begin of the handles' that it has not been told the end of, on the main thread.
    told: AtomicBool,
}

/// What an instance shares with its `ParameterEdits` and its editor's context: its parameters, its notifier, whose
/// wake the edits share, and each parameter's `Slot`. The instance alone holds it strongly. Made once, it allocates
/// no more.
pub(crate) struct Shared {
    parameters: Arc<Parameters>,
    notifier: HostNotifier,
    slots: Box<[Slot]>,
}

impl Shared {
    /// The edits of the instance of `parameters`, waking its adapter through `notifier`.
    pub(crate) fn new(parameters: Arc<Parameters>, notifier: HostNotifier) -> Self {
        let slots = (0..parameters.count()).map(|_| Slot::default()).collect();
        Self {
            parameters,
            notifier,
            slots,
        }
    }

    /// Notes `pending` in a parameter's `slot` and wakes the adapter.
    fn note(&self, slot: &Slot, pending: u8) {
        // Before the notifier's bit, which the main thread clears before it reads the slots: a slot noted is either
        // read there or left for the next time the bit wakes it.
        slot.pending.fetch_or(pending, Ordering::Release);
        self.notifier.notify_edits();
    }

    fn begin(&self, index: usize) {
        if let Some(slot) = self.slots.get(index) {
            slot.open.fetch_add(1, Ordering::Relaxed);
            self.note(slot, GESTURE);
        }
    }

    fn set(&self, index: usize, normalized: f64) {
        if let Some(slot) = self.slots.get(index)
            && self.parameters.set_normalized(index, normalized)
        {
            self.note(slot, VALUE);
        }
    }

    fn end(&self, index: usize) {
        if let Some(slot) = self.slots.get(index)
            && slot
                .open
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |open| {
                    open.checked_sub(1)
                })
                .is_ok()
        {
            self.note(slot, GESTURE);
        }
    }

    /// On the main thread: tells `host` what the handles did since the last time, parameter by parameter: a begin, for
    /// a change that opens no gesture the host knows of, the value the parameter has now, if one was set, and an end,
    /// once the handles' gestures ended, unless the editor's holds the parameter.
    pub(crate) fn tell(&self, host: &dyn HostEdits) {
        if !self.notifier.take_edits() {
            return;
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let pending = slot.pending.swap(0, Ordering::Acquire);
            if pending == 0 {
                continue;
            }
            let open = slot.open.load(Ordering::Relaxed) > 0;
            let value = pending & VALUE != 0;
            let holding = slot.editor.load(Ordering::Relaxed) > 0;
            let mut told = slot.told.load(Ordering::Relaxed);
            if !told && !holding && (value || open) {
                host.begin(index);
                told = true;
            }
            if value {
                host.perform(index, self.parameters.normalized(index));
            }
            if told && !open {
                // The editor's gesture, begun while the host knew the handles', goes on as the one the host knows.
                if !holding {
                    host.end(index);
                }
                told = false;
            }
            slot.told.store(told, Ordering::Relaxed);
        }
    }

    /// On the main thread, as the editor begins a gesture on the parameter at `index`: whether to tell the host, which
    /// does not know of a gesture of the handles' on it.
    pub(crate) fn editor_begins(&self, index: usize) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return true;
        };
        slot.editor.fetch_add(1, Ordering::Relaxed);
        !slot.told.load(Ordering::Relaxed)
    }

    /// On the main thread, as the editor ends a gesture on the parameter at `index`: whether to tell the host, which
    /// does not know of a gesture of the handles' on it.
    pub(crate) fn editor_ends(&self, index: usize) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return true;
        };
        let _ = slot
            .editor
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |editor| {
                editor.checked_sub(1)
            });
        !slot.told.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errors;
    use crate::parameter::{Parameter, Range};
    use crate::testing::{HostEdit, RecordingHost};

    const LIST: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
        Parameter::new("mode", "Mode", Range::Steps { min: 0, max: 4 }, 0.0),
    ];
    const MODE: Param<i32> = Param::new(&LIST, 1);

    fn shared() -> Arc<Shared> {
        Arc::new(Shared::new(
            Arc::new(Parameters::new(&LIST)),
            HostNotifier::default(),
        ))
    }

    fn told(shared: &Shared) -> Vec<HostEdit> {
        let host = RecordingHost::default();
        shared.tell(&host);
        host.take()
    }

    #[test]
    fn a_value_is_in_the_parameters_at_once_and_reaches_the_host_as_an_edit() {
        let shared = shared();
        let edits = ParameterEdits::of(&shared);
        edits.edit(0usize, 0.25);
        assert_eq!(shared.parameters.normalized(0usize), 0.25);
        edits.set_value(MODE, 2);
        assert_eq!(shared.parameters.value(MODE), 2);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.25),
                HostEdit::End(0),
                HostEdit::Begin(1),
                HostEdit::Perform(1, 0.5),
                HostEdit::End(1),
            ],
            "a value set outside a gesture is an edit of its own"
        );
        assert!(told(&shared).is_empty());
    }

    #[test]
    fn values_set_between_two_tellings_reach_the_host_as_the_last() {
        let shared = shared();
        let edits = ParameterEdits::of(&shared);
        edits.begin(0usize);
        edits.set(0usize, 0.1);
        edits.set(0usize, 0.2);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0), HostEdit::Perform(0, 0.2)]
        );
        edits.set(0usize, 0.3);
        edits.set(0usize, 0.4);
        assert_eq!(told(&shared), [HostEdit::Perform(0, 0.4)]);
        edits.set(0usize, 0.5);
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::Perform(0, 0.5), HostEdit::End(0)]);
        edits.end(0usize);
        assert!(told(&shared).is_empty(), "an end without a begin");
    }

    #[test]
    fn a_gesture_that_changes_nothing_is_not_told_and_one_left_open_is_ended_once() {
        let shared = shared();
        let edits = ParameterEdits::of(&shared);
        edits.begin(0usize);
        edits.end(0usize);
        edits.edit(1usize, 0.0);
        assert!(told(&shared).is_empty());
        edits.begin(0usize);
        assert_eq!(told(&shared), [HostEdit::Begin(0)]);
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
        // Two gestures between two tellings, the second still open, reach the host as one.
        edits.edit(0usize, 0.5);
        edits.begin(0usize);
        edits.set(0usize, 0.75);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0), HostEdit::Perform(0, 0.75)]
        );
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
    }

    #[test]
    fn values_join_the_editor_s_gesture_on_the_parameter() {
        let shared = shared();
        let edits = ParameterEdits::of(&shared);
        // The editor holds the parameter: the handle's begin and end are not told.
        assert!(shared.editor_begins(0));
        edits.edit(0usize, 0.5);
        assert_eq!(told(&shared), [HostEdit::Perform(0, 0.5)]);
        assert!(shared.editor_ends(0));
        // The handle holds it: the editor's begin and end are not told, and the handle's end closes the gesture.
        edits.begin(0usize);
        edits.set(0usize, 0.25);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0), HostEdit::Perform(0, 0.25)]
        );
        assert!(!shared.editor_begins(0));
        assert!(!shared.editor_ends(0));
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
        // The editor begins while the host knows the handle's gesture, which ends first: the editor's end ends it.
        edits.begin(0usize);
        edits.set(0usize, 0.5);
        let _ = told(&shared);
        assert!(!shared.editor_begins(0));
        edits.end(0usize);
        assert!(told(&shared).is_empty(), "the editor's gesture goes on");
        assert!(shared.editor_ends(0));
        // Another parameter's gestures are their own.
        assert!(shared.editor_begins(0));
        edits.edit(1usize, 0.25);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(1),
                HostEdit::Perform(1, 0.25),
                HostEdit::End(1)
            ]
        );
        assert!(shared.editor_ends(0));
    }

    #[test]
    fn a_handle_goes_to_any_thread() {
        fn shared_across_threads<T: Send + Sync + Clone>() {}
        shared_across_threads::<ParameterEdits>();
    }

    #[test]
    fn nothing_happens_once_the_instance_is_gone() {
        let shared = shared();
        let parameters = Arc::clone(&shared.parameters);
        let edits = ParameterEdits::of(&shared);
        assert!(format!("{edits:?}").contains("reaches_instance: true"));
        drop(shared);
        edits.edit(0usize, 0.5);
        edits.set_value(MODE, 3);
        assert_eq!(parameters.normalized(0usize), 0.0);
        assert_eq!(parameters.value(MODE), 0);
        assert!(format!("{edits:?}").contains("reaches_instance: false"));
        ParameterEdits::default().edit(0usize, 1.0);
    }

    #[test]
    fn an_index_past_the_last_parameter_does_nothing() {
        let shared = shared();
        let edits = ParameterEdits::of(&shared);
        edits.edit(LIST.len() + 1, 1.0);
        assert!(told(&shared).is_empty());
    }

    #[test]
    fn edits_from_other_threads_reach_the_host_paired_with_the_last_value() {
        let shared = shared();
        let threads: Vec<_> = (0..4u32)
            .map(|thread| {
                let edits = ParameterEdits::of(&shared);
                std::thread::spawn(move || {
                    for step in 0..1_000 {
                        edits.begin(0usize);
                        edits.set(0usize, f64::from(thread * 1_000 + step) / 4_000.0);
                        edits.end(0usize);
                    }
                })
            })
            .collect();
        let mut all = Vec::new();
        while !threads.iter().all(std::thread::JoinHandle::is_finished) {
            all.extend(told(&shared));
        }
        for thread in threads {
            thread.join().expect(errors::TEST_PANICS);
        }
        all.extend(told(&shared));
        let mut open = false;
        for edit in &all {
            match edit {
                HostEdit::Begin(0) => {
                    assert!(!open, "{all:?}");
                    open = true;
                }
                HostEdit::Perform(0, _) => assert!(open, "{all:?}"),
                HostEdit::End(0) => {
                    assert!(open, "{all:?}");
                    open = false;
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(!open, "every begin ended");
        assert_eq!(
            all.iter().rev().find_map(|edit| match edit {
                HostEdit::Perform(_, value) => Some(*value),
                _ => None,
            }),
            Some(shared.parameters.normalized(0usize)),
            "the host's last value is the parameter's"
        );
    }
}
