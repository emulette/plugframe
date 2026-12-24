//! The text an input method composes in a field of the editor, as egui takes it: on Windows and Linux, whose input
//! methods say what they compose and commit; on macOS AppKit asks the view for it instead.

use egui::ImeEvent;
use egui::output::IMEOutput;

/// Whether a frame whose output for the field being typed in is `ime` ends the composition: no field takes it, or
/// egui moved the focus.
pub(crate) fn interrupts(ime: Option<&IMEOutput>) -> bool {
    ime.is_none_or(|ime| ime.should_interrupt_composition)
}

/// Where an input method's composition is, as egui is told of it.
#[derive(Default)]
pub(crate) struct Composition {
    /// Text is being composed, which egui shows in the field.
    composing: bool,
    /// The composition was cancelled: what the input method says of it before it starts another is not the field's.
    cancelled: bool,
}

impl Composition {
    /// A composition starts.
    pub(crate) fn started(&mut self) {
        self.cancelled = false;
    }

    /// The input method committed `committed`, if anything, and composes `composed`, if it says.
    pub(crate) fn changed(
        &mut self,
        committed: Option<String>,
        composed: Option<String>,
    ) -> Vec<egui::Event> {
        if self.cancelled {
            return Vec::new();
        }
        let mut events = Vec::new();
        if let Some(text) = committed {
            self.composing = false;
            events.push(egui::Event::Ime(ImeEvent::Commit(text)));
        }
        if let Some(text) = composed {
            self.composing = !text.is_empty();
            events.push(egui::Event::Ime(ImeEvent::Preedit {
                text,
                active_range_chars: None,
            }));
        }
        events
    }

    /// The composition ends: what is still composed, which the input method did not commit, leaves the field.
    pub(crate) fn ended(&mut self) -> Vec<egui::Event> {
        if self.cancelled || !std::mem::take(&mut self.composing) {
            return Vec::new();
        }
        vec![egui::Event::Ime(ImeEvent::Preedit {
            text: String::new(),
            active_range_chars: None,
        })]
    }

    /// The field's focus left the composition, which egui keeps in it: whether there is one to cancel.
    pub(crate) fn interrupt(&mut self) -> bool {
        if !self.composing {
            return false;
        }
        self.composing = false;
        self.cancelled = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, RawInput, TextEdit};

    use super::*;

    /// What the input method says, in the order a window is sent it.
    enum Said {
        Started,
        Changed(Option<&'static str>, Option<&'static str>),
        Ended,
        /// A key after the composition.
        Key(egui::Key),
        /// The focus moves to the other field, as egui interrupts the composition.
        Refocused,
    }

    use Said::{Changed, Ended, Key, Refocused, Started};

    /// A key pressed.
    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Two fields in egui, the first focused as they first show.
    struct Fields {
        context: Context,
        texts: [String; 2],
        /// The field to focus in the next frame.
        focus: Option<usize>,
    }

    impl Fields {
        /// Runs a frame with `events`: egui's output for the field typed in.
        fn frame(&mut self, events: Vec<egui::Event>) -> Option<IMEOutput> {
            let input = RawInput {
                events,
                ..RawInput::default()
            };
            let focus = self.focus.take();
            let texts = &mut self.texts;
            let mut output = self.context.run_ui(input, |ui| {
                for (index, text) in texts.iter_mut().enumerate() {
                    let response = ui.add(TextEdit::singleline(text).id_salt(index));
                    if focus == Some(index) {
                        response.request_focus();
                    }
                }
            });
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            output.platform_output.ime
        }
    }

    /// The two fields' texts after what the input method says, a frame each, starting with the first field focused
    /// and holding `before`, its cursor at the end; the field's focus interrupts the composition as it does in
    /// a window's `Composer::follow`.
    fn typed(before: &str, said: &[Said]) -> [String; 2] {
        let mut fields = Fields {
            context: Context::default(),
            texts: [before.to_owned(), String::new()],
            focus: Some(0),
        };
        let mut composition = Composition::default();
        fields.frame(Vec::new());
        fields.frame(vec![key(egui::Key::End)]);
        for said in said {
            let events = match said {
                Started => {
                    composition.started();
                    Vec::new()
                }
                Changed(committed, composed) => {
                    composition.changed(committed.map(str::to_owned), composed.map(str::to_owned))
                }
                Ended => composition.ended(),
                Key(pressed) => vec![key(*pressed)],
                Refocused => {
                    fields.focus = Some(1);
                    Vec::new()
                }
            };
            if interrupts(fields.frame(events).as_ref()) {
                composition.interrupt();
            }
        }
        fields.texts
    }

    /// Hangul typed as the Korean input method composes it: ㅎ, ㅏ, ㄴ, then ㄱ, which starts the next syllable.
    const HAN: [Said; 6] = [
        Started,
        Changed(None, Some("ㅎ")),
        Changed(None, Some("하")),
        Changed(None, Some("한")),
        Changed(Some("한"), None),
        Ended,
    ];

    #[test]
    fn syllables_composed_one_after_another_are_the_fields_text() {
        let said = HAN.into_iter().chain([
            Started,
            Changed(None, Some("ㄱ")),
            Changed(None, Some("그")),
            Changed(None, Some("글")),
            Changed(Some("글"), None),
            Ended,
        ]);
        assert_eq!(typed("a", &said.collect::<Vec<_>>())[0], "a한글");
    }

    #[test]
    fn the_text_being_composed_shows_in_the_field() {
        let said = [
            Started,
            Changed(None, Some("ㅎ")),
            Changed(None, Some("하")),
        ];
        assert_eq!(typed("a", &said)[0], "a하");
    }

    #[test]
    fn backspace_takes_the_composition_apart_and_leaves_the_text_before() {
        let said = [
            Started,
            Changed(None, Some("ㅎ")),
            Changed(None, Some("하")),
            Changed(None, Some("ㅎ")),
            Changed(None, Some("")),
            Ended,
        ];
        assert_eq!(typed("a", &said)[0], "a");
    }

    #[test]
    fn a_composition_ended_without_a_commit_leaves_the_field() {
        let said = [Started, Changed(None, Some("ㅎ")), Ended];
        assert_eq!(typed("a", &said)[0], "a");
    }

    #[test]
    fn a_key_that_commits_the_composition_comes_after_its_text() {
        let said = HAN
            .into_iter()
            .chain([Key(egui::Key::ArrowLeft), Key(egui::Key::Backspace)]);
        assert_eq!(typed("a", &said.collect::<Vec<_>>())[0], "한");
    }

    #[test]
    fn a_composition_the_focus_leaves_stays_in_its_field_and_goes_nowhere_else() {
        // The input method, cancelled, says nothing of the composition before it starts another.
        let said = [
            Started,
            Changed(None, Some("ㅎ")),
            Changed(None, Some("하")),
            Refocused,
            Changed(Some("하"), None),
            Ended,
            Started,
            Changed(None, Some("ㄱ")),
        ];
        assert_eq!(typed("a", &said), ["a하".to_owned(), "ㄱ".to_owned()]);
    }
}
