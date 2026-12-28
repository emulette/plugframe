//! The text a key types into a field of the editor, and the text an input method composes there, as the system's text
//! input gives them.
//!
//! baseview passes a key with its event's characters, which are those of the keyboard layout the key was read with. A
//! view that is no client of the text input leaves the layout to whatever set it last: under ABC, after Korean, letters
//! come as Hangul jamo. The view is made a client, so that a key typed into a field goes through the text input of the
//! input source the user chose, and the text it inserts is the key's.
//!
//! While a field other than a password's is typed in, the text an input method marks as it composes goes to egui as
//! `Event::Ime`: it shows in the field, as egui draws it, and the text committed replaces it. While it composes, the
//! method takes the keys that type nothing too, as Backspace, which takes a syllable apart: such a key acts only if the
//! method passes it on, after the text it commits. An accent of the keyboard's own that waits for its letter, which
//! comes as a key of no characters, goes to it as well. A shortcut comes after the text composed, which is committed
//! as it is before the shortcut acts on the field. The candidates show by the field's cursor. A composition the
//! editor's focus leaves, which egui keeps in the field it was in, is discarded, so that the method commits none of it
//! elsewhere. Outside a field the marked text is not shown, and text the method inserts between keys is dropped.
//!
//! The Korean input method tries each app once: it inserts the first jamo typed there, and marks the text it composes
//! from then on if the selection did not follow. The view keeps no text for the selection to follow in, so that jamo
//! would stay apart from its syllable: it is dropped, and its key given to the method again, which now marks it.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use egui::output::IMEOutput;
use egui::{IMEPurpose, ImeEvent, RawInput, Rect};
use keyboard_types::{Key, NamedKey};
use objc2::ffi::{class_addMethod, class_addProtocol};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSEventType, NSView};
use objc2_foundation::{
    NSArray, NSAttributedString, NSPoint, NSRange, NSRect, NSSize, NSString, NSUInteger,
};
use plugframe::panics;
use raw_window_handle::HasWindowHandle;

use super::view::with_view;

thread_local! {
    /// The editors' views on this thread, by address, with what each does with its input method.
    static COMPOSERS: RefCell<Vec<(usize, Weak<Composer>)>> = const { RefCell::new(Vec::new()) };
    /// While a key goes through a view's text input, whether the input method passed it on; `None` between keys.
    static KEY: Cell<Option<bool>> = const { Cell::new(None) };
}

/// No place in the view's text, AppKit's `NSNotFound`: it keeps no selection, and no marked text unless it composes.
const NOWHERE: NSRange = NSRange {
    location: isize::MAX as NSUInteger,
    length: 0,
};

