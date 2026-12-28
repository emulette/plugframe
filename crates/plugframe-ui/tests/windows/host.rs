//! A host's window with an editor in it, whose messages the test takes.

use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use plugframe::{Editor, EditorContext, HostEdits, NoHost, OpenEditor, Parameters, ParentWindow};
use plugframe_ui::EguiEditor;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::SetCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, GW_CHILD, GetWindow, GetWindowRect, MSG,
    MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
    WINDOW_EX_STYLE, WS_CLIPCHILDREN, WS_POPUP, WS_VISIBLE,
};
use windows::core::w;

/// Long past what the editor takes, for a machine under load.
const DEADLINE: Duration = Duration::from_secs(5);

/// Far more messages than an editor has waiting at once.
const MESSAGES: usize = 1000;

pub struct Host {
    window: HWND,
}

impl Host {
    /// A window of `size` pixels, shown.
    pub fn new(size: (i32, i32)) -> Self {
        // SAFETY: the class is the system's, and the window this thread's.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WS_POPUP | WS_CLIPCHILDREN | WS_VISIBLE,
                0,
                0,
                size.0,
                size.1,
                None,
                None,
                None,
                None,
            )
        }
        .expect("the system makes a window");
        Self { window }
    }

    pub fn open<S: 'static>(&self, editor: EguiEditor<S>) -> Box<dyn OpenEditor> {
        self.open_telling(Rc::new(NoHost), editor)
    }

    /// Opens `editor`, whose requests and edits go to `edits`.
    pub fn open_telling<S: 'static>(
        &self,
        edits: Rc<dyn HostEdits>,
        mut editor: EguiEditor<S>,
    ) -> Box<dyn OpenEditor> {
        let handle = NonNull::new(self.window.0).expect("a window's handle is not null");
        // SAFETY: the host's window outlives the editor, which each test drops first, on this thread.
        let parent = unsafe { ParentWindow::new(handle) };
        let context = EditorContext::new(Arc::new(Parameters::new(&[])), edits);
        editor
            .open(parent, None, context)
            .expect("the editor opens")
    }

    /// The editor's window in the host's.
    pub fn editor_window(&self) -> HWND {
        // SAFETY: only looks the host's window's child up.
        unsafe { GetWindow(self.window, GW_CHILD) }.expect("the editor opened a window")
    }

    /// Takes the mouse from the window that has it, as a dialog of the host's does.
    pub fn take_mouse(&self) {
        // SAFETY: the window is this thread's own.
        unsafe { SetCapture(self.window) };
    }

    /// Takes the thread's messages until `done`, the queue emptying each time.
    pub fn until(&self, done: impl Fn() -> bool) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            assert!(take_messages(), "the messages do not end");
            if done() {
                return;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "the editor did not get there");
            // SAFETY: waits for this thread's messages alone.
            unsafe { MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT) };
        }
    }
}

/// Where a window is on the screen, in pixels.
pub fn place(window: HWND) -> RECT {
    let mut rect = RECT::default();
    // SAFETY: the rectangle is written for the call alone.
    unsafe { GetWindowRect(window, &mut rect) }.expect("the window is there");
    rect
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: the window is this thread's own.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

/// Takes the thread's messages, as a host's loop does; whether the queue emptied.
fn take_messages() -> bool {
    let mut message = MSG::default();
    for _ in 0..MESSAGES {
        // SAFETY: the message is written for the call alone, and dispatched as it was taken.
        unsafe {
            if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                return true;
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    false
}
