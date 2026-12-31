//! The editor's windows on Linux, as baseview gives them on macOS and Windows: their handlers run on the thread that
//! made the window, the host's main thread, though baseview runs an X11 window on a thread of its own.
//!
//! That thread (`painter`) takes the window's input and draws the frames laid out here, and never waits for the main
//! thread: what comes to the window is queued, and the host asked to call the main thread, which hands it to the
//! window's handler (`dispatch`). The main thread waits for the window's thread only for a new size, to show, to hide
//! and to close.
//!
//! As a thread's message loop on Windows, `dispatch` serves every window of the thread, those the editor opened beside
//! it included, and a dialog or a menu that waits for the user runs it meanwhile (`wait_while`).

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use baseview::dpi::{PhysicalSize, Size};
use baseview::host::HostCallbacks;
use baseview::{
    Error, Event, EventStatus, HandlerError, MouseCursor, MouseEvent, PlatformHandle,
    WindowSettings, WindowSize,
};
use keyboard_types::{Key, KeyState, KeyboardEvent};
use raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use x11rb::protocol::xproto::{self, KEY_RELEASE_EVENT, KeyPressEvent};

use super::errors::{WindowNotAnswering, WindowNotWatched};
use super::painter::{self, Link, Order, Sent};
use super::typing::{Composer, Pressed};
use super::x11::{self, Display, Given};

/// The least time between two frames that no input brought, as an animation's.
const LEAST_BETWEEN: Duration = Duration::from_millis(10);

/// How long a wait for the user goes on without anything coming to a window before it looks whether it is done.
const LOOK: Duration = Duration::from_millis(50);

/// What a window's handler takes, on the main thread, as baseview's on the other systems.
pub(crate) trait WindowHandler: 'static {
    fn draw(&self) -> Result<(), HandlerError>;
    fn resized(&self, new_size: WindowSize) -> Result<(), HandlerError>;
    fn on_event(&self, event: Event) -> EventStatus;
    fn on_timer(&self, timer: &TimerHandle);
    /// Takes the clipboard's text, which `clipboard::read` was asked for; none where it holds none.
    fn pasted(&self, text: Option<String>);
}

/// What the host does for a window.
#[derive(Default)]
pub(crate) struct Host {
    callbacks: Option<Box<dyn HostCallbacks>>,
    wake: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Host {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn with_callbacks(mut self, callbacks: impl HostCallbacks) -> Self {
        self.callbacks = Some(Box::new(callbacks));
        self
    }

    /// Has `wake` ask the host for a call of the main thread, which runs `dispatch`.
    pub(crate) fn with_wake(mut self, wake: Option<Box<dyn Fn() + Send + Sync>>) -> Self {
        self.wake = wake;
        self
    }
}

/// The window's timer, which runs until the window closes.
pub(crate) struct TimerHandle;

/// Notes that something came to a window of the main thread, for a loop on that thread that waits for it.
#[derive(Default)]
pub(super) struct Pulse {
    came: Mutex<bool>,
    changed: Condvar,
}

impl Pulse {
    pub(super) fn beat(&self) {
        *self.came.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// Waits until something comes, or `most` has passed.
    fn wait(&self, most: Duration) {
        let came = self.came.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut came, _) = self
            .changed
            .wait_timeout_while(came, most, |came| !*came)
            .unwrap_or_else(PoisonError::into_inner);
        *came = false;
    }
}

thread_local! {
    /// The windows this thread made, in the order they opened.
    static WINDOWS: RefCell<Vec<Weak<Body>>> = const { RefCell::new(Vec::new()) };
    static PULSE: Arc<Pulse> = Arc::default();
    /// The window that alone takes input while a dialog waits for the user, if one does; no window for a dialog of the
    /// desktop's.
    static ALONE: Cell<Option<Option<xproto::Window>>> = const { Cell::new(None) };
}

/// Hands what came to the windows of this thread to their handlers, and has those that are to draw do so.
pub(crate) fn dispatch() {
    let windows: Vec<_> = WINDOWS.with_borrow_mut(|windows| {
        windows.retain(|window| window.strong_count() > 0);
        windows.iter().filter_map(Weak::upgrade).collect()
    });
    for window in windows {
        window.run();
    }
}

/// Runs this thread's windows while `waiting` says so, as a dialog or a menu that waits for the user does.
pub(super) fn wait_while(mut waiting: impl FnMut() -> bool) {
    let pulse = PULSE.with(Arc::clone);
    loop {
        dispatch();
        if !waiting() {
            return;
        }
        pulse.wait(LOOK);
    }
}

/// Runs this thread's windows while `waiting` says so, as `wait_while` does, with `window` alone taking input, or none.
pub(super) fn wait_alone(window: Option<&Window>, waiting: impl FnMut() -> bool) {
    /// Lets the windows shut out before take input again, whether the wait ended or panicked.
    struct Before(Option<Option<xproto::Window>>);
    impl Drop for Before {
        fn drop(&mut self) {
            ALONE.set(self.0);
        }
    }
    let _before = Before(ALONE.replace(Some(window.and_then(Window::id))));
    wait_while(waiting);
}

/// Has a wait of this thread look at once whether it is done, from any thread.
pub(super) fn waking() -> impl Fn() + Send + 'static {
    let pulse = PULSE.with(Arc::clone);
    move || pulse.beat()
}

