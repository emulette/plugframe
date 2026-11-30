//! The editor's window, made by baseview in the host's view, in which egui lays out the plugin's editor and the
//! system's renderer draws it. This module decides when to draw:
//!
//! - when input arrives, or egui asks for another frame now (an animation);
//! - when egui asked for another frame after a delay, or a parameter's value changed, as the host automates it, which a
//!   timer looks for;
//! - when the platform asks, as after a resize, and on Windows when the window is to be painted;
//! - as the window opens, and on macOS in AppKit's display pass.
//!
//! The frames drawn as the window opens, in AppKit's display pass and for a new size are presented whether or not the
//! window can be seen yet: they are the frames the host shows the view with, on macOS in the same Core Animation
//! transaction, so the view never shows empty. Other frames are drawn only while the window can be seen.
//!
//! The editor may zoom with egui's zoom factor (`egui::Context::set_zoom_factor`): its points are then that many
//! logical pixels, so that a layout of fixed points grows with the zoom. The editor asks the host for the size the zoom
//! makes, with `Frame::resize`.
//!
//! Keys go to the host, so that its shortcuts (the space bar) reach it with the editor open, except while a field of
//! the editor is being typed in: then they go to the field. On Windows the window takes the keyboard from the host as
//! the typing starts and gives it back as it ends, and the typing ends when the host takes the keyboard back. A field
//! takes the edit shortcuts with ⌘ on macOS and with Ctrl on Windows.
//!
//! What the editor asks for besides drawing (a new size, a menu, something to run after the frame) is done once the
//! frame is drawn, outside egui and the editor's own state: a menu or a dialog waits for the user, and the window may
//! draw meanwhile.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use baseview::dpi::{LogicalSize, PhysicalPosition};
use baseview::host::{Host, HostCallbacks};
use baseview::{
    DamageArea, Event, EventStatus, HandlerError, MouseButton, MouseCursor, MouseEvent,
    ScrollDelta, TimerHandle, Window, WindowContext, WindowEvent, WindowHandler, WindowSettings,
    WindowSize,
};
use egui::{
    Context, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect,
    TouchPhase, Ui, Vec2, ViewportId, pos2, vec2,
};
use keyboard_types::{Key, KeyState, KeyboardEvent, NamedKey};
use plugframe::{EditorContext, OpenEditor, ParentWindow, PluginError, panics};

use crate::errors;
use crate::frame::{After, Frame};
use crate::platform::clipboard;
use crate::platform::renderer::Renderer;
use crate::platform::view;
use crate::platform::view::ParentView;

/// How often the window looks for a frame egui asked for after a delay, and for parameters the host changed.
const CHECK: Duration = Duration::from_millis(16);

/// What lays out the editor: its state, and the function that shows it.
pub(crate) type Update<S> = dyn FnMut(&mut Ui, &mut S, &mut Frame<'_, S>);

/// What styles egui as a window opens.
pub(crate) type Style = dyn Fn(&Context);

/// The editor's own part, which outlives a window: the next one opens with it as the last left it.
pub(crate) struct Content<S> {
    pub(crate) state: S,
    pub(crate) update: Box<Update<S>>,
    /// The editor's size, in logical pixels.
    pub(crate) size: Vec2,
    /// egui's zoom factor as the last frame drew with it, which the next window opens at.
    pub(crate) zoom: f32,
    /// Styles egui as a window opens.
    pub(crate) style: Option<Box<Style>>,
    /// Whether what the editor shows changed since the last frame, asked as the window looks for work to draw.
    pub(crate) redraw_when: Option<Box<Changed<S>>>,
}

/// Whether the editor's state shows something new.
pub(crate) type Changed<S> = dyn FnMut(&mut S) -> bool;

/// Opens the editor of `content` in `parent`, at `scale` if the host gave one.
pub(crate) fn open<S: 'static>(
    parent: ParentWindow,
    scale: Option<f64>,
    content: Rc<RefCell<Content<S>>>,
    context: EditorContext,
) -> Result<Box<dyn OpenEditor>, PluginError> {
    let size = content.borrow().size;
    let settings = WindowSettings::new()
        .with_title(errors::TITLE)
        .with_size(LogicalSize::new(f64::from(size.x), f64::from(size.y)))
        .with_fallback_scale_factor(scale)
        .with_parent(&ParentView(parent.0));
    let host = Host::new().with_callbacks(Resizer(context.clone()));
    let moved = OnThisThread((content, context));
    // The window library makes the window hidden: on Windows it shows only when asked.
    let window = Window::create_with_host(
        settings,
        move |window| {
            let (content, context) = moved.into_inner();
            EditorWindow::new(window, content, context)
        },
        host,
    )
    .and_then(|window| window.show().map(|()| window))
    .map_err(|error| {
        log::error!("{}: {error}", errors::EDITOR_NOT_OPENED);
        failed(error)
    })?;
    Ok(Box::new(Opened(RefCell::new(Some(window)))))
}

