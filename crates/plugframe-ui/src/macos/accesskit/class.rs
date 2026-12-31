//! Classes registered under a name that is a base and a random suffix, so that each image holding this code, as a
//! plug-in's VST3 and AU loaded in one host, registers classes of its own: a class name is the process's, and
//! registering one twice fails. An object of such a class keeps its Rust state boxed in one instance variable.

use std::collections::hash_map::RandomState;
use std::ffi::c_void;
use std::hash::{BuildHasher, Hasher};

use objc2_v05::declare::ClassBuilder;
use objc2_v05::runtime::{AnyClass, AnyObject, Ivar, Sel};
use objc2_v05::{Message, msg_send, sel};

/// The instance variable that holds an object's state.
const STATE: &str = "plugframeState";
/// How many random names to try: one that is taken is the only expected failure, and another suffix avoids it.
const NAME_ATTEMPTS: usize = 8;

/// A class registered by `register`.
pub(super) struct Registered {
    pub(super) class: &'static AnyClass,
    superclass: &'static AnyClass,
    state: &'static Ivar,
}

/// A class registered by `register`, whose objects each hold a `State`.
pub(super) trait Stateful: Message {
    type State: 'static;

    /// The class, registered on first use.
    fn registered() -> &'static Registered;
}

/// Registers a subclass of `superclass` named `base` and a random suffix, whose objects hold a `T::State`, freed as
/// they are deallocated, with the methods `add_methods` adds.
///
/// # Panics
///
/// If the runtime refuses every name tried, which it does only when it cannot allocate the class.
pub(super) fn register<T: Stateful>(
    base: &str,
    superclass: &'static AnyClass,
    add_methods: impl FnOnce(&mut ClassBuilder),
) -> Registered {
    let mut builder = (0..NAME_ATTEMPTS)
        .find_map(|_| {
            let suffix = RandomState::new().build_hasher().finish();
            ClassBuilder::new(&format!("{base}_{suffix:016x}"), superclass)
        })
        .expect("the runtime registers an accessibility class under a random name, with its state's instance variable");
    builder.add_ivar::<*mut c_void>(STATE);
    // SAFETY: `dealloc` has the signature of NSObject's `dealloc`: the receiver and the selector, giving nothing.
    unsafe {
        builder.add_method(sel!(dealloc), dealloc::<T> as unsafe extern "C" fn(_, _));
    }
    add_methods(&mut builder);
    let class = builder.register();
    let state = class
        .instance_variable(STATE)
        .expect("the runtime registers an accessibility class under a random name, with its state's instance variable");
    Registered {
        class,
        superclass,
        state,
    }
}

/// Gives `object`, just initialized, its state.
pub(super) fn set_state<T: Stateful>(object: &T, state: T::State) {
    let object: &AnyObject = object_of(object);
    let boxed = Box::into_raw(Box::new(state)).cast::<c_void>();
    // SAFETY: the object is of `T`'s class, which has the instance variable, a pointer; it holds null until now, as
    // allocation zeroes an object, and an object is given its state once.
    unsafe {
        T::registered()
            .state
            .load_ptr::<*mut c_void>(object)
            .write(boxed)
    };
}

/// The state of `object`, which `set_state` gave it.
///
/// # Panics
///
/// If the object was not given its state, which `new` of each class does as it makes one.
pub(super) fn state<T: Stateful>(object: &T) -> &T::State {
    let object: &AnyObject = object_of(object);
    // SAFETY: the object is of `T`'s class, which has the instance variable, a pointer to a `T::State` or null.
    let state = unsafe { *T::registered().state.load::<*mut c_void>(object) };
    // SAFETY: a pointer `set_state` stored is to a `T::State` it boxed, freed only as the object is deallocated.
    unsafe { state.cast::<T::State>().as_ref() }
        .expect("an accessibility object is given its state as it is made")
}

/// `object` as the runtime sees it.
fn object_of<T: Message>(object: &T) -> &AnyObject {
    // SAFETY: an object of a `Message` type is an Objective-C object.
    unsafe { &*std::ptr::from_ref(object).cast::<AnyObject>() }
}

