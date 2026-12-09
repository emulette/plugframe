//! The text an input method composes in a field of the editor, as Windows' Input Method Manager gives it.
//!
//! baseview takes the keys sent to its window with a hook on the thread's messages, before the message loop translates
//! them: an input method composes as a key is translated, and its keys, which come as `VK_PROCESSKEY`, would compose
//! nothing; and a character sent as a key of its own (`VK_PACKET`), as an on-screen keyboard or a script sends it,
//! comes only as the character message translating it makes. A hook of the editor's own, set after baseview's and so
//! run before it, translates such a key sent to an editor's window. A character beyond UTF-16's first plane comes so in
//! two halves, which the hook joins. The window, subclassed, gives egui the composition as `Event::Ime`: the text being
//! composed shows in the field, as egui draws it, rather than in the system's window, and the text committed goes into
//! it.
//!
//! The window has an input method only while a field of the editor is typed in, so that a key the editor takes otherwise
//! is the key itself, and the candidates show by the field's cursor. A composition the editor's focus leaves, which egui
//! keeps in the field it was in, is cancelled, so that the input method commits none of it elsewhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::IMEPurpose;
use egui::output::IMEOutput;
use egui::{ImeEvent, RawInput, Rect};
use raw_window_handle::HasWindowHandle;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR, GCS_RESULTSTR,
    HIMC, IACE_DEFAULT, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW, ImmAssociateContextEx,
    ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME, ImmReleaseContext,
    ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_PACKET, VK_PROCESSKEY};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, HC_ACTION, HHOOK, MSG,
    PM_REMOVE, SetWindowLongPtrW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_GETMESSAGE, WM_CHAR, WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
    WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_NCDESTROY, WM_USER, WNDPROC,
};

use super::errors;
use super::view::hwnd;

/// An editor's window, subclassed, with the procedure it had.
struct Subclassed {
    hwnd: HWND,
    previous: WNDPROC,
    composer: Rc<Composer>,
}

thread_local! {
    /// The editor's windows on this thread, which the hook translates the keys of.
    static WINDOWS: RefCell<Vec<Subclassed>> = const { RefCell::new(Vec::new()) };
    /// The hook, set while this thread has an editor's window.
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

/// Has the window of `window` give the composition of its input method to egui, as events in `input`: subclasses it,
/// and sets the hook if this thread has none; `None` when it has no window, or Windows refuses.
pub(crate) fn take_text_input(
    window: &impl HasWindowHandle,
    input: Rc<RefCell<RawInput>>,
) -> Option<Rc<Composer>> {
    let hwnd = hwnd(window)?;
    if HOOK.get().is_none() {
        // SAFETY: the procedure has a hook procedure's signature, and the hook is on this thread alone.
        match unsafe {
            SetWindowsHookExW(WH_GETMESSAGE, Some(translate), None, GetCurrentThreadId())
        } {
            Ok(hook) => HOOK.set(Some(hook)),
            Err(error) => {
                log::error!("{}: {error}", errors::NO_INPUT_METHOD);
                return None;
            }
        }
    }
    // SAFETY: `hwnd` is the editor's window, alive while `window` is; its procedure is replaced by one with a window
    // procedure's signature, which calls the one it had, and puts it back as the window is destroyed.
    let previous =
        unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclassed as *const () as isize) };
    // A window always has a procedure: none back is the call failing.
    if previous == 0 {
        log::error!(
            "{}: {}",
            errors::NO_INPUT_METHOD,
            windows::core::Error::from_thread()
        );
        unhook_if_unused();
        return None;
    }
    // SAFETY: a window's procedure, as `GWLP_WNDPROC` gives it, is a window procedure.
    let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(previous) };
    let composer = Rc::new(Composer {
        hwnd,
        input,
        composition: RefCell::new(Composition::default()),
        halves: RefCell::new(Halves::default()),
        // A window has the thread's input method as it is made.
        allowed: Cell::new(true),
    });
    WINDOWS.with_borrow_mut(|windows| {
        windows.push(Subclassed {
            hwnd,
            previous,
            composer: Rc::clone(&composer),
        });
    });
    Some(composer)
}

