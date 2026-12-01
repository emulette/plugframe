//! What the editor's update gets beside egui: the instance to read and change, its size and the size that fits the
//! screen, and what to do once the frame is drawn, which may change the editor's state `S` when it is done, or open a
//! window beside the editor.

use std::cell::RefCell;

use baseview::WindowContext;
use egui::{Rect, Ui, Vec2};
use plugframe::{EditorContext, ResizeLimits};

use crate::menu::Item;
use crate::platform::menu;
use crate::window::{Content, Update};

/// Something to do once the frame is drawn, outside egui; it borrows the editor's state only once what it waited for,
/// a menu or a dialog, is done, as the window may draw meanwhile.
pub(crate) type After<S> = Box<dyn FnOnce(&WindowContext, &EditorContext, &RefCell<Content<S>>)>;

/// A window the editor asks to open beside it.
pub(crate) struct Auxiliary<S> {
    pub(crate) title: String,
    /// Its size in logical pixels.
    pub(crate) size: Vec2,
    pub(crate) update: Box<Update<S>>,
}

/// What a frame asked for once it is drawn.
pub(crate) struct Asked<S> {
    pub(crate) resize: Option<Vec2>,
    pub(crate) resize_limits: Option<ResizeLimits>,
    pub(crate) after: Vec<After<S>>,
    pub(crate) windows: Vec<Auxiliary<S>>,
    /// The titles of the windows to close.
    pub(crate) closing: Vec<String>,
}

/// One frame of the editor whose state is `S`.
pub struct Frame<'a, S> {
    context: &'a EditorContext,
    size: Vec2,
    /// The size that fits the screen, in logical pixels; none while the window is on no screen.
    fit: Option<Vec2>,
    /// egui's zoom factor: logical pixels per point.
    zoom: f32,
    resize: Option<Vec2>,
    resize_limits: Option<ResizeLimits>,
    after: Vec<After<S>>,
    windows: Vec<Auxiliary<S>>,
    closing: Vec<String>,
}

/// The largest size an editor in a view of `view` logical pixels can have within a screen's work area of `work`, its
/// window being `outer` around the view: the work area less what the window takes around the view, its frame and
/// title bar, or a host's toolbar. None of it below 0.
pub(crate) fn fit_size(work: Vec2, outer: Vec2, view: Vec2) -> Vec2 {
    (work - (outer - view).max(Vec2::ZERO)).max(Vec2::ZERO)
}

impl<'a, S: 'static> Frame<'a, S> {
    pub(crate) fn new(
        context: &'a EditorContext,
        size: Vec2,
        fit: Option<Vec2>,
        zoom: f32,
    ) -> Self {
        Self {
            context,
            size,
            fit,
            zoom,
            resize: None,
            resize_limits: None,
            after: Vec::new(),
            windows: Vec::new(),
            closing: Vec::new(),
        }
    }

    /// The instance: its parameters, and the edits the host is told of.
    pub fn context(&self) -> &EditorContext {
        self.context
    }

    /// The editor's size, in logical pixels: its size in points times the zoom.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// The largest size the editor can have on the screen it is on, in logical pixels: the screen's work area, without
    /// the menu bar, the Dock or the taskbar, less what the window around the editor takes (a host's window, or a
    /// window of the editor's own, with its title bar); `None` while the window is on no screen. A size larger than this
    /// goes off the screen in some hosts and is refused by others: an editor fits the size it asks for in it, as it
    /// opens and as it zooms.
    pub fn fit_size(&self) -> Option<Vec2> {
        self.fit
    }

    /// Asks the host to make the editor `size` logical pixels, once the frame is drawn: an editor that zooms asks for
    /// its size in points times the zoom. A window of the editor's own takes the size itself.
    pub fn resize(&mut self, size: Vec2) {
        self.resize = Some(size);
    }

    /// Lets the user resize the editor within `limits` from the next frame on, in place of those it had: by the edges it
    /// draws over itself and, in VST3 and CLAP hosts, by the window's edges, as `EguiEditor::with_resize_limits` does,
    /// for an editor whose least size changes with its view or zoom. An editor made without limits is one the host
    /// may not resize: VST3 hosts ask only as it opens. The size stays as it is; an editor outside the new limits asks
    /// for one within them with `resize`.
    pub fn set_resize_limits(&mut self, limits: ResizeLimits) {
        self.resize_limits = Some(limits);
    }

    /// Opens a window of `size` logical pixels titled `title` beside the editor, once the frame is drawn, as an About
    /// window: `update` lays it out with the editor's state, as the editor's update does, whatever size the editor
    /// has. It stays over the editor's window, and closes with the editor or when the user closes it. While a window
    /// of the title is open, it comes to the front instead.
    pub fn open_window(
        &mut self,
        title: impl Into<String>,
        size: Vec2,
        update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
    ) {
        self.windows.push(Auxiliary {
            title: title.into(),
            size,
            update: Box::new(update),
        });
    }

    /// Closes the window titled `title` once the frame is drawn: this frame's window if it is a window `open_window`
    /// opened under that title, as an About window that closes on a click or Esc, or else the window of that title this
    /// frame's window opened. No window of the title, nothing. A window closed can be opened again under its title.
    pub fn close_window(&mut self, title: impl Into<String>) {
        self.closing.push(title.into());
    }

    /// Opens the system's menu of `items` under `anchor`, in points, once the frame is drawn, over the host's windows,
    /// so it is not cut to the editor; once the menu closes, `chosen` gets the item chosen and the editor's state.
    pub fn menu<T: 'static>(
        &mut self,
        anchor: Rect,
        items: Vec<Item<T>>,
        chosen: impl FnOnce(T, &mut S, &EditorContext) + 'static,
    ) {
        let zoom = self.zoom;
        self.after.push(Box::new(move |window, context, content| {
            if let Some(choice) = menu::pop_up(window, anchor.left_bottom() * zoom, items) {
                chosen(choice, &mut content.borrow_mut().state, context);
            }
        }));
    }

    /// Runs `run` once the frame is drawn, for what waits for the user, as a dialog does, then `apply` with what it gave
    /// and the editor's state.
    pub fn after<T: 'static>(
        &mut self,
        run: impl FnOnce(&EditorContext) -> T + 'static,
        apply: impl FnOnce(T, &mut S) + 'static,
    ) {
        self.after.push(Box::new(move |_, context, content| {
            let done = run(context);
            apply(done, &mut content.borrow_mut().state);
        }));
    }

    pub(crate) fn finish(self) -> Asked<S> {
        Asked {
            resize: self.resize,
            resize_limits: self.resize_limits,
            after: self.after,
            windows: self.windows,
            closing: self.closing,
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    #[test]
    fn the_fit_is_the_work_area_less_the_window_around_the_view() {
        // A 1440 by 875 work area, a window with a 28-point title bar and a host's 40-point toolbar around the view.
        assert_eq!(
            fit_size(vec2(1440.0, 875.0), vec2(800.0, 668.0), vec2(800.0, 600.0)),
            vec2(1440.0, 807.0)
        );
        // A window without a frame around the view fits the work area.
        assert_eq!(
            fit_size(vec2(1280.0, 720.0), vec2(400.0, 300.0), vec2(400.0, 300.0)),
            vec2(1280.0, 720.0)
        );
        // A window larger than the work area still leaves no negative size.
        assert_eq!(
            fit_size(vec2(100.0, 100.0), vec2(300.0, 400.0), vec2(100.0, 100.0)),
            vec2(0.0, 0.0)
        );
    }
}
