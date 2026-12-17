//! The editor view: the host's view, an `NSView` on macOS and an `HWND` on Windows, gets the plugin's editor. The
//! editor sizes itself: the view starts at the editor's size, and when the editor asks for another, the view asks the
//! host's frame to resize, and the host answers with `onSize`. The editor's edits go to the host through its handler.
//!
//! The host gives sizes in its own units: points on macOS, which are the editor's logical pixels, and physical pixels
//! on Windows. A Windows host that follows each monitor's DPI tells the view its scale with `setContentScaleFactor`;
//! the view passes it to the editor, which draws at it, and gives the host its size in pixels at that scale.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use plugframe::{Editor, HostEdits, OpenEditor, ParentWindow, Preset, panics};
#[cfg(windows)]
use vst3::Steinberg::IPlugViewContentScaleSupport;
#[cfg(windows)]
use vst3::Steinberg::IPlugViewContentScaleSupport_::ScaleFactor;
#[cfg(windows)]
use vst3::Steinberg::IPlugViewContentScaleSupportTrait;
#[cfg(windows)]
use vst3::Steinberg::kPlatformTypeHWND;
#[cfg(target_os = "macos")]
use vst3::Steinberg::kPlatformTypeNSView;
use vst3::Steinberg::{
    FIDString, IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewTrait, TBool, ViewRect, char16,
    int16, kInternalError, kInvalidArgument, kResultFalse, kResultOk, kResultTrue, tresult,
};
use vst3::{Class, ComPtr, ComRef, ComWrapper};

use crate::Vst3Plugin;
use crate::component::Shared;
use crate::errors;

/// The kind of view the editor opens in.
#[cfg(target_os = "macos")]
const PLATFORM_TYPE: FIDString = kPlatformTypeNSView;
#[cfg(windows)]
const PLATFORM_TYPE: FIDString = kPlatformTypeHWND;

/// The view's size in the host's units.
#[derive(Clone, Copy, PartialEq)]
struct Size {
    width: u32,
    height: u32,
}

impl Size {
    /// `width` by `height` logical pixels in the host's units at `scale`.
    fn from_logical(width: f64, height: f64, scale: Option<f64>) -> Self {
        let scale = scale.unwrap_or(1.0);
        Self {
            width: (width * scale).round() as u32,
            height: (height * scale).round() as u32,
        }
    }

    fn rect(self) -> ViewRect {
        ViewRect {
            left: 0,
            top: 0,
            right: self.width as i32,
            bottom: self.height as i32,
        }
    }

    fn from_rect(rect: &ViewRect) -> Self {
        Self {
            width: (rect.right - rect.left).max(0) as u32,
            height: (rect.bottom - rect.top).max(0) as u32,
        }
    }

    /// The editor's size in logical pixels, for this size in the host's units at `scale`.
    fn logical(self, scale: Option<f64>) -> (f64, f64) {
        let scale = scale.unwrap_or(1.0);
        (
            f64::from(self.width) / scale,
            f64::from(self.height) / scale,
        )
    }
}

/// What the view and its editor's requests share.
struct Frame {
    /// The size the host has, or is asked for.
    size: Cell<Size>,
    /// The scale the host gave, which it measures sizes at; none until it gives one, as hosts on macOS never do.
    scale: Cell<Option<f64>>,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    /// The view as the host holds it, without a reference of its own, to name it in resize requests.
    view: Cell<*mut IPlugView>,
}

/// The editor an instance keeps while it lives, which each of its views opens.
pub(crate) type KeptEditor = Rc<RefCell<Box<dyn Editor>>>;

pub(crate) struct View<P: Vst3Plugin> {
    editor: KeptEditor,
    shared: Arc<Shared<P>>,
    frame: Rc<Frame>,
    open: RefCell<Option<Box<dyn OpenEditor>>>,
}

impl<P: Vst3Plugin> Class for View<P> {
    #[cfg(target_os = "macos")]
    type Interfaces = (IPlugView,);
    #[cfg(windows)]
    type Interfaces = (IPlugView, IPlugViewContentScaleSupport);
}

impl<P: Vst3Plugin> View<P> {
    fn survey_id(&self) -> usize {
        Arc::as_ptr(&self.shared) as usize
    }