/// The window of this thread the user works in: the one that has the keys, or the one opened first.
fn front_window() -> Option<Rc<Body>> {
    let windows: Vec<_> =
        WINDOWS.with_borrow(|windows| windows.iter().filter_map(Weak::upgrade).collect());
    windows
        .iter()
        .find(|window| {
            x11::id(&window.shared.handle).is_some_and(|id| window.shared.display.has_keys(id))
        })
        .or(windows.first())
        .cloned()
}

/// The top-level window the user works in, which a dialog goes over; none while no window is open.
pub(super) fn front() -> Option<xproto::Window> {
    let window = front_window()?;
    let shared = &window.shared;
    shared.display.top_level(x11::id(&shared.handle)?)
}

/// The egui of the window the user works in, once it drew.
pub(super) fn front_egui() -> Option<egui::Context> {
    front_window()?.shared.egui.borrow().clone()
}

/// What a window's handler reaches of it, beside the handler itself.
struct Shared {
    link: Arc<Link>,
    /// None once it closed.
    window: RefCell<Option<baseview::Window>>,
    /// Hangs up as the window's thread ends.
    ended: mpsc::Receiver<Infallible>,
    handle: PlatformHandle,
    callbacks: RefCell<Option<Box<dyn HostCallbacks>>>,
    scale: Cell<f64>,
    size: Cell<PhysicalSize<u32>>,
    /// The host set the size since the window last asked it for one.
    sized_by_host: Cell<bool>,
    /// A frame is to be drawn.
    redraw: Cell<bool>,
    /// Input came since the last frame, which the next does not wait for the pace of an animation with.
    input: Cell<bool>,
    /// A press or a release of a button came since the last frame.
    button: Cell<bool>,
    /// A key that writes nothing, as Tab or an arrow, was pressed since the last frame.
    moved: Cell<bool>,
    drawn_at: Cell<Option<Instant>>,
    max_texture_side: usize,
    display: Rc<Display>,
    /// What the window's input method composes, which the handler has.
    composer: RefCell<Weak<Composer>>,
    /// What the window is laid out with, once it drew.
    egui: RefCell<Option<egui::Context>>,
}

impl Shared {
    fn size(&self) -> WindowSize {
        WindowSize::from_physical(self.size.get(), self.scale.get())
    }
}

/// A window and its handler, which runs on the thread that made it.
struct Body {
    shared: Rc<Shared>,
    handler: RefCell<Option<Rc<dyn WindowHandler>>>,
}

impl Body {
    fn handler(&self) -> Option<Rc<dyn WindowHandler>> {
        self.handler.borrow().clone()
    }

