//! Native menus on macOS: AppKit's `NSMenu`, which opens over the host's windows. The window shows it under the control
//! that asked, waits while AppKit tracks it, and gives the editor the item chosen.
//!
//! An item's action goes to an object of a class registered once per loaded image, its name made unique by an address
//! in the image, so that the VST3 and AU bundles loaded in one host do not register the same class twice.

use std::cell::Cell;
use std::ffi::CString;
use std::sync::OnceLock;

use egui::Pos2;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, MainThreadMarker, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSInteger, NSPoint, NSString};
use raw_window_handle::HasWindowHandle;

use crate::menu::Item;
use plugframe::panics;

use super::view;

const CLASS_PREFIX: &str = "PlugframeMenuTarget_";

thread_local! {
    /// The tag of the item chosen in the menu open now; menus open only on the main thread.
    static CHOSEN: Cell<Option<NSInteger>> = const { Cell::new(None) };
}

/// Shows `items` in the editor's view, which `window` gives, with the menu's top left corner at `at` in logical
/// pixels from the view's top left, and returns the choice of the item chosen, if any. Returns once the menu has
/// closed.
pub(crate) fn pop_up<T>(window: &impl HasWindowHandle, at: Pos2, items: Vec<Item<T>>) -> Option<T> {
    view::with_view(window, |view| pop_up_in(view, at, items)).flatten()
}

fn pop_up_in<T>(view: &NSView, at: Pos2, items: Vec<Item<T>>) -> Option<T> {
    let mtm = MainThreadMarker::new().expect("the editor opens menus on the main thread");
    let target: Retained<AnyObject> = {
        let class = target_class();
        // SAFETY: the class derives from NSObject, whose `new` makes an initialised instance.
        unsafe { msg_send![class, new] }
    };
    let mut choices = Vec::new();
    let menu = build(mtm, &target, items, &mut choices);
    CHOSEN.set(None);
    // The editor's view is flipped: its origin is at the top left, as egui's.
    let at = NSPoint::new(f64::from(at.x), f64::from(at.y));
    menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(view));
    let chosen = CHOSEN.take()?;
    choices.into_iter().nth(usize::try_from(chosen).ok()?)
}

/// A menu of `items`, whose choices are added to `choices` in the order of their tags.
fn build<T>(
    mtm: MainThreadMarker,
    target: &AnyObject,
    items: Vec<Item<T>>,
    choices: &mut Vec<T>,
) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for item in items {
        match item {
            Item::Choice {
                label,
                checked,
                choice,
            } => {
                let item = menu_item(mtm, &label, Some(sel!(choose:)));
                // SAFETY: the target answers `choose:`, and lives until the menu has closed.
                unsafe { item.setTarget(Some(target)) };
                item.setTag(choices.len() as NSInteger);
                item.setState(if checked {
                    NSControlStateValueOn
                } else {
                    NSControlStateValueOff
                });
                choices.push(choice);
                menu.addItem(&item);
            }
            Item::Note(label) => {
                let item = menu_item(mtm, &label, None);
                item.setEnabled(false);
                menu.addItem(&item);
            }
            Item::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
        }
    }
    menu
}

fn menu_item(mtm: MainThreadMarker, label: &str, action: Option<Sel>) -> Retained<NSMenuItem> {
    // SAFETY: the action is `choose:` or none.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(label),
            action,
            &NSString::new(),
        )
    }
}

/// The class of the items' target, registered on first use.
fn target_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        let address = choose as unsafe extern "C-unwind" fn(_, _, _) as usize;
        let name = CString::new(format!("{CLASS_PREFIX}{address:x}"))
            .expect("the menu target's class name has no nul byte");
        let Some(mut builder) = ClassBuilder::new(&name, NSObject::class()) else {
            // This image was loaded at the same address before and registered the class then.
            return AnyClass::get(&name).expect(
                "a menu target class that could not be registered again was registered before",
            );
        };
        // SAFETY: `choose` has the signature of an action method: the receiver, the selector and the sender;
        // `works_when_modal` that of `worksWhenModal`, which takes no argument and gives a BOOL.
        unsafe {
            builder.add_method(
                sel!(choose:),
                choose as unsafe extern "C-unwind" fn(_, _, _),
            );
            builder.add_method(
                sel!(worksWhenModal),
                works_when_modal as extern "C-unwind" fn(_, _) -> _,
            );
        }
        builder.register()
    })
}

/// The items' action: notes the tag of the item chosen.
///
/// # Safety
///
/// `sender` is null or a menu item alive for the call, as AppKit sends the action with the item chosen.
unsafe extern "C-unwind" fn choose(_this: &AnyObject, _cmd: Sel, sender: *mut NSMenuItem) {
    panics::caught((), || {
        // SAFETY: the caller passes null or an item alive for the call.
        let Some(item) = (unsafe { sender.as_ref() }) else {
            return;
        };
        CHOSEN.set(Some(item.tag()));
    })
}

/// Whether the target takes the items' action while a window is modal: yes, as the editor may be in one, as Audacity's
/// effect dialog is, where AppKit sends an action only to a target that says so.
extern "C-unwind" fn works_when_modal(_this: &AnyObject, _cmd: Sel) -> Bool {
    Bool::YES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_items_target_works_in_a_modal_window() {
        let target: Retained<AnyObject> = {
            // SAFETY: the class derives from NSObject, whose `new` makes an initialised instance.
            unsafe { msg_send![target_class(), new] }
        };
        // SAFETY: the target answers `worksWhenModal` with a BOOL.
        let works: bool = unsafe { msg_send![&*target, worksWhenModal] };
        assert!(works);
    }
}
