//! The editor's `NSView`, from the window's handle, for what baseview does not give: where a click is, whether the
//! mouse has left, a layer to draw in, whether its window can be seen, and the edit shortcuts
//! while a field is typed in.
//!
//! baseview passes a button press without the pointer's position, and passes pointer moves and the mouse leaving only
//! while the editor's window is the key window. Hosts show plug-in windows that are not key, so a first click would
//! land where the pointer was last seen, or nowhere, and the pointer would stay where it was last seen after the mouse
//! left, showing a tooltip there. The position is read instead from the event AppKit is handing out, as baseview reads
//! it for a move, and the mouse's place on the screen tells whether it has left.

use std::ffi::c_void;
use std::ptr;
use std::ptr::NonNull;

use baseview::WindowContext;
use egui::{MouseWheelSource, Pos2, Rect, TouchPhase, Vec2, pos2, vec2};
use objc2::ffi::{
    OBJC_ASSOCIATION_ASSIGN, class_addMethod, objc_getAssociatedObject, objc_setAssociatedObject,
};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSCursor, NSEvent, NSEventModifierFlags, NSEventPhase, NSEventSubtype,
    NSEventType, NSView, NSWindow, NSWindowButton, NSWindowOcclusionState, NSWindowOrderingMode,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_core_graphics::{CGAssociateMouseAndMouseCursorPosition, CGError};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::CALayer;
use raw_window_handle::{
    AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle,
};

use super::errors::PointerNotHeld;
use crate::input::Scrolled;
use crate::{frame, placing};

/// An `NSView` of the host's or the plug-in's own, as the window library takes a parent.
pub(crate) struct ParentView(pub(crate) NonNull<c_void>);

impl HasWindowHandle for ParentView {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = RawWindowHandle::AppKit(AppKitWindowHandle::new(self.0));
        // SAFETY: whoever gives the view keeps it alive while the window is attached to it.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// The key the view's typing mark is kept under: the address of this static.
static TYPING: u8 = 0;
/// The keys a field takes with ⌘ while it is typed in, copy, cut, paste and select all, each with the code AppKit gives
/// the key where it is on a US keyboard.
const EDIT_KEYS: [(egui::Key, u16); 4] = [
    (egui::Key::C, 0x08),
    (egui::Key::X, 0x07),
    (egui::Key::V, 0x09),
    (egui::Key::A, 0x00),
];

/// Calls `use_view` with the view of `window`; `None` when the window has no AppKit view now.
pub(super) fn with_view<R>(
    window: &impl HasWindowHandle,
    use_view: impl FnOnce(&NSView) -> R,
) -> Option<R> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return None;
    };
    // SAFETY: an AppKit window handle points to its NSView, alive while the window that gave the handle is.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    Some(use_view(view))
}

/// Where the mouse event AppKit is handing out happened, in logical pixels from the top left of the view of `window`.
pub(crate) fn event_position(window: &impl HasWindowHandle) -> Option<Pos2> {
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    with_view(window, |view| {
        // The view is flipped: its origin is at the top left, as egui's.
        let point = view.convertPoint_fromView(event.locationInWindow(), None);
        pos2(point.x as f32, point.y as f32)
    })
}

/// Where the pointer is on the screen, in logical pixels with y down from the top of the first screen.
pub(crate) fn pointer_on_screen(_window: &WindowContext) -> Option<Pos2> {
    let at = NSEvent::mouseLocation();
    Some(pos2(at.x as f32, -at.y as f32))
}

/// Whether the mouse is outside the view of `window` with no button held. A held button keeps the pointer: a drag goes
/// on outside the view, as when the window's edge is dragged.
pub(crate) fn mouse_left(window: &impl HasWindowHandle) -> bool {
    if mouse_pressed() {
        return false;
    }
    with_view(window, |view| {
        view.window().is_none_or(|own| {
            let in_window = own.convertPointFromScreen(NSEvent::mouseLocation());
            let point = view.convertPoint_fromView(in_window, None);
            !view.mouse_inRect(point, view.visibleRect())
        })
    })
    .unwrap_or(true)
}