    /// Hands the handler what came, one at a time, so that a loop the handler runs within takes what came after, and
    /// draws the frame asked for.
    fn run(&self) {
        let shared = &self.shared;
        shared.link.taken();
        let mut ticked = false;
        while let Some(sent) = shared.link.next() {
            let Some(handler) = self.handler() else {
                return;
            };
            match sent {
                Sent::Event(event) if self.is_shut_out(&event) => {
                    // The display gave the key to this thread as well: left there, it would be taken for the next stroke
                    // of the same key.
                    if let Event::Keyboard(key) = &event {
                        self.given(key);
                    }
                }
                Sent::Event(Event::Keyboard(mut key)) => {
                    let given = self.given(&key);
                    if let Some(given) = &given {
                        if given.repeats && key.state == KeyState::Up {
                            continue;
                        }
                        key.repeat = given.repeats;
                        if let Some(typed) = shared.display.typed(&given.event, &key.key) {
                            key.key = typed;
                        }
                    }
                    let raw = given.map(|given| given.event);
                    let pressed = Pressed { key, raw };
                    let pressed = match self.composer() {
                        Some(composer) => composer.take_key(pressed),
                        None => Some(pressed),
                    };
                    self.press(&*handler, pressed);
                }
                Sent::Event(event) => self.hand(&*handler, event),
                Sent::Said(line, said) => {
                    let pressed = self.composer().map(|composer| composer.hear(&line, said));
                    self.press(&*handler, pressed.into_iter().flatten());
                }
                Sent::Read(text) => {
                    shared.input.set(true);
                    handler.pasted(text);
                }
                Sent::Resized(size) => self.take_size(size),
                Sent::Tick => {
                    ticked = true;
                    handler.on_timer(&TimerHandle);
                }
                Sent::Redraw => shared.redraw.set(true),
                Sent::Painted => {}
                Sent::Closed => {
                    self.close();
                    return;
                }
            }
        }
        // Once all that came is taken: the answer waited for may have come while the main thread was held up.
        if ticked && let Some(handler) = self.handler() {
            let overdue = self.composer().map(|composer| composer.overdue());
            self.press(&*handler, overdue.into_iter().flatten());
        }
        // The frame before is still to be painted: the painter tells once it is, and this one is drawn then.
        if !shared.redraw.get() || shared.link.is_painting() {
            return;
        }
        let paced = shared
            .drawn_at
            .get()
            .is_some_and(|at| at.elapsed() < LEAST_BETWEEN);
        // The window's timer draws it once it is time.
        if paced && !shared.input.get() {
            return;
        }
        self.draw();
    }

    fn composer(&self) -> Option<Rc<Composer>> {
        self.shared.composer.borrow().upgrade()
    }

    /// `key` as the display gave it, once.
    fn given(&self, key: &KeyboardEvent) -> Option<Given> {
        let window = x11::id(&self.shared.handle)?;
        self.shared.display.raw_key(window, key)
    }

    /// Whether `event` is input to this window while another, or a dialog of the desktop's, alone takes any. The
    /// pointer leaves it all the same, and a button held as the other opened is let go, which ends its drag.
    fn is_shut_out(&self, event: &Event) -> bool {
        let input = match event {
            Event::Mouse(mouse) => !matches!(
                mouse,
                MouseEvent::CursorLeft | MouseEvent::DragLeft | MouseEvent::ButtonReleased { .. }
            ),
            Event::Keyboard(_) => true,
            _ => false,
        };
        input
            && ALONE
                .get()
                .is_some_and(|alone| alone.is_none() || alone != x11::id(&self.shared.handle))
    }

    /// Hands `event` to `handler`.
    fn hand(&self, handler: &dyn WindowHandler, event: Event) {
        let shared = &self.shared;
        let button = matches!(
            event,
            Event::Mouse(MouseEvent::ButtonPressed { .. } | MouseEvent::ButtonReleased { .. })
        );
        // A click that came whole, as a host slow to call the main thread has it come, is a press in one frame and its
        // release in the next: egui sees no press that ends in the frame it began in.
        if button && shared.button.get() {
            self.draw();
        }
        shared.button.set(shared.button.get() || button);
        shared.input.set(true);
        let status = handler.on_event(event);
        shared.link.answer(status);
    }

