//! Hands the audio thread a value it cannot copy, as a sample or an impulse response loaded while it plays, and takes
//! back what it is done with, so that nothing is allocated or freed there.
//!
//! [`handover`] gives two ends: the plugin gives values through the [`Giver`], from any thread but the audio one, and
//! the processor takes the newest through the [`Taker`], as a [`Handed`], which goes back to the giver as it is
//! dropped.
//!
//! The plugin keeps the value it has now beside the giver, under a mutex the audio thread never takes. Each processor
//! starts from that value, with a pair of its own, whose giver replaces the last processor's:
//!
//! ```
//! use std::sync::{Arc, Mutex, PoisonError};
//!
//! use plugframe::handover::{Giver, Handed, Taker, handover};
//! use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup};
//!
//! type Sample = Arc<Vec<f32>>;
//!
//! #[derive(Default)]
//! struct Loaded {
//!     sample: Sample,
//!     giver: Option<Giver<Sample>>,
//! }
//!
//! struct Player {
//!     loaded: Mutex<Loaded>,
//! }
//!
//! impl Player {
//!     /// Plays `sample` from now on: called on the main thread or a worker's, once the sample is loaded.
//!     fn load(&self, sample: Vec<f32>) {
//!         let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
//!         loaded.sample = Arc::new(sample);
//!         if let Some(giver) = &loaded.giver {
//!             giver.give(Arc::clone(&loaded.sample));
//!         }
//!     }
//! }
//!
//! impl Plugin for Player {
//!     const NAME: &'static str = "Player";
//!     const VENDOR: &'static str = "Example";
//!     const VERSION: &'static str = "1.0.0";
//!     const PARAMETERS: &'static [Parameter] = &[];
//!     type Processor = Playing;
//!
//!     fn new() -> Self {
//!         Player { loaded: Mutex::default() }
//!     }
//!
//!     fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Playing, PluginError> {
//!         let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
//!         let (giver, taker) = handover();
//!         giver.give(Arc::clone(&loaded.sample));
//!         loaded.giver = Some(giver);
//!         Ok(Playing { taker, sample: None, position: 0 })
//!     }
//! }
//!
//! struct Playing {
//!     taker: Taker<Sample>,
//!     sample: Option<Handed<Sample>>,
//!     position: usize,
//! }
//!
//! impl Processor for Playing {
//!     fn process(&mut self, block: &mut Block<'_, '_>) {
//!         if let Some(sample) = self.taker.take() {
//!             // The one before goes back to the giver.
//!             self.sample = Some(sample);
//!             self.position = 0;
//!         }
//!         let Some(sample) = &self.sample else { return };
//!         let rest = sample.get(self.position..).unwrap_or_default();
//!         for channel in block.channels() {
//!             for (output, played) in channel.iter_mut().zip(rest) {
//!                 *output += played;
//!             }
//!         }
//!         self.position += block.frames();
//!     }
//!
//!     fn reset(&mut self) {
//!         self.position = 0;
//!     }
//! }
//! #
//! # use plugframe::testing::TestHost;
//! # use plugframe::{ProcessMode, Transport};
//! # let host = TestHost::<Player>::new();
//! # host.activate(48_000.0, 4, ProcessMode::Realtime).unwrap();
//! # host.plugin().load(vec![0.5; 3]);
//! # let (mut left, mut right) = ([0.0f32; 4], [0.0f32; 4]);
//! # host.process(&mut [&mut left, &mut right], Transport::default());
//! # assert_eq!((left, right), ([0.5, 0.5, 0.5, 0.0], [0.5, 0.5, 0.5, 0.0]));
//! # // The next processor starts from the value the plugin has.
//! # host.activate(48_000.0, 4, ProcessMode::Realtime).unwrap();
//! # host.process(&mut [&mut left, &mut right], Transport::default());
//! # assert_eq!(left, [1.0, 1.0, 1.0, 0.0]);
//! ```
//!
//! A value goes to the one processor that holds the taker: a plugin made as above leaves
//! `Plugin::PROCESSOR_PER_CHANNEL` off.

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, Ordering};

/// The two ends of a handover, with nothing given yet: the plugin's and its processor's.
///
/// What is left once both ends and every [`Handed`] are gone is freed by the last of them to go: a processor is dropped
/// on the main thread, and so are its taker and what it holds of the handed values.
pub fn handover<T: Send>() -> (Giver<T>, Taker<T>) {
    let shared = Arc::new(Shared {
        offered: AtomicPtr::new(ptr::null_mut()),
        used: AtomicPtr::new(ptr::null_mut()),
        values: PhantomData,
    });
    (
        Giver {
            shared: Arc::clone(&shared),
        },
        Taker { shared },
    )
}