/// What the window's builder takes: moved into it, and out of it, on the thread that opens the window.
struct OnThisThread<T>(T);

impl<T> OnThisThread<T> {
    fn into_inner(self) -> T {
        self.0
    }
}

// SAFETY: baseview runs the builder of a window with a parent view, or drops it unrun, within `Window::create_with_host`,
// on the thread that calls it: on macOS the main thread it requires, on Windows as the window is created. The builder
// never reaches another thread, which its `Send` bound allows for windows of their own.
unsafe impl<T> Send for OnThisThread<T> {}

/// `error` as a plugin's error: baseview's errors cannot cross threads, their text can.
fn failed(error: baseview::Error) -> PluginError {
    error.to_string().into()
}

/// An open window, closed when dropped.
struct Opened(RefCell<Option<Window>>);

impl OpenEditor for Opened {
    fn set_size(&self, width: f64, height: f64) -> Result<(), PluginError> {
        if let Some(window) = self.0.borrow().as_ref() {
            // A size the editor asked for is already its own, and resizing to it does nothing.
            window
                .resize(LogicalSize::new(width, height))
                .map_err(failed)?;
        }
        Ok(())
    }

    fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
        if let Some(window) = self.0.borrow().as_ref() {
            window
                .suggest_fallback_scale_factor(scale)
                .map_err(failed)?;
        }
        Ok(())
    }

    fn show(&self) -> Result<(), PluginError> {
        if let Some(window) = self.0.borrow().as_ref() {
            window.show().map_err(failed)?;
        }
        Ok(())
    }

    fn hide(&self) -> Result<(), PluginError> {
        if let Some(window) = self.0.borrow().as_ref() {
            window.hide().map_err(failed)?;
        }
        Ok(())
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        if let Some(window) = self.0.borrow_mut().take() {
            window.close();
        }
    }
}

/// Passes the window's resize requests to the host.
struct Resizer(EditorContext);

impl HostCallbacks for Resizer {
    fn request_resize(&mut self, new_size: WindowSize) -> Result<(), HandlerError> {
        if self
            .0
            .request_resize(new_size.logical.width, new_size.logical.height)
        {
            Ok(())
        } else {
            Err(HandlerError::from(errors::ResizeRefused))
        }
    }

    fn destroyed(&mut self) {}
}

/// When a frame is presented.
#[derive(Clone, Copy, PartialEq)]
enum Presenting {
    /// Whether or not the window can be seen: a frame the host shows the view with.
    Always,
    /// Only while the window can be seen.
    WhenSeen,
}

struct EditorWindow<S> {
    window: WindowContext,
    egui: Context,
    renderer: RefCell<Renderer>,
    content: Rc<RefCell<Content<S>>>,
    context: EditorContext,
    /// The parameters' normalized values the last frame showed.
    shown: RefCell<Vec<f64>>,
    /// When egui asked to be drawn again, after a delay: the timer draws then.
    redraw_at: Cell<Option<Instant>>,
    /// Input since the last frame.
    input: RefCell<RawInput>,
    /// Where the pointer is, in points; `None` outside the window.
    pointer: Cell<Option<Pos2>>,
    modifiers: Cell<Modifiers>,
    /// The cursor shown over the view.
    cursor: Cell<MouseCursor>,
    /// A field of the editor is being typed in, as the view was last told.
    typing: Cell<bool>,
    start: Instant,
    /// A frame failed and the log says so: the window library drops the errors, and a failure repeats every frame.
    failure_logged: Cell<bool>,
    /// Keeps the timer running while the window lives.
    _timer: TimerHandle,
}