/// The hook: translates a key an input method takes, or a character sent as a key, sent to an editor's window, as the
/// message loop would, and joins the halves of a character, before baseview takes them. baseview gives its window the
/// keys from its own hook, not through the window's procedure; a half joined becomes a message of no window's, which
/// baseview, and the message loop, pass over.
///
/// # Safety
///
/// Called only by the system, as a `WH_GETMESSAGE` hook of the thread, with the arguments it gives the hook: with
/// `HC_ACTION`, `lparam` points to the message being taken from the queue, alive and the hook's to change for the call.
unsafe extern "system" fn translate(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam.0 == PM_REMOVE.0 as usize {
        // SAFETY: with `HC_ACTION`, `lparam` points to the message being taken from the queue, which the hook may
        // change.
        let message = unsafe { &mut *(lparam.0 as *mut MSG) };
        let composer = WINDOWS.with_borrow(|windows| {
            windows
                .iter()
                .find(|ours| ours.hwnd == message.hwnd)
                .map(|ours| Rc::clone(&ours.composer))
        });
        if let Some(composer) = composer {
            if message.message == WM_KEYDOWN
                && [VK_PROCESSKEY, VK_PACKET]
                    .iter()
                    .any(|key| message.wParam.0 == usize::from(key.0))
            {
                // SAFETY: the message is the one being taken, to a window of this thread.
                let _ = unsafe { TranslateMessage(message) };
            } else if message.message == WM_CHAR && composer.joined(message.wParam.0 as u16) {
                *message = MSG {
                    message: WM_USER,
                    ..MSG::default()
                };
            }
        }
    }
    // SAFETY: the hook passes on what it was given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// An editor's window's procedure: takes the input method's composition, and passes everything else on.
///
/// # Safety
///
/// Called only by the system, as the procedure of a window of this thread, with the arguments of a message to it: those
/// of a message that carries pointers point where the message says, alive for the call.
unsafe extern "system" fn subclassed(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let Some((previous, composer)) = WINDOWS.with_borrow(|windows| {
        windows
            .iter()
            .find(|ours| ours.hwnd == hwnd)
            .map(|ours| (ours.previous, Rc::clone(&ours.composer)))
    }) else {
        // SAFETY: the window's default handling, for a window this procedure no longer knows.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let lparam = match message {
        // The composition shows in the field, as egui draws it, not in the system's window.
        WM_IME_SETCONTEXT => LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)),
        WM_IME_STARTCOMPOSITION => {
            composer.composition.borrow_mut().started();
            return LRESULT(0);
        }
        WM_IME_COMPOSITION => {
            composer.composed(lparam);
            return LRESULT(0);
        }
        WM_IME_ENDCOMPOSITION => {
            let ended = composer.composition.borrow_mut().ended();
            composer.give(ended);
            return LRESULT(0);
        }
        // Committed text goes to egui with the composition, not again as characters.
        WM_IME_CHAR => return LRESULT(0),
        WM_NCDESTROY => {
            forget(hwnd, previous);
            lparam
        }
        _ => lparam,
    };
    // SAFETY: the window's own procedure, with the message it was sent.
    unsafe { CallWindowProcW(previous, hwnd, message, wparam, lparam) }
}

/// Puts back the procedure the window of `hwnd` had, as it is destroyed, and removes the hook with the thread's last
/// editor's window.
fn forget(hwnd: HWND, previous: WNDPROC) {
    // SAFETY: the window is being destroyed, and takes back the procedure it had.
    unsafe {
        SetWindowLongPtrW(
            hwnd,
            GWLP_WNDPROC,
            previous.map_or(0, |proc| proc as usize as isize),
        )
    };
    WINDOWS.with_borrow_mut(|windows| windows.retain(|ours| ours.hwnd != hwnd));
    unhook_if_unused();
}

/// Removes the hook while this thread has no editor's window.
fn unhook_if_unused() {
    if WINDOWS.with_borrow(Vec::is_empty)
        && let Some(hook) = HOOK.take()
    {
        // SAFETY: the hook is this thread's own.
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }
}

/// What an editor's window does with its input method: gives egui the composition, has the input method while a field
/// is typed in, and shows the candidates by its cursor.
pub(crate) struct Composer {
    hwnd: HWND,
    /// The window's input, which egui takes as it draws.
    input: Rc<RefCell<RawInput>>,
    composition: RefCell<Composition>,
    /// The first half of a character typed in a field, waiting for its second.
    halves: RefCell<Halves>,
    /// The window has an input method.
    allowed: Cell<bool>,
}

