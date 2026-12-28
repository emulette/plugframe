//! The editor's window on Windows, from the window's handle, for what baseview does not give: whether it can be seen,
//! the keyboard while a widget has the focus, the size that fits its monitor, the owner of a window beside it, and where an
//! app's window opens and its icon.
//!
//! baseview takes every key sent to its window and passes none on, so a host's shortcuts (the space bar) reach it only
//! while one of its own windows has the keyboard focus. The editor's window takes the focus when a widget of the editor
//! takes it, a field typed in or a slider dragged, and gives it back to the host's window it is in when the widget lets
//! it go, unless the user has moved it elsewhere already, and whenever it has it while no widget has it, as a host
//! gives it as it is clicked.

use std::cell::Cell;
use std::ffi::c_void;
use std::num::NonZeroIsize;
use std::ptr::NonNull;

use baseview::WindowContext;
use baseview::dpi::LogicalSize;
use egui::{MouseWheelSource, Pos2, Rect, TouchPhase, Vec2, pos2, vec2};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, HMONITOR, IntersectRect, MONITOR_DEFAULTTONEAREST,
    MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromRect, MonitorFromWindow, ScreenToClient,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi,
    GetWindowDpiAwarenessContext, PhysicalToLogicalPointForPerMonitorDPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, SetFocus, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GA_ROOT, GWL_EXSTYLE, GWL_STYLE, GWLP_HWNDPARENT, GetAncestor, GetClientRect,
    GetCursorPos, GetForegroundWindow, GetParent, GetWindowRect, HICON, ICON_BIG, ICON_SMALL,
    IMAGE_ICON, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LR_DEFAULTCOLOR, LoadImageW,
    SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_RESTORE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetCursorPos, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, WM_SETICON, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_POPUP,
    WindowFromPoint,
};
use windows::core::PCWSTR;

use super::touch::{self, Finger};
use crate::input::Scrolled;
use crate::{frame, placing};

/// The host's window, as the window library takes a parent.
pub(crate) struct ParentView(pub(crate) NonNull<c_void>);

impl HasWindowHandle for ParentView {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0.as_ptr() as isize).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: whoever gives the window keeps it alive while the editor's is attached to it.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// The window of `window`; `None` when it has no Win32 window now.
pub(super) fn hwnd(window: &impl HasWindowHandle) -> Option<HWND> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(HWND(handle.hwnd.get() as *mut c_void))
}

/// Runs `run` with the thread in the DPI awareness of `hwnd`, so that the positions and sizes it gives and takes are
/// in that window's pixels: baseview makes the editor's window aware of each monitor's DPI where it can, which the
/// host's thread may not be.
pub(super) fn in_dpi_of<R>(hwnd: HWND, run: impl FnOnce() -> R) -> R {
    // SAFETY: the window's awareness is a valid context to set, and the thread's is set back before returning.
    let previous = unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd)) };
    let result = run();
    // SAFETY: as above.
    unsafe { SetThreadDpiAwarenessContext(previous) };
    result
}

/// Whether the window of `window` can be seen now: shown, in a host window that is not minimised.
pub(crate) fn window_shows(window: &impl HasWindowHandle) -> bool {
    hwnd(window).is_some_and(|hwnd| {
        // SAFETY: `hwnd` is the editor's window, alive while `window` is.
        unsafe {
            IsWindowVisible(hwnd).as_bool() && !IsIconic(GetAncestor(hwnd, GA_ROOT)).as_bool()
        }
    })
}

/// Gives the window of `window` the keyboard while a widget of the editor has the focus, and the host's window it is in
/// otherwise, if the editor's still has it.
pub(crate) fn set_typing(window: &impl HasWindowHandle, typing: bool) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: `hwnd` is the editor's window, alive while `window` is, and its parent the host's window it is in.
    unsafe {
        if typing {
            let _ = SetFocus(Some(hwnd));
        } else if GetFocus() == hwnd
            && let Ok(parent) = GetParent(hwnd)
        {
            let _ = SetFocus(Some(parent));
        }
    }
}

