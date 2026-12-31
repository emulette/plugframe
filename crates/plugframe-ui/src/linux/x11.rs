//! What the editor asks the X11 display of its windows and the windows around them, over a connection of the main
//! thread's own. A window may close at any time, the host's among them: what the display refuses is as if it were not
//! there.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};

use baseview::{Error, HandlerError};
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use keyboard_types::{Key, KeyState, KeyboardEvent, NamedKey};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use x11rb::connection::Connection;
use x11rb::errors::ReplyError;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{ConnectionExt as _, NotifyMask};
use x11rb::protocol::xkb::{self, ConnectionExt as _, MapPart, VMod};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConfigureWindowAux,
    ConnectionExt as _, EventMask, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, KeyButMask,
    KeyPressEvent, MapState, PropMode, StackMode, Window,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use super::errors::{ExtensionMissing, NoDisplay};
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

/// Where a window is among those around it, on the screen in pixels.
#[derive(Clone, Copy)]
pub(super) struct Placed {
    /// It and every window it is in are shown.
    viewable: bool,
    pub(super) own: Rect,
    /// The top-level window it is in, with the window manager's frame around it, and without.
    pub(super) outer: Rect,
    pub(super) content: Rect,
    /// The part of the screen the top-level window is on that windows open in.
    pub(super) work: Rect,
}

/// A key as the display gave it.
pub(super) struct Given {
    pub(super) event: KeyPressEvent,
    /// The key is held: the display repeats it, as a release with a press at the same moment.
    pub(super) repeats: bool,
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
    /// The key whose release the display gave last as a part of its repeating, with when.
    repeated: Cell<Option<(u8, u32)>>,
    /// Where the editor's windows are, until the display tells of a change.
    placed: RefCell<Vec<(Window, Placed)>>,
    /// The clipboard, from its first use on.
    clipboard: RefCell<Option<arboard::Clipboard>>,
}

fn keyboard_extension(connection: &RustConnection) -> Result<(), ReplyError> {
    connection.xkb_use_extension(1, 0)?.reply().map(drop)
}

/// Has the display tell `connection` as its monitors change.
fn watch_monitors(connection: &RustConnection, root: Window) -> Result<(), ReplyError> {
    connection
        .randr_select_input(root, NotifyMask::SCREEN_CHANGE | NotifyMask::CRTC_CHANGE)?
        .check()
}

