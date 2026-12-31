//! The editor's windows, made by baseview, in which egui lays out the plugin's editor and the system's renderer draws
//! it: the editor in the host's view, the editor in a window of its own (an app's), the windows the editor opens beside
//! it, and the popups it opens outside it. This module decides when to draw:
//!
//! - when input arrives, or egui asks for another frame now (an animation);
//! - when egui asked for another frame after a delay, or a parameter's value changed, as the host automates it, which a
//!   timer looks for;
//! - when a popup it opened closes, as what the popup chose shows in it;
//! - when the platform asks, as after a resize, and on Windows when the window is to be painted;
//! - on macOS as soon as a frame shows, where the renderer had no room for the one after it;
//! - as the window opens, and on macOS in AppKit's display pass.
//!
//! The frames drawn as the window opens, in AppKit's display pass and for a new size are presented whether or not the
//! window can be seen yet: they are the frames the host shows the view with, on macOS in the same Core Animation
//! transaction, so the view never shows empty. Other frames are drawn only while the window can be seen.
//!
//! The editor may zoom with `Frame::set_zoom`, which sets egui's zoom factor from the next frame: its points are then
//! that many logical pixels, so that a layout of fixed points grows with the zoom, and the window asks the host for the
//! size and the limits the zoom makes.
//!
//! `Frame::take_keys` and `Frame::take_shortcut` say which keys go to the host and which to egui. On Windows and Linux
//! the window takes the keyboard from the host as a widget's focus, or the asking, starts and gives it back as it ends,
//! or as it has it without either, and the focus ends when the host takes the keyboard back. A field takes the edit
//! shortcuts with ⌘ on macOS, before the host's menus do, and with Ctrl on Windows and Linux; a slider leaves them to
//! the host. On Windows a window takes touch: the first finger moves the pointer, and egui has every finger as
//! `Event::Touch`. Files dragged over a window of the editor's own reach egui as `RawInput::hovered_files` and
//! `dropped_files`. Files dragged out of a window end its press for egui and the host as the drag starts: the system
//! has the pointer until the drop.
//!
//! What the editor asks for besides drawing (a new size, a menu, something to run after the frame, a link, a window
//! beside it, a popup, a drag of files out of it) is done once the frame is drawn, outside egui and the editor's own
//! state: a menu or a dialog waits for the user, and the window may draw meanwhile. The windows an editor opens close
//! with the window that opened them. No frame is drawn within another, as within the resize a frame asks for: the size
//! that resize brings is drawn once the frame is done.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

#[cfg(not(target_os = "linux"))]
use baseview::DamageArea;
use baseview::dpi::{LogicalSize, PhysicalPosition};
use baseview::host::HostCallbacks;
use baseview::{
    DropEffect, Event, EventStatus, HandlerError, MouseButton, MouseCursor, MouseEvent,
    PlatformHandle, ScrollDelta, WindowEvent, WindowSettings, WindowSize,
};
use egui::{
    Context, HoveredFile, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect,
    TouchPhase, Ui, Vec2, ViewportId, pos2, vec2,
};
use keyboard_types::{Key, KeyState, KeyboardEvent, NamedKey};
use plugframe::{EditorContext, OpenEditor, ParentWindow, PluginError, ResizeLimits, panics};

use crate::accessibility::Accessibility;
use crate::controls::{self, Controls, HostPress, Hover};
use crate::drag_out::{self, EndedPress};
use crate::drawing::{Drawing, Drawn, Framed, Pass};
use crate::edges;
use crate::errors::{CursorNotShown, PopupNotPlaced, ResizeRefused};
use crate::frame::{After, Asked, AskedPopup, AskedWindow, Frame, PopupsClosed};
use crate::host_keys::HostKeys;
use crate::input::{self, KeysHeld, RawKey, Typed};
use crate::links;
use crate::platform::clipboard;
use crate::platform::drag_out as system_drag;
use crate::platform::renderer::Renderer;
#[cfg(windows)]
use crate::platform::subclass;
use crate::platform::typing;
use crate::platform::view;
use crate::platform::view::{ParentView, PointerLock};
#[cfg(target_os = "macos")]
use crate::pointer::Unheard;
use crate::pointer::{Held, Movement};
use crate::popups::{Group, Shown};
use crate::resizing::{Asker, Learnt, Sizing, same};
use crate::scaling::Scaling;
use crate::waker::{Connection, Waker};
use crate::widgets::OpenEdits;
use crate::windowing::{Host, TimerHandle, Window, WindowContext, WindowHandler};

#[cfg(any(target_os = "linux", test))]
mod pasting;
#[cfg(any(windows, test))]
pub(crate) mod text_keys;

/// The title of the editor's window in a host, and of its popups.
const TITLE: &str = "plugframe editor";

/// How often the window looks for a frame egui asked for after a delay, and for parameters the host changed: just under
/// Windows' timer tick, as Windows fires a timer at the first tick after its period has passed.
const CHECK: Duration = Duration::from_millis(15);

/// What lays out the editor: its state, and the function that shows it.
pub(crate) type Update<S> = dyn FnMut(&mut Ui, &mut S, &mut Frame<'_, S>);

/// What styles egui as a window opens.
pub(crate) type Style = dyn Fn(&Context);

/// The editor's own part, which outlives a window: the next one opens with it as the last left it.
pub(crate) struct Content<S> {
    /// The editor's state; none while what runs after a frame has it, outside the content's borrow.
    pub(crate) state: Option<S>,
    pub(crate) update: Box<Update<S>>,
    /// The editor's size, in logical pixels.
    pub(crate) size: Vec2,
    /// egui's zoom factor as the last frame drew with it, which the next window opens at.
    pub(crate) zoom: f32,
    /// Styles egui as a window opens.
    pub(crate) style: Option<Box<Style>>,
    /// Whether what the editor shows changed since the last frame, asked as the window looks for work to draw.
    pub(crate) redraw_when: Option<Box<Changed<S>>>,
    /// How many frames the editor drew, which the windows beside it follow.
    pub(crate) drawn: u64,
    /// How far the user may resize the editor; none for an editor that sets its own size.
    pub(crate) resize_limits: Option<ResizeLimits>,
    /// How the editor's zoom follows its size; none for one whose zoom is its own.
    pub(crate) scaling: Option<Scaling>,
    /// Wakes the editor's open window from other threads.
    pub(crate) waker: Waker,
}

impl<S> Content<S> {
    /// Runs `run` with the editor's state, as a menu's choice and what a dialog gave do, without the content borrowed:
    /// what `run` brings about within it, as a host's answer to a resize or a dialog's own events, finds the content
    /// free, and a frame asked for meanwhile is drawn once the state is back. Nothing while the state is lent already.
    pub(crate) fn lend(content: &RefCell<Self>, run: impl FnOnce(&mut S)) {
        let state = content.borrow_mut().state.take();
        let mut lent = Lent { content, state };
        if let Some(state) = lent.state.as_mut() {
            run(state);
        }
    }

    /// Takes `limits` as how far the user may resize the editor; whether they are new.
    pub(crate) fn take_limits(&mut self, limits: ResizeLimits) -> bool {
        self.resize_limits.replace(limits) != Some(limits)
    }
}

/// The editor's state lent by `Content::lend`, given back as the call ends, whether it returned or panicked.
struct Lent<'a, S> {
    content: &'a RefCell<Content<S>>,
    state: Option<S>,
}

impl<S> Drop for Lent<'_, S> {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            self.content.borrow_mut().state = Some(state);
        }
    }
}

/// Whether the editor's state shows something new.
pub(crate) type Changed<S> = dyn FnMut(&mut S) -> bool;

/// What a window is.
pub(crate) enum Kind<S> {
    /// The editor in the host's view, which the open editor is told takes the keys while each frame says so, where each
    /// frame drew the parameters' controls, and which of them the host was told the pointer is on.
    Hosted {
        keys: Rc<HostKeys>,
        controls: Rc<Controls>,
        hover: Rc<Hover>,
    },
    /// The editor in a window of its own.
    Standalone,
    /// A window the editor opened beside it, laid out by its own update, over the window `over` that opened it.
    Beside {
        /// Its title, which the editor knows it by.
        title: String,
        update: RefCell<Box<Update<S>>>,
        over: PlatformHandle,
        /// It opened from the editor in a host's view, or from a window beside it: the host's menus come before its keys.
        in_host: bool,
        /// It is over that window already.
        floated: Cell<bool>,
        /// What the window that opened it knows of it.
        tracked: Rc<Tracked>,
    },
    /// A popup the editor opened outside it, `depth` popups under the root of its group, laid out by its own update.
    Popup {
        update: RefCell<Box<Update<S>>>,
        depth: usize,
        /// The group it is in, which the window that opened the root keeps.
        group: Weak<Group>,
        /// What the group knows of it.
        shown: Rc<Shown>,
        /// The window that opened it, the rectangle in its view, in logical pixels, it opens beside, and the scale the
        /// editor draws at in it, from logical pixels to the window's.
        opener: PlatformHandle,
        opener_scale: f64,
        anchor: Rect,
        /// Its size in logical pixels.
        size: Vec2,
        /// It opened from the editor in a host's view: the host's menus come before its keys.
        in_host: bool,
    },
}

/// What a window knows of a window it opened beside it, which that one keeps up to date: whether it is still open, as
/// baseview does not say on macOS, and its handle, to bring it to the front; and what it asks of that one, to close,
/// which that window does itself, as a window closes only once its own handlers are done.
#[derive(Default)]
pub(crate) struct Tracked {
    open: Cell<bool>,
    handle: RefCell<Option<PlatformHandle>>,
    close: Cell<bool>,
}

/// The windows a window opened beside it, which hide, show and close with it.
pub(crate) type Besides = Rc<RefCell<Vec<Beside>>>;

