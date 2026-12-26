//! The editor's window among the display's: whether it can be seen, the keys while a widget has the focus, the size
//! that fits its screen, and where the windows beside it and the popups go.
//!
//! X11 gives keys to the window that has the focus, or to a window in it the pointer is over. The editor's window takes
//! the focus while a widget of the editor has the keys, and gives it back to the window that had it before.

use std::cell::Cell;
use std::ffi::{c_ulong, c_void};
use std::ptr::NonNull;
use std::rc::Rc;

use baseview::dpi::LogicalSize;
use egui::{MouseWheelSource, Pos2, Rect, TouchPhase, Vec2};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
};

use super::window::WindowContext;
use super::x11::{self, id};
use crate::frame;
use crate::input::Scrolled;
use crate::placing;

/// The host's X11 window, its ID given as a pointer, as baseview takes a parent.
pub(crate) struct ParentView(pub(crate) NonNull<c_void>);

impl HasWindowHandle for ParentView {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let window =
            c_ulong::try_from(self.0.as_ptr().addr()).map_err(|_| HandleError::Unavailable)?;
        // An X11 ID has 32 bits: baseview takes a parent it can name alone.
        if u32::try_from(window).is_err() {
            return Err(HandleError::Unavailable);
        }
        let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(window));
        // SAFETY: whoever gives the window keeps it alive while the editor's is attached to it.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// `rect` in the logical pixels of the editor in `window`.
fn logical(window: &WindowContext, rect: Rect) -> Rect {
    rect / window.size().scale_factor as f32
}

/// Whether the window of `window` can be seen now: shown, in a host's window that is not minimised.
pub(crate) fn window_shows(window: &impl HasWindowHandle) -> bool {
    x11::current()
        .zip(id(window))
        .is_some_and(|(display, window)| display.is_viewable(window))
}

/// Gives the window of `window` the keys while a widget of the editor has the focus, and back otherwise.
pub(crate) fn set_typing(window: &impl HasWindowHandle, typing: bool) {
    let (Some(display), Some(window)) = (x11::current(), id(window)) else {
        return;
    };
    if typing {
        display.take_keys(window);
    } else {
        display.give_keys_back(window, display.top_level(window));
    }
}

/// Whether the window of `window` has the keys still, as while the desktop takes them for a shortcut of its own.
pub(crate) fn has_keys(window: &impl HasWindowHandle) -> bool {
    x11::current()
        .zip(id(window))
        .is_some_and(|(display, window)| display.has_keys(window))
}

/// The largest size the editor in `window` can have on the screen its window is on, in logical pixels, as
/// `frame::fit_size` has it; none where the display does not say.
pub(crate) fn fit_size(window: &WindowContext) -> Option<Vec2> {
    let (display, own) = (x11::current()?, id(window)?);
    let view = display.rect(own)?;
    let (outer, content) = display.frames(own)?;
    let work = display.work_area(outer)?;
    let [work, outer, content, view] =
        [work, outer, content, view].map(|rect| logical(window, rect));
    Some(frame::fit_size(work, outer, content, view))
}

/// Where the pointer is on the screen, in the logical pixels of the editor in `window`; none where the display does not
/// say.
pub(crate) fn pointer_on_screen(window: &WindowContext) -> Option<Pos2> {
    let pointer = x11::current()?.pointer(None)?;
    Some(pointer.on_screen / window.size().scale_factor as f32)
}

/// Makes the window of `window` `size` logical pixels, as a window of the editor's own takes the size the editor asks
/// for, whether or not the user may resize it.
pub(crate) fn resize_own_window(window: &WindowContext, size: Vec2) -> Result<(), baseview::Error> {
    window.resize(LogicalSize::new(f64::from(size.x), f64::from(size.y)))
}

/// Brings the window of `window` to the front and gives it the keys.
pub(crate) fn to_front(window: &impl HasWindowHandle) {
    if let (Some(display), Some(window)) = (x11::current(), id(window))
        && let Err(error) = display.to_front(window)
    {
        log::warn!("the window beside the editor did not come to the front: {error}");
    }
}

/// Gives the keys the window of `window` has, as it closes, back to the window that had them before, or to the one of
/// `over`, which opened it.
pub(crate) fn give_keys_back(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    if let (Some(display), Some(window)) = (x11::current(), id(window)) {
        display.give_keys_back(window, id(over));
    }
}

/// Keeps the window of `window` in front of the top-level window the editor in `over` is in; whether both have windows.
pub(crate) fn float_over(window: &impl HasWindowHandle, over: &impl HasWindowHandle) -> bool {
    let (Some(display), Some(own), Some(over)) = (x11::current(), id(window), id(over)) else {
        return false;
    };
    display
        .top_level(over)
        .is_some_and(|over| display.keep_over(own, over).is_ok())
}

/// Moves the window of `window` beside the top-level window of `over`, which opened it, on the same screen.
pub(crate) fn place_beside(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    let (Some(display), Some(own), Some(over)) = (x11::current(), id(window), id(over)) else {
        return;
    };
    let placed = (|| {
        let (outer, _) = display.frames(own)?;
        let (over, _) = display.frames(over)?;
        let corner = placing::beside(display.work_area(over)?, over, outer.size());
        display.place(own, corner, None).ok()
    })();
    if placed.is_none() {
        log::warn!("the window beside the editor stays where it opened");
    }
}