/// The largest size the editor in `window` can have on the monitor its window is on, in logical pixels: from the
/// top-level window's top left corner to the right and bottom edges of the monitor's work area, without the taskbar,
/// less what the top-level window takes around the editor's (a host's frame and toolbar, or a window's own frame and
/// title bar); `None` when Windows does not say.
pub(crate) fn fit_size(window: &WindowContext) -> Option<Vec2> {
    let hwnd = hwnd(window)?;
    let scale = window.size().scale_factor as f32;
    let logical = |rect: RECT| {
        Rect::from_min_max(
            pos2(rect.left as f32, rect.top as f32) / scale,
            pos2(rect.right as f32, rect.bottom as f32) / scale,
        )
    };
    in_dpi_of(hwnd, || {
        // SAFETY: `hwnd` is the editor's window, alive while `window` is, and so is the top-level window it is in; the
        // rectangles and the monitor's information are written for the calls alone.
        unsafe {
            let root = GetAncestor(hwnd, GA_ROOT);
            let (mut outer, mut view, mut content) =
                (RECT::default(), RECT::default(), RECT::default());
            GetWindowRect(root, &mut outer).ok()?;
            GetWindowRect(hwnd, &mut view).ok()?;
            GetClientRect(root, &mut content).ok()?;
            let mut corner = POINT::default();
            if !ClientToScreen(root, &mut corner).as_bool() {
                return None;
            }
            let content = RECT {
                left: corner.x,
                top: corner.y,
                right: corner.x + content.right,
                bottom: corner.y + content.bottom,
            };
            let monitor = monitor_info(MonitorFromWindow(root, MONITOR_DEFAULTTONEAREST))?;
            // A maximised window reaches past the work area by its borders: only what is on the work area is around
            // the view.
            let mut on_work = RECT::default();
            let outer = if IsZoomed(root).as_bool()
                && IntersectRect(&mut on_work, &outer, &monitor.rcWork).as_bool()
            {
                on_work
            } else {
                outer
            };
            // A window the host has yet to show may still be placed.
            let fit_size = if IsWindowVisible(root).as_bool() {
                frame::placed_fit_size
            } else {
                frame::fit_size
            };
            Some(fit_size(
                logical(monitor.rcWork),
                logical(outer),
                logical(content),
                logical(view),
            ))
        }
    })
}

/// Where the pointer is on the screen, in the logical pixels of the editor in `window`: where the finger down on a
/// window of the editor's is, or else the mouse; `None` when Windows does not say.
pub(crate) fn pointer_on_screen(window: &WindowContext) -> Option<Pos2> {
    let hwnd = hwnd(window)?;
    let scale = window.size().scale_factor as f32;
    in_dpi_of(hwnd, || {
        let at = match touch::finger() {
            Some(Finger::Down(at)) => in_pixels_of(hwnd, at),
            Some(Finger::Lifted(_)) | None => cursor()?,
        };
        Some(pos2(at.x as f32, at.y as f32) / scale)
    })
}

/// Where the mouse is on the screen, in the pixels of the thread's DPI awareness; `None` when Windows does not say.
fn cursor() -> Option<POINT> {
    let mut at = POINT::default();
    // SAFETY: the point is written for the call alone.
    unsafe { GetCursorPos(&mut at) }.ok()?;
    Some(at)
}

/// `at`, on the screen in physical pixels, in those the window `hwnd` has the screen in.
fn in_pixels_of(hwnd: HWND, mut at: POINT) -> POINT {
    // SAFETY: the window is alive while its handle is; the point is written for the call alone.
    let _ = unsafe { PhysicalToLogicalPointForPerMonitorDPI(Some(hwnd), &mut at) };
    at
}

/// Makes the window of `window` `size` logical pixels around its view, as a window of the editor's own takes the size
/// the editor asks for: baseview resizes a window on Windows whether or not the user may.
pub(crate) fn resize_own_window(window: &WindowContext, size: Vec2) -> Result<(), baseview::Error> {
    window.resize(LogicalSize::new(f64::from(size.x), f64::from(size.y)))
}

