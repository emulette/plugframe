// Copyright 2022 The AccessKit Authors. All rights reserved.
// Licensed under the Apache License, Version 2.0 (found in
// the LICENSE-APACHE file) or the MIT license (found in
// the LICENSE-MIT file), at your option.

//! An adapter that answers a view's accessibility methods. AccessKit's subclassing adapter gives the view a subclass of
//! its class, kept for each class; baseview makes a class for each view and disposes of it with the view, so the
//! methods are added to the view's own class instead, and go with it.

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use objc2_app_kit_v02::NSView;
use objc2_foundation_v02::{MainThreadMarker, NSArray, NSObject, NSPoint};
use objc2_v05::{
    ClassType,
    encode::{Encode, EncodeArguments, EncodeReturn},
    ffi::{
        OBJC_ASSOCIATION_RETAIN_NONATOMIC, class_addMethod, objc_getAssociatedObject,
        objc_setAssociatedObject,
    },
    msg_send, msg_send_id,
    rc::Id,
    runtime::{AnyClass, AnyObject, Bool, MethodImplementation, Sel},
    sel,
};
use plugframe::panics::caught;
use std::{cell::RefCell, ffi::CString, ffi::c_void, fmt::Write, ptr::null_mut};

use super::adapter::Adapter;
use super::class::{self};
use super::event::QueuedEvents;

/// The key the view's associated object is kept under: the address of this static.
static ASSOCIATED_OBJECT_KEY: u8 = 0;

fn associated_object_key() -> *const c_void {
    std::ptr::from_ref(&ASSOCIATED_OBJECT_KEY).cast()
}

struct AssociatedObjectState {
    adapter: Adapter,
    activation_handler: Box<dyn ActivationHandler>,
}

struct AssociatedObjectIvars {
    state: RefCell<AssociatedObjectState>,
}

class::stateful_class!(
    /// The object a view holds its adapter in.
    struct AssociatedObject: NSObject, "AccessKitSubclassAssociatedObject", AssociatedObjectIvars, |_| {}
);

impl AssociatedObject {
    fn new(adapter: Adapter, activation_handler: impl 'static + ActivationHandler) -> Id<Self> {
        let state = RefCell::new(AssociatedObjectState {
            adapter,
            activation_handler: Box::new(activation_handler),
        });
        // SAFETY: `init` is NSObject's initializer, which takes nothing and gives the object it was sent to.
        let this: Id<Self> = unsafe { msg_send_id![Self::alloc(), init] };
        class::set_state(&*this, AssociatedObjectIvars { state });
        this
    }

    fn ivars(&self) -> &AssociatedObjectIvars {
        class::state(self)
    }
}

fn associated_object(view: &NSView) -> Option<&AssociatedObject> {
    // SAFETY: the view's object under the key is an `AssociatedObject` the view retains, or none; it lives while the
    // view does or until the adapter takes it away, which it does on the main thread, where these methods run too.
    unsafe {
        objc_getAssociatedObject(std::ptr::from_ref(view).cast(), associated_object_key())
            .cast::<AssociatedObject>()
            .as_ref()
    }
}

// Without its adapter, as after the adapter is dropped, the view answers as an `NSView`, the superclass of baseview's
// view class.

unsafe extern "C" fn children(this: &NSView, _cmd: Sel) -> *mut NSArray<NSObject> {
    caught(null_mut(), || {
        let Some(associated) = associated_object(this) else {
            // SAFETY: NSView's `accessibilityChildren` takes nothing and gives an array it does not own, or nil.
            return unsafe { msg_send![super(this, NSView::class()), accessibilityChildren] };
        };
        let mut state = associated.ivars().state.borrow_mut();
        let state_mut = &mut *state;
        state_mut
            .adapter
            .view_children(&mut *state_mut.activation_handler)
    })
}

unsafe extern "C" fn focus(this: &NSView, _cmd: Sel) -> *mut NSObject {
    caught(null_mut(), || {
        let Some(associated) = associated_object(this) else {
            // SAFETY: NSView's `accessibilityFocusedUIElement` takes nothing and gives an object it does not own, or
            // nil.
            return unsafe {
                msg_send![super(this, NSView::class()), accessibilityFocusedUIElement]
            };
        };
        let mut state = associated.ivars().state.borrow_mut();
        let state_mut = &mut *state;
        state_mut.adapter.focus(&mut *state_mut.activation_handler)
    })
}

unsafe extern "C" fn hit_test(this: &NSView, _cmd: Sel, point: NSPoint) -> *mut NSObject {
    caught(null_mut(), || {
        let Some(associated) = associated_object(this) else {
            // SAFETY: NSView's `accessibilityHitTest:` takes a point and gives an object it does not own, or nil.
            return unsafe { msg_send![super(this, NSView::class()), accessibilityHitTest: point] };
        };
        let mut state = associated.ivars().state.borrow_mut();
        let state_mut = &mut *state;
        state_mut
            .adapter
            .hit_test(point, &mut *state_mut.activation_handler)
    })
}

