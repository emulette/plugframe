//! What changes an instance's parameters from outside its editor and tells the host as the editor's edits do.

use std::cell::RefCell;
use std::fmt;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::atomic::{self, AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::editor::HostEdits;
use crate::notifier::{HostNotifier, Notice};
use crate::param::{Param, Value};
use crate::parameter::Parameter;
use crate::parameters::Parameters;

/// Changes the instance's parameters from anywhere outside its editor, as a network thread or another instance's link
/// does, and tells the host as a knob turned in the editor would, so that its automation, its undo and Pro Tools'
/// Compare record the change. `Plugin::set_parameter_edits` gives it.
///
/// It is cheap to clone, and any thread may hold it and call it, the audio thread too: a call neither blocks nor
/// allocates. `set` stores the value into the instance's `Parameters` at once, where the processor's next block and the
/// editor read it; a value set on the audio thread during a block applies from the next. An index past the last
/// parameter does nothing, nor does a read-only parameter's (`Parameter::read_only`). A hidden parameter's change
/// (`Parameter::hidden`) reaches the host as a changed state alone, as `Notice::State` tells it, once its gesture ends.
///
/// The host is told on its main thread, soon after, as the format's adapter tells it the plugin's notices, with or
/// without the editor open:
///
/// - VST3: as the instance's timer fires, through the component handler's `beginEdit`, `performEdit` and `endEdit`;
///   edits made before the host gives its handler wait for it.
/// - CLAP: as the host calls the plugin back, which an edit asks for, as gesture and value events the plugin sends at
///   its next process or flush call, a flush asked for.
/// - AU: as the unit's timer fires, set on the unit as a host's change, its listeners hearing of it and of each
///   gesture's begin and end.
/// - AAX: as the instance's timer fires, as a touch, a value and a release of the parameter.
///
/// For each parameter whose value was set or whose gesture began or ended since the last time, the host is told a
/// begin, unless it knows of a gesture on the parameter already, the value the handles last set, if they set one, and an
/// end, once the gesture ended. Values set between two such times reach the host as the last of them, never lost; the
/// parameter takes that value again as the host is told it, over a value the host set meanwhile, as a host's echo of a
/// value it was told before. A value the host sets itself is never told as the handles'. A value set outside a gesture (`begin` to `end`) reaches the host as an edit of its own, between a
/// begin and an end. A gesture begun and ended between two such times, no value set in it, is not told; one still open
/// at such a time is told its begin then, whether or not a value was set, and its end once it ends. Gestures begun and
/// ended between two such times may reach the host as one.
///
/// Gestures do not nest, and every clone of the handle shares them: `begin` on a parameter whose gesture is open, from
/// any clone, goes on with it, and `end` from any clone ends it, as one that a peer which went away left open.
///
/// The parameter takes the last value set, through the handle or the editor. A value the host is told while the editor
/// holds a gesture on the parameter (`EditorContext::begin` without its `end` yet) is told in that gesture, without a
/// begin and an end of its own; one set while the editor held its gesture but told after the editor's end is an edit of
/// its own. An editor's gesture begun while the host knows of the handle's goes on in it: the host is told no begin and
/// no end of its own, but an end once both ended.
///
/// Set no values in `Plugin::set_parameter_edits` or `Plugin::initial_values`: a host would record them as the user's
/// edits as it makes the instance. `initial_values` sets the parameters themselves.
///
/// A gesture the host was told the begin of and not yet the end is told no end if the instance is destroyed first, nor
/// if a VST3 host terminates the instance or gives it another component handler meanwhile.
///
/// After the instance is gone, calls do nothing. The instance frees what it shares with the handles as it is dropped,
/// waiting out a call that holds it; a call that holds it more than a second after that frees it on its own thread as it
/// returns. Dropping the last handle after the instance is gone frees a small allocation on that thread. A handle made
/// with `default` reaches no instance, for tests.
#[derive(Clone, Default)]
pub struct ParameterEdits {
    shared: Weak<Shared>,
    /// The instance's notifier, woken once a call let go of what it shares with the instance, so that a host that
    /// holds up the wake as it destroys the instance never holds up the instance's drop too.
    notifier: HostNotifier,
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
    /// The handle of the instance whose edits `owner` holds.
    pub(crate) fn of(owner: &Owner) -> Self {
        Self {
            shared: owner.downgrade(),
            notifier: owner.notifier.clone(),
        }
    }

    /// Runs `edit` on what the instance shares, while it lives, then, that let go of, wakes the adapter if `edit` noted
    /// something for the host.
    fn with(&self, edit: impl FnOnce(&Shared) -> Noted) {
        match self.shared.upgrade().map(|shared| edit(&shared)) {
            Some(Noted::Edit) => self.notifier.notify_edits(),
            Some(Noted::State) => self.notifier.notify(Notice::State),
            Some(Noted::Nothing) | None => {}
        }
    }

    /// Starts a change of the parameter at `index`, an index or a `Param`, as a drag does, or goes on with the one open;
    /// end it with `end`.
    pub fn begin(&self, index: impl Into<usize>) {
        self.with(|shared| shared.begin(index.into()));
    }

    /// Sets the parameter at `index`, an index or a `Param`, to `normalized`, clamped from 0 to 1, a stepped one to its
    /// nearest step, as `Parameters::set_normalized` takes it; the host is told if that changed its value, or if a value
    /// set before has yet to be told, as this one is the last.
    pub fn set(&self, index: impl Into<usize>, normalized: f64) {
        self.with(|shared| shared.set(index.into(), normalized));
    }

    /// Sets the parameter `param` to `value`, as `set` does.
    pub fn set_value<T: Value>(&self, param: Param<T>, value: T) {
        self.with(|shared| {
            shared
                .parameters
                .info(param)
                .map_or(Noted::Nothing, |parameter| {
                    shared.set(param.into(), parameter.normalized(value.to_plain()))
                })
        });
    }

    /// Ends the change of the parameter at `index` that a `begin` of any clone started. An end without a begin does
    /// nothing.
    pub fn end(&self, index: impl Into<usize>) {
        self.with(|shared| shared.end(index.into()));
    }

    /// Sets the parameter at `index` to `normalized` as one edit of its own, as a click does: `begin`, `set`, then
    /// `end`.
    pub fn edit(&self, index: impl Into<usize>, normalized: f64) {
        self.with(|shared| {
            let index = index.into();
            let began = shared.begin(index);
            let set = shared.set(index, normalized);
            shared.end(index).or(set).or(began)
        });
    }
}

/// What a call noted for the host, which its adapter is then woken for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Noted {
    Nothing,
    /// An edit of a parameter hosts set.
    Edit,
    /// A hidden parameter's change, which is one of the state.
    State,
}