impl Composer {
    /// Takes a `WM_CHAR` of the UTF-16 unit `unit` that is half of a character, and gives egui the character as its
    /// second half comes, for the field typed in, if any, to take: whether it took it. A half is no key without its
    /// other, in a field or out of one.
    fn joined(&self, unit: u16) -> bool {
        let taken = self.halves.borrow_mut().take(unit);
        if let Some(text) = &taken
            && !text.is_empty()
        {
            self.give(vec![egui::Event::Text(text.clone())]);
        }
        taken.is_some()
    }

    /// Takes the composition a `WM_IME_COMPOSITION` with `lparam` says changed.
    fn composed(&self, lparam: LPARAM) {
        let changed = lparam.0 as u32;
        let text = |part: IME_COMPOSITION_STRING| {
            (changed & part.0 != 0).then(|| self.composition_string(part))
        };
        let (committed, composed) = (text(GCS_RESULTSTR), text(GCS_COMPSTR));
        let events = self.composition.borrow_mut().changed(committed, composed);
        self.give(events);
    }

    /// The window's composition string `part`; empty when there is none.
    fn composition_string(&self, part: IME_COMPOSITION_STRING) -> String {
        self.with_context(|context| {
            // SAFETY: the context is the window's; a null buffer asks for the length, in bytes.
            let bytes = unsafe { ImmGetCompositionStringW(context, part, None, 0) };
            let mut text = vec![0u16; usize::try_from(bytes).unwrap_or(0) / 2];
            if !text.is_empty() {
                // SAFETY: the buffer holds the length given, in bytes.
                let bytes = unsafe {
                    ImmGetCompositionStringW(
                        context,
                        part,
                        Some(text.as_mut_ptr().cast()),
                        bytes as u32,
                    )
                };
                text.truncate(usize::try_from(bytes).unwrap_or(0) / 2);
            }
            String::from_utf16_lossy(&text)
        })
        .unwrap_or_default()
    }

    /// Gives `events` to egui, and has the window draw them.
    fn give(&self, events: Vec<egui::Event>) {
        if events.is_empty() {
            return;
        }
        self.input.borrow_mut().events.extend(events);
        // SAFETY: the window is alive from its procedure and from the hook, which finds it among the editor's windows
        // until it is destroyed; a window gone only fails the call.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    /// Runs `run` with the window's input method context; `None` while it has none.
    fn with_context<R>(&self, run: impl FnOnce(HIMC) -> R) -> Option<R> {
        // SAFETY: the window is the editor's, alive while this is; the context is released as it was taken.
        unsafe {
            let context = ImmGetContext(self.hwnd);
            if context.is_invalid() {
                return None;
            }
            let result = run(context);
            let _ = ImmReleaseContext(self.hwnd, context);
            Some(result)
        }
    }

    /// Follows a frame's `ime`, egui's output for the field being typed in, with `pixels_per_point` the window's pixels
    /// in a point: cancels a composition the field's focus left, gives the window an input method while a field other
    /// than a password's is typed in, and places the candidates by the field's cursor. The context the candidates are
    /// placed in is the thread's, which the host's windows and the editor's others share: they are placed each frame.
    pub(crate) fn follow(&self, ime: Option<&IMEOutput>, pixels_per_point: f32) {
        let ime = ime.filter(|ime| ime.purpose != IMEPurpose::Password);
        if interrupts(ime) && self.composition.borrow_mut().interrupt() {
            self.with_context(|context| {
                // SAFETY: the context is the window's.
                let _ = unsafe { ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0) };
            });
        }
        let allowed = ime.is_some();
        if self.allowed.replace(allowed) != allowed {
            let flags = if allowed { IACE_DEFAULT } else { 0 };
            // SAFETY: the window is the editor's; no context with no flags takes its input method away, the default
            // flag gives it back.
            let _ = unsafe { ImmAssociateContextEx(self.hwnd, HIMC::default(), flags) };
        }
        let Some(ime) = ime else {
            return;
        };
        let cursor = pixels(ime.cursor_rect, pixels_per_point);
        let at = POINT {
            x: cursor.left,
            y: cursor.top,
        };
        self.with_context(|context| {
            // SAFETY: the context is the window's, and the forms are read for the calls alone.
            unsafe {
                let _ = ImmSetCompositionWindow(
                    context,
                    &COMPOSITIONFORM {
                        dwStyle: CFS_POINT,
                        ptCurrentPos: at,
                        rcArea: RECT::default(),
                    },
                );
                let _ = ImmSetCandidateWindow(
                    context,
                    &CANDIDATEFORM {
                        dwIndex: 0,
                        dwStyle: CFS_EXCLUDE,
                        ptCurrentPos: at,
                        rcArea: cursor,
                    },
                );
            }
        });
    }
}