/// Makes the view of `window` a client of the system's text input, which gives egui the text typed and composed, as
/// events in `input`; `None` when the system has no text input client protocol.
pub(crate) fn take_text_input(
    window: &impl HasWindowHandle,
    input: Rc<RefCell<RawInput>>,
) -> Option<Rc<Composer>> {
    let client = AnyProtocol::get(c"NSTextInputClient")?;
    with_view(window, |view| {
        let class: *const AnyClass = view.class();
        let class = class.cast_mut();
        // SAFETY: baseview makes the view's class for this view alone and gives it none of these methods; each has its
        // selector's signature, its types as on Apple silicon, where `BOOL` is `bool`.
        unsafe {
            class_addProtocol(class, client);
            let methods: [(Sel, Imp, &std::ffi::CStr); 11] = [
                (
                    sel!(insertText:replacementRange:),
                    std::mem::transmute::<
                        extern "C-unwind" fn(&NSView, Sel, &AnyObject, NSRange),
                        Imp,
                    >(insert_text),
                    c"v@:@{_NSRange=QQ}",
                ),
                (
                    sel!(doCommandBySelector:),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel, Sel), Imp>(do_command),
                    c"v@::",
                ),
                (
                    sel!(setMarkedText:selectedRange:replacementRange:),
                    std::mem::transmute::<
                        extern "C-unwind" fn(&NSView, Sel, &AnyObject, NSRange, NSRange),
                        Imp,
                    >(set_marked_text),
                    c"v@:@{_NSRange=QQ}{_NSRange=QQ}",
                ),
                (
                    sel!(unmarkText),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel), Imp>(unmark_text),
                    c"v@:",
                ),
                (
                    sel!(selectedRange),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel) -> NSRange, Imp>(
                        nowhere,
                    ),
                    c"{_NSRange=QQ}@:",
                ),
                (
                    sel!(markedRange),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel) -> NSRange, Imp>(
                        marked_range,
                    ),
                    c"{_NSRange=QQ}@:",
                ),
                (
                    sel!(hasMarkedText),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel) -> Bool, Imp>(
                        has_marked_text,
                    ),
                    c"B@:",
                ),
                (
                    sel!(attributedSubstringForProposedRange:actualRange:),
                    std::mem::transmute::<
                        extern "C-unwind" fn(&NSView, Sel, NSRange, *mut NSRange) -> *mut AnyObject,
                        Imp,
                    >(substring),
                    c"@@:{_NSRange=QQ}^{_NSRange=QQ}",
                ),
                (
                    sel!(validAttributesForMarkedText),
                    std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel) -> *mut NSArray, Imp>(
                        marked_text_attributes,
                    ),
                    c"@@:",
                ),
                (
                    sel!(firstRectForCharacterRange:actualRange:),
                    std::mem::transmute::<
                        extern "C-unwind" fn(&NSView, Sel, NSRange, *mut NSRange) -> NSRect,
                        Imp,
                    >(first_rect),
                    c"{CGRect={CGPoint=dd}{CGSize=dd}}@:{_NSRange=QQ}^{_NSRange=QQ}",
                ),
                (
                    sel!(characterIndexForPoint:),
                    std::mem::transmute::<
                        extern "C-unwind" fn(&NSView, Sel, NSPoint) -> NSUInteger,
                        Imp,
                    >(character_index),
                    c"Q@:{CGPoint=dd}",
                ),
            ];
            for (selector, method, types) in methods {
                class_addMethod(class, selector, method, types.as_ptr());
            }
        }
        let composer = Rc::new(Composer {
            input,
            composition: RefCell::new(Composition::default()),
            cursor: Cell::new(None),
            given: Cell::new(false),
        });
        COMPOSERS.with_borrow_mut(|composers| {
            composers.retain(|(_, composer)| composer.strong_count() > 0);
            composers.push((address(view), Rc::downgrade(&composer)));
        });
        composer
    })
}

/// Passes the key press AppKit is handing out through the text input of the view of `window`, which gives egui the
/// text it types or composes; whether the input method passed the key on, as it does a key that types nothing, or
/// `None` when the event AppKit is handing out is no key press.
pub(crate) fn interpret_key(window: &impl HasWindowHandle) -> Option<bool> {
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    if event.r#type() != NSEventType::KeyDown {
        return None;
    }
    with_view(window, |view| {
        let events = NSArray::from_retained_slice(&[event]);
        KEY.set(Some(false));
        view.interpretKeyEvents(&events);
        if let Some(composer) = composer_of(view)
            && composer.composition.borrow().tried
        {
            view.interpretKeyEvents(&events);
            composer.composition.borrow_mut().tried = false;
        }
        KEY.take()
    })
    .flatten()
}

/// Whether the press of `key` goes to the input method before egui has it, as one that types nothing: any while the
/// method is `composing`, and while a field is `typed_in` one the system gives no characters for, as an accent that
/// waits for its letter. A key of characters goes to the method as the text it types.
pub(crate) fn goes_first(key: &Key, composing: bool, typed_in: bool) -> bool {
    match key {
        Key::Character(_) => false,
        Key::Named(NamedKey::Unidentified) => composing || typed_in,
        Key::Named(_) => composing,
    }
}

/// The address `view` is kept under.
fn address(view: &NSView) -> usize {
    std::ptr::from_ref(view) as usize
}

/// What the editor's view of `view` does with its input method.
fn composer_of(view: &NSView) -> Option<Rc<Composer>> {
    let address = address(view);
    COMPOSERS.with_borrow(|composers| {
        composers
            .iter()
            .find(|(of, _)| *of == address)
            .and_then(|(_, composer)| composer.upgrade())
    })
}

