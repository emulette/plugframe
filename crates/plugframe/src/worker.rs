//! A worker thread for a plugin that does its work off the audio thread: it runs a task every few milliseconds, more
//! often while the task says it is busy, until the worker is dropped, which waits for the thread to end: a thread left
//! running would outlive the plugin, and its code once the host unloads it. A panic in the task ends the thread,
//! logged by the panic hook.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::{errors, panics};

/// A thread running a plugin's task off the audio thread, until the worker is dropped.
pub struct Worker {
    stop: Arc<AtomicBool>,
    /// The thread runs its task: until stopped, or until the task panics, which ends it.
    running: Arc<AtomicBool>,
    /// Taken as the worker is dropped.
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts a thread named `name` that runs `task` every `busy` while it returns true, every `idle` while it returns
    /// false, until the worker is dropped.
    ///
    /// # Errors
    ///
    /// The system's error where it starts no thread, as where it has no room for another: a plugin's `processor` gives
    /// it back to the host with `?`, which refuses to activate the instance. `io::ErrorKind::InvalidInput` for a
    /// `name` with a nul, which a thread's name cannot hold.
    pub fn spawn(
        name: &str,
        busy: Duration,
        idle: Duration,
        mut task: impl FnMut() -> bool + Send + 'static,
    ) -> io::Result<Self> {
        if name.contains('\0') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                errors::WORKER_NAME_NUL,
            ));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let running = Arc::new(AtomicBool::new(true));
        let still_running = Arc::clone(&running);
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    let Some(busy_now) = panics::caught(None, || Some(task())) else {
                        break;
                    };
                    thread::park_timeout(if busy_now { busy } else { idle });
                }
                still_running.store(false, Ordering::Release);
            })?;
        Ok(Self {
            stop,
            running,
            thread: Some(thread),
        })
    }

    /// Whether the thread still runs its task, for whoever waits on it, as an offline render waiting for room in a
    /// ring does.
    pub fn running(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.running)
    }

    /// Wakes the thread to run its task now.
    pub fn wake(&self) {
        if let Some(thread) = &self.thread {
            thread.thread().unpark();
        }
    }
}

impl Drop for Worker {
    /// Stops the thread, waking it, and waits for it to end.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            // A thread its task's panic ended has ended already.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    #[test]
    fn a_name_with_a_nul_starts_no_thread() {
        let error = Worker::spawn("a\0b", Duration::ZERO, Duration::ZERO, || false).err();
        assert_eq!(
            error.map(|error| error.kind()),
            Some(io::ErrorKind::InvalidInput)
        );
    }

    #[test]
    fn the_task_runs_until_stopped_and_a_panic_ends_the_thread() {
        let runs = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&runs);
        let worker = Worker::spawn(
            "test",
            Duration::from_millis(1),
            Duration::from_millis(1),
            move || {
                counted.fetch_add(1, Ordering::Relaxed) < 3 || panic!("{}", errors::TEST_PANICS)
            },
        )
        .unwrap();
        let running = worker.running();
        while running.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(runs.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn dropping_the_worker_ends_its_thread() {
        let worker = Worker::spawn(
            "test",
            Duration::from_secs(60),
            Duration::from_secs(60),
            || false,
        )
        .unwrap();
        let running = worker.running();
        drop(worker);
        assert!(!running.load(Ordering::Acquire));
    }
}
