//! What the editor's update gets beside egui: the instance to read and change, its size and the size that fits the
//! screen, and what to do once the frame is drawn, which may change the editor's state `S` when it is done, or open a
//! window beside the editor.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;

use egui::{
    Context, KeyboardShortcut, PointerButton, Pos2, Rect, Response, Ui, UiKind, Vec2, vec2,
};
use plugframe::{EditorContext, ResizeLimits};

use crate::controls::{Control, Sets};
use crate::input::RawKey;
use crate::menu::Item;
use crate::platform::menu;
use crate::scaling::{self, Scaling};
use crate::waker::Waker;
use crate::widgets::{DrawnEdit, ending_edits};
#[cfg(not(target_os = "linux"))]
use crate::window::Content;
use crate::window::Update;
#[cfg(not(target_os = "linux"))]
use crate::windowing::WindowContext;

/// What a fine drag or a fine turn of the wheel moves a control by, of a plain one's movement.
pub(crate) const FINE: f32 = 0.1;

/// What waits for the user, as a dialog, giving what applies its result to the editor's state.
type Run<S> = Box<dyn FnOnce(&EditorContext) -> Box<dyn FnOnce(&mut S)>>;
/// A menu's item chosen, by its index among the items, applied to the editor's state.
type Chosen<S> = Box<dyn FnOnce(usize, &mut S, &EditorContext)>;

/// Something to do once the frame is drawn, outside egui; it borrows the editor's state only once what it waited for,
/// a menu or a dialog, is done, as the window may draw meanwhile.
pub(crate) enum After<S> {
    Menu(AskedMenu<S>),
    /// What waits for the user, as a dialog, then what it gave applied to the editor's state.
    Run(Run<S>),
}

/// A menu a frame asked for with `Frame::menu`. The window shows it once the frame is drawn; a test takes it from a
/// detached frame with `Frame::take_menus`, reads its items, and chooses one as the user would.
pub struct AskedMenu<S> {
    /// Under which it opens, in points, and the zoom it was asked at.
    anchor: Rect,
    zoom: f32,
    /// The items as asked, each choice's value its index among them.
    items: Vec<Item<usize>>,
    chosen: Chosen<S>,
}

impl<S> AskedMenu<S> {
    /// The rectangle, in points, the menu opens under.
    pub fn anchor(&self) -> Rect {
        self.anchor
    }

    /// The items, as the frame asked for them, each choice's value its index among them.
    pub fn items(&self) -> &[Item<usize>] {
        &self.items
    }

    /// Chooses the item at `index` among `items`, as the user does: the frame's `chosen` gets its value, `state` and
    /// `context`. An index of no choice, as a note's, chooses nothing, as closing the menu does.
    pub fn choose(self, index: usize, state: &mut S, context: &EditorContext) {
        (self.chosen)(index, state, context);
    }

    /// The popup that shows the menu, of a window that draws with `egui`, and has `chosen` take the item the user chose,
    /// if any, once the popup's frame is drawn.
    #[cfg(target_os = "linux")]
    pub(crate) fn into_popup(self, egui: &egui::Context) -> AskedPopup<S>
    where
        S: 'static,
    {
        let Self {
            anchor,
            zoom,
            items,
            chosen,
        } = self;
        let mut chosen = Some(chosen);
        AskedPopup {
            anchor: anchor * (zoom / egui.zoom_factor()),
            size: menu::size(egui, &items),
            update: Box::new(move |ui, _, frame| {
                if let Some(index) = menu::lay_out(ui, &items)
                    && let Some(chosen) = chosen.take()
                {
                    let waker = frame.waker().clone();
                    frame.after.push(After::Run(Box::new(move |context| {
                        let context = context.clone();
                        Box::new(move |state| {
                            chosen(index, state, &context);
                            // The editor's window shows what the choice changed.
                            waker.wake();
                        })
                    })));
                    frame.close_popup();
                }
            }),
        }
    }

    /// Shows the system's menu in `window`, and has `chosen` take the item the user chose, if any.
    #[cfg(not(target_os = "linux"))]
    pub(crate) fn pop_up(
        self,
        window: &WindowContext,
        context: &EditorContext,
        content: &RefCell<Content<S>>,
    ) {
        let at = self.anchor.left_bottom() * self.zoom;
        if let Some(index) = menu::pop_up(window, at, self.items) {
            let chosen = self.chosen;
            Content::lend(content, |state| chosen(index, state, context));
        }
    }
}

/// A window a frame asked to open beside the editor with `Frame::open_window`. The window opens it once the frame is
/// drawn; a test takes it from a detached frame with `Frame::take_windows` and draws it with its update.
pub struct AskedWindow<S> {
    pub(crate) title: String,
    /// Its size in points.
    pub(crate) size: Vec2,
    pub(crate) update: Box<Update<S>>,
}

impl<S> AskedWindow<S> {
    /// Its title.
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Its size in points.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Lays the window out with the editor's state, as the window beside the editor does each frame, in `frame`, a
    /// detached frame of the window's size in a test.
    pub fn update(&mut self, ui: &mut Ui, state: &mut S, frame: &mut Frame<'_, S>) {
        (self.update)(ui, state, frame);
    }
}

/// A popup a frame asked to open with `Frame::open_popup`. The window opens it once the frame is drawn; a test takes it
/// from a detached frame with `Frame::take_popup` and draws it with its update.
pub struct AskedPopup<S> {
    /// The rectangle it opens beside, in points of the frame's window.
    pub(crate) anchor: Rect,
    /// Its size in points.
    pub(crate) size: Vec2,
    pub(crate) update: Box<Update<S>>,
}

impl<S> AskedPopup<S> {
    /// The rectangle, in points of the window the frame was in, that the popup opens beside.
    pub fn anchor(&self) -> Rect {
        self.anchor
    }

    /// Its size in points.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// Lays the popup out with the editor's state, as the popup does each frame, in `frame`, a detached frame of the
    /// popup's size in a test.
    pub fn update(&mut self, ui: &mut Ui, state: &mut S, frame: &mut Frame<'_, S>) {
        (self.update)(ui, state, frame);
    }
}

/// Which of the open popups a frame asked to close, from the fewest to the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum PopupsClosed {
    /// The popup the frame's window opened, and those under it: `Frame::close_child_popup`.
    Child,
    /// The frame's popup, and those under it: `Frame::close_popup`.
    This,
    /// Every popup the editor opened: `Frame::close_popups`.
    All,
}

/// What a frame asked for once it is drawn.
pub(crate) struct Asked<S> {
    /// The zoom to draw at from the next frame on.
    pub(crate) zoom: Option<f32>,
    /// The base size, in points, a scaling editor scales from from the next frame on.
    pub(crate) base: Option<Vec2>,
    pub(crate) resize: Option<Vec2>,
    pub(crate) resize_limits: Option<ResizeLimits>,
    pub(crate) after: Vec<After<S>>,
    pub(crate) windows: Vec<AskedWindow<S>>,
    /// The titles of the windows to close.
    pub(crate) closing: Vec<String>,
    pub(crate) popup: Option<AskedPopup<S>>,
    pub(crate) popups_closed: Option<PopupsClosed>,
    /// The editor takes the keys until the next frame.
    pub(crate) keys: bool,
    /// The keys the editor takes until the next frame, where it does not take them all.
    pub(crate) shortcuts: Vec<KeyboardShortcut>,
    /// The parameters' controls the frame drew, in order.
    pub(crate) controls: Vec<Control>,
    /// The files to drag out of the editor.
    pub(crate) dragged_files: Vec<PathBuf>,
    /// The pointer stays where it is until the next frame, while a button of a mouse is held.
    pub(crate) pointer_lock: bool,
}

/// One frame of the editor whose state is `S`.
pub struct Frame<'a, S> {
    context: &'a EditorContext,
    size: Vec2,
    /// The size that fits the screen, in logical pixels; none while the window is on no screen.
    fit: Option<Vec2>,
    /// egui's zoom factor: logical pixels per point.
    zoom: f32,
    /// The host refused the size the editor last asked for, since the frame before.
    refused: bool,
    /// The editor's size changed since the frame before other than as the editor asked.
    dragged: bool,
    /// That size is the host's, in place of the one the editor asked for.
    adjusted: bool,
    /// The resize limits the editor has as the frame starts.
    limits: Option<ResizeLimits>,
    /// The zoom `set_zoom` asked for.
    zoom_to: Option<f32>,
    /// How the editor scales with its size, if it does, as the frame starts.
    scaling: Option<Scaling>,
    /// The zoom `scale_to` asked for.
    scale_to: Option<f32>,
    /// The base size `set_base_size` asked for.
    base_to: Option<Vec2>,
    resize: Option<Vec2>,
    resize_limits: Option<ResizeLimits>,
    after: Vec<After<S>>,
    windows: Vec<AskedWindow<S>>,
    closing: Vec<String>,
    popup: Option<AskedPopup<S>>,
    popups_closed: Option<PopupsClosed>,
    keys: bool,
    shortcuts: Vec<KeyboardShortcut>,
    /// In a cell, as the widgets that take the frame shared tell theirs too.
    controls: RefCell<Vec<Control>>,
    /// The drags of the parameters' widgets it drew, for the window's `OpenEdits`; in a cell as the controls are.
    drawn_edits: RefCell<Vec<DrawnEdit>>,
    waker: Waker,
    raw_keys: &'a [RawKey],
    dragged_files: Vec<PathBuf>,
    /// In a cell too, as a widget asks with the frame shared.
    pointer_lock: Cell<bool>,
    /// How far the wheel moved since the frame before, in notches to the right and up.
    wheel: Vec2,
}