/// Puts `layer` over the view of `window`, which takes a layer of its own for it; whether it could.
pub(super) fn add_layer(window: &impl HasWindowHandle, layer: &CALayer) -> bool {
    with_view(window, |view| {
        view.setWantsLayer(true);
        view.layer().map(|own| own.addSublayer(layer)).is_some()
    })
    .unwrap_or(false)
}

/// Whether the window of the view of `window` can be seen now: on screen and not covered. A window that cannot be
/// seen takes no frame from its layer, and asking for a drawable then waits for one that does not come.
pub(crate) fn window_shows(window: &impl HasWindowHandle) -> bool {
    with_view(window, |view| {
        view.window().is_some_and(|window| {
            window
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible)
        })
    })
    .unwrap_or(false)
}

/// `rect` in AppKit's screen coordinates, whose y runs up from the bottom of the first screen, with y running down.
fn down(rect: NSRect) -> Rect {
    Rect::from_min_size(
        pos2(
            rect.origin.x as f32,
            -(rect.origin.y + rect.size.height) as f32,
        ),
        vec2(rect.size.width as f32, rect.size.height as f32),
    )
}

/// `rect`, with y running down, in AppKit's screen coordinates, whose y runs up from the bottom of the first screen.
fn up(rect: Rect) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(rect.min.x), -f64::from(rect.max.y)),
        NSSize::new(f64::from(rect.width()), f64::from(rect.height())),
    )
}

/// The largest size the view of `window` can have on the screen its window is on, in logical pixels: from the window's
/// top left corner to the right and bottom edges of the screen's visible frame, without the menu bar and the Dock, less
/// what the window takes around the view, a window yet to show counting as at the visible frame's top left corner;
/// `None` while the view is in no window on a screen.
pub(crate) fn fit_size(window: &WindowContext) -> Option<Vec2> {
    with_view(window, |view| {
        let own = view.window()?;
        let screen = own.screen()?;
        let size = |size: NSSize| vec2(size.width as f32, size.height as f32);
        let frame = own.frame();
        let outer = down(frame);
        // A window as large as the screen, or larger, takes no more around the view than the screen leaves.
        let outer = Rect::from_min_size(outer.min, outer.size().min(size(screen.frame().size)));
        let content = down(own.contentRectForFrameRect(frame));
        let in_window = view.convertRect_toView(view.bounds(), None);
        let fit_size = if own.isVisible() {
            frame::fit_size
        } else {
            frame::unplaced_fit_size
        };
        Some(fit_size(
            down(screen.visibleFrame()),
            outer,
            content,
            down(own.convertRectToScreen(in_window)),
        ))
    })
    .flatten()
}

/// Makes the window of the view of `window` `size` logical pixels around the view, as a window of the editor's own
/// takes the size the editor asks for: AppKit's, whether or not the user may resize it, which baseview leaves as it is.
pub(crate) fn resize_own_window(window: &WindowContext, size: Vec2) -> Result<(), baseview::Error> {
    with_view(window, |view| {
        if let Some(own) = view.window() {
            own.setContentSize(NSSize::new(f64::from(size.x), f64::from(size.y)));
        }
    });
    Ok(())
}

/// Brings the window of the view of `window` to the front, the key window.
pub(crate) fn to_front(window: &impl HasWindowHandle) {
    with_view(window, |view| {
        if let Some(own) = view.window() {
            own.makeKeyAndOrderFront(None);
        }
    });
}

/// Makes the window of the view of `over` the key window again, its view the first to take keys, if the window of the
/// view of `window`, which it opened, is the key window now, as that one closes; a window `over` closed meanwhile is
/// left alone.
pub(crate) fn give_keys_back(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    let key = with_view(window, |view| {
        view.window().is_some_and(|own| own.isKeyWindow())
    });
    if key != Some(true) {
        return;
    }
    with_view(over, |view| {
        if let Some(own) = view.window()
            && own.isVisible()
        {
            own.makeKeyWindow();
            // The editor's view first, which passes on what it does not take.
            own.makeFirstResponder(Some(view));
        }
    });
}