    /// Hands the keys `pressed` to `handler`, and those it does not take to the host's window. One the host sent the
    /// window itself stays: it knows of it.
    fn press(&self, handler: &dyn WindowHandler, pressed: impl IntoIterator<Item = Pressed>) {
        let shared = &self.shared;
        for Pressed { key, raw } in pressed {
            let down = key.state == KeyState::Down;
            // The key after one that moves the focus, come with it as from a host slow to call the main thread, is for
            // the widget it moved to, which egui knows in the next frame.
            if down && shared.moved.get() {
                self.draw();
            }
            let moves = down && !matches!(key.key, Key::Character(_));
            let repeated = key.repeat;
            shared.input.set(true);
            if handler.on_event(Event::Keyboard(key)) == EventStatus::Captured {
                shared.moved.set(shared.moved.get() || moves);
            } else if let (Some(window), Some(raw)) = (x11::id(&shared.handle), raw) {
                // The host gets a key held as the display gives it.
                if repeated {
                    let release = KeyPressEvent {
                        response_type: KEY_RELEASE_EVENT,
                        ..raw
                    };
                    shared.display.pass_key(window, &release);
                }
                shared.display.pass_key(window, &raw);
            }
        }
    }

    fn draw(&self) {
        let shared = &self.shared;
        shared.redraw.set(false);
        shared.input.set(false);
        shared.button.set(false);
        shared.moved.set(false);
        shared.drawn_at.set(Some(Instant::now()));
        if let Some(handler) = self.handler()
            && let Err(error) = handler.draw()
        {
            log::error!("the editor's window did not draw: {error}");
        }
    }

    /// Notes the window's new `size`, and tells the handler if it is one.
    fn take_size(&self, size: PhysicalSize<u32>) {
        if self.shared.size.replace(size) == size {
            return;
        }
        self.tell_size();
    }

    fn tell_size(&self) {
        if let Some(handler) = self.handler()
            && let Err(error) = handler.resized(self.shared.size())
        {
            log::error!("the editor did not take its window's size: {error}");
        }
    }

    /// Closes the window: its handler goes first, once nothing runs in it, then the window with its thread.
    fn close(&self) {
        drop(self.handler.take());
        let shared = &self.shared;
        let Some(window) = shared.window.take() else {
            return;
        };
        // baseview joins the thread of a window it drops only where the thread ended before, or shows the window once
        // more first; otherwise the thread goes on with OpenGL and the display meanwhile, and corrupts the heap where
        // the process ends under it.
        shared.link.close();
        if let Err(error) = window.request_poll() {
            log::warn!("{}", WindowNotAnswering(error));
        }
        let _ = shared.ended.recv();
        drop(window);
    }
}

/// A window, which closes when this drops, or when the user or its handler closes it.
pub(crate) struct Window(Rc<Body>);