/// The largest size an editor in the view `view` can have within a screen's work area `work`, its window being `outer`
/// around the view and `content` within the window's frame and title bar, all in logical pixels with y down: from the
/// window's top left corner to the work area's right and bottom edges, the corner of a window partly off the work area
/// taken as moved onto it, so that a window that fits the work area has room for at least its size; less what the
/// window takes around the view, its frame and title bar, or a host's toolbar. The room a host leaves on both sides of
/// an editor narrower than its window's least width, as Pro Tools does, is the editor's: the window grows no wider
/// until the editor is as wide. A view with over a point more room on its right than on its left is in a window the host
/// left larger than it, its corner where the platform keeps a view (AppKit's bottom left, Windows' top left), as an AU
/// host's window stays at the size the editor had as it opened when the editor shrinks: all of the content is the
/// editor's to grow into, a host putting its bars above the view and to its left. None of it below 0. A view reaching
/// past the window's content, in a window smaller than it, has around it the window's frame and title bar and what the
/// host puts above it and to its left: a host's window opens at a size of its own, smaller than the view, as REAPER's
/// does, before it grows around it, and the user can make a host's window smaller than the editor, which cuts it.
pub(crate) fn fit_size(work: Rect, outer: Rect, content: Rect, view: Rect) -> Vec2 {
    let corner = outer.min.min(work.max - outer.size()).max(work.min);
    fit_from(corner, work, outer, content, view)
}

/// `fit_size` with the window's top left corner taken to be at `corner`, within the work area.
fn fit_from(corner: Pos2, work: Rect, outer: Rect, content: Rect, view: Rect) -> Vec2 {
    let room = work.max - corner;
    // Half a point for the rounding of the window's frame.
    let around = if content.expand(0.5).contains_rect(view) {
        let left = view.min.x - content.min.x;
        let right = content.max.x - view.max.x;
        // A host that puts the editor in the middle in whole points leaves up to a point more on one side; half a point
        // more for the rounding.
        if right > left.max(0.0) + 1.5 {
            outer.size() - content.size()
        } else {
            outer.size() - view.size() - vec2(2.0 * left.min(right).max(0.0), 0.0)
        }
    } else {
        outer.size() - content.size() + (view.min - content.min).max(Vec2::ZERO)
    };
    (room - around.max(Vec2::ZERO)).max(Vec2::ZERO)
}

/// The least share of the view's height that is on the work area in a window taken as left where its host opened it.
#[cfg(any(windows, test))]
const LEAST_SHOWN: f32 = 0.5;

/// `fit_size` for a window that shows and that its host leaves where it is, as Pro Tools does on Windows, its bottom
/// below the work area's: the height is the room under the window's top, not that of the window moved up, which hides the
/// editor's bottom. A window with less than `LEAST_SHOWN` of the view's height on the work area is one the user dragged
/// off it, which counts as moved onto it, as one off its right edge does: an editor fitted to what is left there would be
/// too small to use.
#[cfg(any(windows, test))]
pub(crate) fn placed_fit_size(work: Rect, outer: Rect, content: Rect, view: Rect) -> Vec2 {
    let moved = fit_size(work, outer, content, view);
    let below = fit_from(outer.min.max(work.min), work, outer, content, view).y;
    if below < view.height() * LEAST_SHOWN {
        moved
    } else {
        vec2(moved.x, below.min(moved.y))
    }
}

/// `fit_size` for a window the host has yet to place, as one is before it shows: at the work area's top left corner,
/// where it has the most room, in place of where it is, which hosts change as they show it. An AU host's window is a
/// placeholder of its own at the bottom of the screen until then, which leaves little room below it.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn unplaced_fit_size(work: Rect, outer: Rect, content: Rect, view: Rect) -> Vec2 {
    let by = work.min - outer.min;
    fit_size(
        work,
        outer.translate(by),
        content.translate(by),
        view.translate(by),
    )
}

/// The pointer's movement in this pass of `egui`, in points.
pub(crate) fn motion(egui: &Context) -> Vec2 {
    egui.input(|input| {
        input
            .pointer
            .motion()
            .unwrap_or_else(|| input.pointer.delta())
    })
}