/// Adds `func` as the method `sel` of `class`; whether the class took it, which it does unless it has a method of its
/// own of that selector.
///
/// # Safety
///
/// `func` has the signature of the method `sel` of the class's objects.
unsafe fn add_method<F>(class: &AnyClass, sel: Sel, func: F) -> bool
where
    F: MethodImplementation<Callee = NSView>,
{
    // The receiver and the selector come first.
    let mut types = format!(
        "{}{}{}",
        F::Return::ENCODING_RETURN,
        <*mut AnyObject>::ENCODING,
        Sel::ENCODING
    );
    for encoding in F::Arguments::ENCODINGS {
        let _ = write!(types, "{encoding}");
    }
    let Ok(types) = CString::new(types) else {
        return false;
    };
    // SAFETY: the class is registered, and the caller gives a function of the method's signature, which the types
    // describe.
    let added = unsafe {
        class_addMethod(
            std::ptr::from_ref(class).cast_mut().cast(),
            sel.as_ptr(),
            Some(func.__imp()),
            types.as_ptr(),
        )
    };
    Bool::from_raw(added).as_bool()
}

/// Answers the accessibility methods of a view of baseview, whose class is the view's alone, from an AccessKit tree.
pub(crate) struct ViewAdapter {
    view: Id<NSView>,
    associated: Id<AssociatedObject>,
}

impl ViewAdapter {
    /// An adapter for `view`, which it retains while it lives; `None` if the view's class has a method of its own of
    /// a selector it answers, or the view has an adapter already. Called on the main thread, as the handlers are.
    pub(crate) fn new(
        view: &NSView,
        activation_handler: impl 'static + ActivationHandler,
        action_handler: impl 'static + ActionHandler,
    ) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        if associated_object(view).is_some() {
            return None;
        }
        let class: &AnyClass = AsRef::<AnyObject>::as_ref(view).class();
        // SAFETY: each function has the signature of the method of its selector: the receiver, a view, and the
        // selector, giving an object it does not own; `accessibilityHitTest:` takes a point as well.
        let added = unsafe {
            add_method(
                class,
                sel!(accessibilityChildren),
                children as unsafe extern "C" fn(_, _) -> _,
            ) && add_method(
                class,
                sel!(accessibilityFocusedUIElement),
                focus as unsafe extern "C" fn(_, _) -> _,
            ) && add_method(
                class,
                sel!(accessibilityHitTest:),
                hit_test as unsafe extern "C" fn(_, _, _) -> _,
            )
        };
        if !added {
            return None;
        }
        let retained_view = view.retain();
        let adapter = Adapter::new(&retained_view, false, action_handler, mtm);
        let associated = AssociatedObject::new(adapter, activation_handler);
        // SAFETY: the view retains the object under the key, which only this module sets and reads.
        unsafe {
            objc_setAssociatedObject(
                Id::as_ptr(&retained_view).cast_mut().cast(),
                associated_object_key(),
                Id::as_ptr(&associated).cast_mut().cast(),
                OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
        Some(Self {
            view: retained_view,
            associated,
        })
    }

    /// If and only if the tree has been initialized, call the provided function
    /// and apply the resulting update. Note: If the caller's implementation of
    /// [`ActivationHandler::request_initial_tree`] initially returned `None`,
    /// the [`TreeUpdate`] returned by the provided function must contain
    /// a full tree.
    ///
    /// If a [`QueuedEvents`] instance is returned, the caller must call
    /// [`QueuedEvents::raise`] on it.
    pub(crate) fn update_if_active(
        &mut self,
        update_factory: impl FnOnce() -> TreeUpdate,
    ) -> Option<QueuedEvents> {
        let mut state = self.associated.ivars().state.borrow_mut();
        state.adapter.update_if_active(update_factory)
    }

    /// Update the tree state based on whether the window is focused.
    ///
    /// If a [`QueuedEvents`] instance is returned, the caller must call
    /// [`QueuedEvents::raise`] on it.
    pub(crate) fn update_view_focus_state(&mut self, is_focused: bool) -> Option<QueuedEvents> {
        let mut state = self.associated.ivars().state.borrow_mut();
        state.adapter.update_view_focus_state(is_focused)
    }
}

impl Drop for ViewAdapter {
    fn drop(&mut self) {
        // SAFETY: as in `new`; without the object, the view's methods answer as an `NSView`'s.
        unsafe {
            objc_setAssociatedObject(
                Id::as_ptr(&self.view).cast_mut().cast(),
                associated_object_key(),
                null_mut(),
                OBJC_ASSOCIATION_RETAIN_NONATOMIC,
            );
        }
    }
}
