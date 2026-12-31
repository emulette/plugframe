//! What an editor's window knows of its size between frames, for `Frame::resize_refused`, `Frame::dragged` and
//! `Frame::resize_adjusted`.
//!
//! A size asked for reaches the window before the host answers: the window takes it, then baseview asks the host, and
//! puts the window back to the size it had if the host refuses. On macOS the window is told of that size again; on
//! Windows it is not, and a later frame finds the size it had. On Linux the host is asked first, and the window keeps
//! the size it has if it refuses. So a refusal is the host's answer, which the window's host callbacks note, and the
//! way back to the size before it is no drag; a drag is any other new size than the one the editor asked for. A host
//! that takes the size may give another, as one that fits it to the screen does, while it answers: a new size other
//! than the one asked for, before the frame after the answer, is the host's in its place.

use std::cell::Cell;

use egui::Vec2;

/// Who asked for the size the editor's window was last asked to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    /// The editor, with `Frame::resize`.
    Editor,
    /// The user, by the edges the editor draws over itself.
    Edges,
}

/// A size asked for that no frame has seen the host's answer to yet.
#[derive(Debug, Clone, Copy)]
struct Asked {
    asker: Asker,
    size: Vec2,
    /// The size the window had as it was asked.
    before: Vec2,
    /// The host took it.
    taken: bool,
}

/// What a frame learns of its size: as `Frame::resize_refused`, `Frame::dragged` and `Frame::resize_adjusted` say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Learnt {
    pub(crate) refused: bool,
    pub(crate) dragged: bool,
    pub(crate) adjusted: bool,
}

/// What an editor's window knows of its size between frames.
#[derive(Default)]
pub(crate) struct Sizing {
    asked: Cell<Option<Asked>>,
    /// The host refused the size the editor asked for, which no frame has said yet.
    refused: Cell<bool>,
    /// The size the window goes back to after the host refused the editor's.
    reverting: Cell<Option<Vec2>>,
    /// The size the last frame laid out, in logical pixels.
    drawn: Cell<Option<Vec2>>,
}

/// Whether two sizes in logical pixels are the same to the window, which rounds them to its pixels.
pub(crate) fn same(a: Vec2, b: Vec2) -> bool {
    (a - b).abs().max_elem() <= 0.5
}

impl Sizing {
    /// Notes that `asker` asks for `size` while the window is `before`.
    pub(crate) fn asking(&self, asker: Asker, size: Vec2, before: Vec2) {
        self.asked.set(Some(Asked {
            asker,
            size,
            before,
            taken: false,
        }));
    }

    /// Notes that the host took the size asked for: it may have given another meanwhile, which the next frame finds.
    pub(crate) fn accepted(&self) {
        if let Some(asked) = self.asked.get() {
            self.asked.set(Some(Asked {
                taken: true,
                ..asked
            }));
        }
    }

    /// The size asked for that the host has not answered, and the size the window had as it was asked.
    #[cfg(any(windows, test))]
    pub(crate) fn unanswered(&self) -> Option<(Vec2, Vec2)> {
        let asked = self.asked.get().filter(|asked| !asked.taken)?;
        Some((asked.size, asked.before))
    }

    /// Notes that the host refused the size asked for: the window goes back to the size it had. An edge drag the host
    /// refused is no refusal of the editor's, and the size the host keeps is the user's.
    pub(crate) fn refused(&self) {
        if let Some(asked) = self.asked.take()
            && asked.asker == Asker::Editor
        {
            self.refused.set(true);
            self.reverting.set(Some(asked.before));
        }
    }