    /// A view of `editor`, editing the instance in `shared`, with one reference, for the host.
    pub(crate) fn create(editor: KeptEditor, shared: Arc<Shared<P>>) -> *mut IPlugView {
        let (width, height) = editor.borrow().size();
        let view = ComWrapper::new(View {
            editor,
            shared,
            frame: Rc::new(Frame {
                size: Cell::new(Size::from_logical(width, height, None)),
                scale: Cell::new(None),
                frame: RefCell::new(None),
                view: Cell::new(std::ptr::null_mut()),
            }),
            open: RefCell::new(None),
        });
        let pointer = view
            .to_com_ptr::<IPlugView>()
            .expect(errors::VST3_INTERFACE)
            .into_raw();
        view.frame.view.set(pointer);
        pointer
    }
}

impl<P: Vst3Plugin> View<P> {
    /// `kResultTrue` if the open editor took the key the host is handling, and `kResultFalse` otherwise.
    fn took_key(&self) -> tresult {
        if self
            .open
            .borrow()
            .as_ref()
            .is_some_and(|open| open.take_key())
        {
            kResultTrue
        } else {
            kResultFalse
        }
    }
}

impl<P: Vst3Plugin> IPlugViewTrait for View<P> {
    unsafe fn isPlatformTypeSupported(&self, platform_type: FIDString) -> tresult {
        panics::caught(kInternalError, || {
            crate::survey::line!(
                self.survey_id(),
                "view isPlatformTypeSupported {:?}: {}",
                survey_platform(platform_type),
                is_platform_type(platform_type)
            );
            if is_platform_type(platform_type) {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn attached(&self, parent: *mut c_void, platform_type: FIDString) -> tresult {
        panics::caught(kInternalError, || {
            crate::survey::line!(
                self.survey_id(),
                "view attached {:?}, parent null: {}",
                survey_platform(platform_type),
                parent.is_null()
            );
            let Some(parent) = NonNull::new(parent) else {
                return kInvalidArgument;
            };
            if !is_platform_type(platform_type) {
                return kResultFalse;
            }
            let host = Rc::new(ViewHost {
                shared: Arc::clone(&self.shared),
                frame: Rc::clone(&self.frame),
            });
            let context = self.shared.instance.editor_context(host);
            let scale = self.frame.scale.get();
            // SAFETY: the host's view of the platform type checked above, alive until it calls `removed`, which closes
            // the editor first, on the main thread, where the host attaches it.
            let parent = unsafe { ParentWindow::new(parent) };
            match self.editor.borrow_mut().open(parent, scale, context) {
                Ok(open) => {
                    *self.open.borrow_mut() = Some(open);
                    kResultOk
                }
                Err(error) => {
                    crate::survey::line!(self.survey_id(), "view attached failed: {error}");
                    log::error!("{error}");
                    kResultFalse
                }
            }
        })
    }

    unsafe fn removed(&self) -> tresult {
        panics::caught(kInternalError, || {
            crate::survey::line!(self.survey_id(), "view removed");
            self.open.borrow_mut().take();
            kResultOk
        })
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        panics::caught(kInternalError, || kResultFalse)
    }

    /// Whether the editor took the key: while it takes the keys, as while a field of it is typed in, so that the host
    /// does not take it as its own shortcut too, as REAPER takes Esc to close the plug-in's window. REAPER sends a key
    /// the editor took no further, not to the editor's view either, so the editor takes it from here.
    unsafe fn onKeyDown(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        panics::caught(kInternalError, || self.took_key())
    }

    unsafe fn onKeyUp(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        panics::caught(kInternalError, || self.took_key())
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable rectangle or null.
            let Some(size) = (unsafe { size.as_mut() }) else {
                return kInvalidArgument;
            };
            *size = self.frame.size.get().rect();
            crate::survey::line!(
                self.survey_id(),
                "view getSize: {}x{}",
                size.right - size.left,
                size.bottom - size.top
            );
            kResultOk
        })
    }

    unsafe fn onSize(&self, new_size: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid rectangle or null.
            let Some(new_size) = (unsafe { new_size.as_ref() }) else {
                return kInvalidArgument;
            };
            crate::survey::line!(
                self.survey_id(),
                "view onSize: {}x{}",
                new_size.right - new_size.left,
                new_size.bottom - new_size.top
            );
            let size = Size::from_rect(new_size);
            self.frame.size.set(size);
            if let Some(open) = self.open.borrow().as_ref() {
                let (width, height) = size.logical(self.frame.scale.get());
                if open.set_size(width, height).is_err() {
                    return kResultFalse;
                }
            }
            kResultOk
        })
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        panics::caught(kInternalError, || {
            crate::survey::line!(self.survey_id(), "view setFrame, null: {}", frame.is_null());
            // SAFETY: the host passes a valid frame or null.
            *self.frame.frame.borrow_mut() =
                unsafe { ComRef::from_raw(frame) }.map(|frame| frame.to_com_ptr());
            kResultOk
        })
    }