/// Brings the window of `window` to the front, restored if it was minimised, and gives it the keyboard.
pub(crate) fn to_front(window: &impl HasWindowHandle) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: the window is alive while its handle is.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Brings the top-level window the editor in `over` is in to the front again, and gives the window of `over` the
/// keyboard, if the window of `window`, which it opened, is in front now, as that one closes; a window `over` closed
/// meanwhile is left alone. The host's window would give the keyboard to whatever of it had it last, which need not be
/// the editor's; the editor's gives it on to the host's window while nothing of it takes the keys.
pub(crate) fn give_keys_back(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    let (Some(own), Some(over)) = (hwnd(window), hwnd(over)) else {
        return;
    };
    // SAFETY: the window closing is alive while its handle is; the editor's is checked to be a window still.
    unsafe {
        if GetForegroundWindow() == own && IsWindow(Some(over)).as_bool() {
            let _ = SetForegroundWindow(GetAncestor(over, GA_ROOT));
            let _ = SetFocus(Some(over));
        }
    }
}

/// Has the top-level window the editor in `over` is in own the window of `window`, which keeps it in front of it and
/// hides it as it is minimised; whether both have windows.
pub(crate) fn float_over(window: &impl HasWindowHandle, over: &impl HasWindowHandle) -> bool {
    let (Some(own), Some(over)) = (hwnd(window), hwnd(over)) else {
        return false;
    };
    // SAFETY: both windows are alive while their handles are; a top-level window's owner is set by this index.
    unsafe {
        let owner = GetAncestor(over, GA_ROOT);
        SetWindowLongPtrW(own, GWLP_HWNDPARENT, owner.0 as isize);
    }
    true
}

/// Moves the window of `window` beside the top-level window of `over`, which opened it, within the work area of the
/// monitor that one is on; baseview opens a window at the top left of the primary monitor.
pub(crate) fn place_beside(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    let (Some(own), Some(over)) = (hwnd(window), hwnd(over)) else {
        return;
    };
    in_dpi_of(own, || {
        // SAFETY: both windows are alive while their handles are; the rectangles and the monitor's information are
        // written for the calls alone.
        unsafe {
            let root = GetAncestor(over, GA_ROOT);
            let (mut outer, mut parent) = (RECT::default(), RECT::default());
            let monitor = monitor_info(MonitorFromWindow(root, MONITOR_DEFAULTTONEAREST));
            let (Ok(()), Ok(()), Some(monitor)) = (
                GetWindowRect(own, &mut outer),
                GetWindowRect(root, &mut parent),
                monitor,
            ) else {
                return;
            };
            // A window moved onto a monitor of another DPI takes the size of that DPI as it moves: placed again at it.
            for _ in 0..2 {
                let size = rect(outer).size();
                let corner = placing::beside(rect(monitor.rcWork), rect(parent), size);
                let _ = SetWindowPos(
                    own,
                    None,
                    corner.x as i32,
                    corner.y as i32,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if GetWindowRect(own, &mut outer).is_err() || rect(outer).size() == size {
                    break;
                }
            }
        }
    });
}

/// The information of `monitor`; `None` when Windows gives none.
fn monitor_info(monitor: HMONITOR) -> Option<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: the information is written for the call alone.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then_some(info)
}

/// `rect` as a rectangle of egui's.
fn rect(rect: RECT) -> Rect {
    Rect::from_min_max(
        pos2(rect.left as f32, rect.top as f32),
        pos2(rect.right as f32, rect.bottom as f32),
    )
}