    /// What a frame that lays out `size` logical pixels learns: whether the host refused the size the editor asked for,
    /// whether the size changed since the frame before other than as the editor asked, and whether that size is the
    /// host's in place of the one the editor asked for.
    pub(crate) fn frame(&self, size: Vec2) -> Learnt {
        let refused = self.refused.take();
        let unchanged = Learnt {
            refused,
            ..Learnt::default()
        };
        let changed = self
            .drawn
            .replace(Some(size))
            .is_some_and(|drawn| !same(drawn, size));
        if !changed {
            // An answer this frame finds the size as it was has had its size already.
            if self.asked.get().is_some_and(|asked| asked.taken) {
                self.asked.set(None);
            }
            return unchanged;
        }
        if self.reverting.take().is_some_and(|back| same(back, size)) {
            return unchanged;
        }
        let asked = self.asked.get();
        match asked {
            // The size the editor asked for, which it keeps asking for until the host answers.
            Some(asked) if asked.asker == Asker::Editor && same(asked.size, size) => {
                if asked.taken {
                    self.asked.set(None);
                }
                unchanged
            }
            _ => {
                self.asked.set(None);
                Learnt {
                    refused,
                    dragged: true,
                    adjusted: asked.is_some_and(|asked| asked.asker == Asker::Editor),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    const START: Vec2 = vec2(800.0, 600.0);
    const ASKED: Vec2 = vec2(1000.0, 700.0);

    fn learnt(refused: bool, dragged: bool, adjusted: bool) -> Learnt {
        Learnt {
            refused,
            dragged,
            adjusted,
        }
    }

    fn opened() -> Sizing {
        let sizing = Sizing::default();
        assert_eq!(sizing.frame(START), learnt(false, false, false));
        sizing
    }

    #[test]
    fn a_size_the_host_takes_is_neither_refused_nor_dragged() {
        // The window takes the size and draws it before the host answers.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        sizing.accepted();
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        // A drag after is the user's.
        assert_eq!(sizing.frame(vec2(900.0, 650.0)), learnt(false, true, false));
    }

    #[test]
    fn a_refusal_on_macos_puts_the_window_back_and_tells_the_next_frame() {
        // The window takes the size, draws it, and is put back and told so once the host refuses.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        sizing.refused();
        assert_eq!(sizing.frame(START), learnt(true, false, false));
        assert_eq!(sizing.frame(START), learnt(false, false, false));
    }

    #[test]
    fn a_refusal_on_windows_finds_the_size_before_in_a_later_frame() {
        // The window is told of the size asked for again, and put back without being told.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        sizing.refused();
        assert_eq!(sizing.frame(ASKED), learnt(true, false, false));
        assert_eq!(sizing.frame(START), learnt(false, false, false));
    }

    #[test]
    fn a_size_other_than_the_one_asked_for_while_the_host_answers_is_the_host_s() {
        // A host that gives another size before it answers, as the window is told of it within the request.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        assert_eq!(sizing.frame(vec2(900.0, 650.0)), learnt(false, true, true));
        assert_eq!(
            sizing.frame(vec2(900.0, 650.0)),
            learnt(false, false, false)
        );
    }

    #[test]
    fn a_size_the_host_gives_as_it_takes_the_one_asked_for_is_the_host_s() {
        // The host took the size, and gave the window another within the request: the frame after sees that one.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        sizing.accepted();
        assert_eq!(sizing.frame(vec2(900.0, 650.0)), learnt(false, true, true));
        // A drag after is the user's alone.
        assert_eq!(sizing.frame(vec2(950.0, 650.0)), learnt(false, true, false));
    }

    #[test]
    fn a_new_size_nobody_asked_for_is_dragged() {
        // The host's window's edges, or the host's own size.
        let sizing = opened();
        assert_eq!(sizing.frame(ASKED), learnt(false, true, false));
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
    }

    #[test]
    fn the_edges_the_editor_draws_drag_it() {
        let sizing = opened();
        sizing.asking(Asker::Edges, ASKED, START);
        assert_eq!(sizing.frame(ASKED), learnt(false, true, false));
        sizing.accepted();
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
    }

    #[test]
    fn an_edge_drag_the_host_refuses_leaves_the_user_the_size_it_keeps() {
        let sizing = opened();
        sizing.asking(Asker::Edges, ASKED, START);
        assert_eq!(sizing.frame(ASKED), learnt(false, true, false));
        sizing.refused();
        assert_eq!(sizing.frame(START), learnt(false, true, false));
    }

    #[test]
    fn a_window_of_its_own_takes_the_size_and_the_user_drags_it_later() {
        // No host answers: the window takes the size at once.
        let sizing = opened();
        sizing.asking(Asker::Editor, ASKED, START);
        sizing.accepted();
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
        assert_eq!(
            sizing.frame(vec2(1100.0, 700.0)),
            learnt(false, true, false)
        );
    }

    #[test]
    fn a_size_asked_for_is_unanswered_until_the_host_takes_or_refuses_it() {
        for answer in [Sizing::accepted, Sizing::refused] {
            let sizing = opened();
            assert_eq!(sizing.unanswered(), None);
            sizing.asking(Asker::Editor, ASKED, START);
            assert_eq!(sizing.unanswered(), Some((ASKED, START)));
            answer(&sizing);
            assert_eq!(sizing.unanswered(), None);
        }
    }

    #[test]
    fn a_size_within_half_a_pixel_is_the_one_asked_for() {
        // The window rounds the size to its pixels.
        let sizing = opened();
        sizing.asking(Asker::Editor, vec2(1000.4, 700.0), START);
        assert_eq!(sizing.frame(ASKED), learnt(false, false, false));
    }
}