/// The end that gives values to the audio thread, and frees them once it is done with them. It may be shared between
/// threads, the audio thread not among them.
pub struct Giver<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Giver<T> {
    /// Gives the audio thread `value`, in place of one it has not taken yet. Frees that one, and those the audio thread
    /// is done with. Allocates: never on the audio thread.
    pub fn give(&self, value: T) {
        let node = Box::into_raw(Box::new(Node {
            value,
            next: ptr::null_mut(),
        }));
        // In before anything is freed, so that a panic as a value drops cannot keep it from the audio thread.
        let untaken = self.shared.offered.swap(node, Ordering::AcqRel);
        self.collect();
        // SAFETY: a node offered came from `Box::into_raw` with no next, and swapping it out left it to this thread
        // alone.
        unsafe { free(untaken) };
    }

    /// Frees what the audio thread is done with, which waits for the next `give` otherwise. Never on the audio thread.
    pub fn collect(&self) {
        let used = self.shared.used.swap(ptr::null_mut(), Ordering::Acquire);
        // SAFETY: the used nodes came from `Box::into_raw`, each put on the list once, and swapping the list out left it
        // to this thread alone.
        unsafe { free(used) };
    }
}

impl<T> fmt::Debug for Giver<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Giver").finish_non_exhaustive()
    }
}

/// The audio thread's end, which a processor holds.
pub struct Taker<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Taker<T> {
    /// The newest value given since the last time, if any. Neither allocates, frees nor blocks.
    pub fn take(&mut self) -> Option<Handed<T>> {
        let node = self.shared.offered.swap(ptr::null_mut(), Ordering::Acquire);
        NonNull::new(node).map(|node| Handed {
            node,
            shared: Arc::clone(&self.shared),
        })
    }
}

impl<T> fmt::Debug for Taker<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Taker").finish_non_exhaustive()
    }
}

/// A value the audio thread took. Dropped, it goes back to the giver to be freed, also when kept beside its successor,
/// as for a crossfade between two impulse responses: while the taker or the giver lives, dropping it neither allocates,
/// frees nor blocks.
pub struct Handed<T> {
    /// A node from `Box::into_raw` that this alone refers to until it is dropped.
    node: NonNull<Node<T>>,
    shared: Arc<Shared<T>>,
}

// SAFETY: a handed value owns its node as a box does, and gives it to the thread that frees it: both send a `T`.
unsafe impl<T: Send> Send for Handed<T> {}

// SAFETY: a shared handed value gives a shared `T` and nothing else.
unsafe impl<T: Sync> Sync for Handed<T> {}

impl<T> Deref for Handed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        // SAFETY: the node lives, and nothing else refers to it, until this is dropped.
        unsafe { &self.node.as_ref().value }
    }
}

impl<T> DerefMut for Handed<T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as in `deref`; this is borrowed mutably.
        unsafe { &mut self.node.as_mut().value }
    }
}

impl<T: fmt::Debug> fmt::Debug for Handed<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, formatter)
    }
}

impl<T> Drop for Handed<T> {
    fn drop(&mut self) {
        let node = self.node.as_ptr();
        let mut head = self.shared.used.load(Ordering::Relaxed);
        loop {
            // SAFETY: the node is this one's alone until the exchange below puts it on the list. The giver only ever
            // takes the whole list, so a head that is still the same is the one to come next, whatever happened between.
            unsafe { (*node).next = head };
            match self.shared.used.compare_exchange_weak(
                head,
                node,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => return,
                Err(now) => head = now,
            }
        }
    }
}

/// A value on its way, and the next on the list of those used.
struct Node<T> {
    value: T,
    next: *mut Node<T>,
}

/// What both ends and the handed values share.
struct Shared<T> {
    /// The value given and not yet taken, boxed; null for none. Whoever swaps it out has it alone.
    offered: AtomicPtr<Node<T>>,
    /// The values the audio thread is done with, boxed, each pointing to the one before it; null for none. Any number
    /// wait here without room set aside for them.
    used: AtomicPtr<Node<T>>,
    /// Keeps the compiler from sharing it between threads whatever `T` is, as it would the pointers alone.
    values: PhantomData<*mut T>,
}

// SAFETY: it owns the values its lists hold, which another thread may then take or free: both send a `T`.
unsafe impl<T: Send> Send for Shared<T> {}

// SAFETY: threads that share it take whole nodes out by atomic exchanges, each node by one thread, and never refer to a
// value another thread may reach: they send `T`s, and share none.
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        let (offered, used) = (*self.offered.get_mut(), *self.used.get_mut());
        // SAFETY: the nodes came from `Box::into_raw`, no list shares one with another, and neither end nor a handed
        // value is left to refer to them.
        unsafe {
            free(offered);
            free(used);
        }
    }
}