impl Noted {
    /// It, or `other` where it is nothing.
    fn or(self, other: Self) -> Self {
        if self == Self::Nothing { other } else { self }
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
    /// Whether the handles' gesture is open, from any thread.
    open: AtomicBool,
    /// The value the handles last set, as `f64` bits, as the parameters took it, from any thread.
    last: AtomicU64,
    /// How many times the handles set a value, wrapping, from any thread: counted after each value is stored, so that
    /// `last`, read after the count, is never older than the set counted.
    sets: AtomicU32,
    /// The editors' gestures begun and not yet ended, on the main thread.
    editor: AtomicU32,
    /// Whether a hidden parameter's value changed since the host was last told of the state, from any thread.
    changed: AtomicBool,
    /// Whether the host was told a begin of the handles' that it has not been told the end of, on the main thread.
    told: AtomicBool,
    /// `sets` as the host was last told the value, stored on the main thread once the parameter took that value, and
    /// read from any thread.
    told_sets: AtomicU32,
}

/// What an instance shares with its `ParameterEdits` and its editors' contexts: its parameters, its notifier, whose
/// wake the edits share, and each parameter's `Slot`. Made once, it allocates no more.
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

    /// Notes `pending` in a parameter's `slot`, for the adapter, which the caller then wakes.
    fn note(slot: &Slot, pending: u8) {
        // Before the notifier's bit, which the main thread clears before it reads the slots: a slot noted is either
        // read there or left for the next time the bit wakes it.
        slot.pending.fetch_or(pending, Ordering::Release);
    }

    /// Whether the parameter at `index` is hidden.
    fn hidden(&self, index: usize) -> bool {
        self.parameters
            .info(index)
            .is_some_and(Parameter::is_hidden)
    }

    /// What it noted for the host, as `set` and `end` say too.
    fn begin(&self, index: usize) -> Noted {
        let (Some(slot), Some(parameter)) = (self.slots.get(index), self.parameters.info(index))
        else {
            return Noted::Nothing;
        };
        // Neither the plugin's edits nor the host set it.
        if parameter.is_read_only() {
            return Noted::Nothing;
        }
        slot.open.store(true, Ordering::Relaxed);
        if parameter.is_hidden() {
            return Noted::Nothing;
        }
        Self::note(slot, GESTURE);
        Noted::Edit
    }

