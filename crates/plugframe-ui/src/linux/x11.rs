//! What the editor asks the X11 display of its windows and the windows around them, over a connection of the main
//! thread's own. A window may close at any time, the host's among them: what the display refuses is as if it were not
//! there.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use baseview::{Error, HandlerError};
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use keyboard_types::{KeyState, KeyboardEvent};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::Event;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux,
    ConnectionExt as _, EventMask, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask,
    KeyPressEvent, MapState, PropMode, StackMode, Window,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::errors::NoDisplay;
use super::keys;

/// `Xft.dpi` on a desktop that is not scaled.
const UNSCALED_DPI: f64 = 96.0;

/// The most windows a window is in, one in the other, which are looked through for the one of the window manager's.
const DEEPEST: usize = 32;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        UTF8_STRING,
        WM_STATE,
        _NET_ACTIVE_WINDOW,
        _NET_CURRENT_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WORKAREA,
    }
}

thread_local! {
    /// The connection the windows of this thread share while one is open.
    static DISPLAY: RefCell<Weak<Display>> = const { RefCell::new(Weak::new()) };
}

/// The display, connected to where no window of this thread has it yet.
pub(super) fn display() -> Result<Rc<Display>, Error> {
    if let Some(display) = current() {
        return Ok(display);
    }
    let display = Rc::new(Display::connect()?);
    DISPLAY.replace(Rc::downgrade(&display));
    Ok(display)
}

/// The display the windows of this thread are on; none while none is open.
pub(super) fn current() -> Option<Rc<Display>> {
    DISPLAY.with_borrow(Weak::upgrade)
}

/// The ID of the window of `window`.
pub(super) fn id(window: &impl HasWindowHandle) -> Option<Window> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Xlib(handle) => Window::try_from(handle.window).ok(),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

/// Where the pointer is, in pixels, and whether a button is held.
pub(super) struct Pointer {
    pub(super) on_screen: Pos2,
    pub(super) in_window: Pos2,
    pub(super) pressed: bool,
}

pub(super) struct Display {
    connection: RustConnection,
    root: Window,
    atoms: Atoms,
    /// The editor's windows that took the keys, each from the one before it, with the window that had them, and how it
    /// gave them on.
    takers: RefCell<Vec<(Window, (Window, InputFocus))>>,
    /// The keys the display gave the editor's windows, which the windows' own threads take as well.
    keys: RefCell<VecDeque<KeyPressEvent>>,
    /// The clipboard, from its first use on.
    clipboard: RefCell<Option<arboard::Clipboard>>,
}

impl Display {
    fn connect() -> Result<Self, HandlerError> {
        let (connection, screen) = RustConnection::connect(None).map_err(NoDisplay)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        Ok(Self {
            connection,
            root,
            atoms,
            takers: RefCell::default(),
            keys: RefCell::default(),
            clipboard: RefCell::default(),
        })
    }

