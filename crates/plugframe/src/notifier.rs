//! What a plugin tells its host outside its parameters' values: that its latency, its tail, the state it keeps beside
//! its parameters, the names or the texts it gives them, its voices, its auxiliary buses' names, its noise floor or its
//! articulations changed; and how it asks for a call on the host's main thread, or has it show a progress.

use std::fmt;
use std::sync::atomic::{self, AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use crate::progress::{Progress, ProgressHost, ProgressKind, Progresses};

/// What a plugin tells its host through its `HostNotifier`. A VST3 host on Linux that gives no run loop is told none
/// (`HostNotifier`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Notice {
    /// The latency `Plugin::latency` gives changed with the plugin's own state, not a parameter's: the host reads it
    /// again, and the processing takes it with a new processor (`Plugin::latency`).
    Latency,
    /// The tail `Plugin::tail` gives changed with the plugin's own state, not a parameter's. An AU host is told, and
    /// AAX reads the tail at each AudioSuite render without handles; VST3 has no call that tells it, its host reading
    /// the tail when it will, and a CLAP host is told after the next block the plugin processes.
    Tail,
    /// The settings the plugin keeps beside its parameters (`Plugin::save`) changed: the host marks the session or the
    /// preset as changed and not saved. Pro Tools first compares the state with the one it saved
    /// (`Plugin::state_matches`) and, while they match, marks neither Compare nor the session.
    State,
    /// The names `Plugin::parameter_name` gives changed: the host reads the parameters' names again. A VST3 host is
    /// told that the titles changed (`kParamTitlesChanged`), a CLAP host to rescan the parameters' info, an AU host
    /// that the parameter list changed, and an AAX plugin names its parameters again, which tells Pro Tools. plugframe
    /// gives it itself where a state or a preset the host sets changed them.
    ParameterNames,
    /// The texts `Plugin::parameter_text` gives changed: the host reads the values' texts again. A VST3 host is told that
    /// the values changed (`kParamValuesChanged`), a CLAP host to rescan the values' text, an AU host that each
    /// parameter's value strings changed (`kAudioUnitProperty_ParameterValueStrings`), and Pro Tools is given each
    /// parameter's value again.
    ParameterTexts,
    /// The number of voices `Plugin::voices` gives changed: a CLAP host reads it again (`clap_host_voice_info`). The
    /// other formats have nothing to tell.
    Voices,
    /// The names `Plugin::aux_name` gives changed: the host reads the auxiliary buses' names again. A VST3 host is told
    /// that the buses' titles changed (`kIoTitlesChanged`), a CLAP host to rescan the ports' names, where it says it
    /// takes that, and an AU host that each element's name changed (`kAudioUnitProperty_ElementName`). AAX names its
    /// auxiliary output stems as the plugin is described, and Pro Tools is told nothing. plugframe gives it itself where
    /// a state or a preset the host sets changed them.
    AuxNames,
    /// The level `Plugin::noise_floor` gives changed: an AAX host is told the new one. The other formats have nothing to
    /// tell.
    NoiseFloor,
    /// The articulations `Plugin::articulations` gives changed, as of a sampler that loads another library: a VST3 host
    /// is told that the note expressions changed (`kNoteExpressionChanged`). The other formats have nothing to tell.
    Articulations,
}

impl Notice {
    /// Every notice, in the order a host is told them.
    pub(crate) const ALL: [Notice; 9] = [
        Notice::Latency,
        Notice::Tail,
        Notice::State,
        Notice::ParameterNames,
        Notice::ParameterTexts,
        Notice::Voices,
        Notice::AuxNames,
        Notice::NoiseFloor,
        Notice::Articulations,
    ];

    fn bit(self) -> u32 {
        match self {
            Notice::Latency => 1,
            Notice::Tail => 2,
            Notice::State => 4,
            Notice::ParameterNames => 8,
            Notice::ParameterTexts => 16,
            Notice::Voices => 32,
            Notice::AuxNames => 64,
            Notice::NoiseFloor => 128,
            Notice::Articulations => 256,
        }
    }
}