/// The text of `text`, an `NSString` or an `NSAttributedString`.
fn string_of(text: &AnyObject) -> Option<String> {
    if let Some(attributed) = text.downcast_ref::<NSAttributedString>() {
        Some(attributed.string().to_string())
    } else {
        text.downcast_ref::<NSString>().map(NSString::to_string)
    }
}

/// What an editor's view does with its input method: gives egui the text typed and composed, and shows the candidates
/// by the field's cursor.
pub(crate) struct Composer {
    /// The window's input, which egui takes as it draws.
    input: Rc<RefCell<RawInput>>,
    composition: RefCell<Composition>,
    /// The field's cursor in the view, in logical pixels, as the last frame had it; `None` outside a field.
    cursor: Cell<Option<Rect>>,
    /// The input method gave egui text between keys, which no frame has taken yet.
    given: Cell<bool>,
}

impl Composer {
    /// Whether the input method composes text in the field.
    pub(crate) fn composing(&self) -> bool {
        self.composition.borrow().composing()
    }

    /// Whether the input method gave egui text since this was last asked, between keys, as a candidate clicked: the
    /// window draws a frame for it.
    pub(crate) fn take_given(&self) -> bool {
        self.given.take()
    }

    /// Commits the text being composed as it is, before a shortcut acts on the field: the input method in `window`
    /// drops it.
    pub(crate) fn commit(&self, window: &impl HasWindowHandle) {
        let events = self.composition.borrow_mut().unmarked();
        if events.is_empty() {
            return;
        }
        self.give(events);
        discard(window);
    }

    /// Gives `events` to egui.
    fn give(&self, events: Vec<egui::Event>) {
        if events.is_empty() {
            return;
        }
        self.input.borrow_mut().events.extend(events);
        if KEY.get().is_none() {
            self.given.set(true);
        }
    }

    /// Follows a frame's `ime`, egui's output for the field being typed in, with `zoom` the logical pixels in a point:
    /// discards a composition the field's focus left, takes compositions while a field other than a password's is typed
    /// in, and keeps where its cursor is for the candidates.
    pub(crate) fn follow(&self, window: &impl HasWindowHandle, ime: Option<&IMEOutput>, zoom: f32) {
        let ime = ime.filter(|ime| ime.purpose != IMEPurpose::Password);
        let interrupted = {
            let mut composition = self.composition.borrow_mut();
            composition.allowed = ime.is_some();
            interrupts(ime) && composition.interrupt()
        };
        if interrupted {
            discard(window);
        }
        self.cursor.set(ime.map(|ime| ime.cursor_rect * zoom));
    }
}

/// Has the input method in `window` drop the text it composes, once the composition ended. The method, asked to, may
/// insert or unmark the text: the composition, ended, takes none of it.
fn discard(window: &impl HasWindowHandle) {
    with_view(window, |view| {
        if let Some(context) = view.inputContext() {
            context.discardMarkedText();
        }
    });
}

/// Whether a frame whose output for the field being typed in is `ime` ends the composition: no field takes it, or
/// egui moved the focus.
fn interrupts(ime: Option<&IMEOutput>) -> bool {
    ime.is_none_or(|ime| ime.should_interrupt_composition)
}

/// Whether `text` is one jamo, as a key of a Hangul layout types: of Unicode's Hangul Compatibility Jamo.
fn is_jamo(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('\u{3131}'..='\u{318E}'), None)
    )
}

/// An input method's composition, as egui is told of it.
#[derive(Default)]
struct Composition {
    /// A field other than a password's is typed in, which takes compositions.
    allowed: bool,
    /// The text being composed, which egui shows in the field; empty when none is.
    marked: String,
    /// The input method inserted the key's jamo where it would mark it, which was dropped: the key is given to it again.
    tried: bool,
}

impl Composition {
    /// Whether text is being composed.
    fn composing(&self) -> bool {
        !self.marked.is_empty()
    }

