//! The text a key types into a field of the editor, as the system's text input gives it.
//!
//! baseview passes a key with its event's characters, which are those of the keyboard layout the key was read with. A
//! view that is no client of the text input leaves the layout to whatever set it last: under ABC, after Korean, letters
//! come as Hangul jamo. The view is made a client, so that a key typed into a field goes through the text input of the
//! input source the user chose, and the text it inserts is the key's. Text an input method composes is not shown as it
//! is composed: the text is taken as the method inserts it, with a key, and any it inserts between keys is dropped.

use std::cell::RefCell;

use objc2::ffi::{class_addMethod, class_addProtocol};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, Imp, Sel};
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSEventType, NSView};
use objc2_foundation::{
    NSArray, NSAttributedString, NSPoint, NSRange, NSRect, NSString, NSUInteger,
};
use raw_window_handle::HasWindowHandle;

use super::view::with_view;

thread_local! {
    /// The text the view's text input inserts as a key goes through it; `None` between keys.
    static INSERTED: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// No place in the view's text, AppKit's `NSNotFound`: it keeps no selection and no marked text.
const NOWHERE: NSRange = NSRange {
    location: isize::MAX as NSUInteger,
    length: 0,
};

/// Makes the view of `window` a client of the system's text input, which keeps nothing but takes the text inserted.
pub(crate) fn take_text_input(window: &impl HasWindowHandle) {
    let Some(client) = AnyProtocol::get(c"NSTextInputClient") else {
        return;
    };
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
                        nowhere,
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
    });
}

/// The text the key press AppKit is handing out types in the view of `window`, as the view's text input inserts it;
/// `None` when the event AppKit is handing out is no key press.
pub(crate) fn typed_text(window: &impl HasWindowHandle) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    if event.r#type() != NSEventType::KeyDown {
        return None;
    }
    with_view(window, |view| {
        INSERTED.set(Some(String::new()));
        view.interpretKeyEvents(&NSArray::from_retained_slice(&[event]));
        INSERTED.take()
    })
    .flatten()
}

/// The view's `insertText:replacementRange:`: keeps the text, an `NSString` or an `NSAttributedString`, for the key.
extern "C-unwind" fn insert_text(_: &NSView, _: Sel, text: &AnyObject, _: NSRange) {
    let text = if let Some(attributed) = text.downcast_ref::<NSAttributedString>() {
        attributed.string().to_string()
    } else if let Some(plain) = text.downcast_ref::<NSString>() {
        plain.to_string()
    } else {
        return;
    };
    INSERTED.with_borrow_mut(|inserted| {
        if let Some(inserted) = inserted {
            inserted.push_str(&text);
        }
    });
}

/// The view's `doCommandBySelector:`: a key that types nothing, as Return or an arrow, reaches egui as a key.
extern "C-unwind" fn do_command(_: &NSView, _: Sel, _: Sel) {}

/// The view's `setMarkedText:selectedRange:replacementRange:`: marked text is not shown.
extern "C-unwind" fn set_marked_text(_: &NSView, _: Sel, _: &AnyObject, _: NSRange, _: NSRange) {}

/// The view's `unmarkText`.
extern "C-unwind" fn unmark_text(_: &NSView, _: Sel) {}

/// The view's `selectedRange` and `markedRange`.
extern "C-unwind" fn nowhere(_: &NSView, _: Sel) -> NSRange {
    NOWHERE
}

/// The view's `hasMarkedText`.
extern "C-unwind" fn has_marked_text(_: &NSView, _: Sel) -> Bool {
    Bool::NO
}

/// The view's `attributedSubstringForProposedRange:actualRange:`: the view keeps no text to give.
extern "C-unwind" fn substring(_: &NSView, _: Sel, _: NSRange, _: *mut NSRange) -> *mut AnyObject {
    std::ptr::null_mut()
}

/// The view's `validAttributesForMarkedText`: none.
extern "C-unwind" fn marked_text_attributes(_: &NSView, _: Sel) -> *mut NSArray {
    Retained::autorelease_return(NSArray::new())
}

/// The view's `firstRectForCharacterRange:actualRange:`: the view keeps no text to place.
extern "C-unwind" fn first_rect(_: &NSView, _: Sel, _: NSRange, _: *mut NSRange) -> NSRect {
    NSRect::ZERO
}

/// The view's `characterIndexForPoint:`.
extern "C-unwind" fn character_index(_: &NSView, _: Sel, _: NSPoint) -> NSUInteger {
    NOWHERE.location
}