impl Window {
    /// Opens a window as `settings` say, hidden, whose handler `builder` makes on this thread.
    ///
    /// Its scale is the one `settings` fall back on; without one, an embedded window draws at 1, the size its host
    /// takes it to have, and a window of its own at the desktop's. baseview is given sizes in pixels alone, as it puts
    /// the desktop's scale before the host's, which then takes the window to have another size than it has.
    pub(crate) fn create_with_host<H: WindowHandler>(
        settings: WindowSettings,
        builder: impl FnOnce(WindowContext) -> Result<H, HandlerError>,
        host: Host,
    ) -> Result<Self, Error> {
        painter::keep_opengl();
        let display = x11::display()?;
        let scale = settings
            .fallback_scale_factor
            .or_else(|| settings.parent.is_none().then(|| display.scale()).flatten())
            .unwrap_or(1.0);
        let pixels = |size: Size| Size::Physical(size.to_physical(scale));
        let mut settings = settings;
        settings.size = pixels(settings.size);
        settings.min_size = settings.min_size.map(pixels);
        settings.max_size = settings.max_size.map(pixels);
        settings.fallback_scale_factor = None;
        settings.gl_config = Some(painter::config());
        let title = settings.parent.is_none().then(|| settings.title.clone());
        let size = settings.size.to_physical(1.0);

        let link = Arc::new(Link::new(PULSE.with(Arc::clone), host.wake));
        let (opened, open) = mpsc::sync_channel(1);
        let (ending, ended) = mpsc::sync_channel(0);
        let on_x11 = painter::EglOnX11::new();
        let window = baseview::Window::create(settings, {
            let link = Arc::clone(&link);
            move |context| painter::Painter::open(context, link, &opened, ending)
        })?;
        let painter::Opened {
            handle,
            max_texture_side,
        } = open
            .recv()
            .map_err(|error| Error::from(HandlerError::from(error)))?;
        drop(on_x11);
        if let Some(id) = x11::id(&handle) {
            if let Some(title) = title {
                display.name(id, &title);
            }
            if let Err(error) = display.watch(id) {
                log::warn!("{}", WindowNotWatched(error));
            }
        }
        let shared = Rc::new(Shared {
            link,
            window: RefCell::new(Some(window)),
            ended,
            handle,
            callbacks: RefCell::new(host.callbacks),
            scale: Cell::new(scale),
            size: Cell::new(size),
            sized_by_host: Cell::new(false),
            redraw: Cell::new(false),
            input: Cell::new(false),
            button: Cell::new(false),
            moved: Cell::new(false),
            drawn_at: Cell::new(None),
            max_texture_side,
            display,
            composer: RefCell::default(),
            egui: RefCell::default(),
        });
        // Made before its handler, so that it closes as any other where `builder` fails or panics.
        let window = Self(Rc::new(Body {
            shared: Rc::clone(&shared),
            handler: RefCell::new(None),
        }));
        let handler = builder(WindowContext(shared))?;
        window.0.handler.replace(Some(Rc::new(handler)));
        WINDOWS.with_borrow_mut(|windows| windows.push(Rc::downgrade(&window.0)));
        Ok(window)
    }

    /// Runs `run`, which may move or show the window, with the open window; nothing for one that closed.
    fn with(&self, run: impl FnOnce(&baseview::Window) -> Result<(), Error>) -> Result<(), Error> {
        let ran = self.0.shared.window.borrow().as_ref().map_or(Ok(()), run);
        self.0.shared.display.forget_places();
        ran
    }

    /// Shows the window; a popup, which the window manager gives no keys, takes them.
    pub(crate) fn show(&self) -> Result<(), Error> {
        self.with(baseview::Window::show)?;
        let shared = &self.0.shared;
        if let Some(window) = x11::id(&shared.handle)
            && shared.display.is_popup(window)
        {
            shared.display.take_keys(window);
        }
        Ok(())
    }

    pub(crate) fn hide(&self) -> Result<(), Error> {
        self.with(baseview::Window::hide)
    }

    /// Gives the window `size`, as the host says, and has its handler lay out at it.
    pub(crate) fn resize(&self, size: impl Into<Size>) -> Result<(), Error> {
        let shared = &self.0.shared;
        shared.sized_by_host.set(true);
        let size = size.into().to_physical(shared.scale.get());
        self.with(|window| window.resize(Size::Physical(size)))?;
        shared.link.forget_sizes();
        self.0.take_size(size);
        Ok(())
    }

    /// Draws at `scale` from now on, the window as large in logical pixels as before.
    pub(crate) fn suggest_fallback_scale_factor(&self, scale: f64) -> Result<(), Error> {
        let shared = &self.0.shared;
        let logical = shared.size().logical;
        if shared.scale.replace(scale) == scale {
            return Ok(());
        }
        let size = logical.to_physical(scale);
        self.with(|window| window.resize(Size::Physical(size)))?;
        shared.link.forget_sizes();
        shared.size.set(size);
        self.0.tell_size();
        Ok(())
    }