/// Makes the window of `window` a popup the editor's window `opener` opened, `size` logical pixels large at `own_scale`,
/// the scale the popup draws at, beside `anchor`, a rectangle in logical pixels of `opener` at `opener_scale`, the scale
/// the editor draws at there, whatever the window's DPI says, as `placing::popup` has it, or as `placing::under_popup`
/// has it for a popup a popup opened: a popup window with no frame or title bar, not on the taskbar, owned by the top-level
/// window `opener` is in, which keeps it in front of that one, within the work area of the monitor the anchor is on.
/// Whether both have windows.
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
    let (Some(own), Some(opener)) = (hwnd(window), hwnd(opener)) else {
        return false;
    };
    in_dpi_of(opener, || {
        // SAFETY: both windows are alive while their handles are; the point and the monitor's information are written
        // for the calls alone, and a top-level window's styles and owner are set by these indices.
        unsafe {
            let mut corner = POINT::default();
            if !ClientToScreen(opener, &mut corner).as_bool() {
                return false;
            }
            let anchor = Rect::from_min_size(
                pos2(corner.x as f32, corner.y as f32) + anchor.min.to_vec2() * scale,
                anchor.size() * scale,
            );
            let on_screen = RECT {
                left: anchor.min.x as i32,
                top: anchor.min.y as i32,
                right: anchor.max.x as i32,
                bottom: anchor.max.y as i32,
            };
            let Some(monitor) = monitor_info(MonitorFromRect(&on_screen, MONITOR_DEFAULTTONEAREST))
            else {
                return false;
            };
            let work = rect(monitor.rcWork);
            let placed = if under_popup {
                placing::under_popup(work, anchor, size * own_scale, placing::MARGIN * own_scale)
            } else {
                placing::popup(work, anchor, size * own_scale, placing::MARGIN * own_scale)
            };
            SetWindowLongPtrW(own, GWL_STYLE, (WS_POPUP | WS_CLIPSIBLINGS).0 as isize);
            SetWindowLongPtrW(own, GWL_EXSTYLE, WS_EX_TOOLWINDOW.0 as isize);
            SetWindowLongPtrW(
                own,
                GWLP_HWNDPARENT,
                GetAncestor(opener, GA_ROOT).0 as isize,
            );
            // A popup moved onto a monitor of another DPI than the one baseview made it on takes the size of that DPI
            // as it moves: given its size again, at the DPI it has now.
            let mut outer = RECT::default();
            for _ in 0..2 {
                if SetWindowPos(
                    own,
                    None,
                    placed.min.x as i32,
                    placed.min.y as i32,
                    placed.width() as i32,
                    placed.height() as i32,
                    SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE,
                )
                .is_err()
                    || GetWindowRect(own, &mut outer).is_err()
                {
                    return false;
                }
                if (rect(outer).size() - placed.size()).abs().max_elem() < 1.0 {
                    break;
                }
            }
            true
        }
    })
}

/// Where the editor's window `window` is on the screen: its top left corner, in its pixels; `None` when Windows does
/// not say.
pub(crate) fn origin_on_screen(window: &impl HasWindowHandle) -> Option<Pos2> {
    let hwnd = hwnd(window)?;
    in_dpi_of(hwnd, || {
        let mut corner = POINT::default();
        // SAFETY: the window is alive while its handle is; the point is written for the call alone.
        unsafe { ClientToScreen(hwnd, &mut corner) }
            .as_bool()
            .then(|| pos2(corner.x as f32, corner.y as f32))
    })
}

/// Where the child window `hwnd` is in its parent's client area, in its pixels; `None` where Windows does not say.
pub(super) fn rect_in_parent(hwnd: HWND) -> Option<Rect> {
    in_dpi_of(hwnd, || {
        let (mut outer, mut corner) = (RECT::default(), POINT::default());
        // SAFETY: the window is this thread's, and its parent lives while it does; the rectangle and the point are
        // written for the calls alone.
        unsafe {
            let parent = GetParent(hwnd).ok()?;
            GetWindowRect(hwnd, &mut outer).ok()?;
            if !ClientToScreen(parent, &mut corner).as_bool() {
                return None;
            }
        }
        Some(rect(outer).translate(-vec2(corner.x as f32, corner.y as f32)))
    })
}

/// Whether the foreground window is the top-level window of one of `windows`.
pub(crate) fn keys_within(windows: &[impl HasWindowHandle]) -> bool {
    // SAFETY: reads the foreground window, and the top-level window of each window alive while its handle is.
    unsafe {
        let foreground = GetForegroundWindow();
        windows
            .iter()
            .filter_map(hwnd)
            .any(|hwnd| GetAncestor(hwnd, GA_ROOT) == foreground)
    }
}

/// Whether a mouse button is held, or was pressed since this was last asked, as a tap on another app's window that
/// Windows makes a click of is pressed and released at once; or a finger is down on a window of the editor's.
pub(crate) fn mouse_pressed() -> bool {
    // Each button is read, whichever is pressed: reading one forgets that it was.
    let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .iter()
        // SAFETY: reads the buttons' state alone.
        .map(|button| unsafe { GetAsyncKeyState(i32::from(button.0)) } != 0)
        .fold(false, |any, pressed| any | pressed);
    pressed || matches!(touch::finger(), Some(Finger::Down(_)))
}