/// Puts the window of the view of `window` over the window of the view of `over`, as its child, which keeps it in front
/// and moves it with it; whether both are in windows yet.
pub(crate) fn float_over(window: &impl HasWindowHandle, over: &impl HasWindowHandle) -> bool {
    let Some(child) = own_window(window) else {
        return false;
    };
    with_view(over, |view| {
        view.window().is_some_and(|parent| {
            // SAFETY: both windows are alive while their views are; AppKit releases the child as either closes.
            unsafe { parent.addChildWindow_ordered(&child, NSWindowOrderingMode::Above) };
            true
        })
    })
    .unwrap_or(false)
}

/// Moves the window of the view of `window` beside the window of the view of `over`, which opened it, within the
/// visible frame of the screen that one is on; baseview opens a window in the middle of the screen, over the editor.
pub(crate) fn place_beside(window: &impl HasWindowHandle, over: &impl HasWindowHandle) {
    let Some(own) = own_window(window) else {
        return;
    };
    let Some((parent, screen)) = with_view(over, |view| {
        let parent = view.window()?;
        let screen = parent.screen()?;
        Some((parent.frame(), screen.visibleFrame()))
    })
    .flatten() else {
        return;
    };
    let frame = own.frame();
    let size = vec2(frame.size.width as f32, frame.size.height as f32);
    let corner = placing::beside(down(screen), down(parent), size);
    own.setFrameOrigin(NSPoint::new(
        f64::from(corner.x),
        -f64::from(corner.y) - frame.size.height,
    ));
}

/// Has the view of `window` take ⌘C, ⌘X, ⌘V and ⌘A as keys while a field of the editor is typed in. AppKit offers a key
/// with ⌘ to the key window's views and then to the menus before it sends it as a key, and every host's Edit menu has
/// these shortcuts: the host would copy or paste its own selection, and the field would never see the key.
pub(crate) fn take_edit_shortcuts(window: &impl HasWindowHandle) {
    with_view(window, |view| {
        let method: extern "C-unwind" fn(&NSView, Sel, &NSEvent) -> Bool = perform_key_equivalent;
        let class: *const AnyClass = view.class();
        // SAFETY: baseview makes the view's class for this view alone and gives it no `performKeyEquivalent:`; the
        // method has that selector's signature, `B@:@` on Apple silicon, where `BOOL` is `bool`.
        unsafe {
            class_addMethod(
                class.cast_mut(),
                sel!(performKeyEquivalent:),
                std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel, &NSEvent) -> Bool, Imp>(
                    method,
                ),
                c"B@:@".as_ptr(),
            );
        }
    });
}

/// Marks whether a field of the editor in the view of `window` is typed in, for the view's edit shortcuts.
pub(crate) fn set_typing(window: &impl HasWindowHandle, typing: bool) {
    with_view(window, |view| {
        let object: *const NSView = view;
        let mark = if typing {
            object.cast::<AnyObject>().cast_mut()
        } else {
            ptr::null_mut()
        };
        // SAFETY: the mark is assigned, not retained: the view's own address, only ever compared with null.
        unsafe {
            objc_setAssociatedObject(
                object.cast::<AnyObject>().cast_mut(),
                (&raw const TYPING).cast(),
                mark,
                OBJC_ASSOCIATION_ASSIGN,
            );
        }
    });
}

/// Whether a key pressed with ⌘ is one a field takes, by the `characters` it types with the modifiers held and
/// `ignoring` them, and its `code`: as the window then takes it, by the letter it types with ⌘, which on a keyboard of
/// no Latin letters is mostly the Latin one, or else by its place. `ignoring` is what it types without ⌘, as "ㅍ" for V.
fn is_edit_key(characters: &str, ignoring: &str, code: u16) -> bool {
    // With Control too it types a control character.
    let typed = if characters.starts_with(|first: char| first >= ' ') {
        characters
    } else {
        ignoring
    };
    let named = egui::Key::from_name(typed);
    EDIT_KEYS
        .iter()
        .any(|&(key, place)| named.map_or(place == code, |named| named == key))
}

/// Whether the modifiers `held` make a key an edit shortcut: ⌘, with Control or without. With Shift or Option it is
/// another shortcut, as a host's own paste.
fn holds_edit_modifiers(held: NSEventModifierFlags) -> bool {
    held.contains(NSEventModifierFlags::Command)
        && !held.intersects(NSEventModifierFlags::Shift | NSEventModifierFlags::Option)
}

