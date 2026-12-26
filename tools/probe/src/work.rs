//! What the editor's Work button starts: a thread that stands for a plugin's own, as one that reads samples, whose
//! progress the host shows. It ends with the plugin, as a host may unload the plugin meanwhile.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use plugframe::{HostNotifier, ProgressKind};

/// How long the work takes, and in how many steps it says how much is done.
const TIME: Duration = Duration::from_secs(3);
const STEPS: u32 = 30;

/// The threads at work, ended as this is dropped.
#[derive(Default)]
pub struct Work {
    /// Whether the plugin is going, which wakes the threads.
    ends: Arc<(Mutex<bool>, Condvar)>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Work {
    /// Starts a thread that works for `TIME`, its progress shown through `notifier`.
    pub fn start(&self, notifier: HostNotifier) {
        let ends = Arc::clone(&self.ends);
        let started = std::thread::Builder::new()
            .name("probe-work".to_owned())
            .spawn(move || {
                let progress = notifier.start_progress(ProgressKind::Task, "Probe at work");
                let (ends, woken) = &*ends;
                let mut ending = ends.lock().unwrap_or_else(PoisonError::into_inner);
                for step in 1..=STEPS {
                    ending = woken
                        .wait_timeout_while(ending, TIME / STEPS, |ending| !*ending)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                    if *ending {
                        return;
                    }
                    progress.set(f64::from(step) / f64::from(STEPS));
                }
                log::info!("the probe's work is done");
            });
        match started {
            Ok(thread) => {
                log::info!("the probe is at work");
                let mut threads = self.threads.lock().unwrap_or_else(PoisonError::into_inner);
                threads.retain(|thread| !thread.is_finished());
                threads.push(thread);
            }
            Err(error) => log::warn!("the probe's work did not start: {error}"),
        }
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let (ends, woken) = &*self.ends;
        *ends.lock().unwrap_or_else(PoisonError::into_inner) = true;
        woken.notify_all();
        let threads = self
            .threads
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        for thread in threads.drain(..) {
            // One that panicked is over as well.
            let _ = thread.join();
        }
    }
}