/// Whether a frame whose output for the field being typed in is `ime` ends the composition: no field takes it, or
/// egui moved the focus.
fn interrupts(ime: Option<&IMEOutput>) -> bool {
    ime.is_none_or(|ime| ime.should_interrupt_composition)
}

/// `rect`, in points, in the window's pixels.
fn pixels(rect: Rect, pixels_per_point: f32) -> RECT {
    let rect = rect * pixels_per_point;
    RECT {
        left: rect.min.x.floor() as i32,
        top: rect.min.y.floor() as i32,
        right: rect.max.x.ceil() as i32,
        bottom: rect.max.y.ceil() as i32,
    }
}

/// Where an input method's composition is, as egui is told of it.
#[derive(Default)]
struct Composition {
    /// Text is being composed, which egui shows in the field.
    composing: bool,
    /// The composition was cancelled: what the input method says of it before it starts another is not the field's.
    cancelled: bool,
}

impl Composition {
    /// A composition starts.
    fn started(&mut self) {
        self.cancelled = false;
    }

    /// The input method committed `committed`, if anything, and composes `composed`, if it says.
    fn changed(&mut self, committed: Option<String>, composed: Option<String>) -> Vec<egui::Event> {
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
    fn ended(&mut self) -> Vec<egui::Event> {
        if self.cancelled || !std::mem::take(&mut self.composing) {
            return Vec::new();
        }
        vec![egui::Event::Ime(ImeEvent::Preedit {
            text: String::new(),
            active_range_chars: None,
        })]
    }

    /// The field's focus left the composition, which egui keeps in it: whether there is one to cancel.
    fn interrupt(&mut self) -> bool {
        if !self.composing {
            return false;
        }
        self.composing = false;
        self.cancelled = true;
        true
    }
}

/// A character beyond UTF-16's first plane, as the touch keyboard's emoji, sent as characters of their own (`VK_PACKET`)
/// comes as two `WM_CHAR`s, one for each half, and baseview, which takes each on its own, types neither.
#[derive(Default)]
struct Halves {
    first: Option<u16>,
}

impl Halves {
    /// Takes a `WM_CHAR` of the UTF-16 unit `unit`: the text its halves make, empty while a first half waits for its
    /// second; `None` for any other unit, which baseview types, and for a second half without its first. A first half
    /// that another unit follows is no character, and goes.
    fn take(&mut self, unit: u16) -> Option<String> {
        let first = self.first.take();
        match unit {
            0xD800..=0xDBFF => {
                self.first = Some(unit);
                Some(String::new())
            }
            0xDC00..=0xDFFF => first.map(|first| String::from_utf16_lossy(&[first, unit])),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Context, TextEdit};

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
    /// `Composer::follow`.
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

    #[test]
    fn a_character_in_two_halves_comes_whole_and_the_others_go_to_baseview() {
        let mut halves = Halves::default();
        let taken: Vec<_> = "a👍b"
            .encode_utf16()
            .map(|unit| halves.take(unit))
            .collect();
        assert_eq!(
            taken,
            [None, Some(String::new()), Some("👍".to_owned()), None]
        );
        let [first, second] = [0xD83D, 0xDC4D];
        assert_eq!(halves.take(second), None, "a second half alone");
        assert_eq!(halves.take(first), Some(String::new()));
        assert_eq!(
            halves.take(u16::from(b'a')),
            None,
            "a first half followed by another"
        );
        assert_eq!(halves.take(second), None, "the first half went");
    }
}
