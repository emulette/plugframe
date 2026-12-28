//! What wakes an editor from another thread.

#[cfg(any(target_os = "macos", test))]
use std::cell::RefCell;
use std::fmt;
#[cfg(any(target_os = "macos", test))]
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

/// What asks the open window for a frame.
type Wake = Box<dyn Fn() + Send + Sync>;

/// The window a waker wakes, if one is open, and how many windows it was connected to before.
struct Slot {
    wake: Option<Wake>,
    connections: u64,
}

/// A window's connection to the waker, which only it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Connection(u64);

/// What asks a window for a frame from the thread the window is on.
#[cfg(any(target_os = "macos", test))]
struct OwnRedraw {
    /// Which waker it is for, by the address of what its clones share, and which of the waker's connections.
    waker: usize,
    connection: Connection,
    redraw: Rc<dyn Fn()>,
}

#[cfg(any(target_os = "macos", test))]
thread_local! {
    /// What asks this thread's windows for a frame on it, while they are connected: a window's own handle, which does not
    /// leave its thread, as the waker does.
    static OWN_REDRAWS: RefCell<Vec<OwnRedraw>> = const { RefCell::new(Vec::new()) };
}

/// Asks the editor's window for its next frame, from any thread. A thread that has something new for the editor to
/// show, as a decoder's or a network's, has it drawn as soon as the window's thread is free, rather than when the window
/// next looks for work, up to 16 ms later. `Frame::waker` gives it; a clone wakes the same editor.
///
/// It wakes the editor's window, in the host's view or of its own, whichever is open, a window opened again after the
/// host closed one included; the windows the editor opened beside it follow the editor as it draws. While no window is
/// open, waking does nothing. A frame asked for while the window is hidden is drawn as it shows. Waking takes a lock,
/// and on macOS allocates, which the audio thread does not do: there `EguiEditor::redraw_when` notices what the
/// processor handed over.
#[derive(Clone)]
pub struct Waker(Arc<Mutex<Slot>>);

