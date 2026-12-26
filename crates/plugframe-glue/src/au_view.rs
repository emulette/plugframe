//! The AU editor's view, which an AU v2 host makes with the view factory class the unit names in its Cocoa UI property:
//! the host looks the class up by name in the bundle it is told, makes a factory, and asks it for a view of the unit.
//! The view is a container the plugin's editor opens in, as in the host's window in other formats; it sizes itself when
//! the editor asks, and the host follows its frame. The editor closes when the host lets the view go.
//!
//! The editor's edits go to the unit as a host's would, with `AudioUnitSetParameter`, and its listeners hear of them,
//! with the begin and end of each gesture; an edit of the host bypass sets the unit's bypass property. The plugin's edits
//! through its `ParameterEdits` go so too, as the unit's timer ticks, with or without a view open.
//!
//! Both classes are registered at run time under names made unique by an address in the loaded image, so that two
//! plugins, or two builds of one, loaded in one host do not register the same class. A class registered at run time
//! belongs to no bundle of its own: `NSBundle` places it in the host's main bundle, and that is the bundle the unit
//! names, so that the host's lookup of the class in it finds it.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_uint, c_void};
use std::mem::offset_of;
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use objc2::rc::{Allocated, Retained, Weak};
use objc2::runtime::{
    AnyClass, AnyObject, AnyProtocol, ClassBuilder, MessageReceiver, NSObject, Sel,
};
use objc2::{ClassType, MainThreadMarker, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSBundle, NSPoint, NSRect, NSSize, NSString};
use plugframe::wrapper::OpenedEditor;
use plugframe::{HostEdits, Parameters, ParentWindow, panics, wrapper};

use crate::abi::{PfEditor, PfPlugin, tell_gathered};

const FACTORY_PREFIX: &str = "PlugframeAUViewFactory_";
const VIEW_PREFIX: &str = "PlugframeAUView_";
/// The protocol a view factory conforms to, registered by a host that checks it.
const FACTORY_PROTOCOL: &CStr = c"AUCocoaUIBase";
/// The view's instance variable: its open editor, boxed, or null.
const EDITOR_IVAR: &CStr = c"plugframeEditor";
/// The AU glue's private property that gives a unit's instance, a `PfPlugin` pointer, in the global scope; the glue
/// knows it as `PLUGFRAME_AU_PROPERTY_PLUGIN`.
const PLUGIN_PROPERTY: u32 = 64_000;
const GLOBAL_SCOPE: u32 = 0;
/// The factory's interface version, as the Cocoa UI protocol defines it.
const INTERFACE_VERSION: c_uint = 0;
const BEGIN_GESTURE: u32 = 1;
const END_GESTURE: u32 = 2;
/// AudioToolbox's `kAudioUnitProperty_BypassEffect`, a `UInt32`.
const BYPASS_PROPERTY: u32 = 21;

/// AudioToolbox's `AudioUnitParameter`.
#[repr(C)]
#[derive(Clone, Copy)]
struct AudioUnitParameter {
    unit: *mut c_void,
    id: u32,
    scope: u32,
    element: u32,
}

/// AudioToolbox's `AudioUnitEvent` for a parameter's gesture: its union's parameter.
#[repr(C)]
struct AudioUnitEvent {
    kind: u32,
    parameter: AudioUnitParameter,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioUnitGetProperty(
        unit: *mut c_void,
        id: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioUnitSetProperty(
        unit: *mut c_void,
        id: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    fn AudioUnitSetParameter(
        unit: *mut c_void,
        id: u32,
        scope: u32,
        element: u32,
        value: f32,
        offset: u32,
    ) -> i32;
    fn AUParameterListenerNotify(
        listener: *mut c_void,
        object: *mut c_void,
        parameter: *const AudioUnitParameter,
    ) -> i32;
    fn AUEventListenerNotify(
        listener: *mut c_void,
        object: *mut c_void,
        event: *const AudioUnitEvent,
    ) -> i32;
}

/// Where an AU v2 host finds the view factory: the bundle, as a `CFURLRef`, and the class name, as a `CFStringRef`,
/// each owned by the caller; both null when they could not be made.
#[repr(C)]
pub struct PfCocoaView {
    /// The bundle holding the view factory.
    pub bundle: *mut c_void,
    /// The name of the view factory's class.
    pub class_name: *mut c_void,
}

// The C header asserts the same layout, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfCocoaView>() == 16 && offset_of!(PfCocoaView, class_name) == 8);

/// The view factory, for the unit's Cocoa UI property; registered on first use. Called on any thread.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub extern "C" fn plugframe_au_cocoa_view() -> PfCocoaView {
    panics::caught(
        PfCocoaView {
            bundle: ptr::null_mut(),
            class_name: ptr::null_mut(),
        },
        || {
            let class = factory_class();
            // SAFETY: the class is registered.
            let bundle = unsafe { NSBundle::bundleForClass(class) }.bundleURL();
            let name = NSString::from_str(&class.name().to_string_lossy());
            PfCocoaView {
                bundle: Retained::into_raw(bundle).cast(),
                class_name: Retained::into_raw(name).cast(),
            }
        },
    )
}

fn factory_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        register(FACTORY_PREFIX, NSObject::class(), |builder| {
            if let Some(protocol) = AnyProtocol::get(FACTORY_PROTOCOL) {
                builder.add_protocol(protocol);
            }
            // SAFETY: each function has the signature of the method it implements: the receiver and the selector,
            // then the method's arguments.
            unsafe {
                builder.add_method(
                    sel!(interfaceVersion),
                    interface_version as extern "C-unwind" fn(_, _) -> _,
                );
                builder.add_method(
                    sel!(uiViewForAudioUnit:withSize:),
                    view_for_unit as unsafe extern "C-unwind" fn(_, _, _, _) -> _,
                );
            }
        })
    })
}