impl Display {
    fn connect() -> Result<Self, HandlerError> {
        let (connection, screen) = RustConnection::connect(None).map_err(NoDisplay)?;
        let root = connection.setup().roots[screen].root;
        let atoms = Atoms::new(&connection)?.reply()?;
        // The protocol has a client name the version of the extension it speaks before it asks anything of it. Without
        // it, a key types what baseview says.
        if let Err(error) = keyboard_extension(&connection) {
            log::info!("{}", ExtensionMissing("XKEYBOARD", error));
        }
        // What `work_area` hangs on.
        connection.change_window_attributes(
            root,
            &ChangeWindowAttributesAux::new()
                .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE),
        )?;
        // Without it, `work_area` knows of no monitors either, and takes the screen for one.
        if let Err(error) = watch_monitors(&connection, root) {
            log::info!("{}", ExtensionMissing("RANDR", error));
        }
        Ok(Self {
            connection,
            root,
            atoms,
            takers: RefCell::default(),
            keys: RefCell::default(),
            repeated: Cell::new(None),
            placed: RefCell::default(),
            clipboard: RefCell::default(),
        })
    }

    /// Runs `run` with the clipboard, which stays open from then on.
    pub(super) fn with_clipboard<T>(
        &self,
        run: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, arboard::Error> {
        let mut clipboard = self.clipboard.borrow_mut();
        match &mut *clipboard {
            Some(clipboard) => run(clipboard),
            none => arboard::Clipboard::new().and_then(|opened| run(none.insert(opened))),
        }
    }

    /// Has the display tell this connection of the keys of `window`, the editor's, too, for `raw_key`, and of its place,
    /// for `placed`.
    pub(super) fn watch(&self, window: Window) -> Result<(), ReplyError> {
        self.connection
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(
                    EventMask::KEY_PRESS
                        | EventMask::KEY_RELEASE
                        | EventMask::STRUCTURE_NOTIFY
                        | EventMask::PROPERTY_CHANGE,
                ),
            )?
            .check()
    }

    /// Takes what the display told since it was last asked, without waiting for more: keeps the keys, and forgets where
    /// the windows are if one of those around them, or the screen, changed.
    fn take_events(&self) {
        while let Ok(Some(event)) = self.connection.poll_for_event() {
            match event {
                Event::KeyPress(raw) | Event::KeyRelease(raw) => {
                    self.keys.borrow_mut().push_back(raw);
                }
                Event::ConfigureNotify(_)
                | Event::ReparentNotify(_)
                | Event::MapNotify(_)
                | Event::UnmapNotify(_)
                | Event::DestroyNotify(_)
                | Event::RandrScreenChangeNotify(_)
                | Event::RandrNotify(_) => self.forget_places(),
                Event::PropertyNotify(changed)
                    if [
                        self.atoms.WM_STATE,
                        self.atoms._NET_CURRENT_DESKTOP,
                        self.atoms._NET_WORKAREA,
                    ]
                    .contains(&changed.atom) =>
                {
                    self.forget_places();
                }
                _ => {}
            }
        }
    }

    /// Has `placed` ask the display again, as after a change of the editor's own, which the display may tell of later.
    pub(super) fn forget_places(&self) {
        self.placed.borrow_mut().clear();
    }

    /// Where `window`, one `watch` was given, is; none for one that is gone. The display is asked only once something
    /// changed.
    pub(super) fn placed(&self, window: Window) -> Option<Placed> {
        self.take_events();
        let known = self
            .placed
            .borrow()
            .iter()
            .find_map(|(known, placed)| (*known == window).then_some(*placed));
        if known.is_some() {
            return known;
        }
        // Watched before it is asked about, so that a change after the answer is told.
        let ancestry = self.ancestry_with(window, |around| {
            // One that went is no parent of `window` by now, which is told of itself.
            let _ = self.connection.change_window_attributes(
                around,
                &ChangeWindowAttributesAux::new()
                    .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE),
            );
        });
        let outer = self.rect(*ancestry.last()?)?;
        let placed = Placed {
            viewable: self
                .connection
                .get_window_attributes(window)
                .ok()?
                .reply()
                .ok()?
                .map_state
                == MapState::VIEWABLE,
            own: self.rect(window)?,
            outer,
            content: self.rect(self.top_level_of(&ancestry)?)?,
            work: self.work_area(outer)?,
        };
        self.placed.borrow_mut().push((window, placed));
        Some(placed)
    }

    /// `key`, which the thread of `window` took, as the display gave it; none for one another program sent the window,
    /// as a host that hands its own keys on does.
    pub(super) fn raw_key(&self, window: Window, key: &KeyboardEvent) -> Option<Given> {
        // The display's answer comes after every event it gave before, the window's thread's among them.
        self.connection.get_input_focus().ok()?.reply().ok()?;
        self.take_events();
        let mut keys = self.keys.borrow_mut();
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
        let event = keys.remove(at)?;
        // Those before it are none the window's thread is still to give.
        let mut index = 0;
        keys.retain(|other| {
            index += 1;
            other.event != window || index > at
        });
        let this = (event.detail, event.time);
        let repeats = match key.state {
            KeyState::Up => {
                // The display gives the two together, so that the press is there with the release.
                let repeats = keys.iter().any(|next| {
                    next.event == window
                        && next.response_type == KEY_PRESS_EVENT
                        && (next.detail, next.time) == this
                });
                self.repeated.set(repeats.then_some(this));
                repeats
            }
            KeyState::Down => self.repeated.take() == Some(this),
        };
        Some(Given { event, repeats })
    }

    /// The keysym of the key of `raw` as the keyboard is laid out now, by the layout chosen and the modifiers held as it
    /// was struck; none where it has none.
    pub(super) fn keysym(&self, raw: &KeyPressEvent) -> Option<u32> {
        self.keysym_with(raw, raw.state)
    }

    fn keysym_with(&self, raw: &KeyPressEvent, state: KeyButMask) -> Option<u32> {
        let map = self
            .connection
            .xkb_get_map(
                xkb::ID::USE_CORE_KBD.into(),
                MapPart::KEY_TYPES,
                MapPart::KEY_SYMS,
                0,
                0,
                raw.detail,
                1,
                0,
                0,
                0,
                0,
                VMod::default(),
                0,
                0,
                0,
                0,
                0,
                0,
            )
            .ok()?
            .reply()
            .ok()?
            .map;
        keys::symbol(&map.types_rtrn?, map.syms_rtrn?.first()?, state)
    }

    /// What `key`, which the display gave as `raw`, types: baseview knows the keyboard as it was when the window opened,
    /// and the keys that came to the window since alone. With Ctrl it is the key itself, without Shift, as baseview
    /// gives a shortcut's, and what baseview says for an accent, which waits for no letter then.
    pub(super) fn typed(&self, raw: &KeyPressEvent, key: &Key) -> Option<Key> {
        if !matches!(key, Key::Character(_)) {
            return None;
        }
        let mut state = raw.state;
        let control = state.contains(KeyButMask::CONTROL);
        if control {
            state = state.remove(KeyButMask::SHIFT | KeyButMask::LOCK);
        }
        self.keysym_with(raw, state)
            .map(keys::typed)
            .filter(|typed| !control || *typed != Key::Named(NamedKey::Dead))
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
        self.placed(window).is_some_and(|placed| placed.viewable)
    }

    /// `window` and the windows it is in, from the inside out, without the root.
    fn ancestry(&self, window: Window) -> Vec<Window> {
        self.ancestry_with(window, |_| {})
    }

    /// `ancestry`, with `found` called with each window around `window` before the display is asked what it is in.
    fn ancestry_with(&self, window: Window, found: impl Fn(Window)) -> Vec<Window> {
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
            found(tree.parent);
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