impl Waker {
    /// A waker of no window yet.
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(Slot {
            wake: None,
            connections: 0,
        })))
    }

    /// Asks the editor's open window for its next frame; nothing while none is open.
    ///
    /// Each call posts the window a message, as the system's own input does: a thread calls it once for each new thing
    /// to show, as each picture a decoder has, not in a loop.
    pub fn wake(&self) {
        // The lock is held while the window is asked, so that a window closing waits for it to be done.
        let slot = self.slot();
        let Some(wake) = &slot.wake else {
            return;
        };
        #[cfg(any(target_os = "macos", test))]
        if let Some(redraw) = self.own_redraw(Connection(slot.connections)) {
            // On the window's own thread, which closes it: nothing is waited for.
            drop(slot);
            redraw();
            return;
        }
        wake();
    }

    /// Has `wake` ask the window that opened for frames from now on, in place of any window before.
    pub(crate) fn connect(&self, wake: impl Fn() + Send + Sync + 'static) -> Connection {
        let mut slot = self.slot();
        slot.connections += 1;
        slot.wake = Some(Box::new(wake));
        Connection(slot.connections)
    }

    /// Has a wake on this thread, the one the window of `connection` is on, ask the window with `redraw` in place of what
    /// `connect` took. On macOS baseview's waker asks at once there, and a frame being drawn forgets, as it ends, what was
    /// asked for within it other than through the window itself: a wake in the editor's update would be lost.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn redraw_here(&self, connection: Connection, redraw: impl Fn() + 'static) {
        OWN_REDRAWS.with_borrow_mut(|own| {
            own.push(OwnRedraw {
                waker: self.address(),
                connection,
                redraw: Rc::new(redraw),
            });
        });
    }

    /// What asks the window of `connection` for a frame on this thread, if the window is on it and gave it.
    #[cfg(any(target_os = "macos", test))]
    fn own_redraw(&self, connection: Connection) -> Option<Rc<dyn Fn()>> {
        // A thread that ends has none any more.
        OWN_REDRAWS
            .try_with(|own| {
                own.borrow()
                    .iter()
                    .find(|own| own.waker == self.address() && own.connection == connection)
                    .map(|own| Rc::clone(&own.redraw))
            })
            .ok()
            .flatten()
    }

    /// The address of what the waker and its clones share.
    #[cfg(any(target_os = "macos", test))]
    fn address(&self) -> usize {
        Arc::as_ptr(&self.0).addr()
    }

    /// Wakes nothing from now on, as the window of `connection` closes, unless a window opened since: once this
    /// returns, no thread asks the closed window for a frame. A host may open the editor's next window before it closes
    /// the last, which this leaves woken.
    pub(crate) fn disconnect(&self, connection: Connection) {
        #[cfg(any(target_os = "macos", test))]
        let _ = OWN_REDRAWS.try_with(|own| {
            own.borrow_mut()
                .retain(|own| own.waker != self.address() || own.connection != connection);
        });
        let mut slot = self.slot();
        if slot.connections == connection.0 {
            slot.wake = None;
        }
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for Waker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Waker").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    use super::*;

    const _: () = {
        const fn shared_across_threads<T: Send + Sync + Clone>() {}
        shared_across_threads::<Waker>();
    };

    #[test]
    fn a_waker_wakes_the_open_window_from_any_thread_and_nothing_once_it_closed() {
        let waker = Waker::new();
        // No window yet.
        waker.wake();
        let woken = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&woken);
        let connection = waker.connect(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        let clone = waker.clone();
        thread::scope(|scope| {
            scope.spawn(|| clone.wake());
            scope.spawn(|| clone.clone().wake());
        });
        assert_eq!(woken.load(Ordering::Relaxed), 2);
        waker.disconnect(connection);
        thread::scope(|scope| {
            scope.spawn(|| clone.wake());
        });
        assert_eq!(woken.load(Ordering::Relaxed), 2, "the window closed");
    }

    #[test]
    fn a_wake_on_the_window_s_thread_asks_the_window_itself() {
        let waker = Waker::new();
        let from_threads = Arc::new(AtomicUsize::new(0));
        let own = Rc::new(Cell::new(0));
        // The closed window's is asked no more, though the next is on the same thread.
        let closed = waker.connect(|| {});
        waker.redraw_here(closed, || panic!("the window closed"));
        let counted = Arc::clone(&from_threads);
        let connection = waker.connect(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        let counted = Rc::clone(&own);
        waker.redraw_here(connection, move || counted.set(counted.get() + 1));
        waker.disconnect(closed);
        // Another editor's window on the thread.
        let other = Waker::new();
        let others = other.connect(|| {});
        other.redraw_here(others, || panic!("another editor's window"));

        waker.clone().wake();
        assert_eq!((own.get(), from_threads.load(Ordering::Relaxed)), (1, 0));
        thread::scope(|scope| {
            scope.spawn(|| waker.wake());
        });
        assert_eq!((own.get(), from_threads.load(Ordering::Relaxed)), (1, 1));
        waker.disconnect(connection);
        waker.wake();
        assert_eq!((own.get(), from_threads.load(Ordering::Relaxed)), (1, 1));
        assert_eq!(Rc::strong_count(&own), 1, "the window's is let go of");
        other.disconnect(others);
    }

    #[test]
    fn a_window_opened_again_is_woken_by_the_wakers_given_before() {
        let waker = Waker::new();
        let given = waker.clone();
        let woken = Arc::new(AtomicUsize::new(0));
        let closed = waker.connect(|| {});
        waker.disconnect(closed);
        let counted = Arc::clone(&woken);
        waker.connect(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        given.wake();
        assert_eq!(woken.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_window_closing_after_the_next_opened_leaves_the_next_woken() {
        let waker = Waker::new();
        let woken = Arc::new(AtomicUsize::new(0));
        let first = waker.connect(|| {});
        let counted = Arc::clone(&woken);
        let next = waker.connect(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        waker.disconnect(first);
        waker.wake();
        assert_eq!(woken.load(Ordering::Relaxed), 1);
        waker.disconnect(next);
        waker.wake();
        assert_eq!(woken.load(Ordering::Relaxed), 1);
    }
}
