//! The messages of the editor's windows that baseview does not take as an editor needs them: the window procedure of
//! each window plugframe-ui opens is replaced by one that handles those, and passes every other on to baseview's.
//!
//! - baseview validates the update rectangle of a `WM_PAINT` alone, and nothing where that is empty, which can leave the
//!   window to paint: Windows then asks it to for ever, its timers, which come after painting, never firing. A window
//!   larger than its parent is enough: the rectangle is clipped to the parent, and once it is validated Windows gives
//!   an empty one or the same again, until the whole window is validated. The procedure does that then.
//! - A window in another gets no `WM_DPICHANGED`, the one message baseview takes a new DPI from, as the host's window
//!   goes to a monitor of another scale, but a `WM_DPICHANGED_AFTERPARENT`. The procedure gives baseview the first as
//!   the second comes: the window keeps its logical size, which baseview asks the host for in the new pixels.
//! - Touch comes as pointer messages, which `touch` takes.
//! - baseview hides the cursor by a shape Windows has none of, and so leaves the one there was. The procedure sets none
//!   as Windows asks for the cursor over the window while it is hidden; another window sets its own as it is asked.
//! - baseview captures the mouse while a button is held, and does not say where another window, as a host's dialog,
//!   takes it: the release then never comes. The procedure notes it, for the window to end the press.
//!
//! The procedure runs within calls of Windows' and of baseview's, and what it calls may send the window messages of
//! their own: nothing is borrowed while it calls the procedure before it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::RawInput;
use raw_window_handle::HasWindowHandle;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, HTCLIENT, SetCursor, SetWindowLongPtrW,
    WM_CAPTURECHANGED, WM_DPICHANGED, WM_DPICHANGED_AFTERPARENT, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_NCDESTROY, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_XBUTTONUP, WNDPROC,
};

use super::errors::NotSubclassed;
use super::touch::Fingers;
use super::typing::{self, Composer};
use super::view::{hwnd, rect_in_parent};
use crate::placing;

/// An editor's window, subclassed.
struct Subclassed {
    hwnd: HWND,
    /// The procedure it had.
    previous: WNDPROC,
    /// What it does with its input method; none if the system refused it one.
    composer: RefCell<Option<Rc<Composer>>>,
    /// The DPI it draws at.
    dpi: Cell<u32>,
    /// Whether the cursor is hidden over it.
    hides_cursor: Cell<bool>,
    /// baseview is handling a button's release, in which it lets the mouse go itself.
    releasing: Cell<bool>,
    /// The mouse was taken from it, which the window was not told yet.
    capture_lost: Cell<bool>,
    fingers: Fingers,
}

thread_local! {
    /// The editor's windows on this thread.
    static WINDOWS: RefCell<Vec<Rc<Subclassed>>> = const { RefCell::new(Vec::new()) };
}

/// Puts the editor's procedure before the one the window of `window` has, until the window is destroyed; a window
/// Windows refuses it for, which is logged, goes on with its own. Touches go to egui as events in `input`, at
/// `pixels_per_point`, the window's pixels in a point as it is asked.
pub(crate) fn subclass(
    window: &impl HasWindowHandle,
    input: Rc<RefCell<RawInput>>,
    pixels_per_point: impl Fn() -> f32 + 'static,
) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: `hwnd` is the editor's window, alive while `window` is; its procedure is replaced by one with a window
    // procedure's signature, which calls the one it had, and puts it back as the window is destroyed.
    let previous =
        unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, subclassed as *const () as isize) };
    // A window always has a procedure: none back is the call failing.
    if previous == 0 {
        log::error!("{}", NotSubclassed(windows::core::Error::from_thread()));
        return;
    }
    // SAFETY: a window's procedure, as `GWLP_WNDPROC` gives it, is a window procedure.
    let previous: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(previous) };
    let ours = Rc::new(Subclassed {
        hwnd,
        previous,
        composer: RefCell::new(None),
        // SAFETY: the window is the editor's, alive while `window` is.
        dpi: Cell::new(unsafe { GetDpiForWindow(hwnd) }),
        hides_cursor: Cell::new(false),
        releasing: Cell::new(false),
        capture_lost: Cell::new(false),
        fingers: Fingers::new(hwnd, input, pixels_per_point),
    });
    WINDOWS.with_borrow_mut(|windows| windows.push(ours));
}