    /// Runs this thread's windows until this one closes.
    pub(crate) fn run_until_closed(self) -> Result<(), Error> {
        self.show()?;
        wait_while(|| self.is_open());
        Ok(())
    }

    /// The window's X11 ID.
    pub(super) fn id(&self) -> Option<xproto::Window> {
        x11::id(&self.0.shared.handle)
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.shared.window.borrow().is_some()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// What a window's handler asks of its window.
#[derive(Clone)]
pub(crate) struct WindowContext(Rc<Shared>);

impl WindowContext {
    pub(crate) fn size(&self) -> WindowSize {
        self.0.size()
    }

    /// The most texels a side of a texture has.
    pub(super) fn max_texture_side(&self) -> usize {
        self.0.max_texture_side
    }

    /// Has the window's keys go through `composer`.
    pub(super) fn compose_with(&self, composer: &Rc<Composer>) {
        *self.0.composer.borrow_mut() = Rc::downgrade(composer);
    }

    /// Notes that the window is laid out with `egui`.
    pub(super) fn laid_out_with(&self, egui: &egui::Context) {
        self.0.egui.borrow_mut().get_or_insert_with(|| egui.clone());
    }

    pub(super) fn link(&self) -> &Arc<Link> {
        &self.0.link
    }

    pub(crate) fn platform_handle(&self) -> PlatformHandle {
        self.0.handle.clone()
    }

    pub(crate) fn request_redraw(&self) {
        self.0.redraw.set(true);
    }

    pub(crate) fn request_close(&self) {
        self.0.link.close();
        self.poll();
    }

    pub(crate) fn set_mouse_cursor(&self, cursor: MouseCursor) -> Result<(), Error> {
        self.0.link.order(Order::Cursor(cursor));
        self.poll();
        Ok(())
    }

    /// Has the window's thread do what it was ordered to.
    pub(super) fn poll(&self) {
        if let Some(window) = self.0.window.borrow().as_ref()
            && let Err(error) = window.request_poll()
        {
            log::warn!("{}", WindowNotAnswering(error));
        }
    }

    pub(crate) fn waker(&self) -> WindowWaker {
        WindowWaker(Arc::clone(&self.0.link))
    }

    /// The timer's ticks come to the handler every `period`, on the main thread.
    pub(crate) fn create_timer(&self, period: Duration) -> Result<TimerHandle, Error> {
        self.0.link.order(Order::Timer(period));
        self.poll();
        Ok(TimerHandle)
    }

    /// Asks the host for `size`, or takes it for a window with none. The host sets the size within the call as a rule,
    /// or after it; a host that agreed and did not set it yet has the window take it here.
    pub(crate) fn resize(&self, size: impl Into<Size>) -> Result<(), Error> {
        let shared = &self.0;
        let size = size.into().to_physical(shared.scale.get());
        if size == shared.size.get() {
            return Ok(());
        }
        shared.sized_by_host.set(false);
        // Out of its cell for the call, within which the host may have the window ask again.
        let callbacks = shared.callbacks.take();
        if let Some(mut callbacks) = callbacks {
            let asked = WindowSize::from_physical(size, shared.scale.get());
            let answer = callbacks.request_resize(asked);
            *shared.callbacks.borrow_mut() = Some(callbacks);
            // The host's refusal reached whoever asked through the callbacks.
            if answer.is_err() || shared.sized_by_host.get() {
                return Ok(());
            }
        }
        // The window's thread tells the size it took, which the handler hears of as any other.
        shared
            .window
            .borrow()
            .as_ref()
            .map_or(Ok(()), |window| window.resize(Size::Physical(size)))
    }
}

impl HasWindowHandle for WindowContext {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.handle.window_handle()
    }
}

/// Asks a window for a frame from any thread.
#[derive(Clone)]
pub(crate) struct WindowWaker(Arc<Link>);

impl WindowWaker {
    pub(crate) fn request_redraw(&self) {
        self.0.send(Sent::Redraw);
    }
}