/// Opens the editor of `content` in `parent`, at `scale` if the host gave one.
pub(crate) fn open<S: 'static>(
    parent: ParentWindow,
    scale: Option<f64>,
    content: Rc<RefCell<Content<S>>>,
    context: EditorContext,
) -> Result<Box<dyn OpenEditor>, PluginError> {
    let size = content.borrow().size;
    let settings = WindowSettings::new()
        .with_title(TITLE)
        .with_size(logical(size))
        .with_fallback_scale_factor(scale)
        .with_parent(&ParentView(parent.handle()));
    let sizing = Rc::new(Sizing::default());
    let host = Host::new().with_callbacks(Resizer {
        context: context.clone(),
        sizing: Rc::clone(&sizing),
    });
    let beside = Besides::default();
    let keys = Rc::new(HostKeys::default());
    let controls = Rc::new(Controls::default());
    let hover = Rc::new(Hover::default());
    // The window library makes the window hidden: on Windows it shows only when asked.
    let window = create(
        settings,
        host,
        Rc::clone(&content),
        context.clone(),
        Kind::Hosted {
            keys: Rc::clone(&keys),
            controls: Rc::clone(&controls),
            hover: Rc::clone(&hover),
        },
        Rc::clone(&beside),
        Rc::clone(&sizing),
    )?;
    // On Windows baseview tells neither the window nor the host of a size the window takes while it is made, as the one
    // the first frame asks for. A host asked for a size may read the editor's, which is the new one from here on.
    #[cfg(windows)]
    if let Some((size, _)) = sizing.unanswered() {
        content.borrow_mut().size = size;
    }
    window.show().map_err(not_opened)?;
    // On a scaled monitor baseview asked the host as the window showed, for the size it had by then: the host answered.
    #[cfg(windows)]
    if let Some((size, before)) = sizing.unanswered() {
        if context.request_resize(f64::from(size.x), f64::from(size.y)) {
            sizing.accepted();
        } else {
            sizing.refused();
            // The window tells the content of the size it goes back to.
            window.resize(logical(before)).map_err(not_opened)?;
        }
    }
    Ok(Box::new(Opened {
        window,
        #[cfg(target_os = "macos")]
        parent: ParentView(parent.handle()),
        beside,
        keys,
        controls,
        hover,
        context,
    }))
}

/// A window of `settings`, with `host`, in which `content` is laid out as `kind` says, the windows it opens beside it
/// in `beside`, and what it knows of its size in `sizing`, which the host's callbacks share.
pub(crate) fn create<S: 'static>(
    settings: WindowSettings,
    host: Host,
    content: Rc<RefCell<Content<S>>>,
    context: EditorContext,
    kind: Kind<S>,
    beside: Besides,
    sizing: Rc<Sizing>,
) -> Result<Window, PluginError> {
    #[cfg(target_os = "linux")]
    let host = host.with_wake(context.event_wake());
    let moved = OnThisThread((content, context, kind, beside, sizing));
    Window::create_with_host(
        settings,
        move |window| {
            let (content, context, kind, beside, sizing) = moved.into_inner();
            EditorWindow::new(window, content, context, kind, beside, sizing)
        },
        host,
    )
    .map_err(not_opened)
}

/// `size` as baseview takes a logical size.
pub(crate) fn logical(size: Vec2) -> LogicalSize<f64> {
    LogicalSize::new(f64::from(size.x), f64::from(size.y))
}

/// `error` as a window that did not open, logged.
fn not_opened(error: baseview::Error) -> PluginError {
    log::error!("the editor did not open: {error}");
    failed(error)
}

/// What the window's builder takes: moved into it, and out of it, on the thread that opens the window.
struct OnThisThread<T>(T);

impl<T> OnThisThread<T> {
    fn into_inner(self) -> T {
        self.0
    }
}

// SAFETY: on macOS and Windows, baseview runs the builder of a window within `Window::create_with_host`, or as the
// window first shows, or drops it unrun, on the thread that makes the window: on macOS the main thread it requires, on
// Windows the thread whose messages the window takes. On Linux the editor's own window runs it there too, within the same
// call. The builder never reaches another thread, which baseview's `Send` bound allows for its windows on Linux, which
// have threads of their own.
unsafe impl<T> Send for OnThisThread<T> {}

/// `error` as a plugin's error: baseview's errors cannot cross threads, their text can.
pub(crate) fn failed(error: baseview::Error) -> PluginError {
    error.to_string().into()
}

/// An open window in the host's view, closed when dropped, first, with the windows it opened beside it.
struct Opened {
    window: Window,
    /// The host's view the window is in.
    #[cfg(target_os = "macos")]
    parent: ParentView,
    beside: Besides,
    /// The keys the editor takes, as its last frame said.
    keys: Rc<HostKeys>,
    /// Where its last frame drew the parameters' controls.
    controls: Rc<Controls>,
    /// Which of them the host was told the pointer is on.
    hover: Rc<Hover>,
    context: EditorContext,
}

impl Drop for Opened {
    /// The host is told the pointer is on no control while it may be called: the window may outlive this for a moment.
    fn drop(&mut self) {
        self.hover.close(&self.context);
    }
}

impl OpenEditor for Opened {
    fn set_size(&self, width: f64, height: f64) -> Result<(), PluginError> {
        // A size the editor asked for is already its own, and resizing to it does nothing.
        self.window
            .resize(LogicalSize::new(width, height))
            .map_err(failed)
    }

    fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
        self.window
            .suggest_fallback_scale_factor(scale)
            .map_err(failed)
    }

    /// Shows the editor, and the windows it opened beside it.
    fn show(&self) -> Result<(), PluginError> {
        self.window.show().map_err(failed)?;
        for beside in self
            .beside
            .borrow()
            .iter()
            .filter(|beside| beside.tracked.open.get())
        {
            beside.window.show().map_err(failed)?;
        }
        Ok(())
    }

    /// Hides the editor, and the windows it opened beside it, which a host does not know of.
    fn hide(&self) -> Result<(), PluginError> {
        for beside in self
            .beside
            .borrow()
            .iter()
            .filter(|beside| beside.tracked.open.get())
        {
            beside.window.hide().map_err(failed)?;
        }
        self.window.hide().map_err(failed)
    }

    /// Takes the key if it is one the editor takes, as its last frame said (`Frame::take_keys`,
    /// `Frame::take_shortcut`). On macOS the key's event goes to the editor's view, as AppKit would have sent it, if
    /// the view takes the keys in its window, and the key is not taken otherwise. On Windows and Linux the view has the
    /// keys before the host: one the host has is one the view passed on, or that came as the view did not have the
    /// keyboard, and none of the editor's shortcuts.
    fn take_key(&self) -> bool {
        #[cfg(target_os = "macos")]
        return self.keys.offer(|| view::pass_key(&self.parent));
        #[cfg(not(target_os = "macos"))]
        self.keys.takes_every()
    }

    fn parameter_at(&self, x: f64, y: f64) -> Option<usize> {
        self.controls.at_logical(x, y)
    }

    /// Runs the editor's windows, those opened beside it and their popups included, whose input comes on threads of
    /// their own on Linux.
    #[cfg(target_os = "linux")]
    fn take_events(&self) {
        crate::platform::window::dispatch();
    }
}

/// Passes the window's resize requests to the host, and notes the ones it refuses.
struct Resizer {
    context: EditorContext,
    sizing: Rc<Sizing>,
}

impl HostCallbacks for Resizer {
    fn request_resize(&mut self, new_size: WindowSize) -> Result<(), HandlerError> {
        if self
            .context
            .request_resize(new_size.logical.width, new_size.logical.height)
        {
            self.sizing.accepted();
            Ok(())
        } else {
            self.sizing.refused();
            Err(HandlerError::from(ResizeRefused))
        }
    }

    fn destroyed(&mut self) {}
}

/// Whether the host's menus come before the keys of a window of `kind`: the editor in a host's view, and the windows
/// opened beside it there.
fn host_menus<S>(kind: &Kind<S>) -> bool {
    match kind {
        Kind::Hosted { .. } => true,
        Kind::Standalone => false,
        Kind::Beside { in_host, .. } | Kind::Popup { in_host, .. } => *in_host,
    }
}

/// When a frame is presented.
#[derive(Clone, Copy, PartialEq)]
enum Presenting {
    /// Whether or not the window can be seen: a frame the host shows the view with.
    Always,
    /// Only while the window can be seen.
    WhenSeen,
}

/// A window the editor opened beside it, by its title.
pub(crate) struct Beside {
    title: String,
    window: Window,
    tracked: Rc<Tracked>,
}

struct EditorWindow<S> {
    window: WindowContext,
    egui: Context,
    renderer: RefCell<Renderer>,
    content: Rc<RefCell<Content<S>>>,
    context: EditorContext,
    kind: Kind<S>,
    /// The windows this one opened, which close with it.
    beside: Besides,
    /// What the editor's window knows of its size between frames; a window beside it keeps its own size.
    sizing: Rc<Sizing>,
    /// The drags open on the editor's own widgets, which end with the window; a window beside it and a popup have
    /// theirs in their update.
    open_edits: OpenEdits,
    /// The popups this window opened, and those under them; none for a popup, whose popups are its group's.
    popups: Option<Rc<Group>>,
    /// How many frames the editor had drawn as this window, beside it, last drew.
    followed: Cell<u64>,
    /// The parameters' normalized values the last frame showed.
    shown: RefCell<Vec<f64>>,
    /// When egui asked to be drawn again, after a delay: the timer draws then.
    redraw_at: Cell<Option<Instant>>,
    /// Before when no frame is drawn, after frames that failed: other requests to draw wait for it too.
    retry_at: Cell<Option<Instant>>,
    /// The keys the window took since the last frame, as the system gave them, which the editor's next frame gets.
    raw_keys: RefCell<Vec<RawKey>>,
    /// Those of them held, whose releases do not come once the window loses the keyboard.
    keys_held: KeysHeld,
    /// The pastes that wait for the clipboard's text, and what was typed after them.
    #[cfg(target_os = "linux")]
    pasting: RefCell<pasting::Pasting>,
    /// Input since the last frame; on Windows the window's input method gives it its composition too.
    input: Rc<RefCell<RawInput>>,
    /// The window has the keyboard, as each frame's input says: the system tells only as it changes, and egui's own
    /// `RawInput` takes it as had.
    focused: Cell<bool>,
    /// The files dragged over the window, which each frame's input holds until the drag ends.
    hovered: RefCell<Vec<HoveredFile>>,
    /// The press on a parameter's control the host took, which egui is not given.
    host_press: HostPress,
    /// Where the pointer is, in points; `None` outside the window.
    pointer: Cell<Option<Pos2>>,
    movement: Movement,
    /// The buttons held of those pressed in the window.
    held: Held,
    /// Whether a release went elsewhere, as to a menu.
    #[cfg(target_os = "macos")]
    unheard: Unheard,
    /// Holds the pointer where it is, hidden, while a drag's frames ask for it (`Frame::lock_pointer`): dropped, it
    /// lets the pointer go. It is not borrowed over a call to the system, which may send the window messages in one.
    lock: RefCell<Option<Rc<PointerLock>>>,
    /// How far the wheel moved since the last frame, in notches to the right and up.
    wheel: Cell<Vec2>,
    modifiers: Cell<Modifiers>,
    /// The cursor shown over the view.
    cursor: Cell<MouseCursor>,
    /// A field of the editor is being typed in, or on Windows a widget of it has the keyboard focus or the editor takes
    /// the keys, as the view was last told.
    typing: Cell<bool>,
    start: Instant,
    /// How many frames in a row failed: the log names the first, and the next is drawn later each time.
    failures: Cell<u32>,
    /// Whether a frame is being drawn now, and whether one was asked for meanwhile, as for the size the frame's resize
    /// brought.
    drawing: Drawing,
    /// The size that fits the screen as the last frame had it, which the timer compares as the window moves.
    fit: Cell<Option<Vec2>>,
    /// The editor's resize limits changed since the host was last told, which the timer tells it: a frame may run while
    /// the host opens the editor, and a host that asks for the limits again at once must not find it busy.
    limits_untold: Cell<bool>,
    /// baseview's handle to the window's timer, which can stop it sooner; the timer runs without it, until the window is
    /// destroyed, which stops it.
    _timer: TimerHandle,
    /// The executable's icons an app's window shows, kept while it lives.
    #[cfg(windows)]
    _icons: Option<view::Icons>,
    /// What screen readers see of the window; none where the platform's adapter could not take it. On Windows its
    /// procedure goes before the editor's own, and is put back before.
    accessibility: RefCell<Option<Accessibility>>,
    /// What the window does with its input method; none if the system refused it one.
    composer: Option<Rc<typing::Composer>>,
    /// The editor's waker, which wakes this window while it is open; none for a window beside the editor or a popup.
    waker: Option<(Waker, Connection)>,
    /// The press a drag of files ended, whose release may still come.
    ended_press: EndedPress,
    /// What AppKit begins a drag of files from.
    #[cfg(target_os = "macos")]
    last_event: system_drag::LastEvent,
}