/// What tells the host of an instance that its latency, its tail, its state, its parameters' names or texts, its
/// voices, its auxiliary buses' names, its noise floor or its articulations changed, outside its parameters' values,
/// which plugframe tells the host of itself. `Plugin::set_host_notifier` gives it.
///
/// It is cheap to clone. Any thread, including the audio thread, may call [`Self::notify`] and
/// [`Self::call_on_main_thread`] without blocking or allocating. Start and drop a [`Progress`] off the audio thread.
///
/// The adapter delivers notices on the host's main thread. CLAP asks for a callback (`request_callback`)
/// when a notice is first pending; while the host has the plugin stopped, one given off the main thread, or as the
/// processor goes, waits until the plugin starts or is activated again. Repeated notices before delivery
/// reach the host once. A notice given before a VST3 host connects waits for that connection. Notices after
/// the instance is gone do nothing.
/// A VST3 host on Linux that gives no run loop leaves plugframe no way to its main thread. Neither notices
/// nor requests from `call_on_main_thread` reach it. A notifier made with `default` reaches no host, for tests.
#[derive(Clone, Default)]
pub struct HostNotifier {
    shared: Arc<Shared>,
}

/// The bit of `Shared::pending` that says the instance's `ParameterEdits` have edits for the host, apart from the
/// notices' bits.
const EDITS: u32 = 1 << 31;

/// The bit of `Shared::pending` that says the plugin asked for a call on the host's main thread, apart from the
/// notices' bits.
const MAIN_THREAD: u32 = 1 << 30;

/// The bit of `Shared::pending` that says a progress started, moved or finished since the host was told, apart from the
/// notices' bits.
const PROGRESS: u32 = 1 << 29;

/// The bit of `Shared::pending` that says the adapter asked the host for its main thread as it was last woken, and the
/// host has not come since: what is pending needs no other wake. Without it the adapter's wake answered that it did not
/// ask, or still runs, and whatever is given wakes it again.
const ASKED: u32 = 1 << 28;

/// The bits of `Shared::pending` that are no notice's.
const NO_NOTICE: u32 = EDITS | MAIN_THREAD | PROGRESS | ASKED;

/// What every clone of a `HostNotifier` shares.
#[derive(Default)]
struct Shared {
    /// The notices given and not yet taken, as `Notice::bit`s, `EDITS` while edits wait to be told, `MAIN_THREAD` while
    /// a call on the main thread does, `PROGRESS` while what a progress did does, and `ASKED`.
    pending: AtomicU32,
    /// Whether the call on the main thread runs, within which none starts.
    calling: AtomicBool,
    /// What has the format's adapter take the notices on the host's main thread, for a format whose host gives a way to
    /// ask for a call there: called as a notice is given that is not already pending, or that the host was not asked
    /// for.
    wake: OnceLock<Wake>,
    progresses: Progresses,
}

impl Shared {
    /// Wakes the adapter, and notes whether it asked the host.
    fn wake(&self) {
        let Some(wake) = self.wake.get() else {
            return;
        };
        if !wake() {
            self.pending.fetch_and(!ASKED, Ordering::AcqRel);
            return;
        }
        // Where the host came meanwhile and nothing is left, what is given next wakes the adapter anyway.
        let _ = self
            .pending
            .try_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
                (pending & !ASKED != 0).then_some(pending | ASKED)
            });
    }
}

/// What the format's adapter wakes up to, from any thread, to take the notices on the host's main thread; whether it
/// asked the host for a call there.
pub(crate) type Wake = Box<dyn Fn() -> bool + Send + Sync>;

impl fmt::Debug for HostNotifier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HostNotifier")
            .field(
                "pending",
                &Notices(self.shared.pending.load(Ordering::Relaxed) & !NO_NOTICE),
            )
            .finish_non_exhaustive()
    }
}

impl HostNotifier {
    /// Tells the host of the instance `notice`.
    pub fn notify(&self, notice: Notice) {
        self.mark(notice.bit());
    }

    /// Asks the host's main thread to call the plugin's `on_main_thread` soon after. Repeated requests before then
    /// give one call.
    pub fn call_on_main_thread(&self) {
        self.mark(MAIN_THREAD);
    }

    /// Has the host show the progress of a task that takes long, `description` beside it, from its start until what
    /// this gives is dropped, or the instance is gone. VST3 hosts may show it (`IProgress`); in the other formats
    /// nothing does, and the plugin's editor is the place. Starting a progress allocates and takes a lock, so do it
    /// off the audio thread. [`Progress::set`] can run on any thread.
    pub fn start_progress(&self, kind: ProgressKind, description: &str) -> Progress {
        let progress = self
            .shared
            .progresses
            .start(kind, description, self.clone());
        self.notify_progress();
        progress
    }

    /// Notes that a progress did something the host is to be told, waking the adapter as a notice does.
    pub(crate) fn notify_progress(&self) {
        self.mark(PROGRESS);
    }