/// What the system says of the scroll being handled: Windows says neither what scrolled nor whether it goes against the
/// device's movement.
pub(crate) fn scrolled() -> Scrolled {
    Scrolled {
        source: MouseWheelSource::Unknown,
        phase: TouchPhase::Move,
        inverted: false,
    }
}

/// Whether the press being handled is of a mouse's button, rather than of a finger or a pen.
pub(crate) fn pressed_by_mouse() -> bool {
    !touch::from_finger_or_pen()
}

/// Holds the pointer where it is until it is dropped, by putting it back each time the mouse moved it; the window hides
/// it by its cursor.
pub(crate) struct PointerLock {
    hwnd: HWND,
    /// Where the pointer is held, and where it is known to be, on the screen in the window's pixels.
    anchor: POINT,
    at: Cell<POINT>,
    /// The window in front as the pointer was held.
    foreground: HWND,
}

impl PointerLock {
    /// Holds the pointer; `None` where Windows does not say where it is.
    pub(crate) fn start(window: &WindowContext) -> Option<Self> {
        let hwnd = hwnd(window)?;
        let anchor = in_dpi_of(hwnd, cursor)?;
        Some(Self {
            hwnd,
            anchor,
            at: Cell::new(anchor),
            // SAFETY: reads the foreground window alone.
            foreground: unsafe { GetForegroundWindow() },
        })
    }

    /// How far the mouse moved the pointer since it was last asked, in logical pixels, and puts it back. The move that
    /// putting it back makes finds it in its place, and is none; where Windows does not put it back, the next move is
    /// from where it then is.
    pub(crate) fn moved(&self, window: &WindowContext) -> Vec2 {
        let scale = window.size().scale_factor as f32;
        in_dpi_of(self.hwnd, || {
            let Some(to) = cursor() else {
                return Vec2::ZERO;
            };
            let from = self.at.get();
            if to == from {
                return Vec2::ZERO;
            }
            self.put_back();
            self.at.set(cursor().unwrap_or(to));
            vec2((to.x - from.x) as f32, (to.y - from.y) as f32) / scale
        })
    }

    /// Whether a window other than the one the editor is in came to the front since the pointer was held.
    pub(crate) fn is_lost(&self) -> bool {
        // SAFETY: reads the foreground window, and the top-level window of the editor's; none for a window gone.
        unsafe {
            let foreground = GetForegroundWindow();
            foreground != self.foreground && foreground != GetAncestor(self.hwnd, GA_ROOT)
        }
    }

    /// Puts the pointer back where it is held, in the window's DPI awareness.
    fn put_back(&self) {
        // SAFETY: moves the pointer alone; refused, as while another desktop has the screen, it stays.
        let _ = unsafe { SetCursorPos(self.anchor.x, self.anchor.y) };
    }
}

impl Drop for PointerLock {
    fn drop(&mut self) {
        in_dpi_of(self.hwnd, || self.put_back());
    }
}

/// Whether the pointer, a finger down on a window of the editor's or else the mouse, is over the top-level window of
/// one of `windows`.
pub(crate) fn pointer_over(windows: &[impl HasWindowHandle]) -> bool {
    // SAFETY: the context is Windows' own, and the thread's is set back before returning. In it the screen's pixels are
    // physical, as a finger's are.
    let previous =
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let at = match touch::finger() {
        Some(Finger::Down(at)) => Some(at),
        Some(Finger::Lifted(_)) | None => cursor(),
    };
    // SAFETY: only looks up the window at the place.
    let under = at.map(|at| unsafe { WindowFromPoint(at) });
    // SAFETY: as above.
    unsafe { SetThreadDpiAwarenessContext(previous) };
    let Some(under) = under else {
        return false;
    };
    // SAFETY: the windows are alive while their handles are.
    unsafe {
        let under = GetAncestor(under, GA_ROOT);
        windows
            .iter()
            .filter_map(hwnd)
            .any(|hwnd| GetAncestor(hwnd, GA_ROOT) == under)
    }
}

