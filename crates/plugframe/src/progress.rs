//! The progress of what a plugin does that takes long, as a host shows it: the plugin starts one with
//! `HostNotifier::start_progress` and sets it from any thread, and the format's adapter tells the host of it on the
//! host's main thread.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::notifier::HostNotifier;

/// What a progress is of, for a host that shows the two apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProgressKind {
    /// What a state taken back needs, as its samples, read on a thread of the plugin's own after `Plugin::restore`
    /// returned.
    StateRestoration,
    /// Something the user started in the editor.
    Task,
}

/// A progress the host shows, started with [`HostNotifier::start_progress`]. Dropping it finishes the progress.
/// Do this off the audio thread, as it takes a lock and may free memory. A host may unload the plugin during the
/// task, so a thread the plugin started for it ends with the plugin.
#[derive(Debug)]
#[must_use = "the progress is finished as this is dropped"]
pub struct Progress {
    notifier: HostNotifier,
    running: Arc<Running>,
}

impl Progress {
    /// Sets how much is done, from 0 to 1, the nearer of the two past either; what is no number is ignored. From any
    /// thread: it neither blocks nor allocates.
    pub fn set(&self, done: f64) {
        if done.is_nan() {
            return;
        }
        self.running
            .done
            .store(done.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.notifier.notify_progress();
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        if self.notifier.progresses().finish(&self.running) {
            self.notifier.notify_progress();
        }
    }
}

/// What a `Progress` and the list of those running share.
#[derive(Debug)]
struct Running {
    kind: ProgressKind,
    description: String,
    /// How much is done, from 0 to 1, as the bits of an `f64`.
    done: AtomicU64,
}

impl Running {
    fn done(&self) -> f64 {
        f64::from_bits(self.done.load(Ordering::Relaxed))
    }
}

/// A host that shows progresses, as its format's adapter tells it, on the host's main thread. A call may run the host's
/// own loop, within which it calls the plugin back.
pub trait ProgressHost {
    /// Starts showing a progress of `kind`, `description` beside it; the id the host gives it, or `None` where it shows
    /// none.
    fn start(&self, kind: ProgressKind, description: &str) -> Option<u64>;
    /// The progress `id` is now `done`, from 0 to 1.
    fn update(&self, id: u64, done: f64);
    /// The progress `id` is finished.
    fn finish(&self, id: u64);
}

/// What the host has of a progress.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Told {
    Nothing,
    /// It is told of the start, within which it may call the plugin back.
    Starting,
    /// It shows the progress under this id, this much done.
    Started(u64, f64),
    /// It did not take the progress.
    Refused,
}

#[derive(Debug)]
struct Entry {
    running: Arc<Running>,
    told: Told,
    /// The `Progress` was dropped, and the host is yet to be told.
    finished: bool,
}

#[derive(Debug, Default)]
struct List {
    entries: Vec<Entry>,
    /// How often another host took the last one's place.
    hosts: u64,
}

impl List {
    fn entry(&mut self, running: &Arc<Running>) -> Option<&mut Entry> {
        self.entries
            .iter_mut()
            .find(|entry| Arc::ptr_eq(&entry.running, running))
    }

    fn remove(&mut self, running: &Arc<Running>) {
        self.entries
            .retain(|entry| !Arc::ptr_eq(&entry.running, running));
    }
}

/// An instance's progresses that run, and those finished that its host still shows, in the order they started. The lock
/// is never held over a call to the host, and never taken on the audio thread.
#[derive(Debug, Default)]
pub(crate) struct Progresses(Mutex<List>);

impl Progresses {
    fn lock(&self) -> MutexGuard<'_, List> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a progress of `kind`, described as `description`, that `notifier`, whose these are, has the host told of.
    pub(crate) fn start(
        &self,
        kind: ProgressKind,
        description: &str,
        notifier: HostNotifier,
    ) -> Progress {
        let running = Arc::new(Running {
            kind,
            description: description.to_owned(),
            done: AtomicU64::new(0f64.to_bits()),
        });
        self.lock().entries.push(Entry {
            running: Arc::clone(&running),
            told: Told::Nothing,
            finished: false,
        });
        Progress { notifier, running }
    }