fn view_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| {
        register(VIEW_PREFIX, NSView::class(), |builder| {
            builder.add_ivar::<*mut c_void>(EDITOR_IVAR);
            // SAFETY: `dealloc` takes the receiver and the selector, and calls the superclass's `dealloc` last.
            unsafe {
                builder.add_method(sel!(dealloc), dealloc as unsafe extern "C-unwind" fn(_, _));
            }
        })
    })
}

/// Registers a subclass of `superclass` named `prefix` and an address in this image, which `build` adds to; or the
/// one registered before, when this image was loaded at the same address then.
fn register(
    prefix: &str,
    superclass: &AnyClass,
    build: impl FnOnce(&mut ClassBuilder),
) -> &'static AnyClass {
    let address = interface_version as extern "C-unwind" fn(_, _) -> _ as usize;
    let name = CString::new(format!("{prefix}{address:x}"))
        .expect("the AU view classes' names have no nul byte");
    let Some(mut builder) = ClassBuilder::new(&name, superclass) else {
        return AnyClass::get(&name).expect("an AU view class that could not be registered again was registered before, with its instance variable");
    };
    build(&mut builder);
    builder.register()
}

extern "C-unwind" fn interface_version(_this: &AnyObject, _cmd: Sel) -> c_uint {
    panics::caught(0, || INTERFACE_VERSION)
}

/// A new view of the editor of `unit`, autoreleased; null when the unit is not a plugframe plugin, the plugin has no
/// editor, or it does not open.
///
/// # Safety
///
/// `unit` is an AU instance the host made, alive for the call, as the host passes it to the view factory.
unsafe extern "C-unwind" fn view_for_unit(
    _this: &AnyObject,
    _cmd: Sel,
    unit: *mut c_void,
    _size: NSSize,
) -> *mut AnyObject {
    panics::caught(ptr::null_mut(), || {
        // SAFETY: the caller passes its live unit.
        let (Some(plugin), Some(_)) = (unsafe { plugin_of(unit) }, MainThreadMarker::new()) else {
            return ptr::null_mut();
        };
        // SAFETY: the unit gives its own instance, alive while the unit is, which it is during this call.
        let plugin = unsafe { plugin.as_ref() };
        let glued = plugin.glued();
        let Some((width, height)) = plugin.with_editor(|editor| editor.size()) else {
            return ptr::null_mut();
        };
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
        let class = view_class();
        // SAFETY: the class derives from NSView, which `alloc` and `initWithFrame:` make an initialised instance of.
        let view: Retained<NSView> = unsafe {
            let allocated: Allocated<NSView> = msg_send![class, alloc];
            msg_send![allocated, initWithFrame: frame]
        };
        let parent = NonNull::from(&*view).cast::<c_void>();
        let host = Rc::new(UnitHost {
            unit,
            parameters: Arc::clone(glued.parameters()),
            view: Some(Weak::from_retained(&view)),
            gestures: Rc::clone(&plugin.gestures),
        });
        let context = glued.editor_context(host);
        // SAFETY: the NSView made above, on the main thread, which holds the editor and closes it as it goes.
        let parent = unsafe { ParentWindow::new(parent) };
        let open = match plugin
            .with_editor(|editor| OpenedEditor::open(&mut **editor, parent, None, context))
        {
            Some(Ok(open)) => open,
            Some(Err(error)) => {
                log::error!("{error}");
                return ptr::null_mut();
            }
            None => return ptr::null_mut(),
        };
        let editor = Box::into_raw(Box::new(PfEditor { open }));
        // SAFETY: the view is of the class with the editor's instance variable, a pointer, and nothing else holds it yet.
        unsafe { *editor_slot(&view) = editor.cast() };
        Retained::autorelease_return(view).cast()
    })
}