    /// Runs `run` with the clipboard; none where there is none, or `run` fails with it, as for one that holds no text.
    pub(super) fn with_clipboard<T>(
        &self,
        run: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Option<T> {
        let mut clipboard = self.clipboard.borrow_mut();
        let ran = match &mut *clipboard {
            Some(clipboard) => run(clipboard),
            none => arboard::Clipboard::new().and_then(|opened| run(none.insert(opened))),
        };
        match ran {
            Ok(given) => Some(given),
            Err(arboard::Error::ContentNotAvailable) => None,
            Err(error) => {
                log::warn!("the editor did not reach the clipboard: {error}");
                None
            }
        }
    }

    /// Has the display give this connection the keys of `window` too, for `raw_key`.
    pub(super) fn watch_keys(&self, window: Window) -> Result<(), ReplyError> {
        self.connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::KEY_PRESS | EventMask::KEY_RELEASE),
            )?
            .check()
    }

    /// `key`, which the thread of `window` took, as the display gave it; none for one another program sent the window,
    /// as a host that hands its own keys on does.
    pub(super) fn raw_key(&self, window: Window, key: &KeyboardEvent) -> Option<KeyPressEvent> {
        // The display's answer comes after every event it gave before, the window's thread's among them.
        self.connection.get_input_focus().ok()?.reply().ok()?;
        let mut keys = self.keys.borrow_mut();
        while let Ok(Some(event)) = self.connection.poll_for_event() {
            if let Event::KeyPress(raw) | Event::KeyRelease(raw) = event {
                keys.push_back(raw);
            }
        }
        // The highest bit marks an event a program sent.
        let kind = match key.state {
            KeyState::Down => KEY_PRESS_EVENT,
            KeyState::Up => KEY_RELEASE_EVENT,
        };
        let code = keys::keycode(key.code);
        let at = keys.iter().position(|raw| {
            raw.event == window
                && raw.response_type == kind
                && code.is_none_or(|code| raw.detail == code)
        })?;
        let raw = keys.remove(at)?;
        // Those before it are none the window's thread is still to give.
        let mut index = 0;
        keys.retain(|other| {
            index += 1;
            other.event != window || index > at
        });
        Some(raw)
    }

    /// The keysym of the key of `raw` on the keyboard's layout, with the modifiers held; none where it has none.
    pub(super) fn keysym(&self, raw: &KeyPressEvent) -> Option<u32> {
        let mapping = self
            .connection
            .get_keyboard_mapping(raw.detail, 1)
            .ok()?
            .reply()
            .ok()?;
        let state = u16::from(raw.state);
        let held = |modifier: KeyButMask| usize::from(state & u16::from(modifier) != 0);
        // The two layouts X11 tells of come first, two keysyms each, and the first's with AltGr after them.
        let layout = usize::from(state >> 13 & 1);
        let level = held(KeyButMask::SHIFT);
        let at = if held(KeyButMask::MOD5) == 1 {
            4 + level
        } else {
            2 * layout + level
        };
        [at, level, 0]
            .into_iter()
            .filter_map(|at| mapping.keysyms.get(at).copied())
            .find(|&keysym| keysym != x11rb::NO_SYMBOL)
    }

    /// Gives `raw`, a key the editor in `window` does not take, to the host's window around it, as if the editor were
    /// not in it.
    pub(super) fn pass_key(&self, window: Window, raw: &KeyPressEvent) {
        let ancestry = self.ancestry(window);
        let around = ancestry.get(1..).unwrap_or_default();
        // A toolkit that takes its keys in another way than the display's own events takes them at its outermost window.
        let taker = around
            .iter()
            .copied()
            .find(|&window| {
                self.connection
                    .get_window_attributes(window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .is_some_and(|attributes| {
                        attributes.all_event_masks.contains(EventMask::KEY_PRESS)
                    })
            })
            .or_else(|| self.top_level_of(around));
        let Some(taker) = taker else {
            return;
        };
        let corner = self.rect(taker).map_or(Pos2::ZERO, |rect| rect.min);
        let event = KeyPressEvent {
            event: taker,
            child: x11rb::NONE,
            event_x: (f32::from(raw.root_x) - corner.x) as i16,
            event_y: (f32::from(raw.root_y) - corner.y) as i16,
            ..*raw
        };
        // A host's window that went meanwhile takes none.
        let _ = self
            .connection
            .send_event(
                false,
                taker,
                EventMask::KEY_PRESS | EventMask::KEY_RELEASE,
                event,
            )
            .map_err(ReplyError::from)
            .and_then(|cookie| cookie.check());
    }

    /// Whether `window` has the keys, though a program may take them for the moment, as the desktop's own shortcuts do.
    pub(super) fn has_keys(&self, window: Window) -> bool {
        self.focus().is_some_and(|(focus, _)| focus == window)
    }

    /// How much larger than their usual size the desktop has applications draw, which it tells as the resolution of
    /// their text; none where it does not tell. A desktop that enlarges their finished windows itself tells none.
    pub(super) fn scale(&self) -> Option<f64> {
        let resources = x11rb::resource_manager::new_from_default(&self.connection).ok()?;
        let dpi: f64 = resources.get_value("Xft.dpi", "Xft.Dpi").ok()??;
        (dpi.is_finite() && dpi > 0.0).then_some(dpi / UNSCALED_DPI)
    }

    /// The values of `property` of `window`; none where it has none.
    fn values(&self, window: Window, property: Atom, kind: AtomEnum) -> Option<Vec<u32>> {
        const MOST: u32 = 1024;
        let reply = self
            .connection
            .get_property(false, window, property, kind, 0, MOST)
            .ok()?
            .reply()
            .ok()?;
        Some(reply.value32()?.collect())
    }

    /// Whether `window` and every window it is in are shown.
    pub(super) fn is_viewable(&self, window: Window) -> bool {
        self.connection
            .get_window_attributes(window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE)
    }

    /// `window` and the windows it is in, from the inside out, without the root.
    fn ancestry(&self, window: Window) -> Vec<Window> {
        let mut ancestry = vec![window];
        let mut inner = window;
        while ancestry.len() < DEEPEST
            && let Some(tree) = self
                .connection
                .query_tree(inner)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
            && tree.parent != x11rb::NONE
            && tree.parent != self.root
        {
            ancestry.push(tree.parent);
            inner = tree.parent;
        }
        ancestry
    }

    /// The top-level window among `ancestry`: the one the window manager manages, or the outermost where it manages
    /// none, as a popup or without a window manager.
    fn top_level_of(&self, ancestry: &[Window]) -> Option<Window> {
        ancestry
            .iter()
            .copied()
            .find(|&window| {
                self.connection
                    .get_property(false, window, self.atoms.WM_STATE, AtomEnum::ANY, 0, 0)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok())
                    .is_some_and(|state| state.type_ != x11rb::NONE)
            })
            .or_else(|| ancestry.last().copied())
    }

    /// The top-level window `window` is in.
    pub(super) fn top_level(&self, window: Window) -> Option<Window> {
        self.top_level_of(&self.ancestry(window))
    }

    /// Where `window` is on the screen, in pixels, without its border.
    pub(super) fn rect(&self, window: Window) -> Option<Rect> {
        let geometry = self.connection.get_geometry(window).ok()?;
        let corner = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?;
        let (geometry, corner) = (geometry.reply().ok()?, corner.reply().ok()?);
        Some(Rect::from_min_size(
            pos2(f32::from(corner.dst_x), f32::from(corner.dst_y)),
            vec2(f32::from(geometry.width), f32::from(geometry.height)),
        ))
    }

    /// The top-level window `window` is in, with the window manager's frame around it, and without, on the screen.
    pub(super) fn frames(&self, window: Window) -> Option<(Rect, Rect)> {
        let ancestry = self.ancestry(window);
        let content = self.rect(self.top_level_of(&ancestry)?)?;
        let outer = self.rect(*ancestry.last()?)?;
        Some((outer, content))
    }

    /// The part of the screen `at` is on that windows open in, without the desktop's bars.
    pub(super) fn work_area(&self, at: Rect) -> Option<Rect> {
        let screen = self.rect(self.root)?;
        let desktop = self
            .values(
                self.root,
                self.atoms._NET_CURRENT_DESKTOP,
                AtomEnum::CARDINAL,
            )
            .and_then(|values| values.first().copied())
            .and_then(|desktop| usize::try_from(desktop).ok())
            .unwrap_or(0);
        let work = self
            .values(self.root, self.atoms._NET_WORKAREA, AtomEnum::CARDINAL)
            .and_then(|areas| {
                let area = areas.as_chunks::<4>().0.get(desktop)?;
                Some(Rect::from_min_size(
                    pos2(area[0] as f32, area[1] as f32),
                    vec2(area[2] as f32, area[3] as f32),
                ))
            })
            .unwrap_or(screen);
        let monitors: Vec<Rect> = self
            .connection
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| {
                reply
                    .monitors
                    .iter()
                    .map(|monitor| {
                        Rect::from_min_size(
                            pos2(f32::from(monitor.x), f32::from(monitor.y)),
                            vec2(f32::from(monitor.width), f32::from(monitor.height)),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let shared = |monitor: &Rect| {
            let shared = monitor.intersect(at);
            if shared.is_positive() {
                shared.area()
            } else {
                0.0
            }
        };
        let monitor = monitors
            .into_iter()
            .max_by(|a, b| shared(a).total_cmp(&shared(b)))
            .unwrap_or(screen);
        let on_monitor = work.intersect(monitor);
        Some(if on_monitor.is_positive() {
            on_monitor
        } else {
            monitor
        })
    }

    /// Where the pointer is, and in `window`; none for a pointer on another screen.
    pub(super) fn pointer(&self, window: Option<Window>) -> Option<Pointer> {
        let pointer = self
            .connection
            .query_pointer(window.unwrap_or(self.root))
            .ok()?
            .reply()
            .ok()?;
        let buttons = KeyButMask::BUTTON1 | KeyButMask::BUTTON2 | KeyButMask::BUTTON3;
        pointer.same_screen.then(|| Pointer {
            on_screen: pos2(f32::from(pointer.root_x), f32::from(pointer.root_y)),
            in_window: pos2(f32::from(pointer.win_x), f32::from(pointer.win_y)),
            pressed: u16::from(pointer.mask) & u16::from(buttons) != 0,
        })
    }

    /// Moves the pointer to `to`, on the screen in pixels.
    pub(super) fn move_pointer(&self, to: Pos2) -> Result<(), ReplyError> {
        self.connection
            .warp_pointer(x11rb::NONE, self.root, 0, 0, 0, 0, to.x as i16, to.y as i16)?
            .check()
    }

    /// The window that has the keys, and how it gives them on; none where no window has them.
    fn focus(&self) -> Option<(Window, InputFocus)> {
        let focus = self.connection.get_input_focus().ok()?.reply().ok()?;
        let nobody = [x11rb::NONE, u32::from(InputFocus::POINTER_ROOT)];
        (!nobody.contains(&focus.focus)).then_some((focus.focus, focus.revert_to))
    }

    /// The top-level window of the window that has the keys.
    pub(super) fn top_level_with_keys(&self) -> Option<Window> {
        self.top_level(self.focus()?.0)
    }

    fn set_focus(&self, window: Window, revert_to: InputFocus) -> Result<(), ReplyError> {
        self.connection
            .set_input_focus(revert_to, window, x11rb::CURRENT_TIME)?
            .check()
    }

    /// Gives `window` the keys, and notes which window had them. A window not shown takes none.
    pub(super) fn take_keys(&self, window: Window) {
        let before = self.focus();
        if before.is_some_and(|(before, _)| before == window) {
            return;
        }
        if self.set_focus(window, InputFocus::PARENT).is_err() {
            return;
        }
        let mut takers = self.takers.borrow_mut();
        // Those that took the keys from one another up to `window`; the keys went elsewhere meanwhile from the others.
        let under = takers
            .iter()
            .position(|(taker, _)| before.is_some_and(|(before, _)| before == *taker))
            .map_or(0, |at| at + 1);
        takers.truncate(under);
        takers.extend(before.map(|before| (window, before)));
    }

    /// Gives the keys back to the window that had them before `window`, or to `other` where that one is gone, if
    /// `window` has them still.
    pub(super) fn give_keys_back(&self, window: Window, other: Option<Window>) {
        if self.focus().is_none_or(|(focus, _)| focus != window) {
            return;
        }
        let mut takers = self.takers.borrow_mut();
        let given = takers
            .iter()
            .position(|(taker, _)| *taker == window)
            .and_then(|at| takers.drain(at..).next())
            .is_some_and(|(_, (before, revert_to))| self.set_focus(before, revert_to).is_ok());
        if !given && let Some(other) = other {
            // A window that went meanwhile leaves the keys to the window manager.
            let _ = self.set_focus(other, InputFocus::PARENT);
        }
    }

    /// Whether `window` is a popup, which the window manager leaves alone.
    pub(super) fn is_popup(&self, window: Window) -> bool {
        self.connection
            .get_window_attributes(window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|attributes| attributes.override_redirect)
    }

    /// Makes `window`, not shown yet, a popup over the top-level window `over`, at `place`.
    pub(super) fn make_popup(
        &self,
        window: Window,
        over: Window,
        place: Rect,
    ) -> Result<(), ReplyError> {
        self.connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().override_redirect(1),
            )?
            .check()?;
        self.connection.change_property32(
            PropMode::REPLACE,
            window,
            self.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[self.atoms._NET_WM_WINDOW_TYPE_POPUP_MENU],
        )?;
        self.keep_over(window, over)?;
        self.place(window, place.min, Some(place.size()))
    }

    /// Has the window manager keep `window` in front of the top-level window `over`.
    pub(super) fn keep_over(&self, window: Window, over: Window) -> Result<(), ReplyError> {
        self.connection
            .change_property32(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                &[over],
            )?
            .check()
    }

    /// Moves `window` to `corner`, and gives it `size` where there is one.
    pub(super) fn place(
        &self,
        window: Window,
        corner: Pos2,
        size: Option<Vec2>,
    ) -> Result<(), ReplyError> {
        let mut place = ConfigureWindowAux::new()
            .x(corner.x.round() as i32)
            .y(corner.y.round() as i32);
        if let Some(size) = size {
            // X11 has no empty windows.
            place = place
                .width((size.x.round() as u32).max(1))
                .height((size.y.round() as u32).max(1));
        }
        self.connection.configure_window(window, &place)?.check()
    }

    /// Brings `window` to the front and gives it the keys, as the window manager lets it.
    pub(super) fn to_front(&self, window: Window) -> Result<(), ReplyError> {
        // The user asked for the window in the editor: marked as the user's own action, which needs no input's time.
        const USER_ACTION: u32 = 2;
        self.connection
            .configure_window(
                window,
                &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
            )?
            .check()?;
        self.connection
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ClientMessageEvent::new(
                    32,
                    window,
                    self.atoms._NET_ACTIVE_WINDOW,
                    [USER_ACTION, 0, 0, 0, 0],
                ),
            )?
            .check()
    }

    /// Names `window` `title`, in any script, and by the program it is of.
    pub(super) fn name(&self, window: Window, title: &str) {
        let program = std::env::current_exe()
            .ok()
            .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let named = (|| {
            self.connection.change_property8(
                PropMode::REPLACE,
                window,
                self.atoms._NET_WM_NAME,
                self.atoms.UTF8_STRING,
                title.as_bytes(),
            )?;
            self.connection
                .change_property8(
                    PropMode::REPLACE,
                    window,
                    AtomEnum::WM_CLASS,
                    AtomEnum::STRING,
                    format!("{program}\0{program}\0").as_bytes(),
                )?
                .check()
        })();
        if let Err(error) = named {
            log::warn!("the editor's window has no title: {error}");
        }
    }
}
