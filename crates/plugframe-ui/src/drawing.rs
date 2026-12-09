//! One frame at a time. A frame that asks for a new size resizes the window as it ends, and baseview tells the window of
//! the new size within that call: on macOS at once, and again with the size before when the host refuses it. Drawn
//! there, the new size's frame runs within the frame that asked, and an editor that asks for a size again in it, as one
//! whose size follows its view does, goes round within the call until the stack runs out: REAPER refuses a CLAP editor's
//! size, and the window goes back to the size before, which the editor asks to leave again. So no frame is drawn within
//! another: one asked for meanwhile is drawn after it, in a pass of its own.
//!
//! Each frame says how its passes went, as it returns: what a frame asked for runs after it is drawn, and a menu or a
//! dialog there waits for the user while the window draws frames of its own, so the outcome of a pass is the frame's
//! from the moment the pass is drawn, and nothing drawn later takes it.

use std::cell::Cell;

/// Which of a window's passes draws a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Pass {
    /// The frame the window was asked for.
    Asked,
    /// A frame asked for while that one was drawn, as for the size its resize brought, drawn after it.
    Missed,
}

/// A pass drawn: what its frame asked for, to be done once it is drawn, and whether the renderer drew it, which fails
/// the frame if it did not.
pub(crate) struct Drawn<D, E> {
    pub(crate) asked: D,
    pub(crate) rendered: Result<(), E>,
}

/// How a window's frame went.
#[derive(Debug, PartialEq)]
pub(crate) enum Framed<E> {
    /// The window was drawing a frame already: this one is noted as missed, and the window is to be asked for a frame
    /// after it.
    Missed,
    /// No pass drew anything, as while the window cannot be seen: it says nothing of whether frames draw.
    Skipped,
    /// The passes that drew drew whole.
    Drawn,
    /// A pass failed, with the error of the first that did.
    Failed(E),
}

impl<E> Framed<E> {
    /// The frame with `pass` drawn, if it drew, after what it asked for is done with `follow`; a frame whose pass
    /// failed fails, and keeps the first failure.
    fn with<D>(self, pass: Option<Drawn<D, E>>, follow: impl Fn(D)) -> Self {
        let Some(Drawn { asked, rendered }) = pass else {
            return self;
        };
        let framed = match (self, rendered) {
            (Self::Failed(first), _) => Self::Failed(first),
            (_, Err(failed)) => Self::Failed(failed),
            (_, Ok(())) => Self::Drawn,
        };
        follow(asked);
        framed
    }
}

/// Whether a window is drawing a frame, and whether one was asked for meanwhile.
#[derive(Default)]
pub(crate) struct Drawing {
    drawing: Cell<bool>,
    missed: Cell<bool>,
}

