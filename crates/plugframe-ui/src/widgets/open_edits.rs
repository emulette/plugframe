//! The drags open on a window's widgets, whose edits end with the widget: a widget ends its own as it is drawn after the
//! drag, which one no longer drawn, or whose window closed, is not.

use std::cell::RefCell;

use egui::{Context, Id, Ui};
use plugframe::EditorContext;

use super::Grip;
use crate::frame::Frame;

/// A widget drawn with an edit open as its frame began or as it was drawn.
pub(crate) struct DrawnEdit {
    /// Under which egui's memory keeps the widget's grip.
    pub(super) id: Id,
    /// The parameters its edit is of.
    pub(super) indices: Vec<usize>,
    /// The edit goes on after the widget was drawn.
    pub(super) is_open: bool,
}

/// An edit a widget began and has not ended.
struct OpenEdit {
    id: Id,
    indices: Vec<usize>,
    context: EditorContext,
}

impl OpenEdit {
    /// Tells the host the end of the edit, a pad's of both parameters in one step, as the pad does.
    fn end(self) {
        match self.indices[..] {
            [index] => self.context.end(index),
            ref indices => self.context.together(|context| {
                for &index in indices {
                    context.end(index);
                }
            }),
        }
    }
}

/// The edits open on the widgets of one window, which end as this is dropped with the window.
#[derive(Default)]
pub(crate) struct OpenEdits(RefCell<Vec<OpenEdit>>);

impl OpenEdits {
    /// Takes up the edits `frame`, drawn with `egui`, left open, and ends those of widgets it did not draw. A pass egui
    /// lays out again, as it does for a widget that asks, may leave a widget out that the next one draws.
    pub(crate) fn follow<S: 'static>(&self, egui: &Context, frame: &Frame<'_, S>) {
        let drawn = frame.take_drawn_edits();
        let lays_out_again = egui.will_discard();
        let (kept, missing): (Vec<_>, Vec<_>) = self
            .0
            .take()
            .into_iter()
            .filter(|open| drawn.iter().all(|edit| edit.id != open.id))
            .partition(|_| lays_out_again);
        let still_open = drawn
            .into_iter()
            .filter(|edit| edit.is_open)
            .map(|edit| OpenEdit {
                id: edit.id,
                indices: edit.indices,
                context: frame.context().clone(),
            });
        self.0.replace(kept.into_iter().chain(still_open).collect());
        for edit in missing {
            // Drawn again, the widget has no edit left to end.
            let mut grip = Grip::of(egui, edit.id);
            grip.edits = false;
            grip.keep(egui, edit.id);
            edit.end();
        }
    }
}

impl Drop for OpenEdits {
    fn drop(&mut self) {
        for edit in self.0.take() {
            edit.end();
        }
    }
}

