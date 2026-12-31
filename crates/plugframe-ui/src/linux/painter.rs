//! The window's own thread, on which baseview runs an X11 window: it passes the window's input to the main thread, and
//! paints with OpenGL the frames the main thread laid out. The OpenGL context is this thread's alone, so that the host's
//! own on the main thread stays as the host left it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::env;
use std::ffi::{OsStr, OsString};
use std::mem;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError, mpsc};
use std::time::Duration;

use baseview::dpi::PhysicalSize;
use baseview::gl::{GlConfig, GlContext};
use baseview::{
    Event, EventStatus, HandlerError, MouseCursor, MouseEvent, PlatformHandle, TimerHandle,
    WindowContext, WindowHandler, WindowSize,
};
use egui::epaint::ImageDelta;
use egui::{ClippedPrimitive, TextureId};
use plugframe::panics;

use super::errors::NoOpenGl;
use super::typing::{Line, Said};
use super::window::Pulse;
use crate::errors::CursorNotShown;

/// What came to the window, for the main thread.
pub(super) enum Sent {
    Event(Event),
    Resized(PhysicalSize<u32>),
    Tick,
    /// Another thread asks for a frame.
    Redraw,
    /// What the window's input method says, over the line it was reached on.
    Said(Line, Said),
    /// The clipboard's text, read for the window; none where it holds none.
    Read(Option<String>),
    /// The frame given last is painted.
    Painted,
    /// The window is gone: nothing comes after.
    Closed,
}

/// What the main thread has the window's thread do.
pub(super) enum Order {
    Cursor(MouseCursor),
    Timer(Duration),
}

/// A frame laid out, to be painted.
pub(super) struct Painting {
    pub(super) primitives: Vec<ClippedPrimitive>,
    pub(super) pixels_per_point: f32,
    /// The colour under the frame, gamma-encoded.
    pub(super) background: [f32; 4],
    /// The textures changed since the frame before, in order.
    pub(super) set: Vec<(TextureId, ImageDelta)>,
    /// The textures no frame after this one draws.
    pub(super) free: Vec<TextureId>,
}

