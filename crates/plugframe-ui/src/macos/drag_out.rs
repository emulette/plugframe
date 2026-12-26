//! Files dragged out of the editor on macOS: a dragging session of AppKit's, which its run loop carries on after the
//! call that begins it, whether or not the editor's window stays open.
//!
//! AppKit asks an object, the session's source, what the drag may do. It is of a class registered at run time, as a
//! menu's target is, holds nothing, and lives as long as the thread: one serves every session, and none outlives it.

use std::cell::RefCell;
use std::ffi::CString;
use std::path::PathBuf;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{
    AnyClass, AnyObject, AnyProtocol, ClassBuilder, NSObject, ProtocolObject, Sel,
};
use objc2::{AnyThread, ClassType, MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingSession, NSEvent,
    NSEventType, NSWorkspace,
};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::HasWindowHandle;

use super::view;

const CLASS_PREFIX: &str = "PlugframeDragSource_";

/// The side of a file's icon under the pointer, in points, as the Finder's lists have them.
const ICON: f64 = 32.0;

/// How far each file's icon is from the one before it, in points, and the most icons apart: those after lie on the last.
const APART: f64 = 8.0;
const MOST_APART: usize = 4;

thread_local! {
    /// The source of every session, made with the first.
    static SOURCE: Retained<AnyObject> = {
        // SAFETY: the class derives from NSObject, whose `new` makes an initialised instance.
        unsafe { msg_send![source_class(), new] }
    };
}

/// The event of the primary button's press, or of its last drag, which AppKit begins a session from; none while the
/// button is not held.
#[derive(Default)]
pub(crate) struct LastEvent(RefCell<Option<Retained<NSEvent>>>);

impl LastEvent {
    /// Takes the mouse event AppKit is handing out, if it is one of the primary button's.
    pub(crate) fn follow(&self) {
        let event = MainThreadMarker::new()
            .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent());
        let Some(event) = event else {
            return;
        };
        match event.r#type() {
            NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged => {
                self.0.replace(Some(event));
            }
            NSEventType::LeftMouseUp => {
                self.0.replace(None);
            }
            _ => {}
        }
    }

    /// Whether the primary button is held since a press the window had.
    pub(crate) fn is_held(&self) -> bool {
        const PRIMARY: usize = 1;
        self.0.borrow().is_some() && NSEvent::pressedMouseButtons() & PRIMARY != 0
    }
}

/// Begins a drag of `files` from the view of `window`, with the event `last` keeps, and returns.
pub(crate) fn start(window: &impl HasWindowHandle, last: &LastEvent, files: &[PathBuf]) {
    let Some(event) = last.0.take() else {
        return;
    };
    view::with_view(window, |view| {
        let at = view.convertPoint_fromView(event.locationInWindow(), None);
        let items: Vec<_> = files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| item(file, icon_frame(at, index)))
            .collect();
        // AppKit raises an exception for a session of nothing.
        if items.is_empty() {
            return;
        }
        let items = NSArray::from_retained_slice(&items);
        SOURCE.with(|source| {
            // SAFETY: the method takes an array of dragging items, an event and an object that answers the one method
            // `NSDraggingSource` requires, which lives as long as the thread the session goes on on, and gives the
            // session, which AppKit keeps while it goes on.
            let _: Retained<NSDraggingSession> = unsafe {
                msg_send![
                    view,
                    beginDraggingSessionWithItems: &*items,
                    event: &*event,
                    source: &**source,
                ]
            };
        });
    });
}

/// Where the icon of the file at `index` among those dragged is, in the view's points: around the pointer at `at`, or a
/// little down and right of the one before.
fn icon_frame(at: NSPoint, index: usize) -> NSRect {
    let away = APART * index.min(MOST_APART) as f64 - ICON / 2.0;
    NSRect::new(
        NSPoint::new(at.x + away, at.y + away),
        NSSize::new(ICON, ICON),
    )
}

/// What the session drags of `file`: its URL, shown as its icon in `frame`; none for a path no URL can hold.
fn item(file: &PathBuf, frame: NSRect) -> Option<Retained<NSDraggingItem>> {
    let url = NSURL::from_file_path(file)?;
    let item = NSDraggingItem::initWithPasteboardWriter(
        NSDraggingItem::alloc(),
        ProtocolObject::from_ref(&*url),
    );
    let icon =
        NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&file.to_string_lossy()));
    // SAFETY: an `NSImage` is contents an item may show.
    unsafe { item.setDraggingFrame_contents(frame, Some(&icon)) };
    Some(item)
}

/// The class of the sessions' source, registered on first use.
fn source_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let method: extern "C-unwind" fn(_, _, _, _) -> _ = operations;
        let name = CString::new(format!("{CLASS_PREFIX}{:x}", method as usize))
            .expect("the drag source's class name has no nul byte");
        let Some(mut builder) = ClassBuilder::new(&name, NSObject::class()) else {
            // This image was loaded at the same address before and registered the class then.
            return AnyClass::get(&name).expect(
                "a drag source class that could not be registered again was registered before",
            );
        };
        if let Some(protocol) = AnyProtocol::get(c"NSDraggingSource") {
            builder.add_protocol(protocol);
        }
        // SAFETY: `operations` has the signature of the protocol's method: the receiver, the selector, the session and
        // the context, giving the operations.
        unsafe {
            builder.add_method(
                sel!(draggingSession:sourceOperationMaskForDraggingContext:),
                method,
            );
        }
        builder.register()
    })
}

/// What a session's target may do with the files: copy them, in the host as in another program.
extern "C-unwind" fn operations(
    _this: &AnyObject,
    _cmd: Sel,
    _session: *mut NSDraggingSession,
    _context: NSDraggingContext,
) -> NSDragOperation {
    NSDragOperation::Copy
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    #[test]
    fn a_target_in_the_host_and_in_another_program_may_copy_the_files_and_do_no_more() {
        SOURCE.with(|source| {
            for context in [
                NSDraggingContext::WithinApplication,
                NSDraggingContext::OutsideApplication,
            ] {
                // SAFETY: the source answers the method, which reads nothing of the session.
                let operations: NSDragOperation = unsafe {
                    msg_send![
                        &**source,
                        draggingSession: ptr::null_mut::<NSDraggingSession>(),
                        sourceOperationMaskForDraggingContext: context,
                    ]
                };
                assert_eq!(operations, NSDragOperation::Copy);
            }
        });
    }
}
