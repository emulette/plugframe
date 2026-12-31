//! What is typed after a paste while the clipboard is read. On Linux the program that copied gives the text, and may
//! take its time: the keys and the composed text that come meanwhile wait for it, so that a field gets all in the order
//! it was typed, as "x" after the text pasted, and Tab or Enter leaves the field once it has it.

use std::collections::VecDeque;
use std::mem;

use egui::{Event, Id};

/// Something typed, for egui.
enum Typed {
    /// A paste whose text the clipboard is still read for.
    Paste,
    Event(Event),
}

/// The pastes on their way and what was typed after the first of them.
#[derive(Default)]
pub(super) struct Pasting {
    waiting: VecDeque<Typed>,
    /// How many of the window's events since its last frame came before the last of `waiting`.
    before: usize,
    /// The clipboard is being read.
    reading: bool,
    /// The widget that had the focus while the first of `waiting` was a paste, if it is known: egui moves the focus by
    /// the keys given to it, and tells in the frame after.
    field: Option<Option<Id>>,
}

impl Pasting {
    /// Takes a paste typed after `events`, those of the window since its last frame, while the widget `focused` has the
    /// focus: whether the clipboard is to be read for it. A read under way is for this one too.
    pub(super) fn paste(&mut self, events: &mut Vec<Event>, focused: Option<Id>) -> bool {
        self.hold(events, focused);
        self.waiting.push_back(Typed::Paste);
        self.field = self.is_held_up().then_some(focused);
        !mem::replace(&mut self.reading, true)
    }

    /// Takes the clipboard's text, none where it holds none: what waited for it goes to the next frames.
    pub(super) fn answered(
        &mut self,
        text: Option<&str>,
        events: &mut Vec<Event>,
        focused: Option<Id>,
    ) {
        self.hold(events, focused);
        self.reading = false;
        self.waiting = mem::take(&mut self.waiting)
            .into_iter()
            .filter_map(|typed| match typed {
                Typed::Paste => text.map(|text| Typed::Event(Event::Paste(text.to_owned()))),
                typed @ Typed::Event(_) => Some(typed),
            })
            .collect();
    }

    /// Has `events`, those a frame starts with, be what the frame is given of all that came: whether the next frame
    /// has more. A key that writes nothing comes in a frame with no other: egui moves the focus by Tab before the field
    /// takes what came with it, and tells only in the frame after which widget the next key is for.
    pub(super) fn give(&mut self, events: &mut Vec<Event>, focused: Option<Id>) -> bool {
        self.hold(events, focused);
        self.before = 0;
        let mut given = false;
        let mut silent_given = false;
        while let Some(Typed::Event(event)) = self.waiting.front() {
            let released = matches!(event, Event::Key { pressed: false, .. });
            let silent = matches!(event, Event::Key { pressed: true, .. })
                && !matches!(self.waiting.get(1), Some(Typed::Event(Event::Text(_))));
            if !released && (silent_given || silent && given) {
                return true;
            }
            silent_given |= silent;
            given = true;
            self.field = None;
            if let Some(Typed::Event(event)) = self.waiting.pop_front() {
                events.push(event);
            }
        }
        false
    }

    /// Whether what waits does so for the clipboard.
    fn is_held_up(&self) -> bool {
        matches!(self.waiting.front(), Some(Typed::Paste))
    }

    /// Has what was typed of the `events` that came since the last look wait, if anything does.
    fn hold(&mut self, events: &mut Vec<Event>, focused: Option<Id>) {
        let held_up = self.is_held_up();
        if held_up && self.field.is_some_and(|field| field != focused) {
            // The field was left meanwhile, as by a click: it takes nothing, nor does the widget the focus went to. A
            // key let go is let go all the same.
            self.waiting
                .retain(|typed| matches!(typed, Typed::Event(Event::Key { pressed: false, .. })));
        }
        self.field = held_up.then_some(focused);
        if !self.waiting.is_empty() {
            for event in events.split_off(self.before) {
                if is_typed(&event) {
                    self.waiting.push_back(Typed::Event(event));
                } else {
                    events.push(event);
                }
            }
        }
        self.before = events.len();
    }
}

/// Whether `event` is of the keyboard or an input method, rather than of the pointer or the window.
fn is_typed(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { .. }
            | Event::Text(_)
            | Event::Ime(_)
            | Event::Copy
            | Event::Cut
            | Event::Paste(_)
    )
}