    fn set(&self, index: usize, normalized: f64) -> Noted {
        if self.hidden(index) {
            return if self.parameters.set_normalized(index, normalized) {
                self.hidden_changed(index)
            } else {
                Noted::Nothing
            };
        }
        let changed = self.parameters.set_normalized(index, normalized);
        self.settle(index, normalized, changed)
    }

    /// What `set` does once the parameter at `index` took `normalized`, `changed` saying whether its value changed:
    /// notes the value for the host, unless the parameter had it already and no value set before waits to be told.
    fn settle(&self, index: usize, normalized: f64, changed: bool) -> Noted {
        let (Some(slot), Some(parameter)) = (self.slots.get(index), self.parameters.info(index))
        else {
            return Noted::Nothing;
        };
        if !changed {
            // A value the parameter has already is still the last set while one set before waits to be told: the
            // host is told this one, and the parameter takes it again, rather than the earlier one. The
            // read-modify-write reads the latest count, so a set that returned before this call is seen as waiting.
            // `fresh` publishes `told_sets` with release after the parameter took the earlier value; a count read
            // equal to it with acquire orders that store before the parameter's swap below, which then finds the
            // earlier value and reports a change, or finds this one and leaves nothing to tell.
            let sets = slot.sets.fetch_add(0, Ordering::Acquire);
            if sets == slot.told_sets.load(Ordering::Acquire)
                && !self.parameters.set_normalized(index, normalized)
            {
                return Noted::Nothing;
            }
        }
        let stored = parameter.normalized(parameter.plain(normalized));
        slot.last.store(stored.to_bits(), Ordering::Relaxed);
        // After the value: the main thread that reads this count reads the value with it.
        slot.sets.fetch_add(1, Ordering::Release);
        Self::note(slot, VALUE);
        Noted::Edit
    }

    fn end(&self, index: usize) -> Noted {
        let Some(slot) = self.slots.get(index) else {
            return Noted::Nothing;
        };
        if !slot.open.swap(false, Ordering::Relaxed) {
            return Noted::Nothing;
        }
        if self.hidden(index) {
            return Self::hidden_ended(slot);
        }
        Self::note(slot, GESTURE);
        Noted::Edit
    }

    /// The hidden parameter at `index` took another value: a change of the state, once no gesture holds the parameter.
    fn hidden_changed(&self, index: usize) -> Noted {
        let Some(slot) = self.slots.get(index) else {
            return Noted::Nothing;
        };
        slot.changed.store(true, Ordering::Relaxed);
        // With the fence in `hidden_ended`: either the gesture is seen ended here, or its end sees the change.
        atomic::fence(Ordering::SeqCst);
        if slot.open.load(Ordering::Relaxed) || slot.editor.load(Ordering::Relaxed) > 0 {
            return Noted::Nothing;
        }
        Self::hidden_ended(slot)
    }

    /// A gesture on a hidden parameter ended: the state changed if the parameter's value did.
    fn hidden_ended(slot: &Slot) -> Noted {
        atomic::fence(Ordering::SeqCst);
        if slot.changed.swap(false, Ordering::Relaxed) {
            Noted::State
        } else {
            Noted::Nothing
        }
    }

    /// Tells the host's adapter of what the instance's editor `noted` of a hidden parameter, on the main thread.
    fn tell_state(&self, noted: Noted) {
        if noted == Noted::State {
            self.notifier.notify(Notice::State);
        }
    }

    /// On the main thread: the value the handles last set, if they set one since the host was last told, which it is
    /// then noted as. The parameter takes it again: a host's echo of a value it was told before, as a VST3 host's
    /// automation or Pro Tools' update gives back, may have overwritten it since, and the handles' value is the newer.
    /// The count alone says whether a value is new: a host's own value is never told as the handles'.
    fn fresh(&self, index: usize, slot: &Slot) -> Option<f64> {
        let sets = slot.sets.load(Ordering::Acquire);
        if sets == slot.told_sets.load(Ordering::Relaxed) {
            return None;
        }
        let last = f64::from_bits(slot.last.load(Ordering::Relaxed));
        self.parameters.set_normalized(index, last);
        // After the parameter took the value: a set that reads this count sees the value in the parameter.
        slot.told_sets.store(sets, Ordering::Release);
        Some(last)
    }