impl Drawing {
    /// Draws the window's frame with `draw`, which draws nothing and gives `None` while the frame is not to be drawn,
    /// and has `follow` do what it asked for, then draws once more, as `Pass::Missed`, if a frame was asked for while
    /// it was drawn, and follows that one too. `follow` runs outside the frame, so that a window drawn while it waits,
    /// as for a menu, draws, and it runs for a pass the renderer failed as well: a click that opened a menu is spent
    /// whether or not its frame showed. While the window is drawing a frame, it draws none and gives `Framed::Missed`:
    /// the frame is noted as missed, and the window is to be asked for a frame after this one.
    pub(crate) fn frame<D, E>(
        &self,
        draw: impl Fn(Pass) -> Option<Drawn<D, E>>,
        follow: impl Fn(D),
    ) -> Framed<E> {
        let Some(asked) = self.drawn(|| draw(Pass::Asked)) else {
            self.missed.set(true);
            return Framed::Missed;
        };
        let mut framed = Framed::Skipped.with(asked, &follow);
        if self.missed.take()
            && let Some(missed) = self.drawn(|| draw(Pass::Missed))
        {
            framed = framed.with(missed, &follow);
        }
        framed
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

    /// A pass drawn, its frame asking for `asked`, the renderer giving `rendered`.
    fn drawn<D, E>(asked: D, rendered: Result<(), E>) -> Option<Drawn<D, E>> {
        Some(Drawn { asked, rendered })
    }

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
            let framed = self.drawing.frame(
                |pass| {
                    self.depth.set(self.depth.get() + 1);
                    self.deepest.set(self.deepest.get().max(self.depth.get()));
                    self.drawn.borrow_mut().push((pass, self.size.get()));
                    self.resize(self.size.get() + 1);
                    self.depth.set(self.depth.get() - 1);
                    drawn::<_, Infallible>((), Ok(()))
                },
                |()| {},
            );
            if framed == Framed::Missed {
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
        let passes = RefCell::new(Vec::new());
        let followed = Cell::new(0);
        let framed = drawing.frame(
            |pass| {
                passes.borrow_mut().push(pass);
                drawn::<_, Infallible>(pass, Ok(()))
            },
            |_| followed.set(followed.get() + 1),
        );
        assert_eq!(framed, Framed::Drawn);
        assert_eq!(*passes.borrow(), [Pass::Asked]);
        assert_eq!(followed.get(), 1);
    }

    #[test]
    fn a_frame_the_renderer_failed_does_what_it_asked_for_and_fails() {
        let drawing = Drawing::default();
        let followed = Cell::new(false);
        let failed = drawing.frame(|_| drawn((), Err("lost")), |()| followed.set(true));
        assert_eq!(failed, Framed::Failed("lost"));
        assert!(followed.get(), "what it asked for is done all the same");
        assert_eq!(
            drawing.frame(|_| drawn::<_, &str>((), Ok(())), |()| {}),
            Framed::Drawn
        );
    }

    #[test]
    fn a_frame_fails_when_either_pass_fails_with_the_first_failure() {
        let drawing = Drawing::default();
        // The first pass asks for a frame meanwhile, as a resize does, which is drawn as the second.
        let frame = |asked: Result<(), &'static str>, missed: Result<(), &'static str>| {
            drawing.frame(
                |pass| match pass {
                    Pass::Asked => {
                        assert_eq!(
                            drawing.frame(|_| drawn::<_, &str>((), Ok(())), |()| {}),
                            Framed::Missed
                        );
                        drawn((), asked)
                    }
                    Pass::Missed => drawn((), missed),
                },
                |()| {},
            )
        };
        assert_eq!(frame(Ok(()), Ok(())), Framed::Drawn);
        assert_eq!(frame(Err("asked"), Ok(())), Framed::Failed("asked"));
        assert_eq!(frame(Ok(()), Err("missed")), Framed::Failed("missed"));
        assert_eq!(
            frame(Err("asked"), Err("missed")),
            Framed::Failed("asked"),
            "the first failure is the frame's"
        );
    }

    #[test]
    fn a_frame_drawn_while_what_another_asked_for_waits_has_its_own_outcome() {
        let drawing = Drawing::default();
        // A menu the frame asked for waits for the user, and the window draws a frame meanwhile.
        let inner = RefCell::new(None);
        let frame = |outer: Result<(), &'static str>, meanwhile: Result<(), &'static str>| {
            drawing.frame(
                |_| drawn((), outer),
                |()| {
                    *inner.borrow_mut() = Some(drawing.frame(|_| drawn((), meanwhile), |()| {}));
                },
            )
        };
        assert_eq!(frame(Err("outer"), Ok(())), Framed::Failed("outer"));
        assert_eq!(inner.take(), Some(Framed::Drawn));
        assert_eq!(frame(Ok(()), Err("meanwhile")), Framed::Drawn);
        assert_eq!(inner.take(), Some(Framed::Failed("meanwhile")));
    }

    #[test]
    fn a_frame_not_drawn_is_skipped_and_follows_nothing() {
        let drawing = Drawing::default();
        let followed = Cell::new(false);
        let framed = drawing.frame(|_| None::<Drawn<(), ()>>, |()| followed.set(true));
        assert_eq!(framed, Framed::Skipped);
        assert!(!followed.get());
    }

    #[test]
    fn a_frame_that_panicked_leaves_the_window_drawing_again_and_no_failure_behind() {
        let drawing = Drawing::default();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drawing.frame(
                |_| -> Option<Drawn<(), Infallible>> { panic!("{}", crate::errors::TEST_PANICS) },
                |()| {},
            )
        }));
        assert!(panicked.is_err());
        let followed_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            drawing.frame(
                |_| drawn((), Err("lost")),
                |()| panic!("{}", crate::errors::TEST_PANICS),
            )
        }));
        assert!(followed_panicked.is_err());
        assert_eq!(
            drawing.frame(|_| drawn::<_, &str>(1, Ok(())), |_| {}),
            Framed::Drawn,
            "the failure went with the frame that panicked"
        );
    }
}