/// What the main thread and the window's give each other. Neither holds a lock while it calls out.
pub(super) struct Link {
    came: Mutex<VecDeque<Sent>>,
    orders: Mutex<Vec<Order>>,
    /// The window's thread is to close the window, and to end.
    closes: AtomicBool,
    painting: Mutex<Option<Painting>>,
    /// A frame given is being painted now.
    busy: AtomicBool,
    /// Why the last frame was not painted.
    failed: Mutex<Option<NoOpenGl>>,
    /// The main thread is asked to take what came, and has not begun to.
    asked: AtomicBool,
    /// The last drag over the window is one its handler takes.
    takes_drop: AtomicBool,
    pulse: Arc<Pulse>,
    wake: Option<Box<dyn Fn() + Send + Sync>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Link {
    pub(super) fn new(pulse: Arc<Pulse>, wake: Option<Box<dyn Fn() + Send + Sync>>) -> Self {
        Self {
            came: Mutex::default(),
            orders: Mutex::default(),
            closes: AtomicBool::new(false),
            painting: Mutex::default(),
            busy: AtomicBool::new(false),
            failed: Mutex::default(),
            asked: AtomicBool::new(false),
            takes_drop: AtomicBool::new(false),
            pulse,
            wake,
        }
    }

    /// Queues `sent` and asks for the main thread, once until it comes; at each tick again, as a host may have lost
    /// the asking before. A move, a size or a tick right after another takes its place.
    pub(super) fn send(&self, sent: Sent) {
        let again = matches!(sent, Sent::Tick);
        {
            let mut came = lock(&self.came);
            let replaces = matches!(
                (came.back(), &sent),
                (
                    Some(Sent::Event(Event::Mouse(MouseEvent::CursorMoved { .. }))),
                    Sent::Event(Event::Mouse(MouseEvent::CursorMoved { .. })),
                ) | (Some(Sent::Resized(_)), Sent::Resized(_))
                    | (Some(Sent::Tick), Sent::Tick)
                    | (Some(Sent::Redraw), Sent::Redraw)
            );
            if replaces {
                came.pop_back();
            }
            came.push_back(sent);
        }
        self.pulse.beat();
        if (!self.asked.swap(true, Ordering::SeqCst) || again)
            && let Some(wake) = &self.wake
        {
            wake();
        }
    }

    /// The main thread begins to take what came: what comes from now on asks for it again.
    pub(super) fn taken(&self) {
        self.asked.store(false, Ordering::SeqCst);
    }

    pub(super) fn next(&self) -> Option<Sent> {
        lock(&self.came).pop_front()
    }

    /// Notes what the handler made of an event, which the window's thread answers the next drag with.
    pub(super) fn answer(&self, status: EventStatus) {
        self.takes_drop.store(
            matches!(status, EventStatus::AcceptDrop(_)),
            Ordering::Relaxed,
        );
    }

    pub(super) fn order(&self, order: Order) {
        lock(&self.orders).push(order);
    }

    /// Has the window's thread close the window once it is polled.
    pub(super) fn close(&self) {
        self.closes.store(true, Ordering::SeqCst);
    }

    /// Gives `painting` to be painted, in place of one not painted yet, whose changes to the textures it takes on.
    pub(super) fn paint(&self, mut painting: Painting) {
        let mut waiting = lock(&self.painting);
        if let Some(before) = waiting.take() {
            let Painting {
                mut set, mut free, ..
            } = before;
            set.append(&mut painting.set);
            free.append(&mut painting.free);
            painting.set = set;
            painting.free = free;
        }
        *waiting = Some(painting);
    }

    /// Whether a frame given is still to be painted.
    pub(super) fn is_painting(&self) -> bool {
        lock(&self.painting).is_some() || self.busy.load(Ordering::SeqCst)
    }

    /// Has `paint` paint the frame given last; none where there is none. It is painted however `paint` ends, so that the
    /// main thread gives the next though this one panicked.
    fn paint_with(&self, paint: impl FnOnce(Option<Painting>) -> Result<(), NoOpenGl>) {
        struct Painted<'a>(&'a Link);
        impl Drop for Painted<'_> {
            fn drop(&mut self) {
                self.0.painted();
            }
        }
        let given = self.begin();
        let _painted = Painted(self);
        if let Err(failed) = paint(given) {
            *lock(&self.failed) = Some(failed);
        }
    }

    /// Takes the frame to be painted, which `is_painting` says until `painted`.
    fn begin(&self) -> Option<Painting> {
        let mut waiting = lock(&self.painting);
        self.busy.store(waiting.is_some(), Ordering::SeqCst);
        waiting.take()
    }

    fn painted(&self) {
        if self.busy.swap(false, Ordering::SeqCst) {
            self.send(Sent::Painted);
        }
    }

    /// Drops the sizes the window told, which one the main thread gave it since is in place of.
    pub(super) fn forget_sizes(&self) {
        lock(&self.came).retain(|sent| !matches!(sent, Sent::Resized(_)));
    }

    /// Why the last frame was not painted, once.
    pub(super) fn failure(&self) -> Option<NoOpenGl> {
        lock(&self.failed).take()
    }
}

/// What the main thread learns of the window as it opens.
pub(super) struct Opened {
    pub(super) handle: PlatformHandle,
    pub(super) max_texture_side: usize,
}

/// Dropped as the window's thread ends, once the window and its OpenGL context are gone.
pub(super) type Ending = mpsc::SyncSender<Infallible>;

thread_local! {
    static ENDING: Cell<Option<Ending>> = const { Cell::new(None) };
}