    /// Whether the host may resize the editor by its window's edges; an editor without limits sets its own size and
    /// asks the host for it.
    unsafe fn canResize(&self) -> tresult {
        panics::caught(kInternalError, || {
            if self.editor.borrow().resize_limits().is_some() {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    /// Brings the size the host proposes within the editor's limits.
    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid rectangle or null.
            let Some(rect) = (unsafe { rect.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(limits) = self.editor.borrow().resize_limits() else {
                return kResultOk;
            };
            let scale = self.frame.scale.get();
            let (width, height) = Size::from_rect(rect).logical(scale);
            let (width, height) = limits.constrain(width, height);
            let size = Size::from_logical(width, height, scale);
            rect.right = rect.left + size.width as i32;
            rect.bottom = rect.top + size.height as i32;
            kResultOk
        })
    }
}

#[cfg(windows)]
impl<P: Vst3Plugin> IPlugViewContentScaleSupportTrait for View<P> {
    /// Takes the host's scale: the editor keeps its logical size, now so many pixels more or fewer, which the open
    /// editor draws at and the host is asked for.
    unsafe fn setContentScaleFactor(&self, factor: ScaleFactor) -> tresult {
        panics::caught(kInternalError, || {
            let factor = f64::from(factor);
            if !factor.is_finite() || factor <= 0.0 {
                return kInvalidArgument;
            }
            let frame = &self.frame;
            let (width, height) = frame.size.get().logical(frame.scale.get());
            frame.scale.set(Some(factor));
            let size = Size::from_logical(width, height, Some(factor));
            frame.size.set(size);
            // Before the editor opens, it opens at the scale; the host asks for the size then.
            if let Some(open) = self.open.borrow().as_ref() {
                if open.set_scale(factor).is_err() {
                    return kResultFalse;
                }
                if let Some(host_frame) = frame.frame.borrow().as_ref() {
                    let mut rect = size.rect();
                    // SAFETY: this view is alive while the host calls it, and `rect` outlives the call.
                    unsafe { host_frame.resizeView(frame.view.get(), &mut rect) };
                }
            }
            kResultOk
        })
    }
}

/// The platform type the host names, for the survey.
fn survey_platform(platform_type: FIDString) -> Option<String> {
    if platform_type.is_null() {
        return None;
    }
    // SAFETY: the host passes a nul-terminated string, checked not null above.
    let name = unsafe { CStr::from_ptr(platform_type) };
    Some(name.to_string_lossy().into_owned())
}

/// Whether `platform_type` names the kind of view the editor opens in.
fn is_platform_type(platform_type: FIDString) -> bool {
    if platform_type.is_null() {
        return false;
    }
    // SAFETY: the host passes a nul-terminated string, checked not null above, as is the SDK constant.
    unsafe { CStr::from_ptr(platform_type) == CStr::from_ptr(PLATFORM_TYPE) }
}

/// What the host does for the open editor: its handler takes the edits, its frame the resize requests.
struct ViewHost<P: Vst3Plugin> {
    shared: Arc<Shared<P>>,
    frame: Rc<Frame>,
}

impl<P: Vst3Plugin> HostEdits for ViewHost<P> {
    fn begin(&self, index: usize) {
        self.shared.begin_edit(index);
    }

    fn perform(&self, index: usize, normalized: f64) {
        self.shared.perform_edit(index, normalized);
    }

    fn end(&self, index: usize) {
        self.shared.end_edit(index);
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        let frame = &self.frame;
        let Some(host_frame) = frame.frame.borrow().clone() else {
            return false;
        };
        let size = Size::from_logical(width, height, frame.scale.get());
        // The host may ask the view for its size while resizing.
        let previous = frame.size.replace(size);
        let mut rect = size.rect();
        // SAFETY: the view is alive while its editor is open, and `rect` outlives the call.
        if unsafe { host_frame.resizeView(frame.view.get(), &mut rect) } == kResultOk {
            return true;
        }
        frame.size.set(previous);
        false
    }

    fn preset_applied(&self, preset: &Preset) {
        self.shared.preset_applied(preset);
    }
}