#[cfg(test)]
mod tests {
    use egui::{Context, ImeEvent, Key, Modifiers, RawInput, TextEdit, pos2};

    use super::*;

    /// Two fields, the first focused, in a window whose clipboard is read as the test says.
    struct Fields {
        egui: Context,
        texts: [String; 2],
        events: Vec<Event>,
        pasting: Pasting,
    }

    impl Fields {
        fn new() -> Self {
            let mut fields = Self {
                egui: Context::default(),
                texts: Default::default(),
                events: Vec::new(),
                pasting: Pasting::default(),
            };
            fields.focus(0);
            fields.frame();
            fields
        }

        fn focus(&self, field: usize) {
            self.egui
                .memory_mut(|memory| memory.request_focus(Id::unique(field)));
        }

        fn focused(&self) -> Option<Id> {
            self.egui.memory(|memory| memory.focused())
        }

        /// Draws a frame: whether the next has more.
        fn frame(&mut self) -> bool {
            let mut events = mem::take(&mut self.events);
            let more = self.pasting.give(&mut events, self.focused());
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let mut output = self.egui.run_ui(input, |ui| {
                for (field, text) in self.texts.iter_mut().enumerate() {
                    ui.add(TextEdit::singleline(text).id(Id::unique(field)));
                }
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            more
        }

        fn paste(&mut self) -> bool {
            let focused = self.focused();
            self.pasting.paste(&mut self.events, focused)
        }

        /// Types the letter `letter`, or a key that writes nothing.
        fn strike(&mut self, key: Key, letter: Option<&str>) {
            let event = |pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            self.events.push(event(true));
            self.events
                .extend(letter.map(|letter| Event::Text(letter.to_owned())));
            self.events.push(event(false));
        }

        /// The clipboard gives `text`: what the fields hold once the frames gave egui all that was typed.
        fn answer(&mut self, text: Option<&str>) -> [&str; 2] {
            let focused = self.focused();
            self.pasting.answered(text, &mut self.events, focused);
            while self.frame() {}
            self.texts.each_ref().map(String::as_str)
        }
    }

    #[test]
    fn what_is_typed_after_a_paste_comes_after_its_text() {
        // Whether the clipboard is as slow as a few frames, or the keys come at once with the paste.
        for slow in [false, true] {
            let mut fields = Fields::new();
            fields.strike(Key::A, Some("a"));
            assert!(fields.paste());
            fields.strike(Key::X, Some("x"));
            if slow {
                fields.frame();
            }
            fields
                .events
                .push(Event::Ime(ImeEvent::Commit("한".to_owned())));
            fields.strike(Key::Tab, None);
            if slow {
                fields.frame();
            }
            assert!(!fields.paste(), "one read is for both");
            fields.strike(Key::Y, Some("y"));
            fields.strike(Key::Enter, None);
            assert_eq!(fields.answer(Some("PASTE")), ["aPASTEx한", "PASTEy"]);
            assert_eq!(fields.focused(), None, "Enter left the field");
        }
    }

    #[test]
    fn what_is_typed_after_a_paste_of_nothing_is_typed() {
        let mut fields = Fields::new();
        fields.paste();
        fields.strike(Key::X, Some("x"));
        fields.frame();
        fields.strike(Key::Tab, None);
        fields.strike(Key::Y, Some("y"));
        assert_eq!(fields.answer(None), ["x", "y"]);
        fields.strike(Key::Z, Some("z"));
        assert!(!fields.frame());
        assert_eq!(fields.texts[1], "yz", "nothing waits any more");
        assert!(fields.paste(), "the clipboard is read anew");
    }

    #[test]
    fn a_field_left_while_the_clipboard_is_read_takes_nothing_nor_does_the_next() {
        let mut fields = Fields::new();
        fields.paste();
        fields.strike(Key::X, Some("x"));
        fields.frame();
        fields.focus(1);
        fields.strike(Key::Y, Some("y"));
        assert_eq!(fields.answer(Some("PASTE")), ["", "y"]);
    }

    #[test]
    fn the_pointer_does_not_wait_for_the_clipboard() {
        let mut fields = Fields::new();
        fields.paste();
        let at = pos2(500.0, 300.0);
        fields.events.push(Event::PointerMoved(at));
        fields.frame();
        assert_eq!(fields.egui.pointer_latest_pos(), Some(at));
    }
}