/// Declares `$name`, a subclass of `$superclass` registered by `register` under the name `$base` and a suffix, whose
/// objects each hold a `$state`, with the methods `$add_methods` adds.
macro_rules! stateful_class {
    ($(#[$meta:meta])* $vis:vis struct $name:ident: $superclass:ident, $base:literal, $state:ty, $add_methods:expr) => {
        $(#[$meta])*
        #[repr(C)]
        $vis struct $name {
            superclass: $superclass,
        }

        // SAFETY: the struct is laid out as its superclass, an object.
        unsafe impl objc2_v05::encode::RefEncode for $name {
            const ENCODING_REF: objc2_v05::encode::Encoding = objc2_v05::encode::Encoding::Object;
        }

        // SAFETY: the class's objects take messages, as their superclass's do.
        unsafe impl objc2_v05::Message for $name {}

        impl std::ops::Deref for $name {
            type Target = $superclass;

            fn deref(&self) -> &Self::Target {
                &self.superclass
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name)).finish_non_exhaustive()
            }
        }

        // SAFETY: `register` registers the class as a subclass of `Super`, whose mutability it has, and the struct is
        // laid out as `Super`.
        unsafe impl objc2_v05::ClassType for $name {
            type Super = $superclass;
            type Mutability = objc2_v05::mutability::InteriorMutable;
            const NAME: &'static str = $base;

            fn class() -> &'static objc2_v05::runtime::AnyClass {
                <Self as $crate::platform::accesskit::class::Stateful>::registered().class
            }

            fn as_super(&self) -> &Self::Super {
                &self.superclass
            }

            fn as_super_mut(&mut self) -> &mut Self::Super {
                &mut self.superclass
            }
        }

        impl $crate::platform::accesskit::class::Stateful for $name {
            type State = $state;

            fn registered() -> &'static $crate::platform::accesskit::class::Registered {
                static REGISTERED: std::sync::OnceLock<$crate::platform::accesskit::class::Registered> =
                    std::sync::OnceLock::new();
                REGISTERED.get_or_init(|| {
                    $crate::platform::accesskit::class::register::<Self>(
                        $base,
                        <$superclass as objc2_v05::ClassType>::class(),
                        $add_methods,
                    )
                })
            }
        }
    };
}

pub(super) use stateful_class;

/// Frees the object's state, then deallocates it as its superclass does.
///
/// # Safety
///
/// The runtime calls it, as the `dealloc` of an object of `T`'s class.
unsafe extern "C" fn dealloc<T: Stateful>(this: *mut AnyObject, _cmd: Sel) {
    let registered = T::registered();
    // SAFETY: the runtime deallocates an object of `T`'s class, alive until the superclass's `dealloc` returns; its
    // state is null or a `T::State` that `set_state` boxed, which nothing reads once the object is deallocating.
    unsafe {
        let state = registered.state.load_ptr::<*mut c_void>(&*this);
        if !(*state).is_null() {
            drop(Box::from_raw((*state).cast::<T::State>()));
            state.write(std::ptr::null_mut());
        }
        let _: () = msg_send![super(&*this, registered.superclass), dealloc];
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2_foundation_v02::NSObject;
    use objc2_v05::rc::Id;
    use objc2_v05::{ClassType, msg_send_id};

    use super::*;

    /// Counts its drops.
    struct Counted(Arc<AtomicUsize>);

    impl Drop for Counted {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }

    stateful_class!(struct Probe: NSObject, "PlugframeAccessKitTest", Counted, |_| {});

    #[test]
    fn a_class_registered_again_under_its_name_is_another_class() {
        let first = register::<Probe>(Probe::NAME, NSObject::class(), |_| {});
        let second = register::<Probe>(Probe::NAME, NSObject::class(), |_| {});
        assert_ne!(first.class.name(), second.class.name());
        assert!(first.class.name().starts_with(Probe::NAME));
    }

    #[test]
    fn an_object_holds_its_state_until_it_is_deallocated() {
        let dropped = Arc::new(AtomicUsize::new(0));
        // SAFETY: `init` is NSObject's initializer, which takes nothing and gives the object it was sent to.
        let probe: Id<Probe> = unsafe { msg_send_id![Probe::alloc(), init] };
        set_state(&*probe, Counted(Arc::clone(&dropped)));
        assert!(Arc::ptr_eq(&state(&*probe).0, &dropped));
        assert_eq!(dropped.load(Ordering::Relaxed), 0);
        drop(probe);
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
    }
}
