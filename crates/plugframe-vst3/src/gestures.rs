//! The editor's edits as the host was sent them, for finding out why a host does not record them: a host in a
//! touch or latch mode that records nothing, and sends the parameter back to its automation's value while the user
//! drags it, as REAPER is reported to. Each edit's begin and end is logged with its thread, and its end with how many
//! values it sent and how many the host sent the parameter meanwhile, in the process calls and through
//! `setParamNormalized`. The audio thread only counts: the edit's end logs.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// One parameter's edit under way, if any.
#[derive(Default)]
struct Gesture {
    editing: AtomicBool,
    /// The values the edit sent.
    performed: AtomicU32,
    /// The values the host sent the parameter during the edit: in the process calls, and through
    /// `setParamNormalized`.
    processed: AtomicU32,
    set: AtomicU32,
    /// The last value the host sent during the edit, as bits.
    last_from_host: AtomicU64,
}

/// What an edit came to, as its end logs it.
#[derive(Debug, PartialEq)]
pub(crate) struct Ended {
    pub(crate) performed: u32,
    pub(crate) processed: u32,
    pub(crate) set: u32,
    pub(crate) last_from_host: Option<f64>,
}

/// Where a value the host sent came from.
#[derive(Clone, Copy)]
pub(crate) enum Source {
    /// A process call's parameter changes, on the audio thread.
    Process,
    /// `setParamNormalized`, on the UI thread.
    Set,
}

/// The edits under way, by parameter index.
pub(crate) struct Gestures(Box<[Gesture]>);

impl Gestures {
    /// For `count` parameters.
    pub(crate) fn new(count: usize) -> Self {
        Self((0..count).map(|_| Gesture::default()).collect())
    }

    /// The editor began an edit of the parameter at `index`, whose numeric id is `id`.
    pub(crate) fn begin(&self, index: usize, id: u32) {
        let Some(gesture) = self.0.get(index) else {
            return;
        };
        gesture.performed.store(0, Ordering::Relaxed);
        gesture.processed.store(0, Ordering::Relaxed);
        gesture.set.store(0, Ordering::Relaxed);
        gesture
            .last_from_host
            .store(f64::NAN.to_bits(), Ordering::Relaxed);
        gesture.editing.store(true, Ordering::Release);
        log::info!(
            "edit of parameter {id} began on thread {:?}",
            std::thread::current().id()
        );
    }

    /// The edit of the parameter at `index` sent a value.
    pub(crate) fn performed(&self, index: usize) {
        if let Some(gesture) = self.0.get(index) {
            gesture.performed.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The host sent the parameter at `index` `value`, from `from`: counted while it is edited. Allocates nothing.
    pub(crate) fn host_sent(&self, index: usize, value: f64, from: Source) {
        let Some(gesture) = self.0.get(index) else {
            return;
        };
        if !gesture.editing.load(Ordering::Acquire) {
            return;
        }
        let count = match from {
            Source::Process => &gesture.processed,
            Source::Set => &gesture.set,
        };
        count.fetch_add(1, Ordering::Relaxed);
        gesture
            .last_from_host
            .store(value.to_bits(), Ordering::Relaxed);
    }

    /// The editor ended the edit of the parameter at `index`, whose numeric id is `id`; what it came to, logged.
    pub(crate) fn end(&self, index: usize, id: u32) -> Option<Ended> {
        let gesture = self.0.get(index)?;
        gesture.editing.store(false, Ordering::Release);
        let last = f64::from_bits(gesture.last_from_host.load(Ordering::Relaxed));
        let ended = Ended {
            performed: gesture.performed.load(Ordering::Relaxed),
            processed: gesture.processed.load(Ordering::Relaxed),
            set: gesture.set.load(Ordering::Relaxed),
            last_from_host: (!last.is_nan()).then_some(last),
        };
        log::info!(
            "edit of parameter {id} ended on thread {:?}: it sent {} values; the host sent the parameter {} in process \
             calls and {} through setParamNormalized meanwhile, the last {:?}",
            std::thread::current().id(),
            ended.performed,
            ended.processed,
            ended.set,
            ended.last_from_host
        );
        Some(ended)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_counts_what_the_host_sent_the_parameter_while_it_lasted() {
        let gestures = Gestures::new(2);
        // Before the edit, and for another parameter, nothing is counted.
        gestures.host_sent(0, 0.1, Source::Process);
        gestures.begin(0, 7);
        gestures.performed(0);
        gestures.performed(0);
        gestures.host_sent(0, 0.25, Source::Process);
        gestures.host_sent(0, 0.5, Source::Set);
        gestures.host_sent(1, 0.9, Source::Process);
        assert_eq!(
            gestures.end(0, 7),
            Some(Ended {
                performed: 2,
                processed: 1,
                set: 1,
                last_from_host: Some(0.5),
            })
        );
        // After it, nothing is counted, and the next edit starts from none.
        gestures.host_sent(0, 0.3, Source::Process);
        gestures.begin(0, 7);
        assert_eq!(
            gestures.end(0, 7),
            Some(Ended {
                performed: 0,
                processed: 0,
                set: 0,
                last_from_host: None,
            })
        );
    }
}