/// The editor's window `hwnd` on this thread; `None` for any other window.
fn find(hwnd: HWND) -> Option<Rc<Subclassed>> {
    WINDOWS.with_borrow(|windows| windows.iter().find(|ours| ours.hwnd == hwnd).cloned())
}

/// Has the editor's window `hwnd` give its composition to `composer`; whether the window is subclassed.
pub(super) fn attach(hwnd: HWND, composer: Rc<Composer>) -> bool {
    let Some(ours) = find(hwnd) else {
        return false;
    };
    ours.composer.replace(Some(composer));
    true
}

/// Hides the cursor over the window of `window`, or shows the one baseview sets there again; from now on if it is
/// `inside`, or else as it comes in.
pub(crate) fn hide_cursor(window: &impl HasWindowHandle, hidden: bool, inside: bool) {
    let Some(ours) = hwnd(window).and_then(find) else {
        return;
    };
    ours.hides_cursor.set(hidden);
    if hidden && inside {
        // SAFETY: no cursor is a valid one to set, which hides it.
        unsafe { SetCursor(None) };
    }
}

/// Whether the mouse the window of `window` had captured was taken from it, other than by the release of its buttons,
/// since this was last asked.
pub(crate) fn take_capture_lost(window: &impl HasWindowHandle) -> bool {
    hwnd(window)
        .and_then(find)
        .is_some_and(|ours| ours.capture_lost.take())
}

/// What the editor's window `hwnd` on this thread does with its input method, if it has one.
pub(super) fn composer(hwnd: HWND) -> Option<Rc<Composer>> {
    find(hwnd)?.composer.borrow().clone()
}

/// Whether an editor's window on this thread has an input method.
pub(super) fn any_composes() -> bool {
    WINDOWS.with_borrow(|windows| windows.iter().any(|ours| ours.composer.borrow().is_some()))
}

/// An editor's window's procedure: handles the messages the editor takes itself, and passes everything else on.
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
    let Some(ours) = find(hwnd) else {
        // SAFETY: the window's default handling, for a window this procedure no longer knows.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let composer = ours.composer.borrow().clone();
    let lparam = match composer {
        Some(composer) => match composer.take(message, lparam) {
            Some(lparam) => lparam,
            None => return LRESULT(0),
        },
        None => lparam,
    };
    let mouse = |message, wparam, lparam| {
        // SAFETY: a mouse message as the system sends it, which carries no pointer.
        unsafe { ours.pass(message, wparam, lparam) };
    };
    if ours.fingers.take(message, wparam, lparam, mouse) {
        return LRESULT(0);
    }
    match message {
        WM_PAINT => {
            let asked = update_rect(hwnd);
            if asked.is_some() {
                // SAFETY: the message the window was sent.
                unsafe { ours.pass(message, wparam, lparam) };
            }
            // Another rectangle is what the frame left to paint, as by a resize, which the next message paints.
            if update_rect(hwnd) == asked {
                // SAFETY: a window destroyed meanwhile only fails the call; no rectangle validates the whole of it.
                let _ = unsafe { ValidateRect(Some(hwnd), None) };
            }
            return LRESULT(0);
        }
        // The low word says where in the window the cursor is.
        WM_SETCURSOR if ours.hides_cursor.get() && lparam.0 as u32 & 0xFFFF == HTCLIENT => {
            // SAFETY: no cursor is a valid one to set, which hides it.
            unsafe { SetCursor(None) };
            // The windows around it are not asked.
            return LRESULT(1);
        }
        // The window that has the mouse from now on, if any. It is only noted: the message may come within a call of
        // the editor's own, as one the host opens its dialog in.
        WM_CAPTURECHANGED if lparam.0 != hwnd.0 as isize && !ours.releasing.get() => {
            ours.capture_lost.set(true);
        }
        WM_DPICHANGED_AFTERPARENT => ours.follow_dpi(),
        WM_NCDESTROY => ours.forget(),
        _ => {}
    }
    // SAFETY: the message the window was sent.
    unsafe { ours.pass(message, wparam, lparam) }
}

/// The rectangle the window `hwnd` has to paint, clipped to its parent; `None` where it is empty, as baseview judges it.
fn update_rect(hwnd: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: a window destroyed meanwhile only fails the call; the rectangle is written for the call alone.
    let updates = unsafe { GetUpdateRect(hwnd, Some(&mut rect), false) }.as_bool();
    (updates && (rect.left != rect.right || rect.top != rect.bottom)).then_some(rect)
}