impl<S: 'static> EditorWindow<S> {
    fn new(
        window: WindowContext,
        content: Rc<RefCell<Content<S>>>,
        context: EditorContext,
        kind: Kind<S>,
        beside: Besides,
        sizing: Rc<Sizing>,
    ) -> Result<Self, HandlerError> {
        let egui = Context::default();
        // The zoom applies at once, as the first frame lays out: egui's `set_zoom_factor` waits for a pass.
        let zoom = content.borrow().zoom;
        egui.options_mut(|options| options.zoom_factor = zoom);
        // The editor zooms as it chooses, asking for the size its zoom makes: egui's own keys for it would zoom the
        // layout without the window.
        egui.options_mut(|options| options.zoom_with_keyboard = false);
        if let Kind::Beside { tracked, .. } = &kind {
            tracked.open.set(true);
            *tracked.handle.borrow_mut() = Some(window.platform_handle());
        }
        // A popup goes where it opens, as it is, before it first shows.
        if let Kind::Popup {
            shown,
            opener,
            opener_scale,
            anchor,
            size,
            depth,
            ..
        } = &kind
        {
            let own_scale = window.size().scale_factor;
            if !view::place_popup(
                &window,
                opener,
                *opener_scale,
                own_scale,
                *anchor,
                *size,
                *depth > 0,
            ) {
                return Err(HandlerError::from(PopupNotPlaced));
            }
            shown.open.set(true);
            *shown.handle.borrow_mut() = Some(window.platform_handle());
        }
        let popups = (!matches!(kind, Kind::Popup { .. }))
            .then(|| Rc::new(Group::new(window.platform_handle(), Rc::clone(&beside))));
        if let Some(style) = &content.borrow().style {
            style(&egui);
        }
        // An app's window opens in the middle of the screen with the executable's icon; on macOS baseview opens it in the
        // middle, and the app's bundle gives the icon.
        #[cfg(windows)]
        let icons = matches!(kind, Kind::Standalone).then(|| view::dress_app_window(&window));
        let renderer = Renderer::new(&window)?;
        let input = Rc::new(RefCell::new(RawInput::default()));
        #[cfg(windows)]
        subclass::subclass(&window, Rc::clone(&input), {
            let (window, egui) = (window.clone(), egui.clone());
            move || window.size().scale_factor as f32 * egui.zoom_factor()
        });
        let composer = typing::take_text_input(&window, Rc::clone(&input));
        let accessibility = Accessibility::new(&window);
        #[cfg(target_os = "macos")]
        if host_menus(&kind) {
            view::take_edit_shortcuts(&window);
        }
        let timer = window.create_timer(CHECK)?;
        let waker = matches!(kind, Kind::Hosted { .. } | Kind::Standalone).then(|| {
            let waker = content.borrow().waker.clone();
            let window_waker = window.waker();
            let connection = waker.connect(move || window_waker.request_redraw());
            #[cfg(target_os = "macos")]
            waker.redraw_here(connection, {
                let window = window.clone();
                move || window.request_redraw()
            });
            (waker, connection)
        });
        let editor_window = Self {
            window,
            egui,
            renderer: RefCell::new(renderer),
            content,
            context,
            kind,
            beside,
            sizing,
            open_edits: OpenEdits::default(),
            popups,
            followed: Cell::new(0),
            shown: RefCell::new(Vec::new()),
            redraw_at: Cell::new(None),
            retry_at: Cell::new(None),
            raw_keys: RefCell::new(Vec::new()),
            keys_held: KeysHeld::default(),
            #[cfg(target_os = "linux")]
            pasting: RefCell::default(),
            input,
            focused: Cell::new(true),
            hovered: RefCell::new(Vec::new()),
            host_press: HostPress::default(),
            pointer: Cell::new(None),
            movement: Movement::default(),
            held: Held::default(),
            #[cfg(target_os = "macos")]
            unheard: Unheard::default(),
            lock: RefCell::new(None),
            wheel: Cell::new(Vec2::ZERO),
            modifiers: Cell::new(Modifiers::default()),
            cursor: Cell::new(MouseCursor::Default),
            typing: Cell::new(false),
            start: Instant::now(),
            failures: Cell::new(0),
            drawing: Drawing::default(),
            fit: Cell::new(None),
            limits_untold: Cell::new(false),
            _timer: timer,
            #[cfg(windows)]
            _icons: icons,
            accessibility: RefCell::new(accessibility),
            composer,
            waker,
            ended_press: EndedPress::default(),
            #[cfg(target_os = "macos")]
            last_event: system_drag::LastEvent::default(),
        };
        // The view is in its window already, and shows with this frame.
        if let Framed::Failed(failed) = editor_window.frame(Presenting::Always) {
            return Err(failed);
        }
        Ok(editor_window)
    }

    /// Whether this window is the editor itself, in the host's view or a window of its own, whose size and zoom the
    /// editor keeps.
    fn is_editor(&self) -> bool {
        matches!(self.kind, Kind::Hosted { .. } | Kind::Standalone)
    }

    /// Draws a frame as `frame` does. One that fails is skipped, the first of a run logged, and the timer draws the
    /// next after `retry_after`: the window library closes a window whose drawing fails, and the renderer may draw
    /// again, as on a device made anew. A frame that drew nothing, as while the window is hidden, leaves the run as it
    /// is.
    fn logged_frame(&self, presenting: Presenting) {
        if let Some(at) = self.retry_at.get()
            && Instant::now() < at
        {
            self.redraw_at.set(Some(at));
            return;
        }
        match self.frame(presenting) {
            Framed::Drawn => {
                self.failures.set(0);
                self.retry_at.set(None);
            }
            Framed::Missed | Framed::Skipped => {}
            Framed::Failed(error) => {
                let failures = self.failures.get().saturating_add(1);
                self.failures.set(failures);
                if failures == 1 {
                    log::error!("the editor could not draw a frame: {error}");
                }
                let at = Instant::now() + retry_after(failures);
                self.retry_at.set(Some(at));
                self.redraw_at.set(Some(at));
            }
        }
    }

    fn push_all(&self, events: impl IntoIterator<Item = egui::Event>) {
        self.input.borrow_mut().events.extend(events);
    }

    fn push(&self, event: egui::Event) {
        self.input.borrow_mut().events.push(event);
    }

    /// `position` in points.
    fn points(&self, position: PhysicalPosition<f64>) -> Pos2 {
        let scale = self.window.size().scale_factor * f64::from(self.egui.zoom_factor());
        pos2((position.x / scale) as f32, (position.y / scale) as f32)
    }

    /// Every parameter's normalized value now.
    fn values(&self) -> impl Iterator<Item = f64> {
        (0usize..)
            .take_while(|&index| self.context.parameter(index).is_some())
            .map(|index| self.context.normalized(index))
    }

    /// Whether the editor's state shows something new, as its `redraw_when` says; not while a frame or what follows it
    /// holds the state.
    fn changed(&self) -> bool {
        let Ok(mut content) = self.content.try_borrow_mut() else {
            return false;
        };
        let content = &mut *content;
        match (content.redraw_when.as_mut(), content.state.as_mut()) {
            (Some(changed), Some(state)) => changed(state),
            _ => false,
        }
    }

    /// Lays out and draws one frame, presents it as `presenting` says, and does what it asked for; within a frame being
    /// drawn, draws none and has the window draw one once that frame is done. A frame asked for within the frame, as
    /// for the size its resize brought, is drawn after it, presented, once: a frame that asks for a size the host
    /// refuses, as REAPER refuses a CLAP editor's, may ask again within it, and that frame is drawn in the next pass.
    fn frame(&self, presenting: Presenting) -> Framed<HandlerError> {
        let framed = self.drawing.frame(
            |pass| {
                self.draw(match pass {
                    Pass::Asked => presenting,
                    Pass::Missed => Presenting::Always,
                })
            },
            |asked| self.follow(asked),
        );
        if matches!(framed, Framed::Missed) {
            self.window.request_redraw();
        }
        framed
    }

    /// Lays out and draws one frame, presents it as `presenting` says, and asks the window for the size and the zoom it
    /// asked for; what else it asked for, which `follow` does, it gives, with whether the renderer drew it. Nothing while
    /// it is not to be presented.
    fn draw(&self, presenting: Presenting) -> Option<Drawn<Asked<S>, HandlerError>> {
        if presenting == Presenting::WhenSeen && !view::window_shows(&self.window) {
            // The timer draws the frame once the window shows again.
            self.redraw_at.set(Some(Instant::now()));
            return None;
        }
        // Looked at before the frame is laid out, which would be for nothing; its input waits for the frame drawn as one
        // shows.
        #[cfg(target_os = "macos")]
        if presenting == Presenting::WhenSeen && self.renderer.borrow().skips_frame() {
            return None;
        }
        if self.content.borrow().state.is_none() {
            // What runs after a frame has the state, as a menu's choice that opened a dialog: the timer draws the frame
            // once it is done.
            self.redraw_at.set(Some(Instant::now()));
            return None;
        }
        // Once its window is on the screen, a window beside the editor goes over the window that opened it, and beside
        // it on the screen.
        // It takes the keys as it opens, being in front.
        if let Kind::Beside { over, floated, .. } = &self.kind
            && !floated.get()
            && view::float_over(&self.window, over)
        {
            floated.set(true);
            view::place_beside(&self.window, over);
            view::to_front(&self.window);
        }
        let size = self.window.size();
        let in_view = vec2(size.logical.width as f32, size.logical.height as f32);
        let mut input = taken(&self.input, self.focused.get());
        #[cfg(target_os = "linux")]
        if self
            .pasting
            .borrow_mut()
            .give(&mut input.events, self.focused_widget())
        {
            self.window.request_redraw();
        }
        let raw_keys = self.raw_keys.take();
        let wheel = self.wheel.take();
        // egui gives its input to the first pass of a frame alone, and so does the frame its keys and its wheel.
        let first_pass = Cell::new(true);
        input.time = Some(self.start.elapsed().as_secs_f64());
        // egui grows its font atlas, and checks the images an editor loads, up to the side the GPU takes rather than its
        // default of 2048 texels.
        input.max_texture_side = Some(self.renderer.borrow().max_texture_side());
        input.hovered_files.clone_from(&self.hovered.borrow());
        // An editor that scales with its size zooms as its size says, from this frame on.
        let scaling = self.content.borrow().scaling.filter(|_| self.is_editor());
        if let Some(zoom) = scaling.and_then(|scaling| scaling.zoom_for(in_view)) {
            self.egui.options_mut(|options| options.zoom_factor = zoom);
        }
        let zoom = self.egui.zoom_factor();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, in_view / zoom));
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(size.scale_factor as f32);
        if let Some(accessibility) = &*self.accessibility.borrow() {
            accessibility.before_frame(&self.egui, &mut input);
        }
        {
            let mut shown = self.shown.borrow_mut();
            shown.clear();
            shown.extend(self.values());
        }
        let fit = view::fit_size(&self.window);
        self.fit.set(fit);
        let learnt = if self.is_editor() {
            self.sizing.frame(in_view)
        } else {
            Learnt::default()
        };
        // Who asked for the size the frame asks the window to, if it asks.
        let mut asker = Asker::Editor;
        // egui runs a frame again when a widget asks, as a grid does when first shown, with the input in the first pass
        // only: what each pass asked for is kept, not just the last pass's.
        let mut asked = Asked {
            zoom: None,
            base: None,
            resize: None,
            resize_limits: None,
            after: Vec::new(),
            windows: Vec::new(),
            closing: Vec::new(),
            popup: None,
            popups_closed: None,
            keys: false,
            shortcuts: Vec::new(),
            controls: Vec::new(),
            dragged_files: Vec::new(),
            pointer_lock: false,
        };
        let mut clicked = None;
        // Out of the window while the frame is laid out, so that one that panics lets the pointer go.
        let lock = self.lock.take();
        let mut output = {
            let mut content = self.content.borrow_mut();
            let content = &mut *content;
            if self.is_editor() {
                content.zoom = zoom;
                content.drawn += 1;
            } else {
                self.followed.set(content.drawn);
            }
            let mut beside_update = match &self.kind {
                Kind::Beside { update, .. } | Kind::Popup { update, .. } => {
                    Some(update.borrow_mut())
                }
                Kind::Hosted { .. } | Kind::Standalone => None,
            };
            // Each pass starts from the limits the frame started with, as from its size and zoom: a zoom a pass asks
            // for scales them once.
            let limits = content.resize_limits.filter(|_| self.is_editor());
            let on_screen = view::pointer_on_screen(&self.window);
            self.egui.run_ui(input, |ui| {
                let first_pass = first_pass.replace(false);
                let mut frame = Frame::new(&self.context, in_view, fit, zoom)
                    .with_waker(content.waker.clone())
                    .with_raw_keys(if first_pass { &raw_keys } else { &[] })
                    .with_wheel(if first_pass { wheel } else { Vec2::ZERO })
                    .with_scaling_of(scaling)
                    .with_resize_refused(learnt.refused)
                    .with_dragged(learnt.dragged)
                    .with_resize_adjusted(learnt.adjusted);
                if let Some(limits) = limits {
                    frame = frame.with_resize_limits(limits);
                }
                if let Some(state) = content.state.as_mut() {
                    match beside_update.as_mut() {
                        Some(update) => update(ui, state, &mut frame),
                        None => {
                            (content.update)(ui, state, &mut frame);
                            self.open_edits.follow(ui.ctx(), &frame);
                        }
                    }
                }
                if self.is_editor() {
                    crate::hot_reload::badge(
                        ui.ctx(),
                        plugframe::wrapper::hot_reload::status().as_ref(),
                    );
                }
                let mut pass = frame.finish();
                if let Some(limits) = pass.resize_limits
                    && content.take_limits(limits)
                {
                    asked.resize_limits = Some(limits);
                }
                // Over the editor in a host's view; a window of its own has the system's edges.
                let by_edges = if matches!(self.kind, Kind::Hosted { .. })
                    && let Some(limits) = &content.resize_limits
                {
                    edges::dragged(ui, limits, in_view, zoom, on_screen, self.fit.get())
                } else {
                    None
                };
                if let Some(size) = by_edges {
                    pass.resize = Some(size);
                }
                if pass.resize.is_some() {
                    asker = if by_edges.is_some() {
                        Asker::Edges
                    } else {
                        Asker::Editor
                    };
                }
                asked.zoom = pass.zoom.or(asked.zoom);
                if let Some(base) = pass.base
                    && let Some(scaling) = content.scaling.as_mut()
                {
                    scaling.base = base;
                    asked.base = Some(base);
                }
                asked.resize = pass.resize.or(asked.resize);
                asked.after.extend(pass.after);
                asked.windows.extend(pass.windows);
                asked.closing.extend(pass.closing);
                if pass.popup.is_some() {
                    asked.popup = pass.popup;
                }
                asked.popups_closed = asked.popups_closed.max(pass.popups_closed);
                asked.keys |= pass.keys;
                asked.shortcuts.extend(pass.shortcuts);
                // The last pass is the one shown.
                asked.controls = pass.controls;
                // The pass that saw the drag start asks alone.
                if !pass.dragged_files.is_empty() {
                    asked.dragged_files = pass.dragged_files;
                }
                asked.pointer_lock |= pass.pointer_lock;
                clicked = controls::secondary_click(ui.ctx()).or(clicked);
            })
        };
        let repaint = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|viewport| viewport.repaint_delay);
        let accesskit_update = output.platform_output.accesskit_update.take();
        if let Some(accessibility) = self.accessibility.borrow_mut().as_mut() {
            accessibility.after_frame(accesskit_update);
        }
        for command in &output.platform_output.commands {
            match command {
                egui::OutputCommand::CopyText(text) => clipboard::set_text(text),
                // After the frame: on Windows the system may run the window's messages as it opens an address.
                egui::OutputCommand::OpenUrl(link) => {
                    let url = link.url.clone();
                    asked.after.push(After::Run(Box::new(move |_| {
                        links::open(&url);
                        Box::new(|_| {})
                    })));
                }
                _ => {}
            }
        }
        if let Kind::Hosted { keys, controls, .. } = &self.kind {
            keys.follow(
                asked.keys,
                std::mem::take(&mut asked.shortcuts),
                self.egui.egui_wants_keyboard_input(),
            );
            controls.follow(&self.egui, std::mem::take(&mut asked.controls));
            // A menu of the editor's own that the click opened is in place of the host's.
            if asked.popup.is_none()
                && asked.after.is_empty()
                && let Some((index, at)) = clicked.and_then(|at| controls.menu_at(at))
            {
                asked.after.push(After::Run(Box::new(move |context| {
                    context.open_host_menu(index, f64::from(at.x), f64::from(at.y));
                    Box::new(|_| {})
                })));
            }
        }
        // On macOS the mark has a field take the edit shortcuts before a host's menus, which a slider with the focus
        // leaves to them; on Windows the host's window gives the keyboard to the editor's view in it, for the widget
        // with the focus or for the editor that takes the keys, all or some, and passes on those it leaves.
        #[cfg(target_os = "macos")]
        let (marks_typing, typing) = (host_menus(&self.kind), self.egui.text_edit_focused());
        #[cfg(not(target_os = "macos"))]
        let (marks_typing, typing) = match &self.kind {
            Kind::Hosted { keys, .. } => (true, keys.asked() || keys.takes_every()),
            _ => (false, self.egui.egui_wants_keyboard_input()),
        };
        let changed = self.typing.replace(typing) != typing;
        // A host may give the view the keyboard on its own too, as REAPER gives a VST3 editor's view as it is clicked,
        // or as the host's window comes to the front again: the view, which keeps every key it has, gives it back in each
        // frame nothing of it takes the keys in.
        // On Linux the view has them from a popup that closed, too.
        #[cfg(not(target_os = "macos"))]
        let changed = changed || !typing;
        // A popup takes the keys from the view: a host given them for the moment between may take them from the popup,
        // as REAPER on Linux gives them to its own window again a while after it gets them.
        #[cfg(target_os = "linux")]
        let changed = changed
            && (typing
                || asked.popup.is_none()
                    && !asked
                        .after
                        .iter()
                        .any(|after| matches!(after, After::Menu(_))));
        if changed && marks_typing {
            view::set_typing(&self.window, typing);
        }
        if let Some(composer) = &self.composer {
            #[cfg(windows)]
            composer.set_typing(self.egui.text_edit_focused());
            #[cfg(target_os = "macos")]
            composer.follow(&self.window, output.platform_output.ime.as_ref(), zoom);
            #[cfg(not(target_os = "macos"))]
            composer.follow(
                output.platform_output.ime.as_ref(),
                zoom * size.scale_factor as f32,
            );
        }
        let held = self.hold_pointer(asked.pointer_lock, lock);
        // On Windows and X11 the pointer held is hidden by its shape: XWayland moves the pointer only for a window that
        // hides it. On macOS the lock hides it.
        let cursor = if held && cfg!(not(target_os = "macos")) {
            MouseCursor::Hidden
        } else {
            input::mouse_cursor(output.platform_output.cursor_icon)
        };
        self.show_cursor(cursor);
        // A frame the renderer fails still does what it asked for, as a menu a click opened: the click is spent.
        let rendered = self.renderer.borrow_mut().render(
            size,
            &self.egui,
            output,
            presenting == Presenting::Always,
        );
        self.redraw_at.set(None);
        match repaint {
            Some(Duration::ZERO) => self.window.request_redraw(),
            Some(delay) => self.redraw_at.set(Instant::now().checked_add(delay)),
            None => {}
        }
        // The zoom comes before the size it asks for, which a window may draw at before this returns: at once, as egui's
        // `set_zoom_factor` would apply it in the pass after, laid out at the size before.
        if let Some(zoom) = asked.zoom {
            self.egui.options_mut(|options| options.zoom_factor = zoom);
            self.window.request_redraw();
        }
        // A popup keeps the size it opened at.
        if let Some(size) = asked
            .resize
            .filter(|_| !matches!(self.kind, Kind::Popup { .. }))
        {
            // A size the window has already brings no answer from the host.
            if self.is_editor() && !same(size, in_view) {
                self.sizing.asking(asker, size, in_view);
            }
            // In the host's view the host is asked for the new size, and the view takes it once the host agrees; a
            // window of its own takes it at once, whether or not the user may resize it. A resize that fails is logged,
            // and the frame's other requests, which do not hang on it, still run.
            let resized = if matches!(self.kind, Kind::Hosted { .. }) {
                self.window.resize(logical(size))
            } else {
                view::resize_own_window(&self.window, size).inspect(|()| self.sizing.accepted())
            };
            if let Err(error) = resized {
                log::error!("the editor's window did not resize: {error}");
            }
        }
        Some(Drawn { asked, rendered })
    }

    /// Holds the pointer on as the frame before did with `lock`, or from now on, if the frame `asked` for it and a
    /// button of a mouse is held, and lets it go otherwise; whether it is held.
    fn hold_pointer(&self, asked: bool, lock: Option<Rc<PointerLock>>) -> bool {
        let asked = asked && self.held.may_hold();
        let lock = lock
            .filter(|_| asked)
            .or_else(|| asked.then(|| PointerLock::start(&self.window).map(Rc::new))?);
        let held = lock.is_some();
        if asked && !held {
            self.held.lose();
        }
        self.lock.replace(lock);
        held
    }

    /// Lets the pointer go where the drag it is held for ended without the window hearing of it, or another app came to
    /// the front or the window hid amid it. Such a drag has the pointer held no more.
    fn check_pointer_lock(&self) {
        let lock = self.lock.borrow().clone();
        let lost = lock.is_some_and(|lock| {
            lock.is_lost() || !view::mouse_pressed() || !view::window_shows(&self.window)
        });
        if lost {
            self.held.lose();
            self.lock.take();
            self.window.request_redraw();
        }
    }

    /// Ends the press of a button held in the window where another took the mouse from it, as a host's dialog does: its
    /// release goes there, and the window never hears of it. One the host took is the host's to end.
    #[cfg(windows)]
    fn check_capture(&self) {
        // egui holds a button only once a frame gave it the press: looked at again after it.
        if button_waits(&self.input.borrow().events) || !subclass::take_capture_lost(&self.window) {
            return;
        }
        if !self.host_press.is_held() && self.egui.input(|input| input.pointer.any_down()) {
            self.end_press();
        }
    }

    /// Ends the press of a button held in the window whose release went elsewhere, as to a menu or a dialog that opened
    /// meanwhile, which AppKit gives the mouse. One the host took is the host's to end.
    #[cfg(target_os = "macos")]
    fn check_release(&self) {
        // egui holds a button only once a frame gave it the press, and until one gives it the release.
        let held = !button_waits(&self.input.borrow().events)
            && !self.host_press.is_held()
            && self.egui.input(|input| input.pointer.any_down());
        if self.unheard.is_lost(held && !view::mouse_pressed()) {
            self.end_press();
        }
    }

    /// Shows `cursor` over the view, if it is another than the one shown.
    fn show_cursor(&self, cursor: MouseCursor) {
        if self.cursor.replace(cursor) == cursor {
            return;
        }
        if let Err(error) = self.window.set_mouse_cursor(cursor) {
            log::warn!("{}", CursorNotShown(error));
        }
        #[cfg(windows)]
        subclass::hide_cursor(
            &self.window,
            cursor == MouseCursor::Hidden,
            self.pointer.get().is_some(),
        );
    }

    /// Does what a frame drawn asked for besides its size and zoom: runs what it runs after the frame, notes new limits
    /// for the host, and closes and opens the windows beside it.
    fn follow(&self, asked: Asked<S>) {
        // The frame may have moved the controls under the pointer.
        self.tell_hover();
        // The popups stay open while a menu or a dialog opened from one of them, or from the window that opened them,
        // waits for the user: on Windows the timer runs meanwhile, and the menu's window is not theirs.
        let group = self.popup_group().map(|(group, _)| group);
        if let Some(group) = &group {
            group.set_waiting(!asked.after.is_empty() || !asked.dragged_files.is_empty());
        }
        for after in asked.after {
            match after {
                #[cfg(not(target_os = "linux"))]
                After::Menu(menu) => menu.pop_up(&self.window, &self.context, &self.content),
                #[cfg(target_os = "linux")]
                After::Menu(menu) => self.open_popup(menu.into_popup(&self.egui)),
                After::Run(run) => {
                    let apply = run(&self.context);
                    Content::lend(&self.content, apply);
                }
            }
            self.window.request_redraw();
        }
        // After what may have written them.
        if !asked.dragged_files.is_empty() {
            self.drag_files(asked.dragged_files);
        }
        if let Some(group) = &group {
            group.set_waiting(false);
        }
        if asked.resize_limits.is_some() {
            self.limits_untold.set(true);
        }
        for title in asked.closing {
            self.close(&title);
        }
        for window in asked.windows {
            self.open_beside(window);
        }
        if let Some(closed) = asked.popups_closed {
            self.close_popups(closed);
        }
        if let Some(popup) = asked.popup {
            self.open_popup(popup);
        }
    }

    /// The group of the popups this window opens, and how many popups under the root one it opens is.
    fn popup_group(&self) -> Option<(Rc<Group>, usize)> {
        match &self.kind {
            Kind::Popup { group, depth, .. } => Some((group.upgrade()?, depth + 1)),
            Kind::Hosted { .. } | Kind::Standalone | Kind::Beside { .. } => {
                Some((Rc::clone(self.popups.as_ref()?), 0))
            }
        }
    }

    /// Closes the popups `closed` says, from this window: from one that is not a popup, every popup it opened.
    fn close_popups(&self, closed: PopupsClosed) {
        let Some((group, next)) = self.popup_group() else {
            return;
        };
        let from = match closed {
            PopupsClosed::All => 0,
            PopupsClosed::This => next.saturating_sub(1),
            PopupsClosed::Child => next,
        };
        group.close_from(from);
    }

    /// Opens `asked` from this window, at the editor's zoom, closing the popups this window opened before.
    fn open_popup(&self, asked: AskedPopup<S>) {
        let Some((group, depth)) = self.popup_group() else {
            return;
        };
        group.close_from(depth);
        let zoom = self.egui.zoom_factor();
        let size = asked.size * zoom;
        let opener_scale = self.window.size().scale_factor;
        // Where Windows gives the popup no DPI of its own, it draws at the editor's scale.
        let settings = WindowSettings::new()
            .with_title(TITLE)
            .with_size(logical(size))
            .with_fallback_scale_factor(opener_scale)
            .with_resizable(false);
        let shown = Rc::new(Shown::default());
        let kind = Kind::Popup {
            update: RefCell::new(asked.update),
            depth,
            group: Rc::downgrade(&group),
            shown: Rc::clone(&shown),
            opener: self.window.platform_handle(),
            opener_scale,
            anchor: Rect::from_min_size(
                (asked.anchor.min.to_vec2() * zoom).to_pos2(),
                asked.anchor.size() * zoom,
            ),
            size,
            in_host: host_menus(&self.kind),
        };
        if depth == 0 {
            group.opening_root(&self.window, zoom);
        }
        if let Some(window) = self.open_shown(settings, kind) {
            group.add(depth, window, shown);
        }
    }

    /// A window of `settings` that lays out this window's content as `kind` says, shown; `None` when it did not open,
    /// which is logged.
    fn open_shown(&self, settings: WindowSettings, kind: Kind<S>) -> Option<Window> {
        create(
            settings,
            Host::default(),
            Rc::clone(&self.content),
            self.context.clone(),
            kind,
            Besides::default(),
            Rc::default(),
        )
        .and_then(|window| window.show().map(|()| window).map_err(not_opened))
        .ok()
    }

    /// Gives this popup the pointer as it moves over it and leaves it, as baseview does not on macOS while another window
    /// is the key window, as a child popup is, nor while a press in the window that opened the group holds it.
    fn follow_pointer(&self) {
        // The pointer held may be away from its place for the moment until it is put back.
        if self.lock.borrow().is_some() {
            return;
        }
        self.point_at(view::pointer_in_view(&self.window));
    }

    /// Gives this window the pointer at `at`, in logical pixels from its top left; `None` outside it.
    fn point_at(&self, at: Option<Pos2>) {
        let at = at.map(|at| (at.to_vec2() / self.egui.zoom_factor()).to_pos2());
        if at == self.pointer.get() {
            return;
        }
        self.pointer.set(at);
        match at {
            Some(at) => self.push_all(self.movement.to(at)),
            None => {
                self.movement.left(self.held.any());
                self.push(egui::Event::PointerGone);
            }
        }
        self.window.request_redraw();
    }

    /// Gives this popup the release of the pointer pressed in the window that opened its group, if it is over it, which
    /// the popup's update takes as it will.
    fn released_over(&self) {
        // A finger that lifted is no pointer, yet lets go of what it is over.
        #[cfg(windows)]
        self.point_at(view::released_in_view(&self.window));
        #[cfg(not(windows))]
        self.follow_pointer();
        if let Some(pos) = self.pointer.get() {
            self.push(egui::Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: self.modifiers.get(),
            });
            self.window.request_redraw();
        }
    }

    /// Where the windows this window opens beside it go, and the window they go over: a popup's are those of the window
    /// that opened its group, so that they outlive it.
    fn beside_of(&self) -> Option<(Besides, PlatformHandle)> {
        match &self.kind {
            Kind::Popup { group, .. } => {
                let group = group.upgrade()?;
                Some((group.besides(), group.base()))
            }
            Kind::Hosted { .. } | Kind::Standalone | Kind::Beside { .. } => {
                Some((Rc::clone(&self.beside), self.window.platform_handle()))
            }
        }
    }

    /// The popups this window opened, if any is open.
    fn popups_open(&self) -> Option<&Rc<Group>> {
        self.popups.as_ref().filter(|group| group.is_open())
    }

    /// Closes this window if it is a window beside the editor titled `title`, or else asks the open window of that title
    /// beside this one to close.
    fn close(&self, title: &str) {
        if let Kind::Beside { title: own, .. } = &self.kind
            && own == title
        {
            self.close_beside();
            return;
        }
        let Some((beside, _)) = self.beside_of() else {
            return;
        };
        if let Some(open) = beside
            .borrow()
            .iter()
            .find(|open| open.title == title && open.tracked.open.get())
        {
            open.tracked.close.set(true);
        }
    }

    /// Closes this window, beside the editor, giving the keys it has back to the window that opened it.
    fn close_beside(&self) {
        if let Kind::Beside { over, .. } = &self.kind {
            view::give_keys_back(&self.window, over);
        }
        self.window.request_close();
    }

    /// Opens `asked` beside this window, over it, at the editor's zoom, or brings the window of its title to the front;
    /// from a popup, beside the window that opened its group.
    fn open_beside(&self, asked: AskedWindow<S>) {
        let Some((beside, over)) = self.beside_of() else {
            return;
        };
        let mut beside = beside.borrow_mut();
        beside.retain(|open| open.tracked.open.get());
        if let Some(open) = beside.iter().find(|open| open.title == asked.title) {
            if let Some(handle) = open.tracked.handle.borrow().as_ref() {
                view::to_front(handle);
            }
            return;
        }
        // The zoom the new window lays out at: the editor's, which a window beside it does not follow.
        let size = asked.size * self.content.borrow().zoom;
        let settings = WindowSettings::new()
            .with_title(asked.title.as_str())
            .with_size(logical(size))
            .with_resizable(false);
        let tracked = Rc::new(Tracked::default());
        let kind = Kind::Beside {
            title: asked.title.clone(),
            update: RefCell::new(asked.update),
            over,
            in_host: host_menus(&self.kind),
            floated: Cell::new(false),
            tracked: Rc::clone(&tracked),
        };
        if let Some(window) = self.open_shown(settings, kind) {
            beside.push(Beside {
                title: asked.title,
                window,
                tracked,
            });
        }
    }

    /// Whether the editor drew a frame since this window, beside it, last drew; not while a frame holds the editor.
    fn editor_drew(&self) -> bool {
        self.content
            .try_borrow()
            .is_ok_and(|content| content.drawn != self.followed.get())
    }

    /// Where a drag is, as baseview gives it: on macOS from the window's bottom, which the view's top-left origin
    /// turns around.
    fn drag_position(&self, position: PhysicalPosition<f64>) -> PhysicalPosition<f64> {
        #[cfg(target_os = "macos")]
        let position = PhysicalPosition::new(
            position.x,
            f64::from(self.window.size().physical.height) - position.y,
        );
        position
    }

    fn on_mouse(&self, event: MouseEvent) -> EventStatus {
        #[cfg(target_os = "macos")]
        self.last_event.follow();
        #[cfg(windows)]
        self.check_capture();
        if self.ended_press.takes(&event) {
            return EventStatus::Captured;
        }
        match event {
            MouseEvent::CursorMoved {
                position,
                modifiers,
            } => {
                self.set_modifiers(&modifiers);
                let lock = self.lock.borrow().clone();
                match lock {
                    Some(lock) => {
                        let by = lock.moved(&self.window) / self.egui.zoom_factor();
                        self.push(egui::Event::MouseMoved(by));
                    }
                    None => self.pointer_to(position),
                }
                self.host_press.moved(&self.context);
                self.tell_hover();
            }
            // A press in a window whose popups are open closes them, and goes no further.
            MouseEvent::ButtonPressed { .. } if self.popups_open().is_some() => {
                self.close_popups(PopupsClosed::All);
            }
            MouseEvent::ButtonPressed { button, modifiers } => {
                // A click in the editor that takes the keys takes the keyboard back from the host's window.
                #[cfg(not(target_os = "macos"))]
                if let Kind::Hosted { keys, .. } = &self.kind
                    && keys.asked()
                {
                    view::set_typing(&self.window, true);
                }
                self.button(button, true, &modifiers);
            }
            MouseEvent::ButtonReleased { button, modifiers } => {
                if let Some(group) = self.popups_open() {
                    group.released();
                }
                self.button(button, false, &modifiers);
                self.tell_hover();
            }
            MouseEvent::WheelScrolled { delta, modifiers } => {
                self.set_modifiers(&modifiers);
                // baseview gives moves only while the window is key on macOS, and a wheel turns what is under the
                // pointer whether or not it is.
                #[cfg(target_os = "macos")]
                if self.lock.borrow().is_none()
                    && let Some(at) = view::pointer_in_view(&self.window)
                {
                    self.point_at(Some(at));
                    self.tell_hover();
                }
                let scrolled = view::scrolled();
                let notches = input::notches(delta, &scrolled, self.modifiers.get().shift);
                self.wheel.set(self.wheel.get() + notches);
                let (unit, delta) = match delta {
                    ScrollDelta::Lines { x, y } => {
                        // Windows and X11 count a tilt of the wheel to the right as positive, a scroll to the right;
                        // egui counts the content moving right as positive, a scroll to the left, as AppKit does.
                        #[cfg(not(target_os = "macos"))]
                        let x = -x;
                        (MouseWheelUnit::Line, vec2(x, y))
                    }
                    // AppKit gives a precise scroll in logical pixels, the zoom's points.
                    ScrollDelta::Pixels { x, y } => {
                        (MouseWheelUnit::Point, vec2(x, y) / self.egui.zoom_factor())
                    }
                };
                let modifiers = self.modifiers.get();
                let event = |phase, delta| egui::Event::MouseWheel {
                    unit,
                    delta,
                    phase,
                    source: scrolled.source,
                    modifiers,
                };
                // egui takes a movement from the events between a gesture's start and end alone.
                let moved = event(TouchPhase::Move, delta);
                match scrolled.phase {
                    TouchPhase::Start => {
                        self.push_all([event(TouchPhase::Start, Vec2::ZERO), moved])
                    }
                    TouchPhase::Move => self.push(moved),
                    TouchPhase::End | TouchPhase::Cancel => {
                        self.push_all([moved, event(TouchPhase::End, Vec2::ZERO)]);
                    }
                }
            }
            // The pointer held is where it was as it started to be.
            MouseEvent::CursorLeft if self.lock.borrow().is_some() => {}
            MouseEvent::CursorLeft => {
                self.pointer.set(None);
                self.movement.left(self.held.any());
                self.push(egui::Event::PointerGone);
                // The release of a press the host took may never come, as its menu may keep it.
                if let Kind::Hosted { hover, .. } = &self.kind
                    && self.host_press.is_held()
                {
                    hover.release_all();
                }
                self.tell_hover();
            }
            MouseEvent::DragEntered {
                position,
                modifiers,
                data,
            }
            | MouseEvent::DragMoved {
                position,
                modifiers,
                data,
            } if matches!(self.kind, Kind::Standalone) => {
                self.set_modifiers(&modifiers);
                self.pointer_to(self.drag_position(position));
                let files = input::hovered_files(&data);
                // A drag of anything but files is not for the window.
                if files.is_empty() {
                    return EventStatus::Captured;
                }
                *self.hovered.borrow_mut() = files;
                return EventStatus::AcceptDrop(DropEffect::Copy);
            }
            MouseEvent::DragDropped {
                position,
                modifiers,
                data,
            } if matches!(self.kind, Kind::Standalone) => {
                self.set_modifiers(&modifiers);
                self.pointer_to(self.drag_position(position));
                self.hovered.borrow_mut().clear();
                let files = input::dropped_files(&data);
                if files.is_empty() {
                    return EventStatus::Captured;
                }
                self.input.borrow_mut().dropped_files = files;
                return EventStatus::AcceptDrop(DropEffect::Copy);
            }
            MouseEvent::DragLeft => {
                self.hovered.borrow_mut().clear();
            }
            _ => {}
        }
        EventStatus::Captured
    }

    /// Tells the host which parameter's control the pointer is on in its view, if that changed.
    fn tell_hover(&self) {
        if let Kind::Hosted {
            controls, hover, ..
        } = &self.kind
        {
            let index = self.pointer.get().and_then(|at| controls.at(at));
            hover.follow(&self.context, index);
        }
    }

    /// Drags `files` out of the window, if the primary button is held and files are there: the press ends first, as the
    /// system has the pointer from here on. On Windows it returns once they are dropped, the window drawing meanwhile.
    fn drag_files(&self, files: Vec<PathBuf>) {
        #[cfg(target_os = "macos")]
        let held = self.last_event.is_held();
        #[cfg(not(target_os = "macos"))]
        let held = system_drag::is_held();
        if !held || !self.egui.input(|input| input.pointer.primary_down()) {
            return;
        }
        let files = drag_out::there(files);
        if files.is_empty() {
            return;
        }
        self.end_press();
        #[cfg(target_os = "macos")]
        system_drag::start(&self.window, &self.last_event, &files);
        #[cfg(not(target_os = "macos"))]
        system_drag::run(&files);
    }

    /// Ends the press of the window, whose rest the system keeps: the pointer held for it is let go of, egui gets the
    /// release of every button it has held, the host that of a press it took, and the pointer is nowhere until it moves
    /// in the window again.
    fn end_press(&self) {
        self.held.lose();
        self.lock.take();
        let at = self
            .pointer
            .get()
            .or_else(|| self.movement.press_at(&self.egui))
            .unwrap_or_default();
        for event in drag_out::releases(&self.egui, at, self.modifiers.get()) {
            self.push(event);
        }
        for button in [PointerButton::Primary, PointerButton::Secondary] {
            self.host_press.release(&self.context, button);
        }
        self.pointer.set(None);
        self.movement.left(false);
        if let Kind::Hosted { hover, .. } = &self.kind {
            hover.release_all();
        }
        self.tell_hover();
        self.ended_press.end();
        self.window.request_redraw();
    }

    /// Moves the pointer to `position`.
    fn pointer_to(&self, position: PhysicalPosition<f64>) {
        let position = self.points(position);
        self.pointer.set(Some(position));
        self.push_all(self.movement.to(position));
    }

    /// Passes a key to egui, or in the host's view to the host, as `Frame::take_keys` and `Frame::take_shortcut` say.
    fn on_key(&self, event: KeyboardEvent) -> EventStatus {
        // baseview gives an accent typed with Shift the character of its key without it.
        #[cfg(windows)]
        let event = if self
            .composer
            .as_ref()
            .is_some_and(|composer| composer.key_is_dead())
        {
            KeyboardEvent {
                key: Key::Named(NamedKey::Dead),
                ..event
            }
        } else {
            event
        };
        // Esc closes the popups, from the deepest, which has the keys.
        if matches!(self.kind, Kind::Popup { .. })
            && event.state == KeyState::Down
            && event.key == Key::Named(NamedKey::Escape)
        {
            self.close_popups(PopupsClosed::All);
            return EventStatus::Captured;
        }
        if let Kind::Hosted { keys, .. } = &self.kind
            && !keys.takes(
                &event,
                &input::modifiers(&event.modifiers),
                self.egui.egui_wants_keyboard_input(),
            )
        {
            // The host handles a key it offered once it is told the editor did not take it.
            #[cfg(target_os = "macos")]
            if keys.refuse_offered() {
                return EventStatus::Captured;
            }
            // baseview keeps every key of its window on Windows.
            #[cfg(windows)]
            if let Some(composer) = &self.composer {
                composer.pass_key_on();
            }
            return EventStatus::Ignored;
        }
        self.set_modifiers(&event.modifiers);
        let pressed = event.state == KeyState::Down;
        let modifiers = self.modifiers.get();
        let raw_key = input::raw_key(&event, modifiers);
        self.keys_held.follow(&raw_key);
        self.raw_keys.borrow_mut().push(raw_key);
        // Before the key too, which acts on the field itself, as ⌘A does.
        #[cfg(target_os = "macos")]
        if pressed
            && matches!(event.key, Key::Character(_))
            && matches!(input::typed(&modifiers), Typed::Shortcut)
            && let Some(composer) = &self.composer
        {
            composer.commit(&self.window);
        }
        let key_event = input::key_event(&event, modifiers);
        let key = match &key_event {
            Some(egui::Event::Key { key, .. }) => Some(*key),
            _ => None,
        };
        // Whether or not egui has a key for it: an accent may be on one it has none for.
        let passed = self.key_passed(&event.key, pressed, modifiers);
        if let Some(key_event) = key_event
            && passed
        {
            self.push(key_event);
        }
        if let Key::Character(text) = &event.key
            && pressed
        {
            match input::typed(&modifiers) {
                Typed::Shortcut => self.edit(key),
                Typed::Text => {
                    // On macOS the text is the key's as the input source the user chose types or composes it, not as
                    // its event has it.
                    #[cfg(target_os = "macos")]
                    if typing::interpret_key(&self.window).is_none() {
                        self.push(egui::Event::Text(text.clone()));
                    }
                    #[cfg(not(target_os = "macos"))]
                    self.push(egui::Event::Text(text.clone()));
                }
                #[cfg(target_os = "macos")]
                Typed::Neither => {}
            }
        }
        self.window.request_redraw();
        EventStatus::Captured
    }

    /// Whether a key that types nothing reaches egui, `modifiers` held. On macOS an input method that composes takes a
    /// press of one first, as Backspace taking a syllable apart, and an accent that waits for its letter starts a
    /// composition: the key acts only if the method passes it on, after the text it commits.
    #[cfg(target_os = "macos")]
    fn key_passed(&self, key: &Key, pressed: bool, modifiers: Modifiers) -> bool {
        let composing = self
            .composer
            .as_ref()
            .is_some_and(|composer| composer.composing());
        let typed_in = self.typing.get() && matches!(input::typed(&modifiers), Typed::Text);
        if !pressed || !typing::goes_first(key, composing, typed_in) {
            return true;
        }
        typing::interpret_key(&self.window).unwrap_or(true)
    }

    /// Whether a key that types nothing reaches egui: on Windows and Linux the input method takes its keys before the
    /// window.
    #[cfg(not(target_os = "macos"))]
    fn key_passed(&self, _key: &Key, _pressed: bool, _modifiers: Modifiers) -> bool {
        true
    }

    /// Copies, cuts or pastes for the key typed as a shortcut, as the field being typed in asks egui to: by the egui key
    /// it is, which on a keyboard of no Latin letters is the key at its place.
    fn edit(&self, key: Option<egui::Key>) {
        match key {
            Some(egui::Key::C) => self.push(egui::Event::Copy),
            Some(egui::Key::X) => self.push(egui::Event::Cut),
            Some(egui::Key::V) => self.paste(),
            _ => {}
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn paste(&self) {
        if let Some(text) = clipboard::text() {
            self.push(egui::Event::Paste(text));
        }
    }

    /// Has the clipboard read, whose text `pasted` takes, for the field that has the focus. What is typed meanwhile waits
    /// for it, and not for good: the read ends with an answer whatever the program that copied does, as arboard gives up
    /// on one that does not give the text.
    #[cfg(target_os = "linux")]
    fn paste(&self) {
        let events = &mut self.input.borrow_mut().events;
        if self
            .pasting
            .borrow_mut()
            .paste(events, self.focused_widget())
        {
            clipboard::read(&self.window);
        }
    }

    /// The widget of the window that has the keyboard focus.
    #[cfg(target_os = "linux")]
    fn focused_widget(&self) -> Option<egui::Id> {
        self.egui.memory(|memory| memory.focused())
    }

    fn button(&self, button: MouseButton, pressed: bool, modifiers: &keyboard_types::Modifiers) {
        self.set_modifiers(modifiers);
        let button = match button {
            MouseButton::Left => PointerButton::Primary,
            MouseButton::Right => PointerButton::Secondary,
            MouseButton::Middle => PointerButton::Middle,
            MouseButton::Back => PointerButton::Extra1,
            MouseButton::Forward => PointerButton::Extra2,
            _ => return,
        };
        #[cfg(target_os = "macos")]
        let held = self.lock.borrow().is_some();
        if pressed {
            self.held.press(button, view::pressed_by_mouse());
        } else {
            self.held.release(button);
            if !self.held.any() {
                self.lock.take();
            }
        }
        // Whether or not the pointer is in the window.
        if let Kind::Hosted { hover, .. } = &self.kind
            && !pressed
        {
            hover.release(button);
        }
        // baseview gives a press no position. On macOS it gives moves only while the window is key, and the event says
        // where it is; Windows gives the window every move over it, the last one where the pointer is.
        #[cfg(target_os = "macos")]
        let at = (!held)
            .then(|| view::event_position(&self.window))
            .flatten()
            .map(|logical| (logical.to_vec2() / self.egui.zoom_factor()).to_pos2())
            .or(self.pointer.get());
        #[cfg(not(target_os = "macos"))]
        let at = self.pointer.get();
        // The pointer may have left the window since the press, as another opened under it: the press ends where it was.
        let outside = at.is_none();
        let Some(pos) = at.or_else(|| {
            (!pressed)
                .then(|| self.movement.press_at(&self.egui))
                .flatten()
        }) else {
            return;
        };
        let jumped = !outside && self.pointer.replace(Some(pos)) != Some(pos);
        if jumped {
            self.push_all(self.movement.to(pos));
        }
        // egui takes a frame's pointer movement from where the pointer was when the frame began. Moved in the same
        // frame as the press, a drag starting there would take the move as dragging; the move goes in a frame of its
        // own first.
        let moves_pending = self
            .input
            .borrow()
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::PointerMoved(_)));
        if pressed && moves_pending {
            self.logged_frame(Presenting::WhenSeen);
        }
        if let Kind::Hosted {
            controls, hover, ..
        } = &self.kind
        {
            let the_host_s = if pressed {
                self.tell_hover();
                hover.press(button);
                self.host_press
                    .press(&self.context, controls.sets_at(pos), button)
            } else {
                self.host_press.release(&self.context, button)
            };
            if the_host_s {
                return;
            }
        }
        self.push(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.modifiers.get(),
        });
        if outside {
            self.movement.left(self.held.any());
            self.push(egui::Event::PointerGone);
        }
    }

    /// Takes the modifiers held with an event, and tells egui when they changed. The key for commands is ⌘ on macOS
    /// and Ctrl on Windows and Linux.
    fn set_modifiers(&self, modifiers: &keyboard_types::Modifiers) {
        let modifiers = input::modifiers(modifiers);
        if self.modifiers.replace(modifiers) != modifiers {
            self.push(egui::Event::ModifiersChanged(modifiers));
        }
    }
}