/// The view's `performKeyEquivalent:`. While a field is typed in and the view has the keyboard in its window, an edit
/// key with ⌘ goes to the view as a key, which passes it to the field, and the host's menu does not see it. Any other
/// key, or any key while nothing is typed in or a host control has the keyboard, is left to the host: the view has no
/// subviews to offer it to.
extern "C-unwind" fn perform_key_equivalent(view: &NSView, _: Sel, event: &NSEvent) -> Bool {
    let object: *const NSView = view;
    // SAFETY: reads the mark `set_typing` keeps on the view.
    let mark = unsafe { objc_getAssociatedObject(object.cast(), (&raw const TYPING).cast()) };
    let text = |characters: Option<Retained<NSString>>| {
        characters.map_or_else(String::new, |text| text.to_string())
    };
    let edit_key = holds_edit_modifiers(event.modifierFlags())
        && is_edit_key(
            &text(event.characters()),
            &text(event.charactersIgnoringModifiers()),
            event.keyCode(),
        );
    let responder = view.window().and_then(|window| window.firstResponder());
    let has_keys = responder
        .is_some_and(|responder| ptr::eq(Retained::as_ptr(&responder).cast::<NSView>(), object));
    if mark.is_null() || !edit_key || !has_keys {
        return Bool::NO;
    }
    view.keyDown(event);
    Bool::YES
}

/// Passes the key event AppKit is handing out to the view that takes the keys in the window of the host's view
/// `parent`, if that view is within `parent`, as the editor's view is while a field of it is typed in, and not `parent`
/// itself, which would offer it to the editor again: whether it did.
pub(crate) fn pass_key(parent: &ParentView) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(event) = NSApplication::sharedApplication(mtm).currentEvent() else {
        return false;
    };
    with_view(parent, |parent| {
        let Some(responder) = parent.window().and_then(|own| own.firstResponder()) else {
            return false;
        };
        let Ok(view) = responder.downcast::<NSView>() else {
            return false;
        };
        if ptr::eq(&*view, parent) || !view.isDescendantOf(parent) {
            return false;
        }
        match event.r#type() {
            NSEventType::KeyDown => view.keyDown(&event),
            NSEventType::KeyUp => view.keyUp(&event),
            _ => return false,
        }
        true
    })
    .unwrap_or(false)
}

/// Makes the window of the view of `window` a popup the view of `opener` opened, `size` logical pixels large, beside
/// `anchor`, a rectangle in logical pixels of that view, as `placing::popup` has it, or as `placing::under_popup` has
/// it for a popup a popup opened: a window with no title bar or buttons to see that still takes the keys, in front of the
/// opener's window and moving with it, within the visible frame of the screen the opener's window is on. Whether both
/// are in windows on a screen. AppKit places in points, whatever the scale the editor draws at.
pub(crate) fn place_popup(
    window: &impl HasWindowHandle,
    opener: &impl HasWindowHandle,
    _opener_scale: f64,
    _own_scale: f64,
    anchor: Rect,
    size: Vec2,
    under_popup: bool,
) -> bool {
    let Some(own) = own_window(window) else {
        return false;
    };
    let Some((parent, anchor)) = with_view(opener, |view| {
        let parent = view.window()?;
        // The view is flipped: the rectangle's origin is its top left, as egui's.
        let in_view = NSRect::new(
            NSPoint::new(f64::from(anchor.min.x), f64::from(anchor.min.y)),
            NSSize::new(f64::from(anchor.width()), f64::from(anchor.height())),
        );
        let in_window = view.convertRect_toView(in_view, None);
        let on_screen = down(parent.convertRectToScreen(in_window));
        Some((parent, on_screen))
    })
    .flatten() else {
        return false;
    };
    // Where each screen has Spaces of its own, as by default, AppKit keeps a child window on its parent's screen.
    let Some(screen) = parent.screen() else {
        return false;
    };
    let work = down(screen.visibleFrame());
    let placed = if under_popup {
        placing::under_popup(work, anchor, size, placing::MARGIN)
    } else {
        placing::popup(work, anchor, size, placing::MARGIN)
    };
    make_popup(&own);
    own.setFrame_display(up(placed), false);
    // SAFETY: both windows are alive while their views are; AppKit releases the child as either closes.
    unsafe { parent.addChildWindow_ordered(&own, NSWindowOrderingMode::Above) };
    true
}