/// The open editor of `view`, one of the view class.
///
/// # Safety
///
/// `view` is of the view class, and nothing else reads or writes the slot during the borrow.
unsafe fn editor_slot(view: &NSView) -> *mut *mut c_void {
    let ivar = view_class()
        .instance_variable(EDITOR_IVAR)
        .expect("an AU view class that could not be registered again was registered before, with its instance variable");
    // SAFETY: the view's class has the instance variable, a pointer, as the caller promises.
    unsafe { ivar.load_ptr::<*mut c_void>(view) }
}

/// Closes the view's editor, if it opened, then lets AppKit free the view.
///
/// # Safety
///
/// `this` is a view of the view class that AppKit is freeing, and `cmd` is `dealloc`: AppKit's call to the method.
unsafe extern "C-unwind" fn dealloc(this: *mut NSView, cmd: Sel) {
    panics::caught((), || {
        // SAFETY: AppKit sends `dealloc` to a view of the view class, still whole until the superclass's `dealloc`.
        let editor = unsafe { std::mem::replace(&mut *editor_slot(&*this), ptr::null_mut()) };
        if !editor.is_null() {
            // SAFETY: the slot held the box `view_for_unit` made, taken out of it above; dropping it closes the editor.
            drop(unsafe { Box::from_raw(editor.cast::<PfEditor>()) });
        }
        // SAFETY: the superclass's `dealloc` takes no arguments, and is called once, last.
        unsafe { MessageReceiver::send_super_message(this, NSView::class(), cmd, ()) }
    })
}

/// The instance of the AU `unit`, from the glue's private property; `None` when the unit does not give one.
///
/// # Safety
///
/// `unit` is an AU instance the host made, alive for the call.
unsafe fn plugin_of(unit: *mut c_void) -> Option<NonNull<PfPlugin>> {
    let mut plugin: *mut PfPlugin = ptr::null_mut();
    let mut size = size_of::<*mut PfPlugin>() as u32;
    // SAFETY: the caller passes a live unit; the property writes one pointer, the size given.
    let status = unsafe {
        AudioUnitGetProperty(
            unit,
            PLUGIN_PROPERTY,
            GLOBAL_SCOPE,
            0,
            (&raw mut plugin).cast(),
            &mut size,
        )
    };
    if status != 0 || size as usize != size_of::<*mut PfPlugin>() {
        return None;
    }
    NonNull::new(plugin)
}

/// On the host's main thread, as the unit's timer ticks: tells the unit's host the edits the plugin made through its
/// `ParameterEdits` since the last call, as the editor's are, with or without a view open. A listener the unit's calls
/// reach may dispose of the unit, which frees the instance: the edits are gathered from the instance first, and each is
/// told only while `alive`, called with `context`, says the unit lives.
///
/// # Safety
///
/// `plugin` is the live instance of `unit`, the unit the host made, as the call begins; `alive` says whether they still
/// live, and may be called until the call returns.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn plugframe_au_take_edits(
    plugin: *const PfPlugin,
    unit: *mut c_void,
    context: *mut c_void,
    alive: extern "C" fn(context: *mut c_void) -> bool,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance as the call begins.
        let gestures = Rc::clone(&unsafe { &*plugin }.gestures);
        // SAFETY: as above.
        unsafe {
            tell_gathered(
                plugin,
                |parameters| UnitHost {
                    unit,
                    parameters,
                    view: None,
                    gestures,
                },
                || alive(context),
            );
        }
    });
}

/// On the host's main thread, as the unit's timer ticks, after the edits: calls the plugin's `on_main_thread` where it
/// asked for that since the last call, its context's edits reaching the unit's host as the plugin's others do. The
/// instance is not reached once the plugin is called, which may have the host dispose of the unit, as a modal dialog
/// does.
///
/// # Safety
///
/// `plugin` is the live instance of `unit`, the unit the host made, as the call begins; `plugframe_au_unit_gone` is
/// called before the unit is gone.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn plugframe_au_call_main_thread(
    plugin: *const PfPlugin,
    unit: *mut c_void,
) {
    panics::caught((), || {
        let call = {
            // SAFETY: the caller passes a live instance, which nothing frees before the call runs.
            let plugin = unsafe { &*plugin };
            let glued = plugin.glued();
            glued.main_thread_call(&|| {
                Rc::new(LivingUnit {
                    lives: Arc::downgrade(&plugin.unit_lives),
                    host: UnitHost {
                        unit,
                        parameters: Arc::clone(glued.parameters()),
                        view: None,
                        gestures: Rc::clone(&plugin.gestures),
                    },
                })
            })
        };
        if let Some(call) = call {
            call();
        }
    });
}

