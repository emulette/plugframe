//! Counts the allocations and frees code makes on the thread that runs it, for the audio thread's promise to make none.
//! Make [`CountingAllocator`] the global allocator of a test binary, so that it sees the plugin's code, which the
//! binary links, and run the processing in [`allocator_calls`]:
//!
//! ```
//! #[global_allocator]
//! static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;
//!
//! # fn main() {
//! let mut samples = vec![0.5f32; 512];
//! let calls = plugframe::audit::allocator_calls(|| samples.iter_mut().for_each(|sample| *sample *= 0.5));
//! assert_eq!(calls, 0);
//! let allocation_and_free = plugframe::audit::allocator_calls(|| drop(std::hint::black_box(vec![0u8; 16])));
//! assert_eq!(allocation_and_free, 2);
//! # }
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    // Each thread's own, so that threads counting at the same time, as tests do, do not count each other's calls.
    static CALLS: Cell<u64> = const { Cell::new(0) };
}

/// The system allocator, counting the calls made on a thread while it is counting.
pub struct CountingAllocator;

fn count() {
    if COUNTING.get() {
        CALLS.set(CALLS.get() + 1);
    }
}

// SAFETY: every call is passed unchanged to the system allocator.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller's guarantees for `alloc` hold for the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count();
        // SAFETY: `pointer` was allocated by the system allocator with `layout`.
        unsafe { System.dealloc(pointer, layout) }
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count();
        // SAFETY: `pointer` was allocated by the system allocator with `layout`.
        unsafe { System.realloc(pointer, layout, size) }
    }
}

/// The allocations, reallocations and frees `run` makes on this thread, while [`CountingAllocator`] is the global
/// allocator.
pub fn allocator_calls(run: impl FnOnce()) -> u64 {
    let before = CALLS.get();
    COUNTING.set(true);
    run();
    COUNTING.set(false);
    CALLS.get() - before
}
