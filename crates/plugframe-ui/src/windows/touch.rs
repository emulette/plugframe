//! Touch on the editor's windows. Windows turns a finger's drag into a pan gesture, of which baseview hears nothing,
//! unless the window takes the pointer messages; an editor's window takes those of touch, and Windows makes no mouse
//! messages of them. Every finger goes to egui as a touch, for its gestures and for its press and hold, and the first
//! one down moves the pointer too: baseview's procedure gets the messages a mouse would send, so that the keyboard, the
//! capture, the host's menus and the popups work as with a mouse.
//!
//! A host may take the pointer messages before the window has them. The mouse messages Windows then makes of a touch
//! are all there is, and go to baseview.
//!
//! A finger moves neither the system's cursor nor its buttons, which the popups and the edges that resize the editor
//! read: `finger` tells them where it is.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::{Event, Pos2, RawInput, TouchDeviceId, TouchId, TouchPhase, pos2};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient};
use windows::Win32::System::SystemServices::{
    MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::LogicalToPhysicalPointForPerMonitorDPI;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::Input::Pointer::{GetPointerTouchInfo, GetPointerType, POINTER_TOUCH_INFO};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageExtraInfo, GetPhysicalCursorPos, POINTER_MESSAGE_FLAG_CANCELED, PT_POINTER, PT_TOUCH,
    TOUCH_MASK_PRESSURE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEFIRST, WM_MOUSELAST, WM_MOUSEMOVE,
    WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERUP, WM_POINTERUPDATE,
};

use crate::touch::{Pointer, Touches};

/// egui's name for the touchscreen: Windows numbers the fingers of all of them together.
const DEVICE: TouchDeviceId = TouchDeviceId(0);

/// The pressure Windows gives the firmest touch.
const MOST_PRESSURE: f32 = 1024.0;

/// How Windows marks the mouse messages it makes of a touch, in the bits of their extra information that say so.
const FROM_TOUCH: u32 = 0xFF51_5780;
const FROM_TOUCH_BITS: u32 = 0xFFFF_FF80;

/// How Windows marks those it makes of a touch or a pen.
const FROM_TOUCH_OR_PEN: u32 = 0xFF51_5700;
const FROM_TOUCH_OR_PEN_BITS: u32 = 0xFFFF_FF00;

/// The finger that moves the pointer in a window of the editor's, or moved it last.
#[derive(Clone, Copy)]
struct Last {
    hwnd: HWND,
    /// Where it is on the screen, in physical pixels.
    at: POINT,
    down: bool,
    /// Where the system's cursor was as the finger landed.
    cursor: Option<POINT>,
}

thread_local! {
    static LAST: Cell<Option<Last>> = const { Cell::new(None) };
}

/// Where a finger has the pointer, on the screen in physical pixels.
#[derive(Clone, Copy)]
pub(super) enum Finger {
    /// It is down, as a mouse's primary button held.
    Down(POINT),
    /// It lifted there, and the mouse has not moved since: the pointer is nowhere.
    Lifted(POINT),
}

/// Where a finger on a window of the editor's on this thread has the pointer; `None` while the mouse has it.
pub(super) fn finger() -> Option<Finger> {
    let last = LAST.get()?;
    if last.down {
        return Some(Finger::Down(last.at));
    }
    if cursor() != last.cursor {
        LAST.set(None);
        return None;
    }
    Some(Finger::Lifted(last.at))
}

/// Where the system's cursor is, in physical pixels.
fn cursor() -> Option<POINT> {
    let mut at = POINT::default();
    // SAFETY: the point is written for the call alone.
    unsafe { GetPhysicalCursorPos(&mut at) }.ok()?;
    Some(at)
}

/// What a window does with the touches it gets.
pub(super) struct Fingers {
    hwnd: HWND,
    /// The window's input, which egui takes as it draws.
    input: Rc<RefCell<RawInput>>,
    /// The window's pixels in a point.
    pixels_per_point: Box<dyn Fn() -> f32>,
    touches: RefCell<Touches>,
    /// Where a finger was last, in points, for a message that does not say.
    at: Cell<Pos2>,
    /// A touch came as a pointer message: the mouse messages made of touches would repeat it.
    came: Cell<bool>,
}

impl Fingers {
    pub(super) fn new(
        hwnd: HWND,
        input: Rc<RefCell<RawInput>>,
        pixels_per_point: impl Fn() -> f32 + 'static,
    ) -> Self {
        Self {
            hwnd,
            input,
            pixels_per_point: Box::new(pixels_per_point),
            touches: RefCell::default(),
            at: Cell::new(Pos2::ZERO),
            came: Cell::new(false),
        }
    }

    /// Takes the messages of touch to the window: whether `message` is one, which goes no further. What a finger does
    /// with the pointer goes to `mouse` as mouse messages, which may send the window others before it returns.
    pub(super) fn take(
        &self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        mouse: impl Fn(u32, WPARAM, LPARAM),
    ) -> bool {
        match message {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED => {
                self.touched(message, wparam, lparam, mouse)
            }
            // The system's cursor is elsewhere: it leaves the window baseview has it watch, and moves as the windows
            // under it do.
            WM_MOUSELEAVE | WM_MOUSEMOVE if self.touches.borrow().moves_pointer() => true,
            WM_MOUSEFIRST..=WM_MOUSELAST => self.came.get() && from_touch(),
            _ => false,
        }
    }

