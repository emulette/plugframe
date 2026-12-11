//! The editor a plugin gives its host, or opens in a window of its own: egui laying out what the plugin's update shows.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Context, Ui, Vec2};
use plugframe::{Editor, EditorContext, OpenEditor, ParentWindow, PluginError, ResizeLimits};

use crate::errors;
use crate::frame::Frame;
use crate::scaling::{self, Scaling};
use crate::standalone::{self, Standalone};
use crate::waker::Waker;
use crate::window;
use crate::window::Content;

/// An editor drawn with egui. The state, the size and the zoom outlive a window: plugframe keeps the editor an instance's
/// `Plugin::editor` gave for as long as the instance lives, and its next window opens as the last was left.
pub struct EguiEditor<S> {
    content: Rc<RefCell<Content<S>>>,
}

/// An editor of `size` logical pixels, whose `update` lays out `state` in each frame with egui.
pub fn editor<S: 'static>(
    size: Vec2,
    state: S,
    update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
) -> EguiEditor<S> {
    EguiEditor {
        content: Rc::new(RefCell::new(Content {
            state: Some(state),
            update: Box::new(update),
            size,
            zoom: 1.0,
            style: None,
            redraw_when: None,
            drawn: 0,
            resize_limits: None,
            scaling: None,
            waker: Waker::new(),
        })),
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

    /// Lets the user resize the editor within `limits`: by the edges it draws over itself in a host's view, its right
    /// and bottom edges and a grip at its bottom right corner, in every host, and by the window's edges in VST3 and
    /// CLAP hosts. The edges take the pointer within 4 points of the editor's right and bottom. The update lays out
    /// whatever size the window has, which `Frame::size` gives.
    pub fn with_resize_limits(self, limits: ResizeLimits) -> Self {
        self.content.borrow_mut().resize_limits = Some(limits);
        self
    }

    /// Has the editor's zoom follow its size, as other resizable plugins' do: the size it was made with, in points, is
    /// its base, and each frame zooms it by the smaller of its width and height over the base's, down to a step of
    /// 2.5%, the layout filling what the other side and the step leave over: egui draws text anew at each zoom, and a
    /// drag through steps draws each once. The user resizes it from `least` to `most` times its base, keeping the
    /// base's proportions: these are its resize limits, in place of `with_resize_limits`'. REAPER's window around a
    /// VST3 or CLAP editor keeps neither: widened, it leaves room beside the editor; shrunk below the least size, it
    /// cuts a VST3 editor, and a CLAP editor on Windows, while on macOS it draws a CLAP editor smaller, below its least
    /// zoom. `Frame::scale_to` asks for the base times a zoom, as a menu of sizes does, and `Frame::set_base_size`
    /// gives an editor whose views have sizes of their own a new base as its view changes, keeping its zoom. The update
    /// reads the zoom with `ctx.zoom_factor()`, for the plugin to keep, and `with_zoom` opens the editor at it; a zoom
    /// the plugin takes back while the editor is open, as Pro Tools' Paste Settings has it do from the editor's own
    /// window, the update asks for with `Frame::scale_to`, and `redraw_when` notices it, as nothing else draws the
    /// editor for a state whose parameters did not change.
    ///
    /// # Panics
    ///
    /// If `least` or `most` is not finite or not above 0, or `least` is more than `most`.
    pub fn with_scaling(self, least: f32, most: f32) -> Self {
        assert!(
            Scaling::takes_range(least, most),
            "{}",
            errors::SCALING_RANGE
        );
        {
            let mut content = self.content.borrow_mut();
            let scaling = Scaling {
                base: content.size / content.zoom,
                least,
                most,
            };
            content.scaling = Some(scaling);
            content.resize_limits = scaling.limits();
        }
        self
    }

    /// Opens the editor at egui's zoom factor `zoom` (1.5 for 150%), its size the size it was made with times the zoom:
    /// the zoom a plugin kept in its state, so that the first frame draws at it and the host opens the window at its
    /// size. The update reads the zoom it is at with `ctx.zoom_factor()`, for the plugin to keep. A zoom that is not
    /// finite or not above 0, as a damaged state may give, leaves the editor at the zoom it has.
    pub fn with_zoom(self, zoom: f32) -> Self {
        if !scaling::takes_zoom(zoom) {
            return self;
        }
        {
            let mut content = self.content.borrow_mut();
            content.size = content.size / content.zoom * zoom;
            content.zoom = zoom;
        }
        self
    }
}

impl<S: 'static> EguiEditor<S> {
    /// Opens the editor in a window of its own, as an app's, rather than in a host's view, and runs it until the user
    /// closes it, on the main thread. The window opens at the editor's size and zoom, in the middle of the screen: on
    /// Windows, of the primary monitor's work area, with the executable's icon resource 1, if it has one, in its title
    /// bar and the taskbar; on macOS the app's bundle gives the icon. Its editor reads and changes the
    /// parameters `standalone` gives, or none, its widgets' edits setting them alone, and `Frame::resize` resizes the
    /// window itself. The keys go to egui, not to another window; on macOS the app's menus take their shortcuts first. Files dragged onto the
    /// window reach egui as `RawInput::dropped_files`, and while they are dragged over it as `hovered_files`.
    ///
    /// # Errors
    ///
    /// An `Err` when the window does not open, or its event loop fails.
    pub fn run(self, standalone: Standalone) -> Result<(), PluginError> {
        standalone::run(self.content, standalone)
    }
}