    /// On the main thread, as the editor, a state or a preset sets the parameter at `index`: a value the handles set
    /// before, which waits to be told, is older than that one, and is neither told nor taken again. A value they set
    /// after this is newer, and is. Whether a value waited: the host, which was not told it, may know of another.
    pub(crate) fn supersede(&self, index: usize) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return false;
        };
        let sets = slot.sets.load(Ordering::Acquire);
        slot.told_sets.swap(sets, Ordering::AcqRel) != sets
    }

    /// Whether a value the handles set for the parameter at `index` waits to be told, which `supersede` would drop.
    fn waits(&self, index: usize) -> bool {
        self.slots.get(index).is_some_and(|slot| {
            slot.sets.load(Ordering::Acquire) != slot.told_sets.load(Ordering::Acquire)
        })
    }

    /// On the main thread: tells `host` what the handles did since the last time, parameter by parameter: a begin, for
    /// a change while the host knows of no gesture on the parameter, the value the handles last set, if they set one,
    /// and an end, once the handles' gesture ended, unless an editor's holds the parameter.
    pub(crate) fn tell(&self, host: &dyn HostEdits) {
        if !self.notifier.take_edits() {
            return;
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let pending = slot.pending.swap(0, Ordering::Acquire);
            if pending == 0 {
                continue;
            }
            let open = slot.open.load(Ordering::Relaxed);
            let value = if pending & VALUE == 0 {
                None
            } else {
                self.fresh(index, slot)
            };
            let holding = slot.editor.load(Ordering::Relaxed) > 0;
            let mut told = slot.told.load(Ordering::Relaxed);
            if !told && !holding && (value.is_some() || open) {
                host.begin(index);
                told = true;
            }
            if let Some(normalized) = value {
                host.perform(index, normalized);
            }
            if told && !open {
                // An editor's gesture, begun while the host knew the handles', goes on as the one the host knows.
                if !holding {
                    host.end(index);
                }
                told = false;
            }
            slot.told.store(told, Ordering::Relaxed);
        }
    }

    /// On the main thread, as an editor begins a gesture on the parameter at `index`: whether to tell the host, which
    /// knows of no gesture on it then.
    fn editor_begins(&self, index: usize) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return true;
        };
        let before = slot.editor.load(Ordering::Relaxed);
        slot.editor
            .store(before.saturating_add(1), Ordering::Relaxed);
        if self.hidden(index) {
            return false;
        }
        before == 0 && !slot.told.load(Ordering::Relaxed)
    }

    /// On the main thread, as an editor ends `ending` of its gestures on the parameter at `index`, none for an end
    /// without a begin: whether to tell the host, whose gesture on it no editor nor handle holds then.
    fn editor_ends(&self, index: usize, ending: u32) -> bool {
        let Some(slot) = self.slots.get(index) else {
            return true;
        };
        let after = slot.editor.load(Ordering::Relaxed).saturating_sub(ending);
        slot.editor.store(after, Ordering::Relaxed);
        if self.hidden(index) {
            if after == 0 {
                self.tell_state(Self::hidden_ended(slot));
            }
            return false;
        }
        after == 0 && !slot.told.load(Ordering::Relaxed)
    }
}

/// The instance's hold on what it shares with its edits, the one strong hold outside a call.
pub(crate) struct Owner(Option<Arc<Shared>>);

impl Owner {
    pub(crate) fn new(shared: Shared) -> Self {
        Self(Some(Arc::new(shared)))
    }

    /// A hold that reaches it while the instance lives.
    pub(crate) fn downgrade(&self) -> Weak<Shared> {
        self.0.as_ref().map_or_else(Weak::new, Arc::downgrade)
    }
}

impl Deref for Owner {
    type Target = Shared;

    fn deref(&self) -> &Shared {
        self.0
            .as_deref()
            .expect("the instance holds its edits until it is dropped")
    }
}

impl Owner {
    /// Frees what the edits share on this thread, once no handle's call holds it, waiting `patience` at most, without
    /// end where no instant is that far: a call that holds it longer frees it on its own thread as it returns.
    fn release(&mut self, patience: Duration) {
        let Some(mut shared) = self.0.take() else {
            return;
        };
        let deadline = Instant::now().checked_add(patience);
        loop {
            match Arc::try_unwrap(shared) {
                Ok(_) => return,
                Err(held) if deadline.is_some_and(|deadline| Instant::now() >= deadline) => {
                    log::warn!(
                        "a call of the plugin's ParameterEdits held the instance's edits a second after the instance began to be dropped: the call frees them as it returns, on its own thread"
                    );
                    drop(held);
                    return;
                }
                Err(held) => {
                    shared = held;
                    std::thread::yield_now();
                }
            }
        }
    }
}