impl<S: 'static> EditorWindow<S> {
    fn new(
        window: WindowContext,
        content: Rc<RefCell<Content<S>>>,
        context: EditorContext,
    ) -> Result<Self, HandlerError> {
        let egui = Context::default();
        egui.set_zoom_factor(content.borrow().zoom);
        if let Some(style) = &content.borrow().style {
            style(&egui);
        }
        let renderer = Renderer::new(&window)?;
        #[cfg(target_os = "macos")]
        view::take_edit_shortcuts(&window);
        let timer = window.create_timer(CHECK)?;
        let editor_window = Self {
            window,
            egui,
            renderer: RefCell::new(renderer),
            content,
            context,
            shown: RefCell::new(Vec::new()),
            redraw_at: Cell::new(None),
            input: RefCell::new(RawInput::default()),
            pointer: Cell::new(None),
            modifiers: Cell::new(Modifiers::default()),
            cursor: Cell::new(MouseCursor::Default),
            typing: Cell::new(false),
            start: Instant::now(),
            failure_logged: Cell::new(false),
            _timer: timer,
        };
        // The view is in the host's view already, and shows with this frame.
        editor_window.frame(Presenting::Always)?;
        Ok(editor_window)
    }

    /// Draws a frame as `frame` does, and logs the first that fails.
    fn logged_frame(&self, presenting: Presenting) -> Result<(), HandlerError> {
        self.frame(presenting).inspect_err(|error| {
            if !self.failure_logged.replace(true) {
                log::error!("{}: {error}", errors::EDITOR_NOT_DRAWN);
            }
        })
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
        content
            .redraw_when
            .as_mut()
            .is_some_and(|changed| changed(&mut content.state))
    }

    /// Lays out and draws one frame, presents it as `presenting` says, and does what it asked for.
    fn frame(&self, presenting: Presenting) -> Result<(), HandlerError> {
        if presenting == Presenting::WhenSeen && !view::window_shows(&self.window) {
            // The timer draws the frame once the window shows again.
            self.redraw_at.set(Some(Instant::now()));
            return Ok(());
        }
        let size = self.window.size();
        let logical = vec2(size.logical.width as f32, size.logical.height as f32);
        let mut input = self.input.take();
        input.time = Some(self.start.elapsed().as_secs_f64());
        let zoom = self.egui.zoom_factor();
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, logical / zoom));
        input
            .viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(size.scale_factor as f32);
        {
            let mut shown = self.shown.borrow_mut();
            shown.clear();
            shown.extend(self.values());
        }
        // egui runs a frame again when a widget asks, as a grid does when first shown, with the input in the first pass
        // only: what each pass asked for is kept, not just the last pass's.
        let mut resize = None;
        let mut after: Vec<After<S>> = Vec::new();
        let output = {
            let mut content = self.content.borrow_mut();
            let content = &mut *content;
            content.zoom = zoom;
            self.egui.run_ui(input, |ui| {
                let mut frame = Frame::new(&self.context, logical, zoom);
                (content.update)(ui, &mut content.state, &mut frame);
                let (asked, deferred) = frame.finish();
                resize = asked.or(resize);
                after.extend(deferred);
            })
        };
        let repaint = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .map(|viewport| viewport.repaint_delay);
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                clipboard::set_text(text);
            }
        }
        let typing = self.egui.egui_wants_keyboard_input();
        if self.typing.replace(typing) != typing {
            view::set_typing(&self.window, typing);
        }
        let cursor = mouse_cursor(output.platform_output.cursor_icon);
        if self.cursor.replace(cursor) != cursor {
            self.window.set_mouse_cursor(cursor)?;
        }
        self.renderer.borrow_mut().render(
            size,
            &self.egui,
            output,
            presenting == Presenting::Always,
        )?;
        self.redraw_at.set(None);
        match repaint {
            Some(Duration::ZERO) => self.window.request_redraw(),
            Some(delay) => self.redraw_at.set(Instant::now().checked_add(delay)),
            None => {}
        }
        if let Some(asked) = resize {
            // The host is asked for the new size, and the view takes it once the host agrees.
            self.window
                .resize(LogicalSize::new(f64::from(asked.x), f64::from(asked.y)))?;
        }
        for run in after {
            run(&self.window, &self.context, &self.content);
            self.window.request_redraw();
        }
        Ok(())
    }

    fn on_mouse(&self, event: MouseEvent) {
        match event {
            MouseEvent::CursorMoved {
                position,
                modifiers,
            } => {
                self.set_modifiers(&modifiers);
                let position = self.points(position);
                self.pointer.set(Some(position));
                self.push(egui::Event::PointerMoved(position));
            }
            MouseEvent::ButtonPressed { button, modifiers } => {
                self.button(button, true, &modifiers);
            }
            MouseEvent::ButtonReleased { button, modifiers } => {
                self.button(button, false, &modifiers);
            }
            MouseEvent::WheelScrolled { delta, modifiers } => {
                self.set_modifiers(&modifiers);
                let (unit, delta) = match delta {
                    ScrollDelta::Lines { x, y } => {
                        // Windows counts a tilt of the wheel to the right as positive, a scroll to the right; egui
                        // counts the content moving right as positive, a scroll to the left, as AppKit does.
                        #[cfg(windows)]
                        let x = -x;
                        (MouseWheelUnit::Line, vec2(x, y))
                    }
                    // AppKit gives a precise scroll in logical pixels, the zoom's points.
                    ScrollDelta::Pixels { x, y } => {
                        (MouseWheelUnit::Point, vec2(x, y) / self.egui.zoom_factor())
                    }
                };
                self.push(egui::Event::MouseWheel {
                    unit,
                    delta,
                    phase: TouchPhase::Move,
                    source: MouseWheelSource::Unknown,
                    modifiers: self.modifiers.get(),
                });
            }
            MouseEvent::CursorLeft => {
                self.pointer.set(None);
                self.push(egui::Event::PointerGone);
            }
            _ => {}
        }
    }

    /// Passes a key to the field being typed in, if there is one; otherwise it goes to the host.
    fn on_key(&self, event: KeyboardEvent) -> EventStatus {
        if !self.egui.egui_wants_keyboard_input() {
            return EventStatus::Ignored;
        }
        self.set_modifiers(&event.modifiers);
        let pressed = event.state == KeyState::Down;
        let modifiers = self.modifiers.get();
        if let Some(key) = egui_key(&event.key) {
            self.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: event.repeat,
                modifiers,
            });
        }
        if let Key::Character(text) = &event.key
            && pressed
        {
            match typed(&modifiers) {
                Typed::Shortcut => self.edit(text),
                Typed::Text => self.push(egui::Event::Text(text.clone())),
                #[cfg(target_os = "macos")]
                Typed::Neither => {}
            }
        }
        self.window.request_redraw();
        EventStatus::Captured
    }

    /// Copies, cuts or pastes for the key typed as a shortcut, as the field being typed in asks egui to.
    fn edit(&self, key: &str) {
        match key {
            "c" => self.push(egui::Event::Copy),
            "x" => self.push(egui::Event::Cut),
            "v" => {
                if let Some(text) = clipboard::text() {
                    self.push(egui::Event::Paste(text));
                }
            }
            _ => {}
        }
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
        // baseview gives a press no position. On macOS it gives moves only while the window is key, and the event says
        // where it is; Windows gives the window every move over it, the last one where the pointer is.
        #[cfg(target_os = "macos")]
        let at = view::event_position(&self.window)
            .map(|logical| (logical.to_vec2() / self.egui.zoom_factor()).to_pos2())
            .or(self.pointer.get());
        #[cfg(windows)]
        let at = self.pointer.get();
        let Some(pos) = at else {
            return;
        };
        let jumped = self.pointer.replace(Some(pos)) != Some(pos);
        if jumped {
            self.push(egui::Event::PointerMoved(pos));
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
            let _ = self.logged_frame(Presenting::WhenSeen);
        }
        self.push(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: self.modifiers.get(),
        });
    }

    /// Takes the modifiers held with an event, and tells egui when they changed. The key for commands is ⌘ on macOS
    /// and Ctrl on Windows.
    fn set_modifiers(&self, modifiers: &keyboard_types::Modifiers) {
        #[cfg(target_os = "macos")]
        let (mac_cmd, command) = (modifiers.meta(), modifiers.meta());
        #[cfg(windows)]
        let (mac_cmd, command) = (false, modifiers.ctrl());
        let modifiers = Modifiers {
            alt: modifiers.alt(),
            ctrl: modifiers.ctrl(),
            shift: modifiers.shift(),
            mac_cmd,
            command,
        };
        if self.modifiers.replace(modifiers) != modifiers {
            self.push(egui::Event::ModifiersChanged(modifiers));
        }
    }
}