    /// The progress of `running` is finished; whether the host is to be told. One it shows nothing of leaves the list
    /// here, so that none stays in a format whose hosts show none.
    fn finish(&self, running: &Arc<Running>) -> bool {
        let mut list = self.lock();
        let Some(entry) = list.entry(running) else {
            return false;
        };
        match entry.told {
            Told::Nothing | Told::Refused => {
                list.remove(running);
                false
            }
            Told::Starting | Told::Started(..) => {
                entry.finished = true;
                true
            }
        }
    }

    /// Those that run: what each is of, its description and how much is done.
    pub(crate) fn running(&self) -> Vec<(ProgressKind, String, f64)> {
        self.lock()
            .entries
            .iter()
            .filter(|entry| !entry.finished)
            .map(|entry| {
                let running = &entry.running;
                (running.kind, running.description.clone(), running.done())
            })
            .collect()
    }

    /// On the host's main thread: tells `host` the start of each progress it was not told of, how much of each is done
    /// where that changed, and the end of each finished. Within a call the host may call the plugin back, and another
    /// host may take its place (`restart`), which ends the telling.
    pub(crate) fn tell(&self, host: &impl ProgressHost) {
        let (hosts, running): (u64, Vec<_>) = {
            let list = self.lock();
            let running = list.entries.iter().map(|entry| Arc::clone(&entry.running));
            (list.hosts, running.collect())
        };
        for running in &running {
            if !(self.tell_start(running, host, hosts)
                && self.tell_done(running, host, hosts)
                && self.tell_end(running, host, hosts))
            {
                return;
            }
        }
    }

    /// Tells `host` of the start of `running` where it was not; whether it is the host still.
    fn tell_start(&self, running: &Arc<Running>, host: &impl ProgressHost, hosts: u64) -> bool {
        {
            let mut list = self.lock();
            if list.hosts != hosts {
                return false;
            }
            match list.entry(running) {
                Some(entry) if entry.told == Told::Nothing => entry.told = Told::Starting,
                _ => return true,
            }
        }
        let id = host.start(running.kind, &running.description);
        let mut list = self.lock();
        if list.hosts != hosts {
            // It shows a progress that `restart` could not end, as it had no id yet.
            drop(list);
            if let Some(id) = id {
                host.finish(id);
            }
            return false;
        }
        if let Some(entry) = list.entry(running) {
            match id {
                Some(id) => entry.told = Told::Started(id, 0.0),
                None if entry.finished => list.remove(running),
                None => entry.told = Told::Refused,
            }
        }
        true
    }

    /// Tells `host` how much of `running` is done where that changed; whether it is the host still.
    fn tell_done(&self, running: &Arc<Running>, host: &impl ProgressHost, hosts: u64) -> bool {
        let mut list = self.lock();
        if list.hosts != hosts {
            return false;
        }
        let done = running.done();
        if let Some(entry) = list.entry(running)
            && let Told::Started(id, told) = entry.told
            && told != done
        {
            entry.told = Told::Started(id, done);
            drop(list);
            host.update(id, done);
        }
        true
    }

    /// Tells `host` of the end of `running` where it is finished; whether it is the host still.
    fn tell_end(&self, running: &Arc<Running>, host: &impl ProgressHost, hosts: u64) -> bool {
        let mut list = self.lock();
        if list.hosts != hosts {
            return false;
        }
        if let Some(entry) = list.entry(running)
            && entry.finished
            && let Told::Started(id, _) = entry.told
        {
            list.remove(running);
            drop(list);
            host.finish(id);
        }
        true
    }

    /// On the host's main thread, as another host, or none, takes the place of the one told, which `host` gives where
    /// it shows any progress: each it shows ends there, and those that run are told anew; whether any does.
    pub(crate) fn restart<H: ProgressHost>(&self, host: impl FnOnce() -> Option<H>) -> bool {
        let (shown, runs) = {
            let mut list = self.lock();
            list.hosts += 1;
            let shown: Vec<u64> = list
                .entries
                .iter()
                .filter_map(|entry| match entry.told {
                    Told::Started(id, _) => Some(id),
                    _ => None,
                })
                .collect();
            list.entries.retain(|entry| !entry.finished);
            for entry in &mut list.entries {
                entry.told = Told::Nothing;
            }
            (shown, !list.entries.is_empty())
        };
        if !shown.is_empty()
            && let Some(host) = host()
        {
            for id in shown {
                host.finish(id);
            }
        }
        runs
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A host that notes what it is told, gives ids from 1 on, and does `within` in its first start.
    #[derive(Default)]
    struct Showing<'a> {
        told: RefCell<Vec<String>>,
        starts: std::cell::Cell<u64>,
        refuses: bool,
        within: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
    }

