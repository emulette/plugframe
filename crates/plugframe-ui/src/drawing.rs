//! One frame at a time. A frame that asks for a new size resizes the window as it ends, and baseview tells the window of
//! the new size within that call: on macOS at once, and again with the size before when the host refuses it. Drawn
//! there, the new size's frame runs within the frame that asked, and an editor that asks for a size again in it, as one
//! whose size follows its view does, goes round within the call until the stack runs out: REAPER refuses a CLAP editor's
//! size, and the window goes back to the size before, which the editor asks to leave again. So no frame is drawn within
//! another: one asked for meanwhile is drawn after it, in a pass of its own.

use std::cell::Cell;

/// Which of a window's passes draws a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pass {
    /// The frame the window was asked for.
    Asked,
    /// A frame asked for while that one was drawn, as for the size its resize brought, drawn after it.
    Missed,
}

/// Whether a window is drawing a frame, and whether one was asked for meanwhile.
#[derive(Default)]
pub(crate) struct Drawing {
    drawing: Cell<bool>,
    missed: Cell<bool>,
}

impl Drawing {
    /// Draws the window's frame with `draw` and has `follow` do what it asked for, then draws once more, as
    /// `Pass::Missed`, if a frame was asked for while it was drawn, and follows that one too. `follow` runs outside the
    /// frame, so that a window drawn while it waits, as for a menu, draws. While the window is drawing a frame, it draws
    /// none and answers false: the frame is noted as missed, and the window is to be asked for a frame after this one.
    pub(crate) fn frame<D, E>(
        &self,
        draw: impl Fn(Pass) -> Result<D, E>,
        follow: impl Fn(D),
    ) -> Result<bool, E> {
        let Some(drawn) = self.drawn(|| draw(Pass::Asked)) else {
            self.missed.set(true);
            return Ok(false);
        };
        follow(drawn?);
        if self.missed.take()
            && let Some(drawn) = self.drawn(|| draw(Pass::Missed))
        {
            follow(drawn?);
        }
        Ok(true)
    }

    /// Runs `draw` as the window's frame; `None`, without running it, while the window is drawing one already.
    fn drawn<T>(&self, draw: impl FnOnce() -> T) -> Option<T> {
        if self.drawing.replace(true) {
            return None;
        }
        let _done = Done(&self.drawing);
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
    use std::cell::RefCell;
    use std::convert::Infallible;

    use super::*;

    /// A window in a host that refuses every size, whose editor asks for a new size in each frame, as baseview on macOS
    /// runs them: the resize tells the window of the size asked for, and of the size before once the host refuses.
    #[derive(Default)]
    struct Refused {
        drawing: Drawing,
        size: Cell<u32>,
        /// How many frames are being drawn within one another now, and at most.
        depth: Cell<usize>,
        deepest: Cell<usize>,
        /// The passes drawn, with the size each was drawn at.
        drawn: RefCell<Vec<(Pass, u32)>>,
        /// How many times the window was asked for a frame after the one drawn.
        asked_again: Cell<usize>,
    }

    impl Refused {
        fn frame(&self) {
            let drawn = self.drawing.frame(
                |pass| {
                    self.depth.set(self.depth.get() + 1);
                    self.deepest.set(self.deepest.get().max(self.depth.get()));
                    self.drawn.borrow_mut().push((pass, self.size.get()));
                    self.resize(self.size.get() + 1);
                    self.depth.set(self.depth.get() - 1);
                    Ok::<_, Infallible>(())
                },
                |()| {},
            );
            if drawn == Ok(false) {
                self.asked_again.set(self.asked_again.get() + 1);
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
        assert_eq!(
            *window.drawn.borrow(),
            [(Pass::Asked, 0), (Pass::Missed, 0)],
            "the frame missed is drawn once, after the frame, at the size the host left"
        );
        assert_eq!(
            window.asked_again.get(),
            4,
            "each pass's two sizes ask for a frame"
        );
        // The next frame draws and asks again: once a pass, the stack as it was.
        window.frame();
        assert_eq!(window.deepest.get(), 1);
        assert_eq!(window.drawn.borrow().len(), 4);
    }

    #[test]
    fn a_frame_nothing_asked_for_meanwhile_is_drawn_once() {
        let drawing = Drawing::default();
        let drawn = RefCell::new(Vec::new());
        let followed = Cell::new(0);
        let frame = drawing.frame(
            |pass| {
                drawn.borrow_mut().push(pass);
                Ok::<_, Infallible>(pass)
            },
            |_| followed.set(followed.get() + 1),
        );
        assert_eq!(frame, Ok(true));
        assert_eq!(*drawn.borrow(), [Pass::Asked]);
        assert_eq!(followed.get(), 1);
    }

    #[test]
    fn a_frame_that_failed_is_not_followed_and_the_window_draws_again() {
        let drawing = Drawing::default();
        let followed = Cell::new(false);
        let failed = drawing.frame(|_| Err::<(), _>(()), |()| followed.set(true));
        assert_eq!(failed, Err(()));
        assert!(!followed.get());
        assert_eq!(drawing.frame(|_| Ok::<_, ()>(()), |()| {}), Ok(true));
    }

    #[test]
    fn a_frame_that_panicked_leaves_the_window_drawing_again() {
        let drawing = Drawing::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drawing.frame(
                |_| -> Result<(), Infallible> { panic!("{}", crate::errors::TEST_PANICS) },
                |()| {},
            )
        }));
        assert!(panicked.is_err());
        assert_eq!(drawing.frame(|_| Ok::<_, Infallible>(1), |_| {}), Ok(true));
    }
}