impl<S: 'static> WindowHandler for EditorWindow<S> {
    fn draw(&self) -> Result<(), HandlerError> {
        panics::caught(Ok(()), || self.logged_frame(Presenting::WhenSeen))
    }

    fn damage(&self, _area: DamageArea) {
        // In AppKit's display pass, which comes before the host shows the view; the window library has no result here.
        // On Windows a draw follows at once, in the same paint.
        #[cfg(target_os = "macos")]
        panics::caught((), || {
            let _ = self.logged_frame(Presenting::Always);
        })
    }

    fn resized(&self, new_size: WindowSize) -> Result<(), HandlerError> {
        panics::caught(Ok(()), || {
            let logical = vec2(
                new_size.logical.width as f32,
                new_size.logical.height as f32,
            );
            if logical.x > 0.0 && logical.y > 0.0 {
                self.content.borrow_mut().size = logical;
            }
            self.logged_frame(Presenting::Always)
        })
    }

    fn on_event(&self, event: Event) -> EventStatus {
        panics::caught(EventStatus::Ignored, || match event {
            Event::Mouse(mouse) => {
                self.on_mouse(mouse);
                self.window.request_redraw();
                EventStatus::Captured
            }
            Event::Window(WindowEvent::Focused) => {
                self.input.borrow_mut().focused = true;
                EventStatus::Captured
            }
            Event::Window(WindowEvent::Unfocused) => {
                self.input.borrow_mut().focused = false;
                // The host has taken the keyboard back: the typing ends, and a click on a field starts it again.
                #[cfg(windows)]
                {
                    self.egui.memory_mut(|memory| memory.stop_text_input());
                    self.window.request_redraw();
                }
                EventStatus::Captured
            }
            Event::Window(_) => EventStatus::Captured,
            Event::Keyboard(key) => self.on_key(key),
            _ => EventStatus::Ignored,
        })
    }

    fn on_timer(&self, _timer: &TimerHandle) {
        panics::caught((), || {
            if !view::window_shows(&self.window) {
                return;
            }
            // Windows tells the window when the mouse leaves it.
            #[cfg(target_os = "macos")]
            if self.pointer.get().is_some() && view::mouse_left(&self.window) {
                self.on_mouse(MouseEvent::CursorLeft);
                self.window.request_redraw();
            }
            let due = self.redraw_at.get().is_some_and(|at| at <= Instant::now());
            if due || !self.shown.borrow().iter().copied().eq(self.values()) || self.changed() {
                self.window.request_redraw();
            }
        })
    }
}