/// Has the system's OpenGL stay loaded until the process ends. baseview closes it with each window, and it may then be
/// unloaded while the window's thread is yet to run code of it as it ends.
pub(super) fn keep_opengl() {
    static KEPT: Once = Once::new();
    KEPT.call_once(|| {
        for library in [c"libEGL.so.1", c"libGL.so.1"] {
            // SAFETY: the name ends in a null, and the libraries are those baseview opens; one that is not installed is
            // left to it to tell of. The handle is left open, as the library is to stay.
            unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NODELETE) };
        }
    });
}

/// The environment variable that names the windowing system EGL takes a display to be of.
const EGL_PLATFORM: &str = "EGL_PLATFORM";

/// Has EGL take the display baseview gives it as X11's until this drops, where the environment names another windowing
/// system, as a terminal on a Wayland desktop may. baseview does not tell EGL which it gives, and Mesa would read the
/// X11 display as a Wayland one, which crashes the host.
pub(super) struct EglOnX11(Option<OsString>);

impl EglOnX11 {
    pub(super) fn new() -> Self {
        let named = env::var_os(EGL_PLATFORM).filter(|platform| platform != "x11");
        if named.is_some() {
            Self::name("x11".as_ref());
        }
        Self(named)
    }

    fn name(platform: &OsStr) {
        // SAFETY: the variable is set already, and glibc then only swaps the pointer to it in the environment, and frees
        // neither the environment nor the old value: a thread of the host's that reads it meanwhile finds one or the
        // other.
        unsafe { env::set_var(EGL_PLATFORM, platform) };
    }
}

impl Drop for EglOnX11 {
    fn drop(&mut self) {
        if let Some(platform) = &self.0 {
            Self::name(platform);
        }
    }
}

/// The OpenGL the window is drawn with: egui's colours are gamma-encoded already, and it needs neither depth nor
/// stencil. The window is opaque.
pub(super) fn config() -> GlConfig {
    GlConfig {
        alpha_bits: 0,
        depth_bits: 0,
        stencil_bits: 0,
        srgb: false,
        ..GlConfig::default()
    }
}

/// The window's handler on its own thread.
pub(super) struct Painter {
    window: WindowContext,
    link: Arc<Link>,
    canvas: RefCell<Canvas>,
    timer: RefCell<Option<TimerHandle>>,
}

impl Painter {
    /// Makes what paints the window of `window`, and tells `opened` of it; this thread drops `ending` as it ends.
    pub(super) fn open(
        window: WindowContext,
        link: Arc<Link>,
        opened: &mpsc::SyncSender<Opened>,
        ending: Ending,
    ) -> Result<Self, HandlerError> {
        ENDING.set(Some(ending));
        let canvas = Canvas::new(&window)?;
        opened.send(Opened {
            handle: window.platform_handle(),
            max_texture_side: canvas.painter.max_texture_side(),
        })?;
        Ok(Self {
            window,
            link,
            canvas: RefCell::new(canvas),
            timer: RefCell::new(None),
        })
    }

    /// Paints the frame given last, or the one before again where there is none.
    fn paint(&self) {
        let size = self.window.size().physical;
        self.link
            .paint_with(|given| self.canvas.borrow_mut().paint(given, size));
    }

    fn follow_orders(&self) {
        for order in mem::take(&mut *lock(&self.link.orders)) {
            match order {
                Order::Cursor(cursor) => {
                    if let Err(error) = self.window.set_mouse_cursor(cursor) {
                        log::warn!("{}", CursorNotShown(error));
                    }
                }
                Order::Timer(period) => match self.window.create_timer(period) {
                    Ok(timer) => *self.timer.borrow_mut() = Some(timer),
                    Err(error) => log::error!("the editor's window has no timer: {error}"),
                },
            }
        }
    }
}

impl WindowHandler for Painter {
    /// The system asks, as the window shows: the main thread's frames are painted as they come, in `poll`.
    fn draw(&self) -> Result<(), HandlerError> {
        panics::caught((), || self.paint());
        Ok(())
    }