/// `update`, the edits its widgets leave open ended with them, and with the window that lays it out, which drops it.
pub(crate) fn ending_edits<S: 'static>(
    mut update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
) -> impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static {
    let open = OpenEdits::default();
    move |ui, state, frame| {
        update(ui, state, frame);
        open.follow(ui.ctx(), frame);
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
    use plugframe::testing::HostEdit::{Begin, End, FinishGroup, StartGroup};
    use plugframe::testing::{HostEdit, RecordingHost};
    use plugframe::{HostEdits, Param, Parameter, Parameters, Range};

    use super::super::{slider, xy_pad};
    use super::*;
    use crate::frame::AskedPopup;

    const RANGE: Range = Range::Linear {
        min: 0.0,
        max: 100.0,
    };
    const LIST: [Parameter; 2] = [
        Parameter::new("width", "Width", RANGE, 50.0),
        Parameter::new("depth", "Depth", RANGE, 25.0),
    ];
    const SIZE: egui::Vec2 = vec2(400.0, 100.0);
    /// On the slider's rail, and on the pad.
    const ON_WIDGET: Pos2 = pos2(30.0, 10.0);

    /// What the popup tried shows.
    #[derive(Clone, Copy, PartialEq)]
    enum Shown {
        Slider,
        Pad,
        Nothing,
    }

    /// A popup an editor opened, drawn frame by frame.
    struct Tried {
        egui: Context,
        host: Rc<RecordingHost>,
        context: EditorContext,
        popup: Option<AskedPopup<Shown>>,
        shown: Shown,
    }

    impl Tried {
        fn new(shown: Shown) -> Self {
            let host = Rc::new(RecordingHost::default());
            let mut tried = Self {
                egui: Context::default(),
                context: EditorContext::new(
                    Arc::new(Parameters::new(&LIST)),
                    Rc::clone(&host) as Rc<dyn HostEdits>,
                ),
                host,
                popup: None,
                shown,
            };
            tried.open();
            tried
        }

        /// Opens the popup, in a window of its own.
        fn open(&mut self) {
            self.egui = Context::default();
            let mut editor = Frame::detached(&self.context, SIZE);
            editor.open_popup(Rect::NOTHING, SIZE, |ui, shown: &mut Shown, frame| {
                let [x, y] = [0, 1].map(|index| Param::new(&LIST, index));
                match shown {
                    Shown::Slider => drop(slider(ui, frame, x)),
                    Shown::Pad => drop(xy_pad(ui, frame, x, y, vec2(120.0, 90.0))),
                    Shown::Nothing => {}
                }
            });
            self.popup = editor.take_popup();
            self.frame(Vec::new());
        }

        fn close(&mut self) {
            self.popup = None;
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
                events,
                ..RawInput::default()
            };
            let popup = self.popup.as_mut().expect("the test opened the popup");
            let mut output = self.egui.run_ui(input, |ui| {
                let mut frame = Frame::detached(&self.context, SIZE);
                popup.update(ui, &mut self.shown, &mut frame);
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
        }

        fn button(&mut self, pressed: bool) {
            self.frame(vec![
                Event::PointerMoved(ON_WIDGET),
                Event::PointerButton {
                    pos: ON_WIDGET,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }

        /// The begins, the ends and the groups the host was told since the last time.
        fn told(&self) -> Vec<HostEdit> {
            let mut edits = self.host.take();
            edits.retain(|edit| !matches!(edit, HostEdit::Perform(..)));
            edits
        }
    }

    #[test]
    fn a_popup_closed_amid_a_drag_ends_its_edit() {
        let mut tried = Tried::new(Shown::Slider);
        for _ in 0..2 {
            tried.button(true);
            assert_eq!(tried.told(), [Begin(0)]);
            tried.close();
            assert_eq!(tried.told(), [End(0)]);
            // The next drag of the parameter is an edit of its own.
            tried.open();
        }

        let mut tried = Tried::new(Shown::Pad);
        tried.button(true);
        assert_eq!(tried.told(), [StartGroup, Begin(0), Begin(1), FinishGroup]);
        tried.close();
        assert_eq!(tried.told(), [StartGroup, End(0), End(1), FinishGroup]);
    }

    #[test]
    fn a_widget_no_longer_drawn_amid_its_drag_ends_its_edit_once() {
        for (shown, ended) in [
            (Shown::Slider, vec![End(0)]),
            (Shown::Pad, vec![StartGroup, End(0), End(1), FinishGroup]),
        ] {
            let mut tried = Tried::new(shown);
            tried.button(true);
            tried.told();
            tried.shown = Shown::Nothing;
            tried.frame(Vec::new());
            assert_eq!(tried.told(), ended);
            // Released while it is away, drawn again, and closed.
            tried.button(false);
            tried.shown = shown;
            tried.frame(Vec::new());
            tried.close();
            assert_eq!(tried.told(), []);
        }
    }

    #[test]
    fn a_drag_released_on_its_widget_ends_its_edit_once() {
        let mut tried = Tried::new(Shown::Slider);
        tried.button(true);
        tried.frame(Vec::new());
        tried.button(false);
        assert_eq!(tried.told(), [Begin(0), End(0)]);
        tried.frame(Vec::new());
        tried.close();
        assert_eq!(tried.told(), []);
    }
}