    /// The input method inserts `text`, with a key if `with_key`: it commits the composition, or the key types it, but
    /// for a jamo, which is typed only if the method inserts it again.
    fn inserted(&mut self, text: String, with_key: bool) -> Vec<egui::Event> {
        if self.composing() {
            self.marked.clear();
            vec![egui::Event::Ime(ImeEvent::Commit(text))]
        } else if with_key && self.allowed && !self.tried && is_jamo(&text) {
            self.tried = true;
            Vec::new()
        } else if with_key && !text.is_empty() {
            vec![egui::Event::Text(text)]
        } else {
            Vec::new()
        }
    }

    /// The input method marks `text` as it composes: an empty text ends the composition, which leaves the field.
    fn marked(&mut self, text: String) -> Vec<egui::Event> {
        if !self.allowed || (text.is_empty() && !self.composing()) {
            return Vec::new();
        }
        self.marked.clone_from(&text);
        vec![egui::Event::Ime(ImeEvent::Preedit {
            text,
            active_range_chars: None,
        })]
    }

    /// The input method takes the text being composed as it is: it is committed.
    fn unmarked(&mut self) -> Vec<egui::Event> {
        if !self.composing() {
            return Vec::new();
        }
        vec![egui::Event::Ime(ImeEvent::Commit(std::mem::take(
            &mut self.marked,
        )))]
    }

    /// The field's focus left the composition, which egui keeps in it: whether there is one to discard.
    fn interrupt(&mut self) -> bool {
        if !self.composing() {
            return false;
        }
        self.marked.clear();
        true
    }
}

/// The view's `insertText:replacementRange:`.
extern "C-unwind" fn insert_text(view: &NSView, _: Sel, text: &AnyObject, _: NSRange) {
    panics::caught((), || {
        if let Some(composer) = composer_of(view)
            && let Some(text) = string_of(text)
        {
            let events = composer
                .composition
                .borrow_mut()
                .inserted(text, KEY.get().is_some());
            composer.give(events);
        }
    })
}

/// The view's `doCommandBySelector:`: a key that types nothing, as Return or an arrow, reaches egui as a key.
extern "C-unwind" fn do_command(_: &NSView, _: Sel, _: Sel) {
    panics::caught((), || {
        if KEY.get().is_some() {
            KEY.set(Some(true));
        }
    })
}

/// The view's `setMarkedText:selectedRange:replacementRange:`.
extern "C-unwind" fn set_marked_text(
    view: &NSView,
    _: Sel,
    text: &AnyObject,
    _: NSRange,
    _: NSRange,
) {
    panics::caught((), || {
        if let Some(composer) = composer_of(view)
            && let Some(text) = string_of(text)
        {
            let events = composer.composition.borrow_mut().marked(text);
            composer.give(events);
        }
    })
}

/// The view's `unmarkText`.
extern "C-unwind" fn unmark_text(view: &NSView, _: Sel) {
    panics::caught((), || {
        if let Some(composer) = composer_of(view) {
            let events = composer.composition.borrow_mut().unmarked();
            composer.give(events);
        }
    })
}

/// The view's `selectedRange`.
extern "C-unwind" fn nowhere(_: &NSView, _: Sel) -> NSRange {
    NOWHERE
}

/// The view's `markedRange`: the text being composed, as the whole of the view's text.
extern "C-unwind" fn marked_range(view: &NSView, _: Sel) -> NSRange {
    panics::caught(NOWHERE, || {
        composer_of(view)
            .map(|composer| composer.composition.borrow().marked.encode_utf16().count())
            .filter(|&length| length > 0)
            .map_or(NOWHERE, |length| NSRange {
                location: 0,
                length: length as NSUInteger,
            })
    })
}

/// The view's `hasMarkedText`.
extern "C-unwind" fn has_marked_text(view: &NSView, _: Sel) -> Bool {
    panics::caught(Bool::NO, || {
        Bool::new(composer_of(view).is_some_and(|composer| composer.composing()))
    })
}

/// The view's `attributedSubstringForProposedRange:actualRange:`: the view keeps no text to give.
extern "C-unwind" fn substring(_: &NSView, _: Sel, _: NSRange, _: *mut NSRange) -> *mut AnyObject {
    std::ptr::null_mut()
}

