//! The popups a window of the editor opens outside it: a group of a root popup, which the window opened, and the chain
//! of popups under it, each opened by the one before. The window that opened the root keeps the group, which closes as
//! a whole when that window closes, hides, moves or zooms, when the keys go to a window outside it, and on a click
//! outside it; a popup closes itself, once its own handlers are done, when the group asks. The windows a popup opens
//! beside it are that window's, and outlive the group. On macOS a popup stays on the screen the editor's window is on,
//! where AppKit keeps a window's child windows.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use baseview::PlatformHandle;
use egui::Pos2;

use crate::platform::view;
use crate::window::Besides;
use crate::windowing::{Window, WindowContext};

/// What the group knows of one of its popups, which the popup keeps up to date, and what the group asks of it.
#[derive(Default)]
pub(crate) struct Shown {
    /// The popup's window is open, as baseview does not say on macOS.
    pub(crate) open: Cell<bool>,
    pub(crate) handle: RefCell<Option<PlatformHandle>>,
    /// The group asked it to close.
    pub(crate) close: Cell<bool>,
    /// The pointer pressed in the window that opened the group was released since the popup last looked.
    pub(crate) released: Cell<bool>,
}

/// One popup of the group, `depth` popups under the root.
struct Popup {
    depth: usize,
    /// Kept for the group: dropped, it closes.
    _window: Window,
    shown: Rc<Shown>,
}

/// The base window's place and zoom as the root opened, which the group closes as they change.
#[derive(Clone, Copy)]
struct Opened {
    at: Option<Pos2>,
    zoom: f32,
}

/// The popups a window opened, from the root down.
pub(crate) struct Group {
    /// The window that opened the root, which takes the keys back as the group closes, and the windows beside it, which
    /// the popups open theirs among.
    base: PlatformHandle,
    besides: Besides,
    popups: RefCell<Vec<Popup>>,
    opened: Cell<Option<Opened>>,
    /// A mouse button was held as the timer last looked, so that only a new press closes the group.
    held: Cell<bool>,
    /// The keys went to the group's windows or the base's since the root opened, so that only their going elsewhere
    /// closes it.
    had_keys: Cell<bool>,
    /// A menu or a dialog opened from the group or the base waits for the user: the group stays open meanwhile.
    waiting: Cell<bool>,
}

impl Group {
    pub(crate) fn new(base: PlatformHandle, besides: Besides) -> Self {
        Self {
            base,
            besides,
            popups: RefCell::new(Vec::new()),
            opened: Cell::new(None),
            held: Cell::new(false),
            had_keys: Cell::new(false),
            waiting: Cell::new(false),
        }
    }

    pub(crate) fn base(&self) -> PlatformHandle {
        self.base.clone()
    }

    pub(crate) fn besides(&self) -> Besides {
        Rc::clone(&self.besides)
    }

    /// Notes whether a menu or a dialog opened from the group or the base waits for the user.
    pub(crate) fn set_waiting(&self, waiting: bool) {
        self.waiting.set(waiting);
    }

    /// The popups open and not asked to close, from the root down, by their handles.
    fn open_handles(&self) -> Vec<(usize, PlatformHandle)> {
        let mut open: Vec<_> = self
            .popups
            .borrow()
            .iter()
            .filter(|popup| popup.shown.open.get() && !popup.shown.close.get())
            .filter_map(|popup| {
                let handle = popup.shown.handle.borrow().clone()?;
                Some((popup.depth, handle))
            })
            .collect();
        open.sort_by_key(|(depth, _)| *depth);
        open
    }

    /// Whether a popup of the group is open and not asked to close.
    pub(crate) fn is_open(&self) -> bool {
        !self.open_handles().is_empty()
    }

    /// Asks the popups `from` popups under the root, and those under them, to close; the window that opened the first
    /// of them takes the keys back if one of them has them.
    pub(crate) fn close_from(&self, from: usize) {
        let open = self.open_handles();
        let opener = match from {
            0 => Some(self.base.clone()),
            _ => open
                .iter()
                .find(|(depth, _)| *depth + 1 == from)
                .map(|(_, handle)| handle.clone()),
        };
        for (_, handle) in open.iter().filter(|(depth, _)| *depth >= from) {
            if let Some(opener) = &opener {
                view::give_keys_back(handle, opener);
            }
        }
        for popup in self
            .popups
            .borrow()
            .iter()
            .filter(|popup| popup.depth >= from)
        {
            popup.shown.close.set(true);
        }
        if from == 0 {
            self.opened.set(None);
        }
    }

    /// Notes that the root opens now from `base`, its window being at `at` on the screen and drawing at `zoom`.
    pub(crate) fn opening_root(&self, base: &WindowContext, zoom: f32) {
        self.opened.set(Some(Opened {
            at: view::origin_on_screen(base),
            zoom,
        }));
        self.held.set(view::mouse_pressed());
        self.had_keys.set(false);
    }

    /// Adds the popup `depth` popups under the root, open in `window`; the popups closed by now are let go.
    pub(crate) fn add(&self, depth: usize, window: Window, shown: Rc<Shown>) {
        let mut popups = self.popups.borrow_mut();
        popups.retain(|popup| popup.shown.open.get());
        popups.push(Popup {
            depth,
            _window: window,
            shown,
        });
    }

    /// Tells the popups open that the pointer pressed in the base window was released.
    pub(crate) fn released(&self) {
        for popup in self.popups.borrow().iter() {
            popup.shown.released.set(true);
        }
    }

    /// Lets the popups closed by now go, and closes the group if the base window, `base` drawing at `zoom`, hid, moved
    /// or zoomed since the root opened, if the keys went to a window neither the base's nor the group's, or on a new
    /// press of a mouse button outside the group; not while a menu or a dialog waits for the user.
    pub(crate) fn check(&self, base: &WindowContext, zoom: f32) {
        self.popups
            .borrow_mut()
            .retain(|popup| popup.shown.open.get());
        let Some(opened) = self.opened.get() else {
            return;
        };
        if self.waiting.get() {
            return;
        }
        let open: Vec<_> = self
            .open_handles()
            .into_iter()
            .map(|(_, handle)| handle)
            .collect();
        if open.is_empty() {
            self.opened.set(None);
            return;
        }
        let pressed = view::mouse_pressed();
        let new_press = pressed && !self.held.replace(pressed);
        let mut ours = open.clone();
        ours.push(self.base.clone());
        let keys_ours = view::keys_within(&ours);
        let keys_left = self.had_keys.get() && !keys_ours;
        self.had_keys.set(self.had_keys.get() || keys_ours);
        let hidden = !view::window_shows(base);
        let moved = view::origin_on_screen(base) != opened.at;
        let zoomed = zoom != opened.zoom;
        if hidden || moved || zoomed || keys_left || (new_press && !view::pointer_over(&open)) {
            self.close_from(0);
        }
    }
}