    impl ProgressHost for &Showing<'_> {
        fn start(&self, kind: ProgressKind, description: &str) -> Option<u64> {
            let id = self.starts.get() + 1;
            self.starts.set(id);
            self.note(format!("{id} {kind:?} {description}"));
            let within = self.within.take();
            if let Some(within) = within {
                within();
            }
            (!self.refuses).then_some(id)
        }

        fn update(&self, id: u64, done: f64) {
            self.note(format!("{id} {done}"));
        }

        fn finish(&self, id: u64) {
            self.note(format!("{id} finished"));
        }
    }

    impl Showing<'_> {
        fn note(&self, told: String) {
            self.told.borrow_mut().push(told);
        }

        /// What it was told as the notifier's progresses are.
        fn of(&self, notifier: &HostNotifier) -> Vec<String> {
            notifier.tell_progress(|| Some(self));
            self.told.take()
        }
    }

    #[test]
    fn a_host_is_told_each_progress_s_start_what_changed_of_it_and_its_end() {
        let notifier = HostNotifier::default();
        let host = Showing::default();
        let samples = notifier.start_progress(ProgressKind::StateRestoration, "Samples");
        let task = notifier.start_progress(ProgressKind::Task, "Task");
        drop(notifier.start_progress(ProgressKind::Task, "Over before the host is told"));
        assert_eq!(
            host.of(&notifier),
            ["1 StateRestoration Samples", "2 Task Task"]
        );
        assert!(host.of(&notifier).is_empty());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                samples.set(0.25);
                samples.set(0.5);
                samples.set(f64::NAN);
                task.set(-3.0);
            });
        });
        assert_eq!(host.of(&notifier), ["1 0.5"]);
        task.set(f64::INFINITY);
        drop(task);
        assert_eq!(host.of(&notifier), ["2 1", "2 finished"]);
        drop(samples);
        assert_eq!(host.of(&notifier), ["1 finished"]);
        assert!(notifier.progresses().lock().entries.is_empty());
    }

    #[test]
    fn a_host_that_takes_no_progress_is_asked_once_and_the_next_one_anew() {
        let notifier = HostNotifier::default();
        let refusing = Showing {
            refuses: true,
            ..Showing::default()
        };
        let task = notifier.start_progress(ProgressKind::Task, "Task");
        assert_eq!(refusing.of(&notifier), ["1 Task Task"]);
        task.set(0.5);
        assert!(refusing.of(&notifier).is_empty());

        let (first, second) = (Showing::default(), Showing::default());
        notifier.restart_progress(|| Some(&refusing));
        assert_eq!(first.of(&notifier), ["1 Task Task", "1 0.5"]);
        notifier.restart_progress(|| Some(&first));
        assert_eq!(first.told.take(), ["1 finished"]);
        assert_eq!(second.of(&notifier), ["1 Task Task", "1 0.5"]);
        notifier.restart_progress(|| Some(&second));
        assert_eq!(second.told.take(), ["1 finished"]);
        drop(task);
        assert!(
            notifier.progresses().lock().entries.is_empty(),
            "it shows in no host"
        );
    }

    #[test]
    fn a_host_may_end_or_change_and_the_plugin_finish_the_progress_within_its_start() {
        let notifier = HostNotifier::default();
        let mut task = Some(notifier.start_progress(ProgressKind::Task, "Task"));
        let ends = Showing::default();
        ends.within.replace(Some(Box::new(|| {
            notifier.restart_progress(|| None::<&Showing<'_>>);
        })));
        assert_eq!(ends.of(&notifier), ["1 Task Task", "1 finished"]);

        let drops = Showing::default();
        drops.within.replace(Some(Box::new(|| {
            task.take();
            // As its loop has the plugin's timer fire.
            notifier.tell_progress(|| Some(&ends));
        })));
        assert_eq!(drops.of(&notifier), ["1 Task Task", "1 finished"]);
        assert!(ends.told.take().is_empty(), "none starts twice");
        assert!(notifier.progresses().lock().entries.is_empty());
    }
}
