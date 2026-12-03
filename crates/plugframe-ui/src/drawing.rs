//! One frame at a time. A frame that asks for a new size resizes the window as it ends, and baseview tells the window of
//! the new size within that call: on macOS at once, and again with the size before when the host refuses it. Drawn
//! there, the new size's frame runs within the frame that asked, and an editor that asks for a size again in it, as one
//! whose size follows its view does, goes round within the call until the stack runs out: REAPER refuses a CLAP editor's
//! size, and the window goes back to the size before, which the editor asks to leave again. So no frame is drawn within
//! another: one asked for meanwhile is drawn after it, in a pass of its own.

use std::cell::Cell;

/// Whether a window is drawing a frame.
#[derive(Default)]
pub(crate) struct Drawing(Cell<bool>);

impl Drawing {
    /// Runs `draw` as the window's frame; `None`, without running it, while the window is drawing one already.
    pub(crate) fn frame<T>(&self, draw: impl FnOnce() -> T) -> Option<T> {
        if self.0.replace(true) {
            return None;
        }
        let _done = Done(&self.0);
        Some(draw())
    }
}

/// Ends the frame, whether it returned or panicked.
struct Done<'a>(&'a Cell<bool>);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window in a host that refuses every size, whose editor asks for a new size in each frame, as baseview on macOS
    /// runs them: the resize tells the window of the size asked for, and of the size before once the host refuses.
    #[derive(Default)]
    struct Refused {
        drawing: Drawing,
        size: Cell<u32>,
        /// How many frames run within one another now, and at most.
        depth: Cell<usize>,
        deepest: Cell<usize>,
        /// The frames asked for while one was drawn, for the next pass.
        redraws: Cell<usize>,
    }

    impl Refused {
        fn frame(&self) {
            let drawn = self.drawing.frame(|| {
                self.depth.set(self.depth.get() + 1);
                self.deepest.set(self.deepest.get().max(self.depth.get()));
                self.resize(self.size.get() + 1);
                self.depth.set(self.depth.get() - 1);
            });
            if drawn.is_none() {
                self.redraws.set(self.redraws.get() + 1);
            }
        }

        fn resize(&self, size: u32) {
            let before = self.size.replace(size);
            self.frame();
            self.size.set(before);
            self.frame();
        }
    }

    #[test]
    fn a_size_the_host_refuses_within_a_frame_is_drawn_after_it_not_in_it() {
        let window = Refused::default();
        window.frame();
        assert_eq!(window.deepest.get(), 1);
        assert_eq!(window.redraws.get(), 2, "both sizes ask for a frame");
        // The next pass draws once, and asks again: once a pass, the stack as it was.
        window.frame();
        assert_eq!(window.deepest.get(), 1);
    }

    #[test]
    fn a_frame_that_panicked_leaves_the_window_drawing_again() {
        let drawing = Drawing::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drawing.frame(|| panic!("{}", crate::errors::TEST_PANICS))
        }));
        assert!(panicked.is_err());
        assert_eq!(drawing.frame(|| 1), Some(1));
    }
}
