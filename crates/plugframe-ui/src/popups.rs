//! The popups a window of the editor opens outside it: a group of a root popup, which the window opened, and the chain
//! of popups under it, each opened by the one before. The window that opened the root keeps the group, which closes as
//! a whole when that window closes, hides, moves or zooms, when the keys go to a window outside it, and on a click
//! outside it; a popup closes itself, once its own handlers are done, when the group asks. The windows a popup opens
//! beside it are that window's, and outlive the group. On macOS a popup stays on the screen the editor's window is on,
//! where AppKit keeps a window's child windows.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use baseview::PlatformHandle;
use egui::Pos2;

use crate::platform::view;
use crate::window::Besides;
use crate::windowing::WindowContext;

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
    /// A popup this one opened closed since it last looked, which may have changed what this one shows.
    pub(crate) child_closed: Cell<bool>,
}

/// One popup of the group, `depth` popups under the root.
struct Popup {
    depth: usize,
    /// The popup's window, kept for the group: dropped, it closes.
    _window: Box<dyn Any>,
    shown: Rc<Shown>,
}

/// The popups of a group, in the order they opened.
#[derive(Default)]
struct Popups {
    list: RefCell<Vec<Popup>>,
    /// A root closed since the base window last looked, which may have changed what that one shows.
    root_closed: Cell<bool>,
}

impl Popups {
    /// Lets the popups closed by now go, noting for the window that opened each that it closed.
    fn let_closed_go(&self) {
        let mut list = self.list.borrow_mut();
        let closed: Vec<_> = list
            .extract_if(.., |popup| !popup.shown.open.get())
            .map(|popup| popup.depth)
            .collect();
        for depth in closed {
            let Some(opener) = depth.checked_sub(1) else {
                self.root_closed.set(true);
                continue;
            };
            for popup in list.iter().filter(|popup| popup.depth == opener) {
                popup.shown.child_closed.set(true);
            }
        }
    }
}

/// Whether a mouse button was held as the timer last looked, so that only a new press closes the group.
#[derive(Default)]
struct Held(Cell<bool>);

impl Held {
    /// Whether a press is new since the timer last looked, a button being held now if `pressed`.
    fn pressed_anew(&self, pressed: bool) -> bool {
        let held = self.0.replace(pressed);
        pressed && !held
    }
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
    popups: Popups,
    opened: Cell<Option<Opened>>,
    held: Held,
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
            popups: Popups::default(),
            opened: Cell::new(None),
            held: Held::default(),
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
            .list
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
            .list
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
        self.held.0.set(view::mouse_pressed());
        self.had_keys.set(false);
    }

    /// Adds the popup `depth` popups under the root, open in `window`; the popups closed by now are let go.
    pub(crate) fn add(&self, depth: usize, window: impl Any, shown: Rc<Shown>) {
        self.popups.let_closed_go();
        self.popups.list.borrow_mut().push(Popup {
            depth,
            _window: Box::new(window),
            shown,
        });
    }

    /// Whether a popup the base window opened closed since this was last asked.
    pub(crate) fn take_root_closed(&self) -> bool {
        self.popups.root_closed.take()
    }

    /// Tells the popups open that the pointer pressed in the base window was released.
    pub(crate) fn released(&self) {
        for popup in self.popups.list.borrow().iter() {
            popup.shown.released.set(true);
        }
    }

    /// Lets the popups closed by now go, and closes the group if the base window, `base` drawing at `zoom`, hid, moved
    /// or zoomed since the root opened, if the keys went to a window neither the base's nor the group's, or on a new
    /// press of a mouse button outside the group; not while a menu or a dialog waits for the user.
    pub(crate) fn check(&self, base: &WindowContext, zoom: f32) {
        self.popups.let_closed_go();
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
        let new_press = self.held.pressed_anew(view::mouse_pressed());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_after_the_one_that_opened_the_popup_was_let_go_is_new() {
        let held = Held(Cell::new(true));
        let looks = [true, false, true, true, false].map(|pressed| held.pressed_anew(pressed));
        assert_eq!(looks, [false, false, true, false, false]);
    }

    #[test]
    fn a_popup_that_closes_is_told_to_the_window_that_opened_it_once() {
        let popups = Popups::default();
        let [root, child] = [0, 1].map(|depth| {
            let shown = Rc::new(Shown::default());
            shown.open.set(true);
            popups.list.borrow_mut().push(Popup {
                depth,
                _window: Box::new(()),
                shown: Rc::clone(&shown),
            });
            shown
        });
        popups.let_closed_go();
        assert!(!popups.root_closed.get() && !root.child_closed.get());

        child.open.set(false);
        popups.let_closed_go();
        assert!(root.child_closed.take());
        assert!(!popups.root_closed.get(), "the root is open");

        root.open.set(false);
        popups.let_closed_go();
        assert!(popups.root_closed.take());
        popups.let_closed_go();
        assert!(!popups.root_closed.get());
    }
}
