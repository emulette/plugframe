//! Counts the allocations and frees code makes on the thread that runs it, for the audio thread's promise to make none.
//! Make [`CountingAllocator`] the global allocator of a test binary, so that it sees the plugin's code, which the
//! binary links, and run the processing in [`allocator_calls`]:
//!
//! ```ignore
//! #[global_allocator]
//! static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}

static CALLS: AtomicU64 = AtomicU64::new(0);

/// The system allocator, counting the calls made on a thread while it is counting.
pub struct CountingAllocator;

fn count() {
    if COUNTING.get() {
        CALLS.fetch_add(1, Ordering::Relaxed);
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
    let before = CALLS.load(Ordering::Relaxed);
    COUNTING.set(true);
    run();
    COUNTING.set(false);
    CALLS.load(Ordering::Relaxed) - before
}
