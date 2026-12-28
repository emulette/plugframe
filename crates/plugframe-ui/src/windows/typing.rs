//! The text an input method composes in a field of the editor, as Windows' Input Method Manager gives it.
//!
//! baseview takes the keys sent to its window with a hook on the thread's messages, before the message loop translates
//! them: an input method composes as a key is translated, and its keys, which come as `VK_PROCESSKEY`, would compose
//! nothing; and a character sent as a key of its own (`VK_PACKET`), as an on-screen keyboard or a script sends it,
//! comes only as the character message translating it makes. A hook of the editor's own, set after baseview's and so
//! run before it, translates such a key sent to an editor's window, and while a field of the editor is typed in, a
//! password's too, every key that types text: baseview then takes the character the system makes of it, with Caps Lock
//! and with the accent typed before it, and an accent that waits for its letter types nothing. A character beyond
//! UTF-16's first plane comes in two halves, which the hook joins. A key the editor leaves to the host, which baseview
//! would keep, becomes the host's window's own, for the host's loop to translate: the editor takes every key while a
//! field is typed in, so that none is translated twice. The window's procedure (`subclass`) gives egui the composition
//! as `Event::Ime`: the text being composed shows in the field, as egui draws it, rather than in the system's window,
//! and the text committed goes into it.
//!
//! The window has an input method only while a field of the editor is typed in, so that a key the editor takes otherwise
//! is the key itself, and the candidates show by the field's cursor. A composition the editor's focus leaves, which egui
//! keeps in the field it was in, is cancelled, so that the input method commits none of it elsewhere.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::IMEPurpose;
use egui::output::IMEOutput;
use egui::{RawInput, Rect};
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
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_PACKET, VK_PROCESSKEY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetParent, HC_ACTION, HHOOK, MSG, PM_NOREMOVE, PM_REMOVE, PeekMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_GETMESSAGE, WM_CHAR, WM_DEADCHAR,
    WM_IME_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT,
    WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_USER,
};

use super::errors::NoInputMethod;
use super::subclass;
use super::view::hwnd;
use crate::composition::{Composition, interrupts};
use crate::window::text_keys;

thread_local! {
    /// The hook, set while this thread has an editor's window with an input method.
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

/// Has the window of `window`, which `subclass` took the procedure of, give the composition of its input method to
/// egui, as events in `input`, and sets the hook if this thread has none; `None` when it has no window or no procedure
/// of the editor's, or Windows refuses.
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
                log::error!("{}", NoInputMethod(error));
                return None;
            }
        }
    }
    let composer = Rc::new(Composer {
        hwnd,
        input,
        composition: RefCell::new(Composition::default()),
        halves: RefCell::new(Halves::default()),
        // A window has the thread's input method as it is made.
        allowed: Cell::new(true),
        typing: Cell::new(false),
        dead: Cell::new(false),
        passed_on: Cell::new(false),
    });
    if !subclass::attach(hwnd, Rc::clone(&composer)) {
        unhook_if_unused();
        return None;
    }
    Some(composer)
}

/// The hook: translates a key an input method takes, a character sent as a key, or a key typed into a field, sent to an
/// editor's window, as the message loop would, and joins the halves of a character, before baseview takes them.
/// baseview gives its window the keys from its own hook, not through the window's procedure; a half joined becomes a
/// message of no window's, which baseview, and the message loop, pass over. A key the editor did not take as baseview
/// gave it becomes the host's window's, which the message loop then handles as if the host's window had the keyboard,
/// its shortcuts included.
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
        if let Some(composer) = subclass::composer(message.hwnd) {
            let mut translated = false;
            if message.message == WM_KEYDOWN
                && ([VK_PROCESSKEY, VK_PACKET]
                    .iter()
                    .any(|key| message.wParam.0 == usize::from(key.0))
                    || composer.types(message.wParam.0))
            {
                // SAFETY: the message is the one being taken, to a window of this thread.
                translated = unsafe { TranslateMessage(message) }.as_bool();
                composer.dead.set(waits_for_a_letter(message));
            } else if message.message == WM_CHAR && composer.joined(message.wParam.0 as u16) {
                *message = MSG {
                    message: WM_USER,
                    ..MSG::default()
                };
            }
            let given = *message;
            composer.passed_on.set(false);
            // SAFETY: the hook passes on what it was given.
            let result = unsafe { CallNextHookEx(None, code, wparam, lparam) };
            composer.dead.set(false);
            // Of a key translated here, the character it made is passed on, which the host's loop would make again.
            if composer.passed_on.take()
                && !translated
                // SAFETY: the window is the editor's, in the host's; the call only looks its parent up.
                && let Ok(host) = unsafe { GetParent(given.hwnd) }
            {
                // SAFETY: as above; the hooks called are done with it.
                unsafe {
                    *(lparam.0 as *mut MSG) = MSG {
                        hwnd: host,
                        ..given
                    };
                }
            }
            return result;
        }
    }
    // SAFETY: the hook passes on what it was given.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The bits of a key message's `lparam` that say which key of the keyboard it is of.