/// What a character key typed into a field is, by the modifiers held.
enum Typed {
    /// An edit shortcut: copy, cut, paste.
    Shortcut,
    /// The character itself.
    Text,
    /// Neither: a key with Control on macOS, which a field does not take.
    #[cfg(target_os = "macos")]
    Neither,
}

/// A key with ⌘ is a shortcut, one with Control is neither, and any other is text.
#[cfg(target_os = "macos")]
fn typed(modifiers: &Modifiers) -> Typed {
    if modifiers.command {
        Typed::Shortcut
    } else if modifiers.ctrl {
        Typed::Neither
    } else {
        Typed::Text
    }
}

/// A key with Ctrl is a shortcut, unless with Alt too: Windows sends AltGr, which types characters on many keyboards,
/// as Ctrl and Alt.
#[cfg(windows)]
fn typed(modifiers: &Modifiers) -> Typed {
    if modifiers.ctrl && !modifiers.alt {
        Typed::Shortcut
    } else {
        Typed::Text
    }
}

/// The egui key for a key a field takes: editing and moving keys, and characters, as in Command-A.
fn egui_key(key: &Key) -> Option<egui::Key> {
    match key {
        Key::Named(NamedKey::Enter) => Some(egui::Key::Enter),
        Key::Named(NamedKey::Tab) => Some(egui::Key::Tab),
        Key::Named(NamedKey::Escape) => Some(egui::Key::Escape),
        Key::Named(NamedKey::Backspace) => Some(egui::Key::Backspace),
        Key::Named(NamedKey::Delete) => Some(egui::Key::Delete),
        Key::Named(NamedKey::ArrowLeft) => Some(egui::Key::ArrowLeft),
        Key::Named(NamedKey::ArrowRight) => Some(egui::Key::ArrowRight),
        Key::Named(NamedKey::ArrowUp) => Some(egui::Key::ArrowUp),
        Key::Named(NamedKey::ArrowDown) => Some(egui::Key::ArrowDown),
        Key::Named(NamedKey::Home) => Some(egui::Key::Home),
        Key::Named(NamedKey::End) => Some(egui::Key::End),
        Key::Character(text) => egui::Key::from_name(&text.to_uppercase()),
        Key::Named(_) => None,
    }
}

/// The cursor for what egui asks.
fn mouse_cursor(icon: egui::CursorIcon) -> MouseCursor {
    match icon {
        egui::CursorIcon::PointingHand => MouseCursor::Hand,
        egui::CursorIcon::Text => MouseCursor::Text,
        egui::CursorIcon::ResizeVertical | egui::CursorIcon::ResizeRow => MouseCursor::NsResize,
        egui::CursorIcon::ResizeHorizontal | egui::CursorIcon::ResizeColumn => {
            MouseCursor::EwResize
        }
        egui::CursorIcon::ResizeNwSe => MouseCursor::NwseResize,
        egui::CursorIcon::Grab => MouseCursor::Hand,
        egui::CursorIcon::Grabbing => MouseCursor::HandGrabbing,
        _ => MouseCursor::Default,
    }
}