impl<S> Drop for EditorWindow<S> {
    /// The editor's window wakes no more; a window beside the editor, or a popup, tells the one that opened it that it
    /// closed.
    fn drop(&mut self) {
        if let Some((waker, connection)) = &self.waker {
            waker.disconnect(*connection);
        }
        // AppKit keeps the cursor a view set until another sets its own, which the one under it may not. On Windows and
        // X11 a hidden cursor is its window's alone.
        #[cfg(target_os = "macos")]
        if self.cursor.get() == MouseCursor::Hidden
            && let Err(error) = self.window.set_mouse_cursor(MouseCursor::Default)
        {
            log::warn!("{}", CursorNotShown(error));
        }
        match &self.kind {
            Kind::Beside { tracked, .. } => tracked.open.set(false),
            Kind::Popup { shown, .. } => shown.open.set(false),
            Kind::Hosted { .. } | Kind::Standalone => {}
        }
    }
}

impl<S: 'static> WindowHandler for EditorWindow<S> {
    fn draw(&self) -> Result<(), HandlerError> {
        panics::caught(Ok(()), || {
            self.logged_frame(Presenting::WhenSeen);
            Ok(())
        })
    }

    /// Draws the frame the renderer skipped, as it has room for it now: the display's next refresh would show it one
    /// late.
    #[cfg(target_os = "macos")]
    fn poll(&self) {
        panics::caught((), || {
            // The renderer is taken while it draws a frame, which is then the one to show.
            let skipped = self
                .renderer
                .try_borrow()
                .is_ok_and(|renderer| renderer.skipped());
            if skipped {
                self.logged_frame(Presenting::WhenSeen);
            }
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn damage(&self, _area: DamageArea) {
        // In AppKit's display pass, which comes before the host shows the view; the window library has no result here.
        // On Windows a draw follows at once, in the same paint.
        #[cfg(target_os = "macos")]
        panics::caught((), || self.logged_frame(Presenting::Always))
    }

    fn resized(&self, new_size: WindowSize) -> Result<(), HandlerError> {
        panics::caught(Ok(()), || {
            let logical = vec2(
                new_size.logical.width as f32,
                new_size.logical.height as f32,
            );
            if self.is_editor() && logical.x > 0.0 && logical.y > 0.0 {
                self.content.borrow_mut().size = logical;
            }
            self.logged_frame(Presenting::Always);
            Ok(())
        })
    }

    fn on_event(&self, event: Event) -> EventStatus {
        panics::caught(EventStatus::Ignored, || match event {
            Event::Mouse(mouse) => {
                let status = self.on_mouse(mouse);
                self.window.request_redraw();
                status
            }
            // The user closes a window beside the editor: the window that opened it takes the keys it had.
            Event::Window(WindowEvent::WillClose) => {
                if let Kind::Beside { over, .. } = &self.kind {
                    view::give_keys_back(&self.window, over);
                }
                EventStatus::Captured
            }
            Event::Window(WindowEvent::Focused) => {
                set_focused(&self.input, &self.focused, &self.modifiers, true);
                if let Some(accessibility) = self.accessibility.borrow_mut().as_mut() {
                    accessibility.focus(true);
                }
                // A frame shows the focus, and on Windows and Linux gives the keyboard back to the host's window if
                // nothing of the editor takes the keys.
                self.window.request_redraw();
                EventStatus::Captured
            }
            Event::Window(WindowEvent::Unfocused) => {
                set_focused(&self.input, &self.focused, &self.modifiers, false);
                self.raw_keys
                    .borrow_mut()
                    .extend(self.keys_held.release_all());
                if let Some(accessibility) = self.accessibility.borrow_mut().as_mut() {
                    accessibility.focus(false);
                }
                // The host has taken the keyboard back: the typing ends, and a click on a field starts it again. On macOS
                // the view also hears this as its window stops being the key window, the host's in front of other
                // apps', where the field is typed in again as the window comes back: it ends while the window stays
                // key, a host control in it having taken the keyboard.
                #[cfg(windows)]
                let taken_back = true;
                // X11 tells of the keys leaving as the desktop takes them for a shortcut of its own, too.
                #[cfg(target_os = "linux")]
                let taken_back = !view::has_keys(&self.window);
                #[cfg(target_os = "macos")]
                let taken_back = view::keys_within(std::slice::from_ref(&self.window));
                if matches!(self.kind, Kind::Hosted { .. }) && taken_back {
                    self.egui.memory_mut(|memory| memory.stop_text_input());
                    #[cfg(windows)]
                    if let Some(composer) = &self.composer {
                        composer.set_typing(false);
                    }
                }
                self.window.request_redraw();
                EventStatus::Captured
            }
            Event::Window(_) => EventStatus::Captured,
            Event::Keyboard(key) => self.on_key(key),
            _ => EventStatus::Ignored,
        })
    }

    #[cfg(target_os = "linux")]
    fn pasted(&self, text: Option<String>) {
        panics::caught((), || {
            self.pasting.borrow_mut().answered(
                text.as_deref(),
                &mut self.input.borrow_mut().events,
                self.focused_widget(),
            );
            self.window.request_redraw();
        })
    }

    fn on_timer(&self, _timer: &TimerHandle) {
        panics::caught((), || {
            if self.limits_untold.take() {
                self.context.resize_limits_changed();
            }
            self.check_pointer_lock();
            #[cfg(windows)]
            self.check_capture();
            #[cfg(target_os = "macos")]
            self.check_release();
            // The window that opened this one asked it to close.
            if let Kind::Beside { tracked, .. } = &self.kind
                && tracked.close.get()
            {
                self.close_beside();
                return;
            }
            if let Kind::Popup { shown, .. } = &self.kind {
                if shown.close.get() {
                    // baseview takes the view out of the window before it closes the window, which AppKit may show
                    // empty for a frame, white in a light host. Off the screen since the last look, it shows nothing.
                    #[cfg(target_os = "macos")]
                    if view::take_off_screen(&self.window) {
                        return;
                    }
                    self.window.request_close();
                    return;
                }
                if shown.child_closed.take() {
                    self.window.request_redraw();
                }
                if shown.released.take() {
                    self.released_over();
                } else {
                    self.follow_pointer();
                }
            }
            if let Some(group) = &self.popups {
                group.check(&self.window, self.egui.zoom_factor());
            }
            if !view::window_shows(&self.window) {
                if let Kind::Hosted { hover, .. } = &self.kind {
                    hover.follow(&self.context, None);
                }
                return;
            }
            // Windows tells the window when the mouse leaves it.
            #[cfg(target_os = "macos")]
            if self.pointer.get().is_some() && view::mouse_left(&self.window) {
                self.on_mouse(MouseEvent::CursorLeft);
                self.window.request_redraw();
            }
            let due = self.redraw_at.get().is_some_and(|at| at <= Instant::now());
            // On macOS an input method gives text between keys too, as a candidate clicked.
            #[cfg(target_os = "macos")]
            let due = due
                || self
                    .composer
                    .as_ref()
                    .is_some_and(|composer| composer.take_given());
            // The editor asks its `redraw_when`; a window beside it draws again when the editor drew, so that the
            // editor alone takes what the question finds.
            // The editor's window moved, or its screen changed: the size that fits it is new, which the host does not
            // say.
            let new = if self.is_editor() {
                self.changed() || view::fit_size(&self.window) != self.fit.get()
            } else {
                self.editor_drew()
            };
            // What a popup did to the editor's state shows in the window that opened it.
            let popup_closed = self
                .popups
                .as_ref()
                .is_some_and(|group| group.take_root_closed());
            if due || popup_closed || !self.shown.borrow().iter().copied().eq(self.values()) || new
            {
                self.window.request_redraw();
            }
        })
    }
}

/// The input a window's frame starts with: what came since the frame before, which `input` is empty of from then on,
/// and whether the window is `focused`, which stays so between the system's words of it.
fn taken(input: &RefCell<RawInput>, focused: bool) -> RawInput {
    RawInput {
        focused,
        ..input.take()
    }
}

/// Notes in `focused` whether the window has the keyboard, and tells egui in `input`, which lets go of the keys held as
/// the window loses it: their releases go to the window that has it then. egui lets go of the modifiers too, which
/// `modifiers` follows, so that those still held are told it anew with the next event.
fn set_focused(
    input: &RefCell<RawInput>,
    focused: &Cell<bool>,
    modifiers: &Cell<Modifiers>,
    has: bool,
) {
    focused.set(has);
    if !has {
        modifiers.take();
    }
    input
        .borrow_mut()
        .events
        .push(egui::Event::WindowFocused(has));
}

/// Whether a press or a release waits among `events` for the frame that gives it to egui.
#[cfg(not(target_os = "linux"))]
fn button_waits(events: &[egui::Event]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, egui::Event::PointerButton { .. }))
}