const PLACE: isize = 0x01FF_0000;

/// Whether the system made an accent that waits for its letter of `message`, a key just translated.
fn waits_for_a_letter(message: &MSG) -> bool {
    let mut made = MSG::default();
    // SAFETY: looks at this thread's queue alone; the message is written for the call alone.
    let waits = unsafe {
        PeekMessageW(
            &mut made,
            Some(message.hwnd),
            WM_DEADCHAR,
            WM_DEADCHAR,
            PM_NOREMOVE,
        )
    };
    waits.as_bool() && made.lParam.0 & PLACE == message.lParam.0 & PLACE
}

/// Whether `key` is held, as the key message being handled has it.
fn is_held(key: VIRTUAL_KEY) -> bool {
    // SAFETY: reads the thread's keyboard state alone.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// Removes the hook while this thread has no editor's window with an input method.
pub(super) fn unhook_if_unused() {
    if !subclass::any_composes()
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
    /// A field of the editor is typed in, a password's or another.
    typing: Cell<bool>,
    /// The key baseview gives the window now is an accent that waits for its letter.
    dead: Cell<bool>,
    /// The editor did not take the key baseview gives it now, which the hook passes on to the host's window.
    passed_on: Cell<bool>,
}

impl Composer {
    /// Passes the key baseview gives the window now on to the host's window.
    pub(crate) fn pass_key_on(&self) {
        self.passed_on.set(true);
    }

    /// Follows whether a field of the editor is `typing`, typed in, whose keys the editor takes, every one.
    pub(crate) fn set_typing(&self, typing: bool) {
        self.typing.set(typing);
    }

    /// Whether the key of the virtual key code `key`, pressed now, types text into a field of the editor.
    fn types(&self, key: usize) -> bool {
        self.typing.get() && text_keys::types_text(key, is_held(VK_CONTROL), is_held(VK_MENU))
    }

    /// Whether the key baseview gives the window now is an accent that waits for its letter, and types nothing itself.
    pub(crate) fn key_is_dead(&self) -> bool {
        self.dead.get()
    }

    /// Takes the input method's messages to the window: the `lparam` to pass `message` on with, or `None` for one the
    /// editor handled.
    pub(super) fn take(&self, message: u32, lparam: LPARAM) -> Option<LPARAM> {
        match message {
            // The composition shows in the field, as egui draws it, not in the system's window.
            WM_IME_SETCONTEXT => {
                return Some(LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)));
            }
            WM_IME_STARTCOMPOSITION => self.composition.borrow_mut().started(),
            WM_IME_COMPOSITION => self.composed(lparam),
            WM_IME_ENDCOMPOSITION => {
                let ended = self.composition.borrow_mut().ended();
                self.give(ended);
            }
            // Committed text goes to egui with the composition, not again as characters.
            WM_IME_CHAR => {}
            _ => return Some(lparam),
        }
        None
    }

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
    use std::ptr::NonNull;

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SetKeyboardState, VK_A, VK_CAPITAL, VK_ESCAPE, VK_SPACE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, PeekMessageW, PostMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
        WS_CHILD, WS_POPUP,
    };
    use windows::core::w;

    use super::super::view::ParentView;
    use super::*;

    /// Takes a key sent to the editor's window as baseview's hook does, which keeps each: the editor takes Esc alone.
    ///
    /// # Safety
    ///
    /// As `translate`'s.
    unsafe extern "system" fn as_baseview(_: i32, _: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: `lparam` points to the message being taken from the queue, which the hook may change.
        let message = unsafe { &mut *(lparam.0 as *mut MSG) };
        if let Some(composer) = subclass::composer(message.hwnd)
            && message.message == WM_KEYDOWN
        {
            if message.wParam.0 != usize::from(VK_ESCAPE.0) {
                composer.pass_key_on();
            }
            *message = MSG {
                message: WM_USER,
                ..MSG::default()
            };
        }
        LRESULT(0)
    }

    /// Has the test's `as_baseview` come after the editor's hook, as baseview's does, set as its window opens: the last
    /// hook set runs first.
    fn hook_as_baseview() -> HHOOK {
        // SAFETY: the procedure has a hook procedure's signature, and the hook is on this thread alone.
        unsafe { SetWindowsHookExW(WH_GETMESSAGE, Some(as_baseview), None, GetCurrentThreadId()) }
            .expect("the thread takes a hook")
    }

    /// A window with nothing in it, never shown, in `parent`.
    fn window(style: WINDOW_STYLE, parent: Option<HWND>) -> HWND {
        // SAFETY: the class is the system's, and the parent a window of this thread.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                style,
                0,
                0,
                100,
                100,
                parent,
                None,
                None,
                None,
            )
        }
        .expect("the system makes a window")
    }

    #[test]
    fn a_key_the_editor_does_not_take_becomes_the_host_s_window_s() {
        let baseview = hook_as_baseview();
        let host = window(WS_POPUP, None);
        let editor = window(WS_CHILD, Some(host));
        let handle = ParentView(NonNull::new(editor.0).expect("a window's handle is not null"));
        subclass::subclass(&handle, Rc::default(), || 1.0);
        take_text_input(&handle, Rc::default()).expect("the window is subclassed");

        let reaches_the_host = |key: VIRTUAL_KEY| {
            let key = WPARAM(usize::from(key.0));
            let mut taken = MSG::default();
            // SAFETY: the window is this thread's, and the message is written for the call alone.
            unsafe {
                PostMessageW(Some(editor), WM_KEYDOWN, key, LPARAM(1)).expect("the queue has room");
                assert!(
                    PeekMessageW(&mut taken, None, WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE).as_bool()
                );
            }
            (taken.hwnd, taken.message, taken.wParam) == (host, WM_KEYDOWN, key)
        };
        assert!(reaches_the_host(VK_SPACE));
        assert!(!reaches_the_host(VK_ESCAPE), "the editor took it");
        assert!(
            !reaches_the_host(VK_PACKET),
            "the character it made is passed on instead"
        );

        // SAFETY: the window and the hook are this thread's own.
        unsafe {
            DestroyWindow(host).expect("the window is there");
            UnhookWindowsHookEx(baseview).expect("the hook is set");
        }
    }

    #[test]
    fn a_letter_typed_into_a_field_is_translated_with_caps_lock_and_not_the_host_s_too() {
        let baseview = hook_as_baseview();
        let host = window(WS_POPUP, None);
        let editor = window(WS_CHILD, Some(host));
        let handle = ParentView(NonNull::new(editor.0).expect("a window's handle is not null"));
        subclass::subclass(&handle, Rc::default(), || 1.0);
        let composer = take_text_input(&handle, Rc::default()).expect("the window is subclassed");
        // On, and not held.
        let mut keys = [0u8; 256];
        keys[usize::from(VK_CAPITAL.0)] = 1;
        // SAFETY: sets this thread's keyboard state alone.
        unsafe { SetKeyboardState(&keys) }.expect("the thread takes a keyboard state");

        // The window the key ends up at, and the character made of it, if any.
        let typed = || {
            let (mut taken, mut made) = (MSG::default(), MSG::default());
            // SAFETY: the window is this thread's, and the messages are written for the calls alone.
            unsafe {
                PostMessageW(
                    Some(editor),
                    WM_KEYDOWN,
                    WPARAM(usize::from(VK_A.0)),
                    LPARAM(1),
                )
                .expect("the queue has room");
                assert!(
                    PeekMessageW(&mut taken, None, WM_KEYDOWN, WM_KEYDOWN, PM_REMOVE).as_bool()
                );
                let is_made = PeekMessageW(&mut made, None, WM_CHAR, WM_CHAR, PM_REMOVE).as_bool();
                (taken.hwnd, is_made.then_some((made.hwnd, made.wParam.0)))
            }
        };
        assert_eq!(typed(), (host, None), "outside a field");
        composer.set_typing(true);
        let (at, made) = typed();
        assert_ne!(at, host, "the host's loop would translate it again");
        assert_eq!(made, Some((editor, usize::from(b'A'))));

        // SAFETY: the window and the hook are this thread's own.
        unsafe {
            DestroyWindow(host).expect("the window is there");
            UnhookWindowsHookEx(baseview).expect("the hook is set");
        }
    }

    #[test]
    fn a_key_the_system_makes_an_accent_of_waits_for_its_letter() {
        let editor = window(WS_POPUP, None);
        // The keys of 6 and of 7 on a US keyboard, by their scan codes.
        let [accent, other] = [0x07, 0x08].map(|place| MSG {
            hwnd: editor,
            message: WM_KEYDOWN,
            lParam: LPARAM(1 | place << 16),
            ..MSG::default()
        });
        assert!(!waits_for_a_letter(&accent));
        // SAFETY: the window is this thread's.
        unsafe {
            PostMessageW(
                Some(editor),
                WM_DEADCHAR,
                WPARAM(usize::from(b'^')),
                accent.lParam,
            )
        }
        .expect("the queue has room");
        assert!(waits_for_a_letter(&accent));
        assert!(!waits_for_a_letter(&other), "another key's");
        // SAFETY: the window is this thread's own.
        unsafe { DestroyWindow(editor) }.expect("the window is there");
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
