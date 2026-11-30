//! The editor a plugin gives its host: egui laying out what the plugin's update shows.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Context, Ui, Vec2};
use plugframe::{Editor, EditorContext, OpenEditor, ParentWindow, PluginError, ResizeLimits};

use crate::frame::Frame;
use crate::window;
use crate::window::Content;

/// An editor drawn with egui. The state, the size and the zoom outlive a window: plugframe keeps the editor an instance's
/// `Plugin::editor` gave for as long as the instance lives, and its next window opens as the last was left.
pub struct EguiEditor<S> {
    content: Rc<RefCell<Content<S>>>,
    resize_limits: Option<ResizeLimits>,
}

/// An editor of `size` logical pixels, whose `update` lays out `state` in each frame with egui.
pub fn editor<S: 'static>(
    size: Vec2,
    state: S,
    update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
) -> EguiEditor<S> {
    EguiEditor {
        content: Rc::new(RefCell::new(Content {
            state,
            update: Box::new(update),
            size,
            zoom: 1.0,
            style: None,
            redraw_when: None,
        })),
        resize_limits: None,
    }
}

impl<S> EguiEditor<S> {
    /// Has `style` set egui's style and fonts as each window opens.
    pub fn with_style(self, style: impl Fn(&Context) + 'static) -> Self {
        self.content.borrow_mut().style = Some(Box::new(style));
        self
    }

    /// Draws the editor again when `changed` says its state shows something new, as data the processor hands over:
    /// the window asks it each time it looks for work, about sixty times a second, instead of the editor asking egui
    /// to draw at a fixed rate. Input, egui's own requests and the host's automation draw it as well.
    pub fn redraw_when(self, changed: impl FnMut(&mut S) -> bool + 'static) -> Self {
        self.content.borrow_mut().redraw_when = Some(Box::new(changed));
        self
    }

    /// Lets VST3 and CLAP hosts resize the editor by its window's edges within `limits`; the update lays out whatever
    /// size the window has, which `Frame::size` gives.
    pub fn with_resize_limits(mut self, limits: ResizeLimits) -> Self {
        self.resize_limits = Some(limits);
        self
    }
}

impl<S: 'static> Editor for EguiEditor<S> {
    fn size(&self) -> (f64, f64) {
        let size = self.content.borrow().size;
        (f64::from(size.x), f64::from(size.y))
    }

    fn resize_limits(&self) -> Option<ResizeLimits> {
        self.resize_limits
    }

    fn open(
        &mut self,
        parent: ParentWindow,
        scale: Option<f64>,
        context: EditorContext,
    ) -> Result<Box<dyn OpenEditor>, PluginError> {
        window::open(parent, scale, Rc::clone(&self.content), context)
    }
}