impl<S: 'static> Editor for EguiEditor<S> {
    fn size(&self) -> (f64, f64) {
        let size = self.content.borrow().size;
        (f64::from(size.x), f64::from(size.y))
    }

    fn resize_limits(&self) -> Option<ResizeLimits> {
        self.content.borrow().resize_limits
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

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;

    #[test]
    fn an_editor_made_at_a_zoom_opens_at_its_points_times_the_zoom() {
        let zoomed = editor(vec2(360.0, 240.0), (), |_, _, _| {}).with_zoom(1.5);
        assert_eq!(zoomed.size(), (540.0, 360.0));
        assert_eq!(zoomed.content.borrow().zoom, 1.5);
        // A zoom set again is from the size in points, not from the size zoomed.
        assert_eq!(zoomed.with_zoom(2.0).size(), (720.0, 480.0));
    }

    #[test]
    fn a_scaling_editor_scales_from_its_size_in_points_within_its_range() {
        let scaling = editor(vec2(400.0, 300.0), (), |_, _, _| {})
            .with_zoom(1.5)
            .with_scaling(0.5, 2.0);
        assert_eq!(
            scaling.content.borrow().scaling.map(|scaling| scaling.base),
            Some(vec2(400.0, 300.0))
        );
        assert_eq!(
            scaling.resize_limits(),
            Some(
                ResizeLimits::new((200.0, 150.0), (800.0, 600.0))
                    .unwrap()
                    .with_aspect_ratio(400, 300)
                    .unwrap()
            )
        );
        // Opened at a zoom the plugin kept, it opens at its base times the zoom.
        assert_eq!(scaling.with_zoom(2.0).size(), (800.0, 600.0));
    }

    #[test]
    fn limits_set_while_running_are_the_ones_hosts_get() {
        let made = ResizeLimits::new((450.0, 280.0), (1800.0, 1120.0)).unwrap();
        let doubled = ResizeLimits::new((900.0, 560.0), made.max()).unwrap();
        let resizable = editor(vec2(900.0, 560.0), (), |_, _, _| {}).with_resize_limits(made);
        assert!(resizable.content.borrow_mut().take_limits(doubled));
        assert_eq!(resizable.resize_limits(), Some(doubled));
        assert!(
            !resizable.content.borrow_mut().take_limits(doubled),
            "the same limits again are not new"
        );
    }

    #[test]
    fn a_callback_with_the_lent_state_finds_the_content_free_and_gives_the_state_back() {
        let counted = editor(vec2(360.0, 240.0), 0u32, |_, _, _| {});
        let content = &counted.content;
        Content::lend(content, |state| {
            *state += 1;
            // The host's answer to a resize the callback asked for, and a frame drawn meanwhile, which waits.
            content.borrow_mut().size = vec2(720.0, 480.0);
            assert!(content.borrow().state.is_none());
            Content::lend(content, |_| unreachable!("the state is lent already"));
        });
        assert_eq!(content.borrow().state, Some(1));
        assert_eq!(counted.size(), (720.0, 480.0));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Content::lend(content, |_| panic!("the callback panics"));
        }));
        assert!(panicked.is_err());
        assert_eq!(
            content.borrow().state,
            Some(1),
            "given back after a panic too"
        );
    }
}