/// On any thread, as the unit's destructor starts: the contexts the plugin kept from its calls on the main thread reach
/// the unit no more.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn plugframe_au_unit_gone(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { &*plugin }
            .unit_lives
            .store(false, Ordering::Release);
    });
}

/// On the host's main thread: whether a gesture of the plugin's edits, its editor's or one outside it, is open, begun
/// and told the unit's host but not ended.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn plugframe_au_gesture_open(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { &*plugin }.gestures.get() > 0
    })
}

/// What the unit's host does for the plugin's edits: the unit takes them as a host's, and, for an open editor, the view
/// follows the editor's size, which the host follows.
struct UnitHost {
    unit: *mut c_void,
    parameters: Arc<Parameters>,
    /// The open editor's view; none for the edits made outside the editor.
    view: Option<Weak<NSView>>,
    /// The instance's gestures told and not ended.
    gestures: Rc<Cell<u32>>,
}

impl UnitHost {
    /// The plugin's parameter at `index` as the unit's; `None` for the host bypass, which is the unit's property.
    fn parameter(&self, index: usize) -> Option<AudioUnitParameter> {
        if index == self.parameters.bypass_index() {
            return None;
        }
        let parameter = self.parameters.info(index)?;
        Some(AudioUnitParameter {
            unit: self.unit,
            id: parameter.numeric_id(),
            scope: GLOBAL_SCOPE,
            element: 0,
        })
    }

    fn gesture(&self, index: usize, kind: u32) {
        if let Some(parameter) = self.parameter(index) {
            let event = AudioUnitEvent { kind, parameter };
            // SAFETY: the unit outlives its view, and lives at each edit told outside it; the event is valid for the
            // call.
            unsafe { AUEventListenerNotify(ptr::null_mut(), ptr::null_mut(), &event) };
        }
    }
}

/// The unit's host for a context outside the editor, which the plugin may keep past the unit: it reaches the unit while
/// that lives.
struct LivingUnit {
    lives: std::sync::Weak<AtomicBool>,
    host: UnitHost,
}

impl LivingUnit {
    fn living(&self) -> Option<&UnitHost> {
        self.lives
            .upgrade()
            .is_some_and(|lives| lives.load(Ordering::Acquire))
            .then_some(&self.host)
    }
}

impl HostEdits for LivingUnit {
    fn begin(&self, index: usize) {
        if let Some(host) = self.living() {
            host.begin(index);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(host) = self.living() {
            host.perform(index, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(host) = self.living() {
            host.end(index);
        }
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
}

impl HostEdits for UnitHost {
    fn begin(&self, index: usize) {
        self.gestures.set(self.gestures.get().saturating_add(1));
        self.gesture(index, BEGIN_GESTURE);
    }

    fn perform(&self, index: usize, normalized: f64) {
        if index == self.parameters.bypass_index() {
            // The value told, not the parameter's: a render sets the parameter to the unit's bypass property until
            // this sets it.
            let bypassed = u32::from(normalized >= 0.5);
            // SAFETY: the unit outlives its view, and lives at each edit told outside it; the property takes the
            // `UInt32` given, of its size.
            unsafe {
                AudioUnitSetProperty(
                    self.unit,
                    BYPASS_PROPERTY,
                    GLOBAL_SCOPE,
                    0,
                    (&raw const bypassed).cast(),
                    size_of::<u32>() as u32,
                );
            }
            return;
        }
        let (Some(parameter), Some(info)) = (self.parameter(index), self.parameters.info(index))
        else {
            return;
        };
        let plain = wrapper::host_plain(info, info.plain(normalized)) as f32;
        // SAFETY: the unit outlives its view, and lives at each edit told outside it; the parameter is valid for the
        // calls.
        unsafe {
            AudioUnitSetParameter(
                parameter.unit,
                parameter.id,
                parameter.scope,
                parameter.element,
                plain,
                0,
            );
            AUParameterListenerNotify(ptr::null_mut(), ptr::null_mut(), &parameter);
        }
    }

    fn end(&self, index: usize) {
        self.gestures.set(self.gestures.get().saturating_sub(1));
        self.gesture(index, END_GESTURE);
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        let Some(view) = self.view.as_ref().and_then(Weak::load) else {
            return false;
        };
        view.setFrameSize(NSSize::new(width, height));
        true
    }
}