    /// Takes a pointer message, if it is a touch's.
    fn touched(
        &self,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        mouse: impl Fn(u32, WPARAM, LPARAM),
    ) -> bool {
        let finger = u32::from(wparam.0 as u16);
        let flags = (wparam.0 >> 16) as u32 & 0xFFFF;
        // The messages of a finger the window was not told of as it landed are for what took it then.
        let ours = if message == WM_POINTERDOWN {
            is_touch(finger)
        } else {
            self.touches.borrow().holds(finger)
        };
        if !ours {
            return false;
        }
        self.came.set(true);
        let phase = match message {
            WM_POINTERDOWN => TouchPhase::Start,
            WM_POINTERUPDATE => TouchPhase::Move,
            WM_POINTERUP if flags & POINTER_MESSAGE_FLAG_CANCELED == 0 => TouchPhase::End,
            _ => TouchPhase::Cancel,
        };
        // The capture's message has a window in the place of the finger's.
        let on_screen = (message != WM_POINTERCAPTURECHANGED).then(|| POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        });
        let in_window = on_screen.map(|mut at| {
            // SAFETY: the window is alive for the message it is sent; the point is written for the call alone.
            let _ = unsafe { ScreenToClient(self.hwnd, &mut at) };
            at
        });
        if let Some(at) = in_window {
            let pixels_per_point = (self.pixels_per_point)();
            self.at.set(pos2(
                at.x as f32 / pixels_per_point,
                at.y as f32 / pixels_per_point,
            ));
        }
        self.input.borrow_mut().events.push(Event::Touch {
            device_id: DEVICE,
            id: TouchId::from(finger),
            phase,
            pos: self.at.get(),
            force: force(finger),
        });
        let pointer = self.touches.borrow_mut().take(finger, phase);
        if let Some(pointer) = pointer {
            self.follow(pointer, on_screen);
            let at = in_window.map_or(LPARAM(0), packed);
            let keys = held_keys();
            let pressed = WPARAM(keys.0 | MK_LBUTTON.0 as usize);
            match pointer {
                Pointer::Press => {
                    mouse(WM_MOUSEMOVE, keys, at);
                    mouse(WM_LBUTTONDOWN, pressed, at);
                }
                Pointer::Drag => mouse(WM_MOUSEMOVE, pressed, at),
                Pointer::Release => {
                    mouse(WM_LBUTTONUP, keys, at);
                    mouse(WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
                }
            }
        }
        // SAFETY: a window gone meanwhile only fails the call.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
        true
    }

    /// Notes where the finger that moves the pointer is, for `finger`: at `on_screen`, or where it was.
    fn follow(&self, pointer: Pointer, on_screen: Option<POINT>) {
        let before = LAST.get().filter(|last| last.hwnd == self.hwnd);
        let at = on_screen.map(|mut at| {
            // SAFETY: the window is alive for the message it is sent; the point is written for the call alone.
            let _ = unsafe { LogicalToPhysicalPointForPerMonitorDPI(Some(self.hwnd), &mut at) };
            at
        });
        let Some(at) = at.or(before.map(|last| last.at)) else {
            return;
        };
        LAST.set(Some(Last {
            hwnd: self.hwnd,
            at,
            down: pointer != Pointer::Release,
            cursor: match pointer {
                Pointer::Press => cursor(),
                Pointer::Drag | Pointer::Release => before.and_then(|last| last.cursor),
            },
        }));
    }

    /// Lets go of a finger still down on the window, which is being destroyed.
    pub(super) fn forget(&self) {
        if LAST
            .get()
            .is_some_and(|last| last.hwnd == self.hwnd && last.down)
        {
            LAST.set(None);
        }
    }
}

/// Whether the pointer `pointer` is a finger on a touchscreen.
fn is_touch(pointer: u32) -> bool {
    let mut kind = PT_POINTER;
    // SAFETY: the type is written for the call alone.
    unsafe { GetPointerType(pointer, &mut kind) }.is_ok() && kind == PT_TOUCH
}

/// How firmly `finger` presses, up to 1; `None` where the touchscreen does not say.
fn force(finger: u32) -> Option<f32> {
    let mut info = POINTER_TOUCH_INFO::default();
    // SAFETY: the information is written for the call alone.
    unsafe { GetPointerTouchInfo(finger, &mut info) }.ok()?;
    (info.touchMask & TOUCH_MASK_PRESSURE != 0).then(|| info.pressure as f32 / MOST_PRESSURE)
}

/// Whether Windows made the mouse message being handled of a touch.
fn from_touch() -> bool {
    marks() & FROM_TOUCH_BITS == FROM_TOUCH
}

/// Whether the mouse message being handled is of a finger or a pen: one Windows made, or one a window of the editor's
/// got of its finger.
pub(super) fn from_finger_or_pen() -> bool {
    marks() & FROM_TOUCH_OR_PEN_BITS == FROM_TOUCH_OR_PEN
        || matches!(finger(), Some(Finger::Down(_)))
}

/// The extra information of the message being handled.
fn marks() -> u32 {
    // SAFETY: reads the thread's message alone.
    unsafe { GetMessageExtraInfo() }.0 as u32
}

/// The keys held that a mouse message tells of.
fn held_keys() -> WPARAM {
    let held = |key: i32, flag: MODIFIERKEYS_FLAGS| {
        // SAFETY: reads the thread's keyboard state alone.
        if unsafe { GetKeyState(key) } < 0 {
            flag.0 as usize
        } else {
            0
        }
    };
    WPARAM(held(i32::from(VK_CONTROL.0), MK_CONTROL) | held(i32::from(VK_SHIFT.0), MK_SHIFT))
}

/// `at` as a mouse message has it.
fn packed(at: POINT) -> LPARAM {
    let word =
        |pixels: i32| pixels.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16 as u16 as isize;
    LPARAM(word(at.x) | word(at.y) << 16)
}