/// The view's `validAttributesForMarkedText`: none.
extern "C-unwind" fn marked_text_attributes(_: &NSView, _: Sel) -> *mut NSArray {
    // Nothing here panics: an allocation that fails aborts.
    Retained::autorelease_return(NSArray::new())
}

/// The view's `firstRectForCharacterRange:actualRange:`: the field's cursor on the screen, which the input method shows
/// its candidates by.
extern "C-unwind" fn first_rect(view: &NSView, _: Sel, _: NSRange, _: *mut NSRange) -> NSRect {
    panics::caught(NSRect::ZERO, || {
        let Some(cursor) = composer_of(view).and_then(|composer| composer.cursor.get()) else {
            return NSRect::ZERO;
        };
        let Some(own) = view.window() else {
            return NSRect::ZERO;
        };
        // The view is flipped: its origin is at the top left, as egui's.
        let in_view = NSRect::new(
            NSPoint::new(f64::from(cursor.min.x), f64::from(cursor.min.y)),
            NSSize::new(f64::from(cursor.width()), f64::from(cursor.height())),
        );
        own.convertRectToScreen(view.convertRect_toView(in_view, None))
    })
}

/// The view's `characterIndexForPoint:`.
extern "C-unwind" fn character_index(_: &NSView, _: Sel, _: NSPoint) -> NSUInteger {
    NOWHERE.location
}

#[cfg(test)]
mod tests {
    use egui::{Context, TextEdit};
    use raw_window_handle::{HandleError, WindowHandle};

    use super::*;