/// Makes the window of `window` a popup the editor's window `opener` opened, `size` logical pixels large at `own_scale`,
/// the scale the popup draws at, beside `anchor`, a rectangle in logical pixels of `opener` at `opener_scale`, as
/// `placing::popup` has it, or as `placing::under_popup` has it for a popup a popup opened: a window without a frame,
/// which the window manager leaves alone. Whether it is one.
pub(crate) fn place_popup(
    window: &impl HasWindowHandle,
    opener: &impl HasWindowHandle,
    opener_scale: f64,
    own_scale: f64,
    anchor: Rect,
    size: Vec2,
    under_popup: bool,
) -> bool {
    let (scale, own_scale) = (opener_scale as f32, own_scale as f32);
    let (Some(display), Some(own), Some(opener)) = (x11::current(), id(window), id(opener)) else {
        return false;
    };
    let placed = (|| {
        let corner = display.rect(opener)?.min;
        let anchor = (anchor * scale).translate(corner.to_vec2());
        let work = display.work_area(anchor)?;
        let place = if under_popup {
            placing::under_popup
        } else {
            placing::popup
        };
        let place = place(work, anchor, size * own_scale, placing::MARGIN * own_scale);
        display
            .make_popup(own, display.top_level(opener)?, place)
            .ok()
    })();
    placed.is_some()
}

/// Where the editor's window `window` is on the screen: its top left corner, in pixels; none where the display does not
/// say.
pub(crate) fn origin_on_screen(window: &impl HasWindowHandle) -> Option<Pos2> {
    Some(x11::current()?.rect(id(window)?)?.min)
}

/// Whether the window that has the keys is in the top-level window of one of `windows`.
pub(crate) fn keys_within(windows: &[impl HasWindowHandle]) -> bool {
    let Some(display) = x11::current() else {
        return false;
    };
    let Some(with_keys) = display.top_level_with_keys() else {
        return false;
    };
    windows
        .iter()
        .filter_map(id)
        .any(|window| display.top_level(window) == Some(with_keys))
}

/// Whether a mouse button is held.
pub(crate) fn mouse_pressed() -> bool {
    x11::current()
        .and_then(|display| display.pointer(None))
        .is_some_and(|pointer| pointer.pressed)
}

/// What the system says of the scroll being handled: X11 says neither what scrolled nor whether it goes against the
/// device's movement.
pub(crate) fn scrolled() -> Scrolled {
    Scrolled {
        source: MouseWheelSource::Unknown,
        phase: TouchPhase::Move,
        inverted: false,
    }
}

/// Whether the press being handled is of a mouse's button: X11 gives a pen's and a finger's as a mouse's.
pub(crate) fn pressed_by_mouse() -> bool {
    true
}

/// Holds the pointer where it is until it is dropped, by putting it back each time the mouse moved it; the window hides
/// it by its cursor.
pub(crate) struct PointerLock {
    display: Rc<x11::Display>,
    window: u32,
    /// Where the pointer is held, and where it is known to be, on the screen in pixels.
    anchor: Pos2,
    at: Cell<Pos2>,
    /// The top-level window that had the keys as the pointer was held.
    with_keys: Option<u32>,
}

impl PointerLock {
    /// Holds the pointer; none where the display does not say where it is.
    pub(crate) fn start(window: &WindowContext) -> Option<Self> {
        let display = x11::current()?;
        let anchor = display.pointer(None)?.on_screen;
        Some(Self {
            window: id(window)?,
            anchor,
            at: Cell::new(anchor),
            with_keys: display.top_level_with_keys(),
            display,
        })
    }

    /// How far the mouse moved the pointer since it was last asked, in logical pixels, and puts it back. The move that
    /// putting it back makes finds it in its place, and is none; where the display does not put it back, the next move
    /// is from where it then is.
    pub(crate) fn moved(&self, window: &WindowContext) -> Vec2 {
        let place = || self.display.pointer(None).map(|pointer| pointer.on_screen);
        let Some(to) = place() else {
            return Vec2::ZERO;
        };
        let from = self.at.get();
        if to == from {
            return Vec2::ZERO;
        }
        let _ = self.display.move_pointer(self.anchor);
        self.at.set(place().unwrap_or(to));
        (to - from) / window.size().scale_factor as f32
    }

    /// Whether a window other than the one the editor is in took the keys since the pointer was held.
    pub(crate) fn is_lost(&self) -> bool {
        let with_keys = self.display.top_level_with_keys();
        with_keys.is_some()
            && with_keys != self.with_keys
            && with_keys != self.display.top_level(self.window)
    }
}

impl Drop for PointerLock {
    fn drop(&mut self) {
        let _ = self.display.move_pointer(self.anchor);
    }
}

/// Whether the pointer is over one of `windows`, popups, which nothing is in front of.
pub(crate) fn pointer_over(windows: &[impl HasWindowHandle]) -> bool {
    let Some(display) = x11::current() else {
        return false;
    };
    let Some(pointer) = display.pointer(None) else {
        return false;
    };
    windows
        .iter()
        .filter_map(id)
        .filter_map(|window| display.rect(window))
        .any(|window| window.contains(pointer.on_screen))
}

/// Where the pointer is in the window of `window`, in logical pixels from its top left; none outside it.
pub(crate) fn pointer_in_view(window: &WindowContext) -> Option<Pos2> {
    let pointer = x11::current()?.pointer(Some(id(window)?))?;
    let size = window.size();
    let view = Rect::from_min_size(
        Pos2::ZERO,
        egui::vec2(size.physical.width as f32, size.physical.height as f32),
    );
    view.contains(pointer.in_window)
        .then(|| pointer.in_window / size.scale_factor as f32)
}