impl Drop for Owner {
    /// Frees what the edits share on the thread that drops the instance, its main thread: a handle's call on another
    /// thread, as an audio thread, holds it for that call alone, which this waits out, so that the call does not free
    /// it; a call held up longer than a second, as by a thread the system no longer runs, frees it instead.
    fn drop(&mut self) {
        self.release(Duration::from_secs(1));
    }
}

/// The gestures an instance's editor context began and has not ended, which its clones share: dropped with the last of
/// them, as when the editor's window closes amid a drag, it ends them, telling the host the end of those it was told
/// the begin of.
pub(crate) struct EditorGestures {
    shared: Weak<Shared>,
    host: Rc<dyn HostEdits>,
    /// By parameter, the gestures begun and not ended.
    open: RefCell<Box<[u32]>>,
}

impl EditorGestures {
    /// The gestures of a context telling `host`, of the instance whose edits `shared` holds, of `count` parameters.
    pub(crate) fn new(shared: Weak<Shared>, host: Rc<dyn HostEdits>, count: usize) -> Self {
        Self {
            shared,
            host,
            open: RefCell::new(vec![0; count].into()),
        }
    }

    /// The context sets the parameter at `index`: a value the handles set before is older (`Shared::supersede`).
    /// Whether such a value waited to be told.
    pub(crate) fn supersede(&self, index: usize) -> bool {
        self.shared
            .upgrade()
            .is_some_and(|shared| shared.supersede(index))
    }

    /// Whether a value the handles set for the parameter at `index` waits to be told (`Shared::waits`).
    pub(crate) fn waits(&self, index: usize) -> bool {
        self.shared
            .upgrade()
            .is_some_and(|shared| shared.waits(index))
    }

    /// The context set the hidden parameter at `index` to another value.
    pub(crate) fn hidden_changed(&self, index: usize) {
        if let Some(shared) = self.shared.upgrade() {
            shared.tell_state(shared.hidden_changed(index));
        }
    }

    /// The context begins a gesture on the parameter at `index`: the host is told unless it knows of one on it.
    pub(crate) fn begin(&self, index: usize) {
        let tell = self.shared.upgrade().is_none_or(|shared| {
            if let Some(open) = self.open.borrow_mut().get_mut(index) {
                *open = open.saturating_add(1);
            }
            shared.editor_begins(index)
        });
        if tell {
            self.host.begin(index);
        }
    }

    /// The context ends a gesture on the parameter at `index`: the host is told unless a gesture on it goes on.
    pub(crate) fn end(&self, index: usize) {
        let tell =
            self.shared.upgrade().is_none_or(|shared| {
                let ending = self.open.borrow_mut().get_mut(index).map_or(0, |open| {
                    match open.checked_sub(1) {
                        Some(left) => {
                            *open = left;
                            1
                        }
                        None => 0,
                    }
                });
                shared.editor_ends(index, ending)
            });
        if tell {
            self.host.end(index);
        }
    }
}