    pub(crate) fn progresses(&self) -> &Progresses {
        &self.shared.progresses
    }

    /// On the host's main thread: tells the host `host` gives, if it shows progresses, what those did since the last
    /// time. Without one it is told as another takes its place (`restart_progress`).
    pub(crate) fn tell_progress<H: ProgressHost>(&self, host: impl FnOnce() -> Option<H>) {
        if self.shared.pending.fetch_and(!PROGRESS, Ordering::AcqRel) & PROGRESS != 0
            && let Some(host) = host()
        {
            self.shared.progresses.tell(&host);
        }
    }

    /// On the host's main thread, as another host, or none, takes the place of the one told of the progresses, which
    /// `host` gives: they end there, and those that run are told the next.
    pub(crate) fn restart_progress<H: ProgressHost>(&self, host: impl FnOnce() -> Option<H>) {
        if self.shared.progresses.restart(host) {
            self.notify_progress();
        }
    }

    /// Notes that the instance's `ParameterEdits` have edits for the host, waking the adapter as a notice does.
    pub(crate) fn notify_edits(&self) {
        self.mark(EDITS);
    }

    /// Sets `bit` pending, and wakes the adapter if it was not, or if the host was not asked for what is.
    fn mark(&self, bit: u32) {
        let before = self.shared.pending.fetch_or(bit, Ordering::AcqRel);
        // With the fence in `wake_with`: a notice given as the adapter connects is either seen pending there or finds
        // the wake here, never neither.
        atomic::fence(Ordering::SeqCst);
        if before & bit == 0 || before & ASKED == 0 {
            self.shared.wake();
        }
    }

    /// The notices given since the last time, each once, in the order of `Notice::ALL`; none are left. Edits, a call on
    /// the main thread and a progress waiting stay so. The host, which came for this, is asked anew for what is given
    /// from now on.
    pub(crate) fn take(&self) -> Notices {
        let left = NO_NOTICE & !ASKED;
        Notices(self.shared.pending.fetch_and(left, Ordering::AcqRel) & !NO_NOTICE)
    }

    /// Whether edits waited to be told since the last time; they no longer do.
    pub(crate) fn take_edits(&self) -> bool {
        self.shared.pending.fetch_and(!EDITS, Ordering::AcqRel) & EDITS != 0
    }

    /// On the host's main thread: takes the call on it the plugin asked for since the last time, which runs until what
    /// this gives is dropped; `None` where it asked for none, and while a call runs, where what is asked for waits for
    /// that one to end.
    pub(crate) fn take_main_thread_call(&self) -> Option<Calling> {
        if self.shared.pending.load(Ordering::Acquire) & MAIN_THREAD == 0
            || self.shared.calling.swap(true, Ordering::AcqRel)
        {
            return None;
        }
        self.shared
            .pending
            .fetch_and(!MAIN_THREAD, Ordering::AcqRel);
        Some(Calling {
            notifier: self.clone(),
        })
    }

    /// Calls `wake` as a notice not already pending is given, or edits as none wait, or a call on the main thread is
    /// asked for as none is, and now if any of them waits; once for the notifier's life, later calls doing nothing.
    /// After a wake that answers `false`, each of them calls it, also one already pending.
    pub(crate) fn wake_with(&self, wake: Wake) {
        let set = self.shared.wake.set(wake).is_ok();
        atomic::fence(Ordering::SeqCst);
        if set && self.shared.pending.load(Ordering::Acquire) != 0 {
            self.shared.wake();
        }
    }
}

/// A call on the host's main thread that runs until this is dropped.
pub(crate) struct Calling {
    notifier: HostNotifier,
}

impl Drop for Calling {
    fn drop(&mut self) {
        let shared = &self.notifier.shared;
        shared.calling.store(false, Ordering::Release);
        // The host may have come within the call, where nothing was taken, for one asked for meanwhile.
        if shared.pending.load(Ordering::Acquire) & MAIN_THREAD != 0 {
            shared.wake();
        }
    }
}

/// The notices given to a `HostNotifier` and not yet told to the host, each once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Notices(u32);

impl Notices {
    /// Whether `notice` is among them.
    pub fn contains(self, notice: Notice) -> bool {
        self.0 & notice.bit() != 0
    }

    /// Whether there are none.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Them, in the order of `Notice::ALL`.
    pub fn iter(self) -> impl Iterator<Item = Notice> {
        Notice::ALL
            .into_iter()
            .filter(move |&notice| self.contains(notice))
    }