    /// What the input method does as keys go through the view's text input, in order.
    enum Said {
        /// It marks the text, as it composes.
        Marked(&'static str),
        /// It inserts the text, with a key.
        Inserted(&'static str),
        /// It inserts the text between keys, as when it is asked to discard the composition.
        Given(&'static str),
        /// It takes the text being composed as it is.
        Unmarked,
        /// A key it passed on.
        Key(egui::Key),
        /// The focus moves to the other field, as egui interrupts the composition.
        Refocused,
    }

    use Said::{Given, Inserted, Key, Marked, Refocused, Unmarked};

    /// A window with no view.
    struct Closed;

    impl HasWindowHandle for Closed {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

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

    /// The two fields' texts after what the input method does, a frame each, starting with the first field focused
    /// and holding `before`, its cursor at the end; each frame's output is followed as in `Composer::follow`.
    fn typed(before: &str, said: &[Said]) -> [String; 2] {
        let mut fields = Fields {
            context: Context::default(),
            texts: [before.to_owned(), String::new()],
            focus: Some(0),
        };
        let mut composition = Composition::default();
        follow(fields.frame(Vec::new()), &mut composition);
        follow(fields.frame(vec![key(egui::Key::End)]), &mut composition);
        for said in said {
            let events = match said {
                Marked(text) => composition.marked((*text).to_owned()),
                Inserted(text) => composition.inserted((*text).to_owned(), true),
                Given(text) => composition.inserted((*text).to_owned(), false),
                Unmarked => composition.unmarked(),
                Key(pressed) => vec![key(*pressed)],
                Refocused => {
                    fields.focus = Some(1);
                    Vec::new()
                }
            };
            follow(fields.frame(events), &mut composition);
        }
        fields.texts
    }

    /// Follows a frame's `ime` as `Composer::follow` does.
    fn follow(ime: Option<IMEOutput>, composition: &mut Composition) {
        composition.allowed = ime.is_some();
        if interrupts(ime.as_ref()) {
            composition.interrupt();
        }
    }

    /// Hangul typed as the Korean input method composes it, ㅎ, ㅏ, ㄴ, then ㄱ, which commits 한 and starts the next
    /// syllable.
    const HAN: [Said; 5] = [
        Marked("ㅎ"),
        Marked("하"),
        Marked("한"),
        Inserted("한"),
        Marked("ㄱ"),
    ];

    #[test]
    fn syllables_composed_one_after_another_are_the_fields_text() {
        let said =
            HAN.into_iter()
                .chain([Marked("그"), Marked("글"), Inserted("글"), Inserted(" ")]);
        assert_eq!(typed("a", &said.collect::<Vec<_>>())[0], "a한글 ");
    }

    #[test]
    fn a_first_jamo_the_method_inserts_is_composed_as_its_key_is_given_again() {
        let said = [Inserted("ㅎ"), Marked("ㅎ"), Marked("하"), Marked("한")];
        assert_eq!(typed("a", &said)[0], "a한");
    }

    #[test]
    fn a_jamo_the_method_inserts_again_is_typed() {
        assert_eq!(typed("a", &[Inserted("ㅎ"), Inserted("ㅎ")])[0], "aㅎ");
    }

    #[test]
    fn the_text_being_composed_shows_in_the_field() {
        assert_eq!(typed("a", &[Marked("ㅎ"), Marked("하")])[0], "a하");
    }

    #[test]
    fn backspace_takes_the_composition_apart_and_leaves_the_text_before() {
        let said = [Marked("ㅎ"), Marked("하"), Marked("ㅎ"), Marked("")];
        assert_eq!(typed("a", &said)[0], "a");
    }

    #[test]
    fn a_key_that_commits_the_composition_comes_after_its_text() {
        let said = [
            Marked("ㅎ"),
            Marked("하"),
            Inserted("하"),
            Key(egui::Key::ArrowLeft),
            Key(egui::Key::Backspace),
        ];
        assert_eq!(typed("a", &said)[0], "하");
    }

    #[test]
    fn a_composition_taken_as_it_is_is_committed() {
        assert_eq!(typed("a", &[Marked("か"), Unmarked])[0], "aか");
    }

    #[test]
    fn a_composition_the_focus_leaves_stays_in_its_field_and_goes_nowhere_else() {
        // The input method, asked to discard the composition, may insert it: the other field takes none of it.
        let said = [
            Marked("ㅎ"),
            Marked("하"),
            Refocused,
            Given("하"),
            Marked("ㄱ"),
        ];
        assert_eq!(typed("a", &said), ["a하".to_owned(), "ㄱ".to_owned()]);
    }

    #[test]
    fn a_shortcut_comes_after_the_text_composed_which_is_committed_once() {
        let input = Rc::new(RefCell::new(RawInput::default()));
        let composer = Composer {
            input: Rc::clone(&input),
            composition: RefCell::new(Composition {
                allowed: true,
                ..Composition::default()
            }),
            cursor: Cell::new(None),
            given: Cell::new(false),
        };
        let mut fields = Fields {
            context: Context::default(),
            texts: ["a".to_owned(), String::new()],
            focus: Some(0),
        };
        fields.frame(Vec::new());
        fields.frame(vec![key(egui::Key::End)]);
        fields.frame(composer.composition.borrow_mut().marked("한".to_owned()));

        composer.commit(&Closed);
        // The method, asked to drop the text, inserts it.
        let dropped = composer
            .composition
            .borrow_mut()
            .inserted("한".to_owned(), false);
        composer.give(dropped);
        composer.commit(&Closed);
        let mut events = input.take().events;
        events.push(egui::Event::Paste("b".to_owned()));
        fields.frame(events);
        assert!(!composer.composing());
        assert_eq!(fields.texts[0], "a한b");
    }

    #[test]
    fn a_key_of_no_characters_goes_to_the_input_method_first_in_a_field_and_any_as_it_composes() {
        use keyboard_types::Key as Pressed;
        let accent = Pressed::Named(NamedKey::Unidentified);
        let backspace = Pressed::Named(NamedKey::Backspace);
        let letter = Pressed::Character("e".to_owned());
        // Whether each goes first: outside a field, in one, and as the method composes.
        for (key, first) in [
            (accent, [false, true, true]),
            (backspace, [false, false, true]),
            (letter, [false, false, false]),
        ] {
            let states = [(false, false), (false, true), (true, true)];
            assert_eq!(
                states.map(|(composing, typed_in)| goes_first(&key, composing, typed_in)),
                first,
                "{key:?}"
            );
        }
    }
}