impl Drop for EditorGestures {
    fn drop(&mut self) {
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        for (index, &open) in self.open.get_mut().iter().enumerate() {
            if open > 0 && shared.editor_ends(index, open) {
                self.host.end(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::Range;
    use crate::testing::{HostEdit, RecordingHost};

    const LIST: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
        Parameter::new("mode", "Mode", Range::Steps { min: 0, max: 4 }, 0.0),
    ];
    const MODE: Param<i32> = Param::new(&LIST, 1);

    fn owner() -> Owner {
        Owner::new(Shared::new(
            Arc::new(Parameters::new(&LIST)),
            HostNotifier::default(),
        ))
    }

    fn told(shared: &Shared) -> Vec<HostEdit> {
        let host = RecordingHost::default();
        shared.tell(&host);
        host.take()
    }

    /// An editor's gestures on `owner`'s instance, telling `host`.
    fn editor(owner: &Owner, host: &Rc<RecordingHost>) -> EditorGestures {
        EditorGestures::new(
            owner.downgrade(),
            Rc::clone(host) as Rc<dyn HostEdits>,
            LIST.len() + 1,
        )
    }

    #[test]
    fn a_read_only_parameter_takes_no_edit_and_the_host_is_told_none() {
        const SHOWN: [Parameter; 1] = [LIST[0].read_only()];
        let shared = Owner::new(Shared::new(
            Arc::new(Parameters::new(&SHOWN)),
            HostNotifier::default(),
        ));
        let edits = ParameterEdits::of(&shared);
        edits.edit(0usize, 0.25);
        edits.begin(0usize);
        assert_eq!(shared.parameters.normalized(0usize), 0.0);
        assert_eq!(told(&shared), []);
    }

    #[test]
    fn a_hidden_parameter_s_edit_is_a_changed_state_once_no_gesture_holds_it() {
        const OWN: [Parameter; 1] = [LIST[0].hidden()];
        let notifier = HostNotifier::default();
        let shared = Owner::new(Shared::new(
            Arc::new(Parameters::new(&OWN)),
            notifier.clone(),
        ));
        let edits = ParameterEdits::of(&shared);
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        let state_changed = || notifier.take().contains(Notice::State);
        edits.set(0usize, 0.25);
        assert!(state_changed());
        edits.edit(0usize, 0.25);
        assert!(!state_changed(), "the value it had");
        edits.begin(0usize);
        edits.set(0usize, 0.5);
        assert!(!state_changed());
        edits.end(0usize);
        assert!(state_changed());
        editor.begin(0);
        edits.edit(0usize, 0.75);
        shared.parameters.set_normalized(0usize, 1.0);
        editor.hidden_changed(0);
        notifier.take();
        editor.hidden_changed(0);
        assert!(!state_changed());
        editor.end(0);
        assert!(state_changed());
        editor.begin(0);
        editor.hidden_changed(0);
        drop(editor);
        assert!(state_changed(), "an editor gone amid its gesture ends it");
        assert_eq!(told(&shared), []);
        assert_eq!(host.take(), []);
    }

    #[test]
    fn a_value_is_in_the_parameters_at_once_and_reaches_the_host_as_an_edit() {
        let shared = owner();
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
        let shared = owner();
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
    fn a_gesture_without_a_value_is_told_only_while_it_is_open_at_a_telling() {
        let shared = owner();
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
    fn gestures_do_not_nest_and_any_clone_ends_one_left_open() {
        let shared = owner();
        let gone = ParameterEdits::of(&shared);
        let other = gone.clone();
        gone.begin(0usize);
        gone.begin(0usize);
        gone.set(0usize, 0.5);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0), HostEdit::Perform(0, 0.5)]
        );
        drop(gone);
        other.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
        // The editor's gestures are told again.
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        editor.begin(0);
        editor.end(0);
        assert_eq!(host.take(), [HostEdit::Begin(0), HostEdit::End(0)]);
    }

    #[test]
    fn a_value_noted_again_after_it_was_told_is_not_told_twice() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.edit(0usize, 0.5);
        let _ = told(&shared);
        // As a set that stored its value while the last telling read it notes it after.
        Shared::note(&shared.slots[0], VALUE);
        shared.notifier.notify_edits();
        assert!(told(&shared).is_empty());
        // The host set another value, and the handle sets the one it was told again: it is told.
        shared.parameters.set_normalized(0usize, 0.0);
        edits.edit(0usize, 0.5);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ]
        );
    }

    #[test]
    fn a_host_s_echo_of_a_value_told_before_loses_no_newer_one() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.edit(0usize, 0.25);
        let _ = told(&shared);
        edits.edit(0usize, 0.5);
        // The host gives back the value it was told before, over the newer one.
        shared.parameters.set_normalized(0usize, 0.25);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ]
        );
        assert_eq!(shared.parameters.normalized(0usize), 0.5);
    }

    #[test]
    fn a_value_the_instance_sets_after_the_handle_s_is_the_last() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.edit(0usize, 0.25);
        // The editor, a state or a preset sets the parameter before the host is told the handle's value.
        shared.parameters.set_normalized(0usize, 0.75);
        shared.supersede(0);
        assert!(
            told(&shared).is_empty(),
            "the handle's older value is not told"
        );
        assert_eq!(shared.parameters.normalized(0usize), 0.75);
        edits.set(0usize, 0.5);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ],
            "one the handle sets after it is"
        );
        assert_eq!(shared.parameters.normalized(0usize), 0.5);
    }

    #[test]
    fn the_last_value_set_wins_though_the_parameter_has_it_already() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.set(0usize, 0.5);
        // The host sets a value, which the handle then sets too.
        shared.parameters.set_normalized(0usize, 0.25);
        edits.set(0usize, 0.25);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.25),
                HostEdit::End(0)
            ]
        );
        assert_eq!(shared.parameters.normalized(0usize), 0.25);
        // Nothing waiting, a value the parameter has is not told.
        edits.set(0usize, 0.25);
        assert!(told(&shared).is_empty());
    }

    #[test]
    fn a_value_unchanged_as_the_earlier_one_is_told_is_still_the_last() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.set(0usize, 0.5);
        shared.parameters.set_normalized(0usize, 0.25);
        // A set of the host's value finds it unchanged, then the earlier value is told before it goes on.
        assert!(!shared.parameters.set_normalized(0usize, 0.25));
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ]
        );
        assert_eq!(shared.settle(0, 0.25, false), Noted::Edit);
        shared.notifier.notify_edits();
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.25),
                HostEdit::End(0)
            ]
        );
        assert_eq!(shared.parameters.normalized(0usize), 0.25);
    }

    #[test]
    fn a_host_s_value_is_never_told_as_the_handles() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.begin(0usize);
        // A set that stored and counted its value, read by the telling below before it noted it.
        let slot = &shared.slots[0];
        shared.parameters.set_normalized(0usize, 0.5);
        slot.last.store(0.5f64.to_bits(), Ordering::Relaxed);
        slot.sets.fetch_add(1, Ordering::Release);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0)],
            "only the gesture was noted"
        );
        Shared::note(slot, VALUE);
        shared.notifier.notify_edits();
        assert_eq!(told(&shared), [HostEdit::Perform(0, 0.5)]);
        // The host's automation lands, and the set notes its value late again.
        shared.parameters.set_normalized(0usize, 0.75);
        Shared::note(slot, VALUE);
        shared.notifier.notify_edits();
        assert!(told(&shared).is_empty());
        assert_eq!(shared.parameters.normalized(0usize), 0.75);
    }

    #[test]
    fn the_adapter_is_woken_once_the_call_let_go_of_the_instance_s_edits() {
        use std::sync::atomic::AtomicUsize;

        let notifier = HostNotifier::default();
        let owner = Owner::new(Shared::new(
            Arc::new(Parameters::new(&LIST)),
            notifier.clone(),
        ));
        let held_at_wake = Arc::new(AtomicUsize::new(usize::MAX));
        notifier.wake_with(Box::new({
            let shared = owner.downgrade();
            let held_at_wake = Arc::clone(&held_at_wake);
            move || {
                held_at_wake.store(shared.strong_count(), Ordering::Relaxed);
                true
            }
        }));
        ParameterEdits::of(&owner).edit(0usize, 0.5);
        assert_eq!(
            held_at_wake.load(Ordering::Relaxed),
            1,
            "the owner's hold alone"
        );
    }

    #[test]
    fn a_call_that_holds_the_edits_past_the_wait_frees_them() {
        let mut owner = owner();
        let held = owner.downgrade().upgrade().expect("the test panics");
        owner.release(Duration::from_millis(1));
        assert_eq!(Arc::strong_count(&held), 1);
        let freed = Arc::downgrade(&held);
        drop(held);
        assert!(freed.upgrade().is_none());
        drop(owner);
    }

    #[test]
    fn values_told_while_the_editor_holds_the_parameter_join_its_gesture() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        // The editor holds the parameter: the handle's begin and end are not told.
        editor.begin(0);
        edits.edit(0usize, 0.5);
        assert_eq!(told(&shared), [HostEdit::Perform(0, 0.5)]);
        editor.end(0);
        assert_eq!(host.take(), [HostEdit::Begin(0), HostEdit::End(0)]);
        // The handle holds it: the editor's begin and end are not told, and the handle's end ends the gesture.
        edits.begin(0usize);
        edits.set(0usize, 0.25);
        assert_eq!(
            told(&shared),
            [HostEdit::Begin(0), HostEdit::Perform(0, 0.25)]
        );
        editor.begin(0);
        editor.end(0);
        assert!(host.take().is_empty());
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
        // The editor begins while the host knows the handle's gesture, which ends first: the editor's end ends it.
        edits.begin(0usize);
        edits.set(0usize, 0.5);
        let _ = told(&shared);
        editor.begin(0);
        edits.end(0usize);
        assert!(told(&shared).is_empty(), "the editor's gesture goes on");
        editor.end(0);
        assert_eq!(host.take(), [HostEdit::End(0)]);
        // A value set while the editor held the parameter, told after its end, is an edit of its own.
        editor.begin(0);
        edits.set(0usize, 0.75);
        editor.end(0);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.75),
                HostEdit::End(0)
            ]
        );
        assert_eq!(host.take(), [HostEdit::Begin(0), HostEdit::End(0)]);
        // Another parameter's gestures are their own.
        editor.begin(0);
        edits.edit(1usize, 0.25);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(1),
                HostEdit::Perform(1, 0.25),
                HostEdit::End(1)
            ]
        );
        editor.end(0);
    }

    #[test]
    fn an_editor_gone_amid_its_gestures_ends_them() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        editor.begin(0);
        editor.begin(1);
        editor.begin(1);
        assert_eq!(host.take(), [HostEdit::Begin(0), HostEdit::Begin(1)]);
        drop(editor);
        assert_eq!(host.take(), [HostEdit::End(0), HostEdit::End(1)]);
        edits.edit(0usize, 0.5);
        assert_eq!(
            told(&shared),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ],
            "the handle's edits are their own again"
        );
        // An editor gone amid a gesture begun in the handle's ends nothing: the handle's end does.
        let editor = self::editor(&shared, &host);
        edits.begin(0usize);
        let _ = told(&shared);
        editor.begin(0);
        drop(editor);
        assert!(host.take().is_empty());
        edits.end(0usize);
        assert_eq!(told(&shared), [HostEdit::End(0)]);
    }

    #[test]
    fn an_end_without_a_begin_reaches_the_host_only_while_no_gesture_is_open() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        editor.end(0);
        assert_eq!(host.take(), [HostEdit::End(0)]);
        edits.begin(0usize);
        let _ = told(&shared);
        editor.end(0);
        assert!(host.take().is_empty());
    }

    #[test]
    fn a_handle_goes_to_any_thread() {
        fn shared_across_threads<T: Send + Sync + Clone>() {}
        shared_across_threads::<ParameterEdits>();
    }

    #[test]
    fn nothing_happens_once_the_instance_is_gone() {
        let shared = owner();
        let parameters = Arc::clone(&shared.parameters);
        let edits = ParameterEdits::of(&shared);
        let host = Rc::new(RecordingHost::default());
        let editor = editor(&shared, &host);
        drop(shared);
        edits.edit(0usize, 0.5);
        edits.set_value(MODE, 3);
        assert_eq!(parameters.normalized(0usize), 0.0);
        assert_eq!(parameters.value(MODE), 0);
        ParameterEdits::default().edit(0usize, 1.0);
        editor.begin(0);
        editor.end(0);
        assert_eq!(
            host.take(),
            [HostEdit::Begin(0), HostEdit::End(0)],
            "an editor of no instance tells its host alone"
        );
    }

    #[test]
    fn the_instance_frees_its_edits_though_a_call_holds_them() {
        use std::sync::mpsc;

        /// Notes the thread that drops it.
        struct Noting(mpsc::Sender<std::thread::ThreadId>);

        impl Drop for Noting {
            fn drop(&mut self) {
                let _ = self.0.send(std::thread::current().id());
            }
        }

        let (dropped, freed_on) = mpsc::channel();
        let notifier = HostNotifier::default();
        let noting = Noting(dropped);
        notifier.wake_with(Box::new(move || {
            let _ = &noting;
            true
        }));
        let owner = Owner::new(Shared::new(Arc::new(Parameters::new(&LIST)), notifier));
        let held = owner.downgrade().upgrade().expect("the test panics");
        let (release, released) = mpsc::channel::<()>();
        let calling = std::thread::spawn(move || {
            let _ = released.recv();
            drop(held);
        });
        let dropping = std::thread::spawn(move || {
            let mut owner = owner;
            let _ = release.send(());
            // As the instance's drop does, waiting out the call however long the system takes to run it.
            owner.release(Duration::MAX);
            drop(owner);
            std::thread::current().id()
        });
        calling.join().expect("the test panics");
        let dropper = dropping.join().expect("the test panics");
        assert_eq!(freed_on.recv().ok(), Some(dropper));
    }

    #[test]
    fn an_index_past_the_last_parameter_does_nothing() {
        let shared = owner();
        let edits = ParameterEdits::of(&shared);
        edits.edit(LIST.len() + 1, 1.0);
        assert!(told(&shared).is_empty());
    }

    #[test]
    fn edits_from_other_threads_reach_the_host_paired_with_the_last_value() {
        let shared = owner();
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
            thread.join().expect("the test panics");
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