/// How long after the last of `failures` frames that failed in a row the next is drawn: 50 ms after the first, twice
/// as long after each more, up to a second.
fn retry_after(failures: u32) -> Duration {
    const FIRST: Duration = Duration::from_millis(50);
    const MOST: Duration = Duration::from_secs(1);
    FIRST
        .checked_mul(1 << failures.saturating_sub(1).min(16))
        .map_or(MOST, |delay| delay.min(MOST))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_after_failures_waits_longer_each_time_up_to_a_second() {
        let mut last = Duration::ZERO;
        for failures in (1..40).chain([u32::MAX]) {
            let delay = retry_after(failures);
            assert!(
                delay > last || delay == Duration::from_secs(1),
                "{failures}"
            );
            last = delay;
        }
        assert_eq!(last, Duration::from_secs(1));
    }

    #[test]
    fn every_frame_of_a_window_without_the_keyboard_says_so_until_it_has_it_again() {
        let egui = Context::default();
        let input = RefCell::new(RawInput::default());
        for focused in [true, false, false, true] {
            let mut output = egui.run_ui(taken(&input, focused), |_| {});
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            assert_eq!(egui.input(|input| input.focused), focused);
        }
    }

    #[test]
    fn a_key_held_as_the_window_loses_the_keyboard_is_let_go() {
        let egui = Context::default();
        let input = RefCell::new(RawInput::default());
        let focused = Cell::new(true);
        let modifiers = Cell::new(Modifiers::SHIFT);
        let key_is_down = || {
            let mut output = egui.run_ui(taken(&input, focused.get()), |_| {});
            // No renderer takes the font atlas.
            output.textures_delta.clear();
            egui.input(|input| input.key_down(egui::Key::A))
        };
        input.borrow_mut().events.extend([
            egui::Event::ModifiersChanged(modifiers.get()),
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: modifiers.get(),
            },
        ]);
        assert!(key_is_down());
        for has in [false, true] {
            set_focused(&input, &focused, &modifiers, has);
            assert!(!key_is_down());
            assert_eq!(egui.input(|input| input.modifiers), modifiers.get());
        }
    }
}