    fn poll(&self) {
        panics::caught((), || {
            self.follow_orders();
            if lock(&self.link.painting).is_some() {
                self.paint();
            }
        });
        if self.link.closes.load(Ordering::SeqCst) {
            self.window.request_close();
        }
    }

    fn resized(&self, new_size: WindowSize) -> Result<(), HandlerError> {
        self.link.send(Sent::Resized(new_size.physical));
        Ok(())
    }

    fn on_event(&self, event: Event) -> EventStatus {
        let dragged = matches!(
            event,
            Event::Mouse(
                MouseEvent::DragEntered { .. }
                    | MouseEvent::DragMoved { .. }
                    | MouseEvent::DragDropped { .. }
            )
        );
        self.link.send(Sent::Event(event));
        // The handler answers later: a drag is told what it made of the last event of it.
        if dragged && self.link.takes_drop.load(Ordering::Relaxed) {
            EventStatus::AcceptDrop(baseview::DropEffect::Copy)
        } else {
            EventStatus::Captured
        }
    }

    fn on_timer(&self, _timer: &TimerHandle) {
        self.link.send(Sent::Tick);
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.link.send(Sent::Closed);
    }
}

/// The window's OpenGL context with what egui's frames are painted with in it.
struct Canvas {
    context: GlContext,
    painter: egui_glow::Painter,
    /// The last frame painted, without its textures, to be painted again as the window is uncovered.
    last: Option<Painting>,
}

impl Canvas {
    fn new(window: &WindowContext) -> Result<Self, NoOpenGl> {
        let context = window.gl_context().ok_or(NoOpenGl::NoContext)?;
        // SAFETY: the context is current on this thread alone, the window's, which has no other.
        unsafe { context.make_current() }.map_err(NoOpenGl::called)?;
        // SAFETY: the context is current, and gives the functions of its own version.
        let functions = unsafe {
            egui_glow::glow::Context::from_loader_function_cstr(|name| {
                context.get_proc_address(name)
            })
        };
        let painter = egui_glow::Painter::new(Arc::new(functions), "", None, true)
            .map_err(NoOpenGl::called)?;
        Ok(Self {
            context,
            painter,
            last: None,
        })
    }

    /// Paints `given`, or the last frame where there is none, over a window of `size`: one laid out for another size
    /// keeps its top left corner.
    fn paint(&mut self, given: Option<Painting>, size: PhysicalSize<u32>) -> Result<(), NoOpenGl> {
        let free = match given {
            Some(mut painting) => {
                for (id, delta) in mem::take(&mut painting.set) {
                    self.painter.set_texture(id, &delta);
                }
                let free = mem::take(&mut painting.free);
                self.last = Some(painting);
                free
            }
            None => Vec::new(),
        };
        let Some(last) = &self.last else {
            return Ok(());
        };
        let size = [size.width, size.height];
        self.painter.clear(size, last.background);
        self.painter
            .paint_primitives(size, last.pixels_per_point, &last.primitives);
        for id in free {
            self.painter.free_texture(id);
        }
        self.context.swap_buffers().map_err(NoOpenGl::called)
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.painter.destroy();
        // SAFETY: nothing draws with the context after its painter.
        let _ = unsafe { self.context.make_not_current() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_whose_painting_panics_is_done_and_the_next_is_painted() {
        let link = Link::new(Arc::default(), None);
        let frame = || Painting {
            primitives: Vec::new(),
            pixels_per_point: 1.0,
            background: [0.0; 4],
            set: Vec::new(),
            free: Vec::new(),
        };
        link.paint(frame());
        panics::caught((), || {
            link.paint_with(|_| panic!("a frame that does not paint"));
        });
        assert!(!link.is_painting());
        assert!(matches!(link.next(), Some(Sent::Painted)));

        link.paint(frame());
        let mut painted = false;
        link.paint_with(|given| {
            painted = given.is_some();
            Ok(())
        });
        assert!(painted);
    }
}