/// Takes the window of the view of `window` off the screen; whether it was on it.
pub(crate) fn take_off_screen(window: &impl HasWindowHandle) -> bool {
    let Some(own) = own_window(window).filter(|own| own.isVisible()) else {
        return false;
    };
    own.orderOut(None);
    true
}

/// Turns `own`, a window baseview made with a title bar, into one whose view fills it, with no title bar or buttons to
/// see, that cannot be dragged: a titled window still takes the keys, as one without a title bar cannot by default.
fn make_popup(own: &NSWindow) {
    own.setStyleMask(NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView);
    own.setTitlebarAppearsTransparent(true);
    own.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = own.standardWindowButton(kind) {
            button.setHidden(true);
        }
    }
    own.setMovable(false);
}

/// Where the view of `window` is on the screen: its top left corner, in logical pixels with y down; `None` while it is
/// in no window.
pub(crate) fn origin_on_screen(window: &impl HasWindowHandle) -> Option<Pos2> {
    with_view(window, |view| {
        let own = view.window()?;
        let in_window = view.convertRect_toView(view.bounds(), None);
        Some(down(own.convertRectToScreen(in_window)).min)
    })
    .flatten()
}

/// The window of the view of `window`.
fn own_window(window: &impl HasWindowHandle) -> Option<Retained<NSWindow>> {
    with_view(window, |view| view.window()).flatten()
}

/// Whether the key window is the window of the view of one of `windows`.
pub(crate) fn keys_within(windows: &[impl HasWindowHandle]) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(key) = NSApplication::sharedApplication(mtm).keyWindow() else {
        return false;
    };
    windows
        .iter()
        .filter_map(own_window)
        .any(|own| Retained::as_ptr(&own) == Retained::as_ptr(&key))
}

/// Whether a mouse button is held.
pub(crate) fn mouse_pressed() -> bool {
    NSEvent::pressedMouseButtons() != 0
}

/// What AppKit says of the scroll it is handing out: a trackpad's fingers go through phases, as does the momentum after
/// them, and a wheel has none.
pub(crate) fn scrolled() -> Scrolled {
    let event = MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent())
        // An event of another type has no phases.
        .filter(|event| event.r#type() == NSEventType::ScrollWheel);
    let Some(event) = event else {
        return Scrolled {
            source: MouseWheelSource::Unknown,
            phase: TouchPhase::Move,
            inverted: false,
        };
    };
    let (source, phase) = match (event.momentumPhase(), event.phase()) {
        (NSEventPhase::None, NSEventPhase::None) => (MouseWheelSource::Wheel, NSEventPhase::None),
        (NSEventPhase::None, phase) => (MouseWheelSource::Trackpad, phase),
        (momentum, _) => (MouseWheelSource::Momentum, momentum),
    };
    let phase = match phase {
        NSEventPhase::MayBegin | NSEventPhase::Began => TouchPhase::Start,
        NSEventPhase::Ended | NSEventPhase::Cancelled => TouchPhase::End,
        _ => TouchPhase::Move,
    };
    Scrolled {
        source,
        phase,
        inverted: event.isDirectionInvertedFromDevice(),
    }
}

/// Whether the press AppKit is handing out is of a mouse's or a trackpad's button, rather than of a pen's tip.
pub(crate) fn pressed_by_mouse() -> bool {
    let event = MainThreadMarker::new()
        .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent());
    // An event of another type has no such subtype.
    event.is_some_and(|event| {
        matches!(
            event.r#type(),
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
        ) && event.subtype() != NSEventSubtype::TabletPoint
    })
}

/// Holds the pointer where it is, hidden, until it is dropped: the mouse moves on without it, and its events tell by
/// how much.
pub(crate) struct PointerLock {
    /// The app was in front as the pointer was held.
    active: bool,
    mtm: MainThreadMarker,
}