/// Frees the list of nodes that starts at `node`, null for none. A panic as a value drops leaves the rest unfreed.
///
/// # Safety
///
/// Each node came from `Box::into_raw`, and nothing else refers to any of them.
unsafe fn free<T>(mut node: *mut Node<T>) {
    while !node.is_null() {
        // SAFETY: the caller passes nodes from `Box::into_raw` that nothing else refers to.
        let freed = unsafe { Box::from_raw(node) };
        node = freed.next;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    use std::thread::{self, ThreadId};

    use super::*;

    type Freed = Arc<Mutex<Vec<(u32, ThreadId)>>>;

    /// A number that notes, as it is dropped, the thread it is dropped on.
    struct Noting(u32, Freed);

    impl Drop for Noting {
        fn drop(&mut self) {
            self.1
                .lock()
                .expect("no test thread panicked while holding the lock")
                .push((self.0, thread::current().id()));
        }
    }

    /// The numbers freed so far, in order.
    fn numbers(freed: &Freed) -> Vec<u32> {
        freed
            .lock()
            .expect("no test thread panicked while holding the lock")
            .iter()
            .map(|&(number, _)| number)
            .collect()
    }

    #[test]
    fn the_newest_value_wins_and_the_giver_frees_the_one_not_taken() {
        let freed = Freed::default();
        let (giver, mut taker) = handover();
        assert!(taker.take().is_none());
        giver.give(Noting(1, Arc::clone(&freed)));
        giver.give(Noting(2, Arc::clone(&freed)));
        assert_eq!(numbers(&freed), [1]);
        let mut taken = taker.take().expect("a value was given");
        assert_eq!(taken.0, 2);
        taken.0 = 3;
        assert_eq!(taken.0, 3);
        assert!(taker.take().is_none(), "none given since");
    }

    #[test]
    fn values_taken_are_freed_on_the_giver_s_thread_however_many_are_held_at_once() {
        let freed = Freed::default();
        let (giver, mut taker) = handover();
        giver.give(Noting(1, Arc::clone(&freed)));
        let mut taker = thread::spawn(move || {
            let first = taker.take();
            assert!(first.is_some());
            (taker, first)
        })
        .join()
        .expect("the taker's thread took the first");
        giver.give(Noting(2, Arc::clone(&freed)));
        assert_eq!(numbers(&freed), [], "the first is still held");
        let taker = thread::spawn(move || {
            let second = taker.0.take();
            assert_eq!(second.as_ref().map(|second| second.0), Some(2));
            assert_eq!(taker.1.as_ref().map(|first| first.0), Some(1));
            drop((second, taker.1));
            taker.0
        })
        .join()
        .expect("the taker's thread held both");
        assert_eq!(numbers(&freed), [], "the taker frees none");
        giver.collect();
        let here = thread::current().id();
        let mut all = freed
            .lock()
            .expect("no test thread panicked while holding the lock")
            .clone();
        all.sort_by_key(|&(number, _)| number);
        assert_eq!(all, [(1, here), (2, here)]);
        drop(taker);
    }

    #[test]
    fn what_is_left_is_freed_by_the_last_to_go_whichever_end_goes_first() {
        // The order the giver, the taker and a value held go in.
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let freed = Freed::default();
            let (giver, mut taker) = handover();
            giver.give(Noting(1, Arc::clone(&freed)));
            let held = taker.take();
            giver.give(Noting(2, Arc::clone(&freed)));
            let (mut giver, mut taker, mut held) = (Some(giver), Some(taker), held);
            for (gone, part) in order.into_iter().enumerate() {
                assert_eq!(numbers(&freed), [], "{gone} gone of {order:?}");
                match part {
                    0 => drop(giver.take()),
                    1 => drop(taker.take()),
                    _ => drop(held.take()),
                }
            }
            let mut all = numbers(&freed);
            all.sort_unstable();
            assert_eq!(all, [1, 2], "{order:?}");
        }
    }

    #[test]
    fn every_value_given_is_freed_once_while_two_threads_give_and_take() {
        const GIVEN: usize = 20_000;

        /// Counts itself as it is dropped.
        struct Counted(usize, Arc<AtomicUsize>);

        impl Drop for Counted {
            fn drop(&mut self) {
                self.1.fetch_add(1, Ordering::Relaxed);
            }
        }

        let freed = Arc::new(AtomicUsize::new(0));
        let (giver, mut taker) = handover::<Counted>();
        let taking = thread::spawn(move || {
            let mut held: [Option<Handed<Counted>>; 2] = [None, None];
            let mut newest = 0;
            while newest < GIVEN {
                let Some(taken) = taker.take() else {
                    std::hint::spin_loop();
                    continue;
                };
                assert!(taken.0 > newest, "none comes twice or late");
                newest = taken.0;
                held.swap(0, 1);
                held[0] = Some(taken);
            }
        });
        for number in 1..=GIVEN {
            giver.give(Counted(number, Arc::clone(&freed)));
        }
        taking.join().expect("the taker's thread saw them in order");
        giver.collect();
        assert_eq!(freed.load(Ordering::Relaxed), GIVEN);
    }
}