    /// Them, as a C ABI's bits: 1 for the latency, 2 for the tail, 4 for the state, 8 for the parameters' names, 16 for
    /// their texts, 32 for the voices, 64 for the auxiliary buses' names, 128 for the noise floor, 256 for the
    /// articulations.
    pub fn bits(self) -> u32 {
        self.0
    }

    /// Them with `other`'s.
    #[must_use]
    pub fn with(self, other: Notices) -> Notices {
        Notices(self.0 | other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notices_given_again_are_taken_once_and_then_none_are_left() {
        let notifier = HostNotifier::default();
        let held = notifier.clone();
        assert!(notifier.take().is_empty());
        held.notify(Notice::State);
        held.notify(Notice::Latency);
        held.notify(Notice::State);
        let taken = notifier.take();
        assert_eq!(
            taken.iter().collect::<Vec<_>>(),
            [Notice::Latency, Notice::State]
        );
        assert_eq!(taken.bits(), 5);
        assert!(notifier.take().is_empty());
    }

    #[test]
    fn a_new_notice_wakes_the_adapter_and_one_pending_does_not() {
        use std::sync::atomic::AtomicUsize;

        let notifier = HostNotifier::default();
        notifier.notify(Notice::State);
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        notifier.wake_with(Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }));
        assert_eq!(wakes.load(Ordering::Relaxed), 1, "a notice was pending");
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        notifier.notify(Notice::Latency);
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        let _ = notifier.take();
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_wake_that_did_not_ask_the_host_comes_again_with_a_notice_already_pending() {
        use std::sync::atomic::AtomicUsize;

        let notifier = HostNotifier::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let asks = Arc::new(AtomicBool::new(false));
        notifier.wake_with(Box::new({
            let (wakes, asks) = (Arc::clone(&wakes), Arc::clone(&asks));
            move || {
                wakes.fetch_add(1, Ordering::Relaxed);
                asks.load(Ordering::Relaxed)
            }
        }));
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 2, "the host was not asked");
        asks.store(true, Ordering::Relaxed);
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 3, "nor was it then");
        notifier.notify(Notice::State);
        assert_eq!(wakes.load(Ordering::Relaxed), 3, "it was asked");
        assert_eq!(
            notifier.take().iter().collect::<Vec<_>>(),
            [Notice::State],
            "each once, and nothing beside them"
        );
    }

    #[test]
    fn edits_wake_the_adapter_and_are_taken_apart_from_the_notices() {
        use std::sync::atomic::AtomicUsize;

        let notifier = HostNotifier::default();
        notifier.notify_edits();
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        notifier.wake_with(Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }));
        assert_eq!(wakes.load(Ordering::Relaxed), 1, "edits were waiting");
        assert!(notifier.take().is_empty(), "edits are no notice");
        assert!(notifier.take_edits());
        assert!(!notifier.take_edits());
        notifier.notify(Notice::State);
        notifier.notify_edits();
        notifier.notify_edits();
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
        assert_eq!(notifier.take().iter().collect::<Vec<_>>(), [Notice::State]);
        assert!(notifier.take_edits(), "taking the notices leaves the edits");
    }

    #[test]
    fn a_call_on_the_main_thread_is_taken_once_apart_from_the_notices_and_not_within_itself() {
        use std::sync::atomic::AtomicUsize;

        let notifier = HostNotifier::default();
        assert!(notifier.take_main_thread_call().is_none());
        notifier.call_on_main_thread();
        notifier.call_on_main_thread();
        assert!(notifier.take().is_empty(), "the call is no notice");
        assert!(!notifier.take_edits());
        let wakes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&wakes);
        notifier.wake_with(Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }));
        assert_eq!(wakes.load(Ordering::Relaxed), 1, "a call was waiting");
        let running = notifier.take_main_thread_call();
        assert!(running.is_some());
        notifier.call_on_main_thread();
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert!(notifier.take_main_thread_call().is_none(), "one runs");
        drop(running);
        assert_eq!(
            wakes.load(Ordering::Relaxed),
            3,
            "the host may have come while it ran"
        );
        assert!(notifier.take_main_thread_call().is_some());
        assert!(notifier.take_main_thread_call().is_none());
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn a_notice_from_another_thread_is_taken() {
        let notifier = HostNotifier::default();
        let held = notifier.clone();
        std::thread::spawn(move || held.notify(Notice::Tail))
            .join()
            .expect("the test panics");
        assert!(notifier.take().contains(Notice::Tail));
    }
}