impl Subclassed {
    /// Passes a message on to the procedure the window had.
    ///
    /// # Safety
    ///
    /// The arguments are those of a message to the window: any pointer they carry points where the message says, alive
    /// for the call.
    unsafe fn pass(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        let releasing = matches!(
            message,
            WM_LBUTTONUP | WM_MBUTTONUP | WM_RBUTTONUP | WM_XBUTTONUP
        );
        let before = self.releasing.replace(releasing);
        // SAFETY: the window's own procedure, with the arguments of a message, as the caller has it.
        let result = unsafe { CallWindowProcW(self.previous, self.hwnd, message, wparam, lparam) };
        self.releasing.set(before);
        result
    }

    /// Has baseview take the DPI the window has, if it is another than it had.
    fn follow_dpi(&self) {
        // SAFETY: the window is alive for the message it is sent.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        let Some(scaled) =
            rect_in_parent(self.hwnd).and_then(|rect| placing::scaled(rect, self.dpi.get(), dpi))
        else {
            return;
        };
        // Before the message: the host may move the window again within it.
        self.dpi.set(dpi);
        let suggested = RECT {
            left: scaled.min.x as i32,
            top: scaled.min.y as i32,
            right: scaled.max.x as i32,
            bottom: scaled.max.y as i32,
        };
        let dpi = dpi as usize;
        // SAFETY: the window's own procedure, with the DPI across and down and the rectangle the message has, which
        // outlives the call.
        unsafe {
            CallWindowProcW(
                self.previous,
                self.hwnd,
                WM_DPICHANGED,
                WPARAM(dpi | dpi << 16),
                LPARAM(&raw const suggested as isize),
            );
            // baseview does not tell the editor of the size it goes back to where the host refuses the new one: the
            // next frame finds it.
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// Puts back the procedure the window had, as it is destroyed, and removes the thread's input method hook with the
    /// last window that needs it.
    fn forget(&self) {
        // SAFETY: the window is being destroyed, and takes back the procedure it had.
        unsafe {
            SetWindowLongPtrW(
                self.hwnd,
                GWLP_WNDPROC,
                self.previous.map_or(0, |proc| proc as usize as isize),
            )
        };
        WINDOWS.with_borrow_mut(|windows| windows.retain(|ours| ours.hwnd != self.hwnd));
        self.fingers.forget();
        typing::unhook_if_unused();
    }
}

#[cfg(test)]
mod tests {
    use std::ptr::NonNull;

    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, SendMessageW, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::w;

    use super::super::view::ParentView;
    use super::*;

    /// A window's procedure that lets the mouse go as a button is released, as baseview's does.
    ///
    /// # Safety
    ///
    /// As `subclassed`'s.
    unsafe extern "system" fn as_baseview(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: the mouse is this thread's to let go, and the message is passed on as it came.
        unsafe {
            if message == WM_LBUTTONUP {
                let _ = ReleaseCapture();
            }
            DefWindowProcW(hwnd, message, wparam, lparam)
        }
    }

    /// A window with nothing in it, never shown.
    fn window() -> HWND {
        // SAFETY: the class is the system's.
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                None,
                None,
            )
        }
        .expect("the system makes a window")
    }

    #[test]
    fn the_mouse_is_lost_to_another_window_and_not_by_a_release() {
        let (host, editor) = (window(), window());
        // SAFETY: the window is this thread's own, and the procedure has a window procedure's signature.
        unsafe { SetWindowLongPtrW(editor, GWLP_WNDPROC, as_baseview as *const () as isize) };
        let handle = ParentView(NonNull::new(editor.0).expect("a window's handle is not null"));
        subclass(&handle, Rc::default(), || 1.0);
        // SAFETY: the windows are this thread's own, and the message carries no pointer.
        unsafe {
            SetCapture(editor);
            SendMessageW(editor, WM_LBUTTONUP, None, None);
            assert!(!take_capture_lost(&handle), "the button was released");

            SetCapture(editor);
            SetCapture(host);
            assert!(take_capture_lost(&handle));
            assert!(!take_capture_lost(&handle), "it was told of");

            for window in [editor, host] {
                DestroyWindow(window).expect("the window is there");
            }
        }
    }
}