/// How much of a movement counts: `FINE` while a key for it is held, Shift, or the one for commands, as Pro Tools' own
/// controls have it.
pub(crate) fn slowed(egui: &Context) -> f32 {
    if egui.input(|input| input.modifiers.shift || input.modifiers.command) {
        FINE
    } else {
        1.0
    }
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
            refused: false,
            dragged: false,
            adjusted: false,
            limits: None,
            zoom_to: None,
            scaling: None,
            scale_to: None,
            base_to: None,
            resize: None,
            resize_limits: None,
            after: Vec::new(),
            windows: Vec::new(),
            closing: Vec::new(),
            popup: None,
            popups_closed: None,
            keys: false,
            shortcuts: Vec::new(),
            controls: RefCell::new(Vec::new()),
            drawn_edits: RefCell::new(Vec::new()),
            waker: Waker::new(),
            raw_keys: &[],
            dragged_files: Vec::new(),
            pointer_lock: Cell::new(false),
            wheel: Vec2::ZERO,
        }
    }

    /// A frame in no window, for an editor's tests: the editor's update runs with it in an egui context of the test's
    /// own, and what it asked for reads back with `asked_resize`, `asked_limits`, `asked_after`, `opened_windows`,
    /// `closed_windows` and `asked_popups_closed`. The editor is `size` logical pixels, at zoom 1, on no screen, as
    /// `with_zoom` and `with_fit_size` change; `context` is its instance's, made with `plugframe::NoHost` where the
    /// test has no host. Nothing it asks for is done until the test does it: no window or popup opens or closes, and no
    /// menu, dialog or `after` runs, but `take_menus`, `run_after`, `take_windows`, `take_popup` and
    /// `take_dragged_files` give the test what it asked for. egui leaves the font atlas in the output of the test's run
    /// for a renderer, which a test without one clears (`textures_delta`).
    pub fn detached(context: &'a EditorContext, size: Vec2) -> Self {
        Self::new(context, size, None, 1.0)
    }

    /// The frame, its editor zoomed by egui's zoom factor `zoom`. The test sets the same zoom on its egui context
    /// (`set_zoom_factor`) for an update that reads it there. A zoom not from 1/40 to 40 leaves the editor at the zoom
    /// it has, as `EguiEditor::with_zoom` does.
    pub fn with_zoom(mut self, zoom: f32) -> Self {
        if !scaling::takes_zoom(zoom) {
            return self;
        }
        self.zoom = zoom;
        self
    }

    /// The frame, its editor on a screen where `fit` logical pixels fit, as `fit_size` gives it.
    pub fn with_fit_size(mut self, fit: Vec2) -> Self {
        self.fit = Some(fit);
        self
    }

    /// The frame, its editor resizable within `limits` as it starts, as an editor made `with_resize_limits` or a frame
    /// before that set them is.
    pub fn with_resize_limits(mut self, limits: ResizeLimits) -> Self {
        self.limits = Some(limits);
        self
    }

    /// The frame, its editor scaling with its size from the base size `base`, in points, within the zoom range `least`
    /// to `most`, as an editor made `with_scaling` does: its resize limits are the range's, unless `with_resize_limits`
    /// gives others.
    ///
    /// # Panics
    ///
    /// If `least` or `most` is not finite or not above 0, or `least` is more than `most`.
    pub fn with_scaling(mut self, base: Vec2, least: f32, most: f32) -> Self {
        Scaling::check_range(least, most);
        let scaling = Scaling { base, least, most };
        self.scaling = Some(scaling);
        self.limits = self.limits.or(scaling.limits());
        self
    }

    pub(crate) fn with_scaling_of(mut self, scaling: Option<Scaling>) -> Self {
        self.scaling = scaling;
        self
    }

    pub(crate) fn with_waker(mut self, waker: Waker) -> Self {
        self.waker = waker;
        self
    }

    /// The frame, its window having taken `keys` since the frame before, as `raw_keys` gives them.
    pub fn with_raw_keys(mut self, keys: &'a [RawKey]) -> Self {
        self.raw_keys = keys;
        self
    }

    /// The frame, the wheel having moved by `notches` since the frame before, to the right and up above 0, as `wheel`
    /// reads them where the pointer of the test's egui context is.
    pub fn with_wheel(mut self, notches: Vec2) -> Self {
        self.wheel = notches;
        self
    }

    /// The frame, `resize_refused` saying `refused`.
    pub fn with_resize_refused(mut self, refused: bool) -> Self {
        self.refused = refused;
        self
    }

    /// The frame, `dragged` saying `dragged`.
    pub fn with_dragged(mut self, dragged: bool) -> Self {
        self.dragged = dragged;
        self
    }

    /// The frame, `resize_adjusted` saying `adjusted`.
    pub fn with_resize_adjusted(mut self, adjusted: bool) -> Self {
        self.adjusted = adjusted;
        self
    }

    /// The instance: its parameters, and the edits the host is told of.
    pub fn context(&self) -> &EditorContext {
        self.context
    }

    /// What asks the editor's window for its next frame from another thread, as a decoder's that has a new picture: the
    /// editor keeps a clone, as in its state, and hands it to that thread. The same editor's frames give wakers that wake
    /// the same window, the one opened after the host closed one included. A detached frame's wakes nothing.
    pub fn waker(&self) -> &Waker {
        &self.waker
    }

    /// The keys the window took since the frame before, in order, as the system gave them: each press, repeat and
    /// release, with its place on the keyboard and what it is under the layout, the keys egui reads too. An editor reads
    /// them for what egui's own events leave out, as a key's place whatever the layout, for a keyboard played as a piano,
    /// or a key egui has no name for. A key held as the window loses the keyboard is released then, as the system does not
    /// tell the window when it is. A frame egui draws in two passes gives them to the first; a detached frame has none but
    /// those `with_raw_keys` gives.
    pub fn raw_keys(&self) -> &[RawKey] {
        self.raw_keys
    }

    /// The editor's size, in logical pixels: its size in points times the zoom.
    pub fn size(&self) -> Vec2 {
        self.size
    }

    /// The largest size the editor can have on the screen it is on, in logical pixels: from the top left corner of the
    /// window around the editor (a host's window, or a window of the editor's own, with its title bar) to the right and
    /// bottom edges of the screen's work area, without the menu bar, the Dock or the taskbar, less what that window
    /// takes around the editor, its frame, its title bar and a host's toolbar; `None` while the window is on no screen.
    /// Room a host's window leaves beside the editor is the editor's to grow into, and a window partly off the work
    /// area counts as moved onto it; but on Windows, where a host may leave its window reaching below the work area, as
    /// Pro Tools does, the height is the room under the top of a window that shows, unless less than half of the editor's
    /// height is on the work area. It is new in the frame after the window moves. A size larger than this goes off
    /// the screen in some hosts and is refused by others: an editor fits the size it asks for in it, as it opens and as
    /// it zooms.
    pub fn fit_size(&self) -> Option<Vec2> {
        self.fit
    }

    /// Whether the host refused the size the editor last asked for with `resize`, since the frame before: the editor
    /// goes back to the size it had, which this frame's `size` gives on macOS and Linux and a later frame's on Windows,
    /// where the window still has the size refused as the refusal arrives. In the frame that follows the refusal alone.
    /// An editor's window of its own refuses no size.
    pub fn resize_refused(&self) -> bool {
        self.refused
    }

    /// Whether the editor's size changed since the frame before other than as the editor asked: the user dragged the
    /// edges the editor draws or the window's, or the host gave it a size of its own, as in place of one the editor
    /// asked for. A size the editor asked for with `resize`, as the window takes it, and the way back from one the
    /// host refused, are not dragged. In the frame that first has the new size alone; an editor that keeps the user's
    /// size with its state keeps `size` then.
    pub fn dragged(&self) -> bool {
        self.dragged
    }

    /// Whether the host took the size the editor last asked for with `resize` but gave it another, as one that fits it
    /// to the screen does: the new size came while the host answered, and `size` gives it. `dragged` says so too. In the
    /// frame that first has the new size alone.
    pub fn resize_adjusted(&self) -> bool {
        self.adjusted
    }

    /// Asks the host to make the editor `size` logical pixels, once the frame is drawn: an editor that zooms asks for
    /// its size in points times the zoom. A window of the editor's own takes the size itself.
    pub fn resize(&mut self, size: Vec2) {
        self.resize = Some(size);
    }

    /// Zooms the editor to `zoom`, egui's zoom factor, from the next frame on, and keeps its size and resize limits in
    /// points: asks the host for the size it has times the change in zoom, within the limits and no larger than
    /// `fit_size`, where it is known, and sets limits that many times its own, the least no larger than `fit_size`
    /// either. Limits the frame sets with `set_resize_limits`, before or after, are the new zoom's in their place, and
    /// a size it asks for with `resize` is asked for in place of the one the zoom makes; an editor with an aspect ratio
    /// fits it by one factor, keeping it. A call of a zoom not from 1/40 to 40 is ignored, and of the others the last
    /// in a frame counts: one at the zoom the editor has asks for nothing. The zoom and the limits stay if the host
    /// refuses the size: an editor that undoes the zoom then sets the zoom and the limits it had back, and asks for the
    /// size it had.
    pub fn set_zoom(&mut self, zoom: f32) {
        if !scaling::takes_zoom(zoom) {
            return;
        }
        self.zoom_to = (zoom != self.zoom).then_some(zoom);
    }

    /// Asks the host to make an editor that scales with its size (`EguiEditor::with_scaling`) its base size times `zoom`,
    /// once the frame is drawn, as a menu of sizes does: within its resize limits, and shrunk to `fit_size`, where it is
    /// known, keeping its proportions; the zoom follows the size the host gives. To fit the editor to the screen, ask
    /// for the zoom it has. A size asked for with `resize` is asked for in its place; an editor that does not scale asks
    /// for nothing, as does a zoom not from 1/40 to 40.
    pub fn scale_to(&mut self, zoom: f32) {
        if !scaling::takes_zoom(zoom) {
            return;
        }
        self.scale_to = Some(zoom);
    }

    /// Has an editor that scales with its size scale from `base`, in points, from the next frame on, as one whose views
    /// have sizes of their own does as its view changes: asks for `base` times the zoom it has, fitted as `scale_to`
    /// fits it, and sets the resize limits of its zoom range around `base`, unless the frame sets limits of its own. An
    /// editor that does not scale asks for nothing.
    pub fn set_base_size(&mut self, base: Vec2) {
        self.base_to = Some(base);
    }

    /// The base size, in points, of an editor that scales with its size, as the frame starts; `None` for one that does
    /// not.
    pub fn base_size(&self) -> Option<Vec2> {
        self.scaling.map(|scaling| scaling.base)
    }

    /// The base size the frame asked for with `set_base_size`, the last if it asked more than once.
    pub fn asked_base_size(&self) -> Option<Vec2> {
        self.scaling.and(self.base_to)
    }

    /// Lets the user resize the editor within `limits` from the next frame on, in place of those it had: by the edges it
    /// draws over itself and, in VST3 and CLAP hosts, by the window's edges, as `EguiEditor::with_resize_limits` does,
    /// for an editor whose least size changes with its view or zoom. An editor made without limits is one the host
    /// may not resize: VST3 hosts ask only as it opens. The size stays as it is; an editor outside the new limits asks
    /// for one within them with `resize`.
    pub fn set_resize_limits(&mut self, limits: ResizeLimits) {
        self.resize_limits = Some(limits);
    }

    /// Opens a window `size` points large titled `title` beside the editor, once the frame is drawn, as an About
    /// window: `update` lays it out with the editor's state, as the editor's update does, and it draws at the editor's
    /// zoom as it opens. It opens to the right of the window the editor is in, or to its left where the right has no
    /// room, its top along that window's, within the screen; it stays in front of that window, and closes with the
    /// editor or when the user closes it. It takes the keys as it opens, and gives them back to the editor's window as
    /// it closes, if it still has them. While a window of the title is open, it comes to the front instead, taking the
    /// keys.
    pub fn open_window(
        &mut self,
        title: impl Into<String>,
        size: Vec2,
        update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
    ) {
        self.windows.push(AskedWindow {
            title: title.into(),
            size,
            update: Box::new(ending_edits(update)),
        });
    }

    /// Closes the window titled `title` once the frame is drawn: this frame's window if it is a window `open_window`
    /// opened under that title, as an About window that closes on a click or Esc, or else the window of that title this
    /// frame's window opened. No window of the title, nothing. A window closed can be opened again under its title.
    pub fn close_window(&mut self, title: impl Into<String>) {
        self.closing.push(title.into());
    }

    /// Opens a popup `size` points large beside `anchor`, a rectangle in points of this frame's window, once the frame
    /// is drawn: a window with no frame of its own, outside the editor's, so it is not cut to the editor, that `update`
    /// lays out with the editor's state, as a menu drawn with egui. From the editor, under the anchor, as a button's
    /// menu, or over it where the screen has no room below and more above; from a popup, as its child, to the right of
    /// the anchor, its row, or to its left where the screen has no room on the right. It stays on the screen the anchor
    /// is on, or on macOS the editor's window, smaller than asked where the screen is smaller, the update then
    /// scrolling what does not fit, and draws at the editor's zoom.
    ///
    /// The popups an editor opens are a chain, each but the first opened by the one before. A popup opened from the
    /// editor closes those open, and one opened from a popup closes that popup's child and those under it, as when the
    /// pointer moves to another row. The deepest popup takes the keys, all of them, while it is open, and gives them back
    /// to the one that opened it as it closes. They all close on Esc, on a click outside them (one in the window that
    /// opened them goes no further), when the keys go to a window neither the editor's nor theirs, and when the editor's
    /// window closes, hides, moves or zooms. While the pointer is pressed in the editor, its moves and its release go to
    /// the popup under it, which chooses as it will. A window a popup opens beside it with `open_window` is the
    /// editor's, and stays open as the popups close.
    pub fn open_popup(
        &mut self,
        anchor: Rect,
        size: Vec2,
        update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>) + 'static,
    ) {
        self.popup = Some(AskedPopup {
            anchor,
            size,
            update: Box::new(ending_edits(update)),
        });
    }

    /// Closes every popup the editor opened once the frame is drawn, as when an item is chosen.
    pub fn close_popups(&mut self) {
        self.closing_popups(PopupsClosed::All);
    }

    /// Closes this frame's popup, and those under it, once the frame is drawn, as a child popup does on the left arrow
    /// key; from the editor, every popup it opened.
    pub fn close_popup(&mut self) {
        self.closing_popups(PopupsClosed::This);
    }

    /// Closes the popup this frame's window opened, and those under it, once the frame is drawn, as a popup does as the
    /// pointer moves to a row with no child; from the editor, every popup it opened.
    pub fn close_child_popup(&mut self) {
        self.closing_popups(PopupsClosed::Child);
    }

    /// Asks to close `closed`, or more where the frame asked for more.
    fn closing_popups(&mut self, closed: PopupsClosed) {
        self.popups_closed = Some(self.popups_closed.map_or(closed, |asked| asked.max(closed)));
    }

    /// Opens the system's menu of `items` under `anchor`, in points, once the frame is drawn, over the host's windows,
    /// so it is not cut to the editor; once the menu closes, `chosen` gets the item chosen and the editor's state.
    pub fn menu<T: 'static>(
        &mut self,
        anchor: Rect,
        items: Vec<Item<T>>,
        chosen: impl FnOnce(T, &mut S, &EditorContext) + 'static,
    ) {
        let mut choices = Vec::with_capacity(items.len());
        let items = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| match item {
                Item::Choice {
                    label,
                    checked,
                    choice,
                } => {
                    choices.push(Some(choice));
                    Item::Choice {
                        label,
                        checked,
                        choice: index,
                    }
                }
                Item::Note(label) => {
                    choices.push(None);
                    Item::Note(label)
                }
                Item::Separator => {
                    choices.push(None);
                    Item::Separator
                }
            })
            .collect();
        self.after.push(After::Menu(AskedMenu {
            anchor,
            zoom: self.zoom,
            items,
            chosen: Box::new(move |index, state, context| {
                if let Some(Some(choice)) = choices.into_iter().nth(index) {
                    chosen(choice, state, context);
                }
            }),
        }));
    }

    /// Runs `run` once the frame is drawn, for what waits for the user, as a dialog does, then `apply` with what it gave
    /// and the editor's state.
    pub fn after<T: 'static>(
        &mut self,
        run: impl FnOnce(&EditorContext) -> T + 'static,
        apply: impl FnOnce(T, &mut S) + 'static,
    ) {
        self.after.push(After::Run(Box::new(move |context| {
            let done = run(context);
            Box::new(move |state: &mut S| apply(done, state))
        })));
    }

    /// Drags `files` out of the editor once this frame is drawn, for the user to drop where they let the button go: on a
    /// track of the host's, or in a folder. Asked as a drag starts (`Response::drag_started`), while the primary button is
    /// held; without it, or without files, nothing. The last files a frame asks for count.
    ///
    /// The files are to exist by then, by absolute paths; one that does not, or by a relative path, is logged and left
    /// out. They are to stay after the drop, as a host reads them when it will: write them to a folder of the plugin's
    /// own, as `plugframe::support_folder` gives, not to one that is emptied behind the drop. The target copies them.
    ///
    /// egui has the button's release as the drag starts, as the system keeps the rest of it. A window beside the editor
    /// and a popup drag files out as the editor does. Esc ends the drag without a drop on macOS and Windows. On Windows
    /// a finger drags nothing out, and a pen does where Windows makes a mouse's button of it. On Linux no key ends the
    /// drag, which a drop on the editor does, and the files go to the windows of X11, not to a Wayland program's but
    /// where the desktop passes them on.
    pub fn drag_files(&mut self, files: Vec<PathBuf>) {
        self.dragged_files = files;
    }

    /// Tells the host that `response` is the control of the parameter at `index`, an index or a `Param`: for a widget the
    /// editor draws itself, in each frame it draws it. The `widgets` do so on their own.
    ///
    /// A click on it with the secondary button, or a finger held on it on a touchscreen, then opens the host's menu of
    /// the parameter, as for its automation, in the VST3 hosts that have one, unless the click opened a menu or a popup
    /// of the editor's own. Pro Tools takes the clicks on it that are its own before egui sees them, as ⌃⌥⌘-click for
    /// the parameter's automation menu. A VST3 host also learns which parameter is under the pointer, as Cubase does
    /// for its AI Knob, and so do Pro Tools and a CLAP host with the draft extension `param-hovered`, as REAPER has.
    /// Only the controls in the editor's own view in a host count, not those in a popup or a window it opened. The host
    /// is told of no control of a read-only or a hidden parameter, which it does not set.
    pub fn control(&self, response: &Response, index: impl Into<usize>) {
        self.control_of_several(response, &[index.into()]);
    }

    /// As `control`, for one that sets several parameters at once, as an XY pad, given by their indices: Pro Tools
    /// takes its own clicks on it for all of them. A host that asks for one, as for its menu or what is under the
    /// pointer, gets the first. Those the host does not set are left out.
    ///
    /// ```
    /// use plugframe_ui::Frame;
    /// use plugframe_ui::egui::{Sense, Ui, vec2};
    ///
    /// /// The places of the filter's frequency and resonance among the plugin's parameters.
    /// const FREQUENCY: usize = 0;
    /// const RESONANCE: usize = 1;
    ///
    /// fn pad(ui: &mut Ui, frame: &Frame<'_, ()>) {
    ///     let pad = ui.allocate_response(vec2(120.0, 120.0), Sense::drag());
    ///     frame.control_of_several(&pad, &[FREQUENCY, RESONANCE]);
    /// }
    /// ```
    pub fn control_of_several(&self, response: &Response, indices: &[usize]) {
        let context = self.context();
        let mut set = indices.iter().copied().filter(|&index| {
            !context
                .parameter(index)
                .is_some_and(|parameter| parameter.is_read_only() || parameter.is_hidden())
        });
        let Some(first) = set.next() else {
            return;
        };
        self.controls.borrow_mut().push(Control {
            rect: response.interact_rect,
            layer: response.layer_id,
            sets: Sets {
                first,
                others: set.collect(),
            },
        });
    }

    /// Has the editor take every key in a host's view until the next frame, as for a panel it draws over itself that is
    /// typed in. For keys the editor knows, as Esc to close the panel, `take_shortcut` leaves the host the others.
    ///
    /// In a host's view the keys go to the host, so that its shortcuts (the space bar) reach it with the editor open,
    /// except while a widget of the editor has the keyboard focus, or in the frames that call this: then they go to
    /// egui. A field has the focus while it is typed in, a slider while it is dragged, and a widget Tab moved the focus
    /// to until it moves on. An editor asks in each frame it takes the keys in, and only while it must: the host's
    /// shortcuts do not reach the host meanwhile. On Windows and Linux the editor's view takes the keyboard from the
    /// host's window as the editor starts asking, and gives it back as it stops; a click in the host's window takes it
    /// back meanwhile. A window of the editor's own, or beside it, gives egui every key, on macOS those the app's menus
    /// do not take.
    ///
    /// A host may keep a key before the editor's view has it: REAPER on macOS keeps Esc, which closes the plugin's
    /// window, and the space bar from a CLAP or AU editor, unless the user turns on its "Send all keyboard input to
    /// plug-in" for the plugin. It offers a VST3 editor each key first.
    pub fn take_keys(&mut self) {
        self.keys = true;
    }

    /// Whether the frame asked for the keys with `take_keys`.
    pub fn asked_keys(&self) -> bool {
        self.keys
    }

    /// Has the editor take `shortcut`, a key with the modifiers held with it, in a host's view until the next frame, the
    /// other keys going to the host as they do without it: Esc to close a panel, the space bar still playing the host.
    /// An editor asks for each of its keys, in each frame it takes them in; egui then has them, as `take_keys` says of
    /// every key.
    ///
    /// The key is `shortcut`'s if egui's `InputState::consume_shortcut` would have it so: with Shift or Alt held besides,
    /// too. A key a host's menus have with ⌘ is the menus' on macOS. On Windows and Linux the editor's view takes the
    /// keyboard from the host's window, as for `take_keys`, and passes the keys not asked for on to it.
    ///
    /// ```
    /// use plugframe_ui::Frame;
    /// use plugframe_ui::egui::{Key, KeyboardShortcut, Modifiers, Ui};
    ///
    /// const CLOSE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::Escape);
    ///
    /// fn panel(ui: &Ui, open: &mut bool, frame: &mut Frame<'_, bool>) {
    ///     frame.take_shortcut(CLOSE);
    ///     if ui.input_mut(|input| input.consume_shortcut(&CLOSE)) {
    ///         *open = false;
    ///     }
    /// }
    /// ```
    pub fn take_shortcut(&mut self, shortcut: KeyboardShortcut) {
        self.shortcuts.push(shortcut);
    }

    /// The keys the frame asked for with `take_shortcut`, in the order it asked.
    pub fn asked_shortcuts(&self) -> &[KeyboardShortcut] {
        &self.shortcuts
    }

    /// Hides the pointer and holds it where it is while the drag under way goes on, so that a knob turns on past the
    /// edge of the screen: egui tells the movement as `Response::drag_motion`, and the pointer shows again where it was
    /// as the button is released. Asked in each frame of the drag, as `take_keys` is; a frame that does not ask lets
    /// the pointer go. Nothing without a button of a mouse held, the primary, the secondary or the middle one, as for a
    /// finger or a pen, which on Linux X11 gives as a mouse.
    ///
    /// The pointer is let go of too as the window closes or hides, or another app comes to the front; the drag then
    /// goes on by the pointer's own movements until the button is released. `Response::drag_motion` is the movement
    /// either way, where `Response::drag_delta` is none while the pointer is held.
    ///
    /// ```
    /// use plugframe_ui::Frame;
    /// use plugframe_ui::egui::{Sense, Ui, vec2};
    ///
    /// /// Turns `angle` by a degree for each point the pointer moves up.
    /// fn knob(ui: &mut Ui, frame: &Frame<'_, ()>, angle: &mut f32) {
    ///     let knob = ui.allocate_response(vec2(40.0, 40.0), Sense::drag());
    ///     if knob.dragged() {
    ///         frame.lock_pointer();
    ///         *angle -= knob.drag_motion().y;
    ///     }
    /// }
    /// ```
    pub fn lock_pointer(&self) {
        self.pointer_lock.set(true);
    }

    /// Whether the frame asked to hold the pointer with `lock_pointer`.
    pub fn asked_pointer_lock(&self) -> bool {
        self.pointer_lock.get()
    }

    /// The movement of a drag of `response` by the primary button in this frame, in points, a tenth of the pointer's
    /// while Shift is held, or ⌘, on Windows and Linux Ctrl, for a fine drag, as the `widgets` have it; none while it
    /// is not dragged. The pointer is held where it is for it (`lock_pointer`), so that a knob turns on past the edge
    /// of the screen. The frame that releases it has the movement up to the release.
    ///
    /// ```
    /// use plugframe::Param;
    /// use plugframe_ui::Frame;
    /// use plugframe_ui::egui::{PointerButton, Sense, Ui, vec2};
    ///
    /// /// How many points a drag up goes from the least value to the most.
    /// const TRAVEL: f64 = 200.0;
    ///
    /// /// A knob of `param`; `at` is where a drag of it is, from 0 to 1, as the parameter may round its value.
    /// fn knob(ui: &mut Ui, frame: &Frame<'_, f64>, param: Param<f64>, at: &mut f64) {
    ///     let context = frame.context();
    ///     let knob = ui.allocate_response(vec2(40.0, 40.0), Sense::drag());
    ///     if knob.drag_started_by(PointerButton::Primary) {
    ///         *at = context.normalized(param);
    ///         context.begin(param);
    ///     }
    ///     let up = -f64::from(frame.drag(&knob).y);
    ///     if up != 0.0 {
    ///         *at = (*at + up / TRAVEL).clamp(0.0, 1.0);
    ///         context.set_normalized(param, *at);
    ///     }
    ///     if knob.drag_stopped_by(PointerButton::Primary) {
    ///         context.end(param);
    ///     }
    ///     let notches = frame.wheel(ui, &knob);
    ///     if notches != 0.0 {
    ///         context.begin(param);
    ///         context.set_normalized(param, context.normalized(param) + notches / 100.0);
    ///         context.end(param);
    ///     }
    ///     frame.control(&knob, param);
    /// }
    /// ```
    pub fn drag(&self, response: &Response) -> Vec2 {
        if response.dragged_by(PointerButton::Primary) {
            self.lock_pointer();
        } else if !response.drag_stopped_by(PointerButton::Primary) {
            return Vec2::ZERO;
        }
        motion(&response.ctx) * slowed(&response.ctx)
    }

    /// How far the wheel moved over `response`, a widget of `ui`, in this frame, in notches, more above 0: up or to the
    /// right, whichever way the system scrolls, a tenth of it while Shift is held, or ⌘, on Windows and Linux Ctrl, as
    /// for `drag`. A trackpad's fingers or a smooth wheel move by parts of a notch. The movement that goes on after the
    /// fingers left a trackpad on macOS does not count.
    ///
    /// None while a button is held, nor in a `ScrollArea`, whose the wheel is.
    pub fn wheel(&self, ui: &Ui, response: &Response) -> f64 {
        let by = self.notches(ui, response);
        f64::from(by.x + by.y) * f64::from(slowed(ui.ctx()))
    }

    /// The notches `wheel` counts, to the right and up, whatever keys are held.
    pub(crate) fn notches(&self, ui: &Ui, response: &Response) -> Vec2 {
        let taken = self.wheel == Vec2::ZERO
            || !response.hovered()
            || ui.input(|input| input.pointer.any_down())
            || ui.stack().contained_in(UiKind::ScrollArea);
        if taken { Vec2::ZERO } else { self.wheel }
    }

    /// Tells the window of a parameter's widget drawn while the user drags it, or as the drag ended.
    pub(crate) fn drew_edit(&self, edit: DrawnEdit) {
        self.drawn_edits.borrow_mut().push(edit);
    }

    /// What the frame's widgets told with `drew_edit`, taken from it.
    pub(crate) fn take_drawn_edits(&self) -> Vec<DrawnEdit> {
        self.drawn_edits.take()
    }

    /// The zoom the frame asked for with `set_zoom`, the last if it asked more than once.
    pub fn asked_zoom(&self) -> Option<f32> {
        self.zoom_to
    }

    /// The size the frame asks the host for: the one it asked for with `resize`, the last if it asked more than once,
    /// or else, in a scaling editor, the one `scale_to` or `set_base_size` makes, or else the one `set_zoom` makes.
    pub fn asked_resize(&self) -> Option<Vec2> {
        self.zoomed().0
    }

    /// The resize limits the frame sets: the ones it set with `set_resize_limits`, the last if it set them more than
    /// once, or else, in a scaling editor, the ones `set_base_size` makes; or else, where the frame asked for neither a
    /// scale nor a base size, the ones `set_zoom` makes.
    pub fn asked_limits(&self) -> Option<ResizeLimits> {
        self.zoomed().1
    }

    /// The size and the limits the frame asks for, with the ones a zoom, a scale or a base size makes where the frame
    /// asked for none.
    fn zoomed(&self) -> (Option<Vec2>, Option<ResizeLimits>) {
        if let Some(scaling) = self.scaling
            && (self.scale_to.is_some() || self.base_to.is_some())
        {
            let scaling = Scaling {
                base: self.base_to.unwrap_or(scaling.base),
                ..scaling
            };
            let limits = self
                .resize_limits
                .or_else(|| self.base_to.and_then(|_| scaling.limits()));
            let zoom = self.scale_to.unwrap_or(self.zoom);
            let resize = self.resize.or_else(|| {
                Some(scaling::fitted(
                    scaling.base * zoom,
                    limits.or(self.limits),
                    self.fit,
                ))
            });
            return (resize, limits);
        }
        let Some(zoom) = self.zoom_to else {
            return (self.resize, self.resize_limits);
        };
        let change = f64::from(zoom / self.zoom);
        let fit = self.fit.map(|fit| (f64::from(fit.x), f64::from(fit.y)));
        // A size of an aspect ratio of its own fits by one factor across, keeping it.
        let within = |(width, height): (f64, f64), keeps_ratio: bool| match fit {
            None => (width, height),
            Some(fit) if keeps_ratio => {
                let factor = (fit.0 / width).min(fit.1 / height).min(1.0);
                (width * factor, height * factor)
            }
            Some(fit) => (width.min(fit.0), height.min(fit.1)),
        };
        let limits = self.resize_limits.or_else(|| {
            self.limits.and_then(|limits| {
                let (min, max) = (limits.min(), limits.max());
                let zoomed = ResizeLimits::new(
                    within(
                        (min.0 * change, min.1 * change),
                        limits.aspect_ratio().is_some(),
                    ),
                    (max.0 * change, max.1 * change),
                )?;
                match limits.aspect_ratio() {
                    Some((across, down)) => zoomed.with_aspect_ratio(across, down),
                    None => Some(zoomed),
                }
            })
        });
        let resize = self.resize.or_else(|| {
            let size = self.size * zoom / self.zoom;
            let (width, height) = (f64::from(size.x), f64::from(size.y));
            let (width, height) = within(
                limits.map_or((width, height), |limits| limits.constrain(width, height)),
                limits.is_some_and(|limits| limits.aspect_ratio().is_some()),
            );
            Some(vec2(width as f32, height as f32))
        });
        (resize, limits)
    }

    /// The menus the frame asked for with `menu`, in the order it asked, taken from it, as a test reads their items and
    /// chooses one.
    pub fn take_menus(&mut self) -> Vec<AskedMenu<S>> {
        let mut menus = Vec::new();
        let mut kept = Vec::new();
        for after in self.after.drain(..) {
            match after {
                After::Menu(menu) => menus.push(menu),
                run @ After::Run(_) => kept.push(run),
            }
        }
        self.after = kept;
        menus
    }

    /// How many runs the frame asked for with `after` and the test has not run with `run_after`, as a test reads that
    /// the update asked for a dialog without showing it.
    pub fn asked_after(&self) -> usize {
        self.after
            .iter()
            .filter(|after| matches!(after, After::Run(_)))
            .count()
    }

    /// Runs what the frame asked to run with `after`, in the order it asked, as the window does once the frame is
    /// drawn, applying what each gave to `state`.
    pub fn run_after(&mut self, state: &mut S) {
        let mut kept = Vec::new();
        for after in self.after.drain(..) {
            match after {
                After::Run(run) => run(self.context)(state),
                menu @ After::Menu(_) => kept.push(menu),
            }
        }
        self.after = kept;
    }

    /// The windows the frame asked `open_window` for, in the order it asked, taken from it, as a test draws them.
    pub fn take_windows(&mut self) -> Vec<AskedWindow<S>> {
        std::mem::take(&mut self.windows)
    }

    /// The popup the frame asked `open_popup` for, the last if it asked more than once, taken from it, as a test draws it.
    pub fn take_popup(&mut self) -> Option<AskedPopup<S>> {
        self.popup.take()
    }

    /// The files the frame asked `drag_files` to drag out, as it gave them, taken from it; empty if it asked for none.
    pub fn take_dragged_files(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.dragged_files)
    }

    /// The popups the frame asked to close, the most if it asked more than once.
    pub fn asked_popups_closed(&self) -> Option<PopupsClosed> {
        self.popups_closed
    }

    /// The titles of the windows the frame asked `open_window` for, in the order it asked.
    pub fn opened_windows(&self) -> impl Iterator<Item = &str> {
        self.windows.iter().map(|window| window.title.as_str())
    }

    /// The titles of the windows the frame asked `close_window` for, in the order it asked.
    pub fn closed_windows(&self) -> impl Iterator<Item = &str> {
        self.closing.iter().map(String::as_str)
    }

    pub(crate) fn finish(self) -> Asked<S> {
        let (resize, resize_limits) = self.zoomed();
        Asked {
            zoom: self.zoom_to,
            base: self.scaling.and(self.base_to),
            resize,
            resize_limits,
            after: self.after,
            windows: self.windows,
            closing: self.closing,
            popup: self.popup,
            popups_closed: self.popups_closed,
            keys: self.keys,
            shortcuts: self.shortcuts,
            controls: self.controls.into_inner(),
            dragged_files: self.dragged_files,
            pointer_lock: self.pointer_lock.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use egui::{Context, RawInput, pos2, vec2};
    use plugframe::{NoHost, Parameters};

    use super::*;

    fn context() -> EditorContext {
        EditorContext::new(Arc::new(Parameters::new(&[])), Rc::new(NoHost))
    }

    /// Runs `update` once with `frame` in an egui context of its own, with `state`.
    fn run<S: 'static>(
        frame: &mut Frame<'_, S>,
        state: &mut S,
        mut update: impl FnMut(&mut Ui, &mut S, &mut Frame<'_, S>),
    ) {
        let mut output =
            Context::default().run_ui(RawInput::default(), |ui| update(ui, state, frame));
        // No renderer takes the font atlas.
        output.textures_delta.clear();
    }

    #[test]
    fn a_detached_frame_reads_back_what_the_update_asked_for() {
        let context = context();
        let mut frame = Frame::detached(&context, vec2(800.0, 600.0))
            .with_zoom(1.5)
            .with_fit_size(vec2(1000.0, 700.0));
        let mut about_open = true;
        run(&mut frame, &mut about_open, |_, about_open, frame| {
            // An update that grows its editor to what fits, closes its About and opens a window of its own.
            let fit = frame.fit_size().unwrap_or(frame.size());
            frame.resize(fit);
            frame.set_resize_limits(LIMITS);
            if *about_open {
                frame.close_window("About");
                *about_open = false;
            }
            frame.open_window("Help", vec2(300.0, 200.0), |_, _, _| {});
        });
        assert_eq!(frame.asked_resize(), Some(vec2(1000.0, 700.0)));
        assert_eq!(frame.asked_limits(), Some(LIMITS));
        assert_eq!(frame.closed_windows().collect::<Vec<_>>(), ["About"]);
        assert_eq!(frame.opened_windows().collect::<Vec<_>>(), ["Help"]);
        assert!(!about_open);
    }

    /// What a test editor's update asked for once it is drawn: a menu's choice, a dialog's result and a window's.
    #[derive(Default)]
    struct Chosen {
        size: Option<&'static str>,
        file: Option<&'static str>,
        drawn: u32,
    }

    #[test]
    fn a_test_chooses_a_menu_item_runs_what_comes_after_and_draws_a_window() {
        let context = context();
        let mut frame = Frame::detached(&context, vec2(400.0, 300.0)).with_zoom(2.0);
        let mut chosen = Chosen::default();
        run(&mut frame, &mut chosen, |_, _, frame| {
            frame.menu(
                Rect::from_min_size(pos2(10.0, 20.0), vec2(80.0, 16.0)),
                vec![
                    Item::Note("Sizes".to_owned()),
                    Item::choice("Small", false, "small"),
                    Item::Separator,
                    Item::choice("Large", true, "large"),
                ],
                |size, chosen: &mut Chosen, _| chosen.size = Some(size),
            );
            frame.after(|_| "song.wav", |file, chosen| chosen.file = Some(file));
            frame.after(|_| (), |(), chosen| chosen.drawn += 10);
            frame.open_window("Help", vec2(300.0, 200.0), |_, chosen, _| chosen.drawn += 1);
        });
        // Nothing is done until the test does it, as the window does once the frame is drawn.
        assert!(chosen.size.is_none() && chosen.file.is_none());
        assert_eq!(frame.asked_after(), 2);
        let mut menus = frame.take_menus();
        assert_eq!(menus.len(), 1);
        let menu = menus.remove(0);
        assert_eq!(menu.anchor().min, pos2(10.0, 20.0));
        let labels: Vec<_> = menu
            .items()
            .iter()
            .map(|item| match item {
                Item::Choice { label, checked, .. } => {
                    format!("{label}{}", if *checked { " *" } else { "" })
                }
                Item::Note(label) => format!("({label})"),
                Item::Separator => "-".to_owned(),
            })
            .collect();
        assert_eq!(labels, ["(Sizes)", "Small", "-", "Large *"]);
        menu.choose(3, &mut chosen, &context);
        assert_eq!(chosen.size, Some("large"));
        // The menu taken, the runs are still asked for.
        assert_eq!(frame.asked_after(), 2);
        frame.run_after(&mut chosen);
        assert_eq!((chosen.file, chosen.drawn), (Some("song.wav"), 10));
        // Taken and run, they are not done again.
        assert!(frame.take_menus().is_empty());
        assert_eq!(frame.asked_after(), 0);
        let mut windows = frame.take_windows();
        assert_eq!(windows.len(), 1);
        assert_eq!(
            (windows[0].title(), windows[0].size()),
            ("Help", vec2(300.0, 200.0))
        );
        let mut window_frame = Frame::detached(&context, windows[0].size());
        run(&mut window_frame, &mut chosen, |ui, chosen, frame| {
            windows[0].update(ui, chosen, frame);
        });
        assert_eq!(chosen.drawn, 11);
    }

    /// A menu drawn in popups, as a test editor's update has it: a button opens it, its row opens a child, and the
    /// child's item chosen closes them all.
    #[derive(Default)]
    struct Menu {
        chosen: Option<&'static str>,
    }

    #[test]
    fn a_test_draws_the_popups_a_frame_opens_and_reads_which_it_closes() {
        let context = context();
        let mut frame = Frame::detached(&context, vec2(400.0, 300.0));
        let mut menu = Menu::default();
        let anchor = Rect::from_min_size(pos2(10.0, 20.0), vec2(80.0, 16.0));
        run(&mut frame, &mut menu, |_, _, frame| {
            frame.open_popup(
                anchor,
                vec2(120.0, 200.0),
                |ui, _, frame: &mut Frame<'_, Menu>| {
                    let row = ui.label("More").rect;
                    frame.open_popup(row, vec2(100.0, 60.0), |_, menu: &mut Menu, frame| {
                        menu.chosen = Some("Large");
                        frame.close_popups();
                    });
                    frame.close_child_popup();
                },
            );
        });
        assert_eq!(frame.asked_popups_closed(), None);
        let mut popup = frame
            .take_popup()
            .expect("the test's frame asked for a popup");
        assert!(frame.take_popup().is_none());
        assert_eq!((popup.anchor(), popup.size()), (anchor, vec2(120.0, 200.0)));
        let mut popup_frame = Frame::detached(&context, popup.size());
        run(&mut popup_frame, &mut menu, |ui, menu, frame| {
            popup.update(ui, menu, frame)
        });
        // A frame that closes its child and opens another reads back both, the window closing first.
        assert_eq!(popup_frame.asked_popups_closed(), Some(PopupsClosed::Child));
        let mut child = popup_frame
            .take_popup()
            .expect("the test's frame asked for a popup");
        assert_eq!(child.size(), vec2(100.0, 60.0));
        let mut child_frame = Frame::detached(&context, child.size());
        run(&mut child_frame, &mut menu, |ui, menu, frame| {
            frame.close_popup();
            child.update(ui, menu, frame);
            frame.close_child_popup();
        });
        // The most it asked to close counts.
        assert_eq!(child_frame.asked_popups_closed(), Some(PopupsClosed::All));
        assert_eq!(menu.chosen, Some("Large"));
    }

    #[test]
    fn a_test_takes_the_files_a_frame_drags_out_which_are_the_last_it_asked_for() {
        let context = context();
        let mut frame = Frame::detached(&context, vec2(400.0, 300.0));
        run(&mut frame, &mut (), |_, (), frame| {
            frame.drag_files(vec!["/a.wav".into()]);
            frame.drag_files(vec!["/b.wav".into(), "/b.mid".into()]);
        });
        let files = ["/b.wav", "/b.mid"].map(PathBuf::from);
        assert_eq!(frame.take_dragged_files(), files);
        assert!(frame.take_dragged_files().is_empty());
    }

    #[test]
    fn choosing_no_choice_chooses_nothing() {
        let context = context();
        let mut frame = Frame::detached(&context, vec2(400.0, 300.0));
        let mut chosen = Chosen::default();
        run(&mut frame, &mut chosen, |_, _, frame| {
            frame.menu(
                Rect::ZERO,
                vec![
                    Item::Note("Nothing".to_owned()),
                    Item::choice("Small", false, "small"),
                ],
                |size, chosen: &mut Chosen, _| chosen.size = Some(size),
            );
        });
        let menu = frame.take_menus().remove(0);
        menu.choose(0, &mut chosen, &context);
        assert!(chosen.size.is_none());
    }

    #[test]
    fn an_editor_takes_the_keys_while_its_panel_is_open() {
        let context = context();
        let update = |_: &mut Ui, open: &mut bool, frame: &mut Frame<'_, bool>| {
            if *open {
                frame.take_keys();
            }
        };
        for open in [true, false] {
            let mut frame = Frame::detached(&context, vec2(800.0, 600.0));
            run(&mut frame, &mut open.clone(), update);
            assert_eq!(frame.asked_keys(), open);
        }
    }

    const LIMITS: ResizeLimits = ResizeLimits::new((600.0, 400.0), (1600.0, 1200.0)).unwrap();

    #[test]
    fn a_zoom_keeps_the_size_and_the_limits_in_points() {
        let context = context();
        let mut frame =
            Frame::<()>::detached(&context, vec2(800.0, 600.0)).with_resize_limits(LIMITS);
        frame.set_zoom(1.5);
        assert_eq!(frame.asked_zoom(), Some(1.5));
        assert_eq!(frame.asked_resize(), Some(vec2(1200.0, 900.0)));
        assert_eq!(
            frame.asked_limits(),
            Some(ResizeLimits::new((900.0, 600.0), (2400.0, 1800.0)).unwrap())
        );
    }

    #[test]
    fn a_zoom_fits_the_size_and_the_least_size_to_the_screen() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(800.0, 600.0))
            .with_resize_limits(LIMITS)
            .with_fit_size(vec2(1400.0, 900.0));
        frame.set_zoom(2.5);
        assert_eq!(frame.asked_resize(), Some(vec2(1400.0, 900.0)));
        let limits = frame.asked_limits().unwrap();
        assert_eq!(limits.min(), (1400.0, 900.0));
        assert_eq!(limits.max(), (4000.0, 3000.0));
    }

    #[test]
    fn a_zoom_grows_a_size_below_the_least_up_to_it() {
        // A window the host left smaller than the least size.
        let context = context();
        let mut frame =
            Frame::<()>::detached(&context, vec2(500.0, 300.0)).with_resize_limits(LIMITS);
        frame.set_zoom(1.25);
        assert_eq!(frame.asked_resize(), Some(vec2(750.0, 500.0)));
    }

    #[test]
    fn a_zoom_from_a_zoomed_editor_changes_it_by_the_ratio() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(1600.0, 1200.0)).with_zoom(2.0);
        frame.set_zoom(1.0);
        assert_eq!(frame.asked_resize(), Some(vec2(800.0, 600.0)));
        // An editor without limits has none to change.
        assert_eq!(frame.asked_limits(), None);
    }

    #[test]
    fn the_limits_and_the_size_the_frame_sets_are_the_zooms() {
        let context = context();
        let own = ResizeLimits::new((1000.0, 700.0), (2000.0, 1400.0)).unwrap();
        let mut frame =
            Frame::<()>::detached(&context, vec2(800.0, 600.0)).with_resize_limits(LIMITS);
        frame.set_zoom(1.5);
        frame.set_resize_limits(own);
        assert_eq!(frame.asked_limits(), Some(own));
        // The size the zoom makes is within the frame's limits.
        assert_eq!(frame.asked_resize(), Some(vec2(1200.0, 900.0)));
        frame.resize(vec2(1100.0, 800.0));
        assert_eq!(frame.asked_resize(), Some(vec2(1100.0, 800.0)));
    }

    #[test]
    fn a_zoom_fits_an_editor_of_an_aspect_ratio_keeping_it() {
        let context = context();
        let limits = LIMITS.with_aspect_ratio(4, 3).unwrap();
        let mut frame = Frame::<()>::detached(&context, vec2(800.0, 600.0))
            .with_resize_limits(
                ResizeLimits::new((600.0, 450.0), limits.max())
                    .and_then(|limits| limits.with_aspect_ratio(4, 3))
                    .unwrap(),
            )
            .with_fit_size(vec2(1440.0, 807.0));
        frame.set_zoom(2.0);
        assert_eq!(frame.asked_resize(), Some(vec2(1076.0, 807.0)));
        assert_eq!(frame.asked_limits().unwrap().min(), (1076.0, 807.0));
    }

    #[test]
    fn a_zoom_no_editor_draws_at_asks_for_nothing() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(400.0, 300.0)).with_scaling(
            vec2(400.0, 300.0),
            0.5,
            3.0,
        );
        for zoom in [0.0, -1.0, 1e-30, 1e30, f32::NAN, f32::INFINITY] {
            frame.set_zoom(zoom);
            frame.scale_to(zoom);
        }
        assert_eq!(frame.asked_zoom(), None);
        assert_eq!(frame.asked_resize(), None);
        assert_eq!(frame.asked_limits(), None);
    }

    #[test]
    #[should_panic]
    fn a_zoom_range_whose_least_is_above_its_most_is_refused() {
        let context = context();
        let _ = Frame::<()>::detached(&context, vec2(400.0, 300.0)).with_scaling(
            vec2(400.0, 300.0),
            2.0,
            1.0,
        );
    }

    #[test]
    fn a_scaling_editor_asks_for_its_base_times_a_zoom_fitted_to_the_screen() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(400.0, 300.0))
            .with_scaling(vec2(400.0, 300.0), 0.5, 3.0)
            .with_fit_size(vec2(1400.0, 900.0));
        assert_eq!(frame.base_size(), Some(vec2(400.0, 300.0)));
        frame.scale_to(2.0);
        assert_eq!(frame.asked_resize(), Some(vec2(800.0, 600.0)));
        // 300% does not fit the screen's height: the size shrinks to it, keeping the proportions.
        frame.scale_to(3.0);
        assert_eq!(frame.asked_resize(), Some(vec2(1200.0, 900.0)));
        let mut frame = Frame::<()>::detached(&context, vec2(400.0, 300.0))
            .with_scaling(vec2(400.0, 300.0), 0.5, 3.0)
            .with_fit_size(vec2(1400.0, 600.0));
        frame.scale_to(3.0);
        assert_eq!(frame.asked_resize(), Some(vec2(800.0, 600.0)));
        assert_eq!(frame.asked_limits(), None, "the limits stay the range's");
    }

    #[test]
    fn a_new_base_keeps_the_zoom_and_sets_the_range_s_limits_around_it() {
        // A meter at 150% that turns from its full view to a compact one.
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(600.0, 450.0))
            .with_zoom(1.5)
            .with_scaling(vec2(400.0, 300.0), 0.5, 2.0);
        frame.set_base_size(vec2(400.0, 120.0));
        assert_eq!(frame.asked_base_size(), Some(vec2(400.0, 120.0)));
        assert_eq!(frame.asked_resize(), Some(vec2(600.0, 180.0)));
        assert_eq!(
            frame.asked_limits(),
            Some(
                ResizeLimits::new((200.0, 60.0), (800.0, 240.0))
                    .unwrap()
                    .with_aspect_ratio(400, 120)
                    .unwrap()
            )
        );
    }

    #[test]
    fn an_editor_that_does_not_scale_asks_for_no_scale() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(400.0, 300.0));
        frame.scale_to(2.0);
        frame.set_base_size(vec2(200.0, 100.0));
        assert_eq!(frame.base_size(), None);
        assert_eq!(frame.asked_base_size(), None);
        assert_eq!(frame.asked_resize(), None);
        assert_eq!(frame.asked_limits(), None);
    }

    #[test]
    fn the_last_zoom_a_frame_asks_for_counts() {
        let context = context();
        let mut frame = Frame::<()>::detached(&context, vec2(800.0, 600.0));
        frame.set_zoom(1.5);
        frame.set_zoom(1.0);
        assert_eq!(frame.asked_zoom(), None);
        assert_eq!(frame.asked_resize(), None);
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(width, height))
    }

    /// `fit_size` for a window `outer` whose content is all of it below a title bar `title` high, and a view `view`
    /// large at `at` within the content.
    fn fit(work: Rect, outer: Rect, title: f32, at: Vec2, view: Vec2) -> Vec2 {
        let content = Rect::from_min_max(outer.min + vec2(0.0, title), outer.max);
        fit_size(
            work,
            outer,
            content,
            Rect::from_min_size(content.min + at, view),
        )
    }

    #[test]
    fn the_fit_is_the_work_area_less_the_window_around_the_view() {
        // A 1440 by 875 work area below a 25-point menu bar, and a window at its top left with a 28-point title bar and
        // a host's 40-point toolbar around the view.
        let work = rect(0.0, 25.0, 1440.0, 875.0);
        assert_eq!(
            fit(
                work,
                rect(0.0, 25.0, 800.0, 668.0),
                28.0,
                vec2(0.0, 40.0),
                vec2(800.0, 600.0)
            ),
            vec2(1440.0, 807.0)
        );
        // A window without a frame around the view fits the work area.
        assert_eq!(
            fit(
                work,
                rect(0.0, 25.0, 400.0, 300.0),
                0.0,
                Vec2::ZERO,
                vec2(400.0, 300.0)
            ),
            vec2(1440.0, 875.0)
        );
        // A window whose frame is larger than the work area still leaves no negative size.
        let view = rect(100.0, 300.0, 100.0, 100.0);
        assert_eq!(
            fit_size(
                rect(0.0, 0.0, 100.0, 100.0),
                rect(0.0, 0.0, 300.0, 400.0),
                view,
                view
            ),
            vec2(0.0, 0.0)
        );
    }

    #[test]
    fn the_room_on_both_sides_of_an_editor_narrower_than_its_window_is_the_editor_s() {
        // A window 893 points wide, at its least width, with a 72-point header, around an editor 800 wide in its middle.
        let work = rect(0.0, 25.0, 1440.0, 875.0);
        assert_eq!(
            fit(
                work,
                rect(100.0, 100.0, 893.0, 700.0),
                28.0,
                vec2(46.5, 72.0),
                vec2(800.0, 600.0)
            ),
            vec2(1340.0, 700.0)
        );
        // A list on one side of the view is the host's: the window keeps it as the editor grows.
        assert_eq!(
            fit(
                work,
                rect(100.0, 100.0, 1000.0, 628.0),
                28.0,
                vec2(200.0, 0.0),
                vec2(800.0, 600.0)
            ),
            vec2(1140.0, 772.0)
        );
    }

    #[test]
    fn an_editor_a_point_off_its_window_s_middle_leaves_the_host_its_header() {
        // Pro Tools' window on Windows at 200%, 469 points wide around an editor of 360 with 46 points on its left and
        // 47 on its right, 115 points from the window's top with the header above it.
        assert_eq!(
            fit_size(
                rect(0.0, 0.0, 1440.0, 852.0),
                rect(644.0, 129.0, 469.0, 643.0),
                rect(652.0, 160.0, 453.0, 604.0),
                rect(698.0, 244.0, 360.0, 520.0)
            ),
            vec2(779.0, 600.0)
        );
    }

    #[test]
    fn a_window_its_host_leaves_below_the_work_area_has_the_room_under_its_top() {
        // Pro Tools' window on Windows at 200%, opened around an editor of 1000 by 720 points with its bottom 120 points
        // below the work area.
        let work = rect(0.0, 0.0, 1440.0, 852.0);
        let outer = rect(200.0, 129.0, 1016.0, 843.0);
        let content = rect(208.0, 160.0, 1000.0, 804.0);
        let view = rect(208.0, 244.0, 1000.0, 720.0);
        assert_eq!(
            placed_fit_size(work, outer, content, view),
            vec2(1224.0, 600.0)
        );
        // Fitted to it, the window is on the work area, and the fit stays.
        let fitted = |rect: Rect| Rect::from_min_max(rect.min, rect.max - vec2(0.0, 120.0));
        assert_eq!(
            placed_fit_size(work, fitted(outer), fitted(content), fitted(view)),
            vec2(1224.0, 600.0)
        );
        // Dragged down by the user until little of the editor shows, or off the right edge, it counts as moved back.
        for by in [vec2(0.0, 300.0), vec2(700.0, -120.0)] {
            let [outer, content, view] = [outer, content, view].map(|rect| rect.translate(by));
            assert_eq!(
                placed_fit_size(work, outer, content, view),
                fit_size(work, outer, content, view)
            );
        }
    }

    #[test]
    fn a_window_left_larger_than_its_view_gives_the_editor_all_of_its_content() {
        // An AU host's window opened at the editor's 1280 by 800 points, its view shrunk to 480 by 300 and left in the
        // content's bottom left corner, where AppKit keeps it, on a 1920 by 1080 screen below a 25-point menu bar.
        let work = rect(0.0, 25.0, 1920.0, 1055.0);
        let outer = rect(320.0, 125.0, 1280.0, 828.0);
        assert_eq!(
            fit(work, outer, 28.0, vec2(0.0, 500.0), vec2(480.0, 300.0)),
            vec2(1600.0, 927.0)
        );
        // On Windows, where it is kept in the top left corner.
        assert_eq!(
            fit(work, outer, 28.0, Vec2::ZERO, vec2(480.0, 300.0)),
            vec2(1600.0, 927.0)
        );
    }

    #[test]
    fn a_window_yet_to_be_placed_has_the_room_of_the_work_area_s_top_left_corner() {
        // An AU host's window before it shows, 400 by 332 points at the bottom of a 1512 by 949 work area, with the
        // editor's view of 1280 by 800 points reaching past it.
        let work = rect(0.0, -949.0, 1512.0, 949.0);
        let outer = rect(0.0, -332.0, 400.0, 332.0);
        let content = rect(0.0, -300.0, 400.0, 300.0);
        let view = rect(0.0, -800.0, 1280.0, 800.0);
        assert_eq!(fit_size(work, outer, content, view), vec2(1512.0, 300.0));
        assert_eq!(
            unplaced_fit_size(work, outer, content, view),
            vec2(1512.0, 917.0)
        );
        // A VST3 or CLAP host's window, the editor's size before it shows, still fits a larger editor to the screen.
        let outer = rect(0.0, -332.0, 2000.0, 1232.0);
        let content = rect(0.0, -300.0, 2000.0, 1200.0);
        assert_eq!(
            unplaced_fit_size(work, outer, content, content),
            vec2(1512.0, 917.0)
        );
    }

    #[test]
    fn a_view_past_its_window_has_the_window_s_frame_and_the_host_s_bars_around_it() {
        // A host window with a list left of the view and its title bar and toolbar above it, grown around the view,
        // leaving a point on its right and below.
        let work = rect(0.0, 25.0, 1920.0, 1055.0);
        let view = rect(350.0, 344.0, 360.0, 440.0);
        assert_eq!(
            fit_size(
                work,
                rect(112.0, 264.0, 599.0, 521.0),
                rect(112.0, 292.0, 599.0, 493.0),
                view
            ),
            vec2(1571.0, 735.0)
        );
        // As its first frame finds it, at a size of its own, the view hanging below it.
        assert_eq!(
            fit_size(
                work,
                rect(112.0, 264.0, 724.0, 393.0),
                rect(112.0, 292.0, 724.0, 365.0),
                view
            ),
            vec2(1570.0, 736.0)
        );
        // Made narrower than the editor by the user, cutting the view on its right.
        assert_eq!(
            fit_size(
                work,
                rect(112.0, 264.0, 500.0, 521.0),
                rect(112.0, 292.0, 500.0, 493.0),
                view
            ),
            vec2(1570.0, 736.0)
        );
    }

    #[test]
    fn the_fit_runs_from_the_window_to_the_work_areas_edges() {
        let work = rect(0.0, 25.0, 1440.0, 875.0);
        // A window 600 points in and 100 down has 840 by 775 points to the edges, less its title bar and toolbar.
        assert_eq!(
            fit(
                work,
                rect(600.0, 125.0, 800.0, 668.0),
                28.0,
                vec2(0.0, 40.0),
                vec2(800.0, 600.0)
            ),
            vec2(840.0, 707.0)
        );
        // On a second screen to the right, the work area's own left edge counts.
        assert_eq!(
            fit(
                rect(1440.0, 0.0, 1920.0, 1080.0),
                rect(2400.0, 0.0, 400.0, 300.0),
                0.0,
                Vec2::ZERO,
                vec2(400.0, 300.0)
            ),
            vec2(960.0, 1080.0)
        );
        // A window partly off the work area's left or top edge has no more than the work area.
        assert_eq!(
            fit(
                work,
                rect(-200.0, 0.0, 400.0, 300.0),
                0.0,
                Vec2::ZERO,
                vec2(400.0, 300.0)
            ),
            vec2(1440.0, 875.0)
        );
        // A window hanging off the right or bottom edge has room as if moved onto the work area: at least its size.
        assert_eq!(
            fit(
                work,
                rect(1300.0, 800.0, 400.0, 300.0),
                0.0,
                Vec2::ZERO,
                vec2(400.0, 300.0)
            ),
            vec2(400.0, 300.0)
        );
        // A window larger than the work area has the work area less what it takes around the view.
        assert_eq!(
            fit(
                work,
                rect(100.0, 100.0, 1600.0, 1000.0),
                40.0,
                Vec2::ZERO,
                vec2(1600.0, 960.0)
            ),
            vec2(1440.0, 835.0)
        );
    }
}