impl PointerLock {
    /// Holds the pointer; `None` where the system refuses, which is logged.
    pub(crate) fn start(_window: &WindowContext) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let error = CGAssociateMouseAndMouseCursorPosition(false);
        if error != CGError::Success {
            log::warn!("{}", PointerNotHeld(error));
            return None;
        }
        // AppKit counts these: the drop shows it once.
        NSCursor::hide();
        Some(Self {
            active: NSApplication::sharedApplication(mtm).isActive(),
            mtm,
        })
    }

    /// How far the mouse moved in the event AppKit is handing out, in logical pixels.
    pub(crate) fn moved(&self, _window: &WindowContext) -> Vec2 {
        let Some(event) = NSApplication::sharedApplication(self.mtm).currentEvent() else {
            return Vec2::ZERO;
        };
        match event.r#type() {
            // An event of another type has none. Its y runs down, as egui's.
            NSEventType::MouseMoved
            | NSEventType::LeftMouseDragged
            | NSEventType::RightMouseDragged
            | NSEventType::OtherMouseDragged => vec2(event.deltaX() as f32, event.deltaY() as f32),
            _ => Vec2::ZERO,
        }
    }

    /// Whether another app came to the front since the pointer was held.
    pub(crate) fn is_lost(&self) -> bool {
        self.active && !NSApplication::sharedApplication(self.mtm).isActive()
    }
}

impl Drop for PointerLock {
    fn drop(&mut self) {
        CGAssociateMouseAndMouseCursorPosition(true);
        NSCursor::unhide();
    }
}

/// Whether the pointer is over the window of the view of one of `windows`.
pub(crate) fn pointer_over(windows: &[impl HasWindowHandle]) -> bool {
    let at = NSEvent::mouseLocation();
    let at = pos2(at.x as f32, -at.y as f32);
    windows
        .iter()
        .filter_map(own_window)
        .any(|own| down(own.frame()).contains(at))
}

/// Where the pointer is in the view of `window`, in logical pixels from its top left; `None` outside it.
pub(crate) fn pointer_in_view(window: &impl HasWindowHandle) -> Option<Pos2> {
    with_view(window, |view| {
        let own = view.window()?;
        let in_window = own.convertPointFromScreen(NSEvent::mouseLocation());
        let point = view.convertPoint_fromView(in_window, None);
        view.mouse_inRect(point, view.visibleRect())
            .then(|| pos2(point.x as f32, point.y as f32))
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_s_shortcuts_are_the_same_on_every_keyboard() {
        // The characters with ⌘ and without, and the key's code.
        for (characters, ignoring, code) in [
            ("v", "v", 0x09),
            // Korean and Russian, which type Latin letters with ⌘, and a layout that does not.
            ("v", "ㅍ", 0x09),
            ("c", "с", 0x08),
            ("ㅁ", "ㅁ", 0x00),
            // A on AZERTY, where Q is on a US keyboard.
            ("a", "a", 0x0C),
            // "Dvorak - QWERTY ⌘", whose letters move to a US keyboard's places while ⌘ is held.
            ("v", "k", 0x09),
            // With Control too.
            ("\u{1}", "a", 0x00),
        ] {
            assert!(is_edit_key(characters, ignoring, code), "{characters:?}");
        }
        for (characters, ignoring, code) in [
            ("z", "ㅋ", 0x06),
            // Q on AZERTY, where A is on a US keyboard.
            ("q", "q", 0x00),
            (".", "v", 0x2F),
            ("", "", 0x7B),
        ] {
            assert!(!is_edit_key(characters, ignoring, code), "{characters:?}");
        }
    }

    #[test]
    fn a_field_s_shortcuts_take_the_command_key_without_shift_or_option() {
        use NSEventModifierFlags as Held;
        for (held, edits) in [
            (Held::Command, true),
            (Held::Command | Held::Control, true),
            (Held::Command | Held::CapsLock, true),
            (Held::Command | Held::Shift, false),
            (Held::Command | Held::Option, false),
            (Held::Control, false),
        ] {
            assert_eq!(holds_edit_modifiers(held), edits, "{held:?}");
        }
    }
}