/// Where the pointer is in the window of `window`, in logical pixels from its top left: the finger down on a window of
/// the editor's, or else the mouse; `None` outside it, and where a finger lifted until the mouse moves.
pub(crate) fn pointer_in_view(window: &WindowContext) -> Option<Pos2> {
    match touch::finger() {
        Some(Finger::Down(at)) => in_view(window, Some(at)),
        Some(Finger::Lifted(_)) => None,
        None => in_view(window, None),
    }
}

/// Where the pointer pressed in a window of the editor's was let go in the window of `window`, as `pointer_in_view`
/// gives it: where the finger lifted, or else where the mouse is.
pub(crate) fn released_in_view(window: &WindowContext) -> Option<Pos2> {
    match touch::finger() {
        Some(Finger::Down(at) | Finger::Lifted(at)) => in_view(window, Some(at)),
        None => in_view(window, None),
    }
}

/// Where `finger`, on the screen in physical pixels, or else the mouse, is in the window of `window`, in logical pixels
/// from its top left; `None` outside it.
fn in_view(window: &WindowContext, finger: Option<POINT>) -> Option<Pos2> {
    let hwnd = hwnd(window)?;
    let scale = window.size().scale_factor as f32;
    in_dpi_of(hwnd, || {
        let mut at = match finger {
            Some(at) => in_pixels_of(hwnd, at),
            None => cursor()?,
        };
        let mut client = RECT::default();
        // SAFETY: the window is alive while its handle is; the point and the rectangle are written for the calls alone.
        unsafe {
            if !ScreenToClient(hwnd, &mut at).as_bool() {
                return None;
            }
            GetClientRect(hwnd, &mut client).ok()?;
        }
        let at = pos2(at.x as f32, at.y as f32);
        rect(client).contains(at).then(|| at / scale)
    })
}

/// The executable's icon an app's window shows: its icon resource 1.
const APP_ICON: PCWSTR = PCWSTR(std::ptr::without_provenance(1));

/// The icons a window was given, destroyed once it is gone.
pub(crate) struct Icons(Vec<HICON>);

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in &self.0 {
            // SAFETY: the icon was loaded for the window alone, which no longer shows it.
            let _ = unsafe { DestroyIcon(*icon) };
        }
    }
}

/// Opens the app's window of `window` in the middle of the work area of the primary monitor, which baseview makes it
/// on, at its top left, and gives it the executable's icon resource 1, if it has one, at the sizes of the monitor's DPI,
/// in its title bar and the taskbar. Called as the window is made, at its size for the monitor's DPI, before it first
/// shows.
pub(crate) fn dress_app_window(window: &WindowContext) -> Icons {
    let Some(hwnd) = hwnd(window) else {
        return Icons(Vec::new());
    };
    in_dpi_of(hwnd, || {
        // SAFETY: `hwnd` is the app's window, alive while `window` is; the rectangles and the monitor's information are
        // written for the calls alone, and each icon loaded is the window's until `Icons` destroys it.
        unsafe {
            let dpi = GetDpiForWindow(hwnd);
            let mut outer = RECT::default();
            if GetWindowRect(hwnd, &mut outer).is_ok()
                && let Some(monitor) =
                    monitor_info(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY))
            {
                let width = outer.right - outer.left;
                let height = outer.bottom - outer.top;
                let work = monitor.rcWork;
                let x = work.left + ((work.right - work.left) - width).max(0) / 2;
                let y = work.top + ((work.bottom - work.top) - height).max(0) / 2;
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let Ok(executable) = GetModuleHandleW(None) else {
                return Icons(Vec::new());
            };
            let mut icons = Vec::new();
            for (kind, across, down) in [
                (ICON_BIG, SM_CXICON, SM_CYICON),
                (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
            ] {
                if let Ok(icon) = LoadImageW(
                    Some(executable.into()),
                    APP_ICON,
                    IMAGE_ICON,
                    GetSystemMetricsForDpi(across, dpi),
                    GetSystemMetricsForDpi(down, dpi),
                    LR_DEFAULTCOLOR,
                ) {
                    let icon = HICON(icon.0);
                    SendMessageW(
                        hwnd,
                        WM_SETICON,
                        Some(WPARAM(kind as usize)),
                        Some(LPARAM(icon.0 as isize)),
                    );
                    icons.push(icon);
                }
            }
            Icons(icons)
        }
    })
}
