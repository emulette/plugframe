//! What the editor's update gets beside egui: the instance to read and change, its size, and what to do once the frame
//! is drawn, which may change the editor's state `S` when it is done.

use std::cell::RefCell;

use baseview::WindowContext;
use egui::{Rect, Vec2};
use plugframe::EditorContext;

use crate::menu::Item;
use crate::platform::menu;
use crate::window::Content;

/// Something to do once the frame is drawn, outside egui; it borrows the editor's state only once what it waited for,
/// a menu or a dialog, is done, as the window may draw meanwhile.
pub(crate) type After<S> = Box<dyn FnOnce(&WindowContext, &EditorContext, &RefCell<Content<S>>)>;

/// One frame of the editor whose state is `S`.
pub struct Frame<'a, S> {
    context: &'a EditorContext,
    size: Vec2,
    /// egui's zoom factor: logical pixels per point.
    zoom: f32,
    resize: Option<Vec2>,
    after: Vec<After<S>>,
}

impl<'a, S: 'static> Frame<'a, S> {
    pub(crate) fn new(context: &'a EditorContext, size: Vec2, zoom: f32) -> Self {
        Self {
            context,
            size,
            zoom,
            resize: None,
            after: Vec::new(),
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

    /// Asks the host to make the editor `size` logical pixels, once the frame is drawn: an editor that zooms asks for
    /// its size in points times the zoom.
    pub fn resize(&mut self, size: Vec2) {
        self.resize = Some(size);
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

    pub(crate) fn finish(self) -> (Option<Vec2>, Vec<After<S>>) {
        (self.resize, self.after)
    }
}
