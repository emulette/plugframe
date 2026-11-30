//! The editor in a window of its own rather than a host's view: an app's window that shows the same screen as the
//! plugin's editor, with the same renderer and window code, and runs until the user closes it. The app itself (its
//! files, menu bar and bundle) is the app's; plugframe-ui opens the window and runs it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use baseview::WindowSettings;
use baseview::host::Host;
use egui::Vec2;
use plugframe::{EditorContext, HostEdits, Parameters, PluginError, ResetRequest};

use crate::window::{self, Besides, Content, Kind};

/// How the editor's window of its own opens: its title, the least size it takes, whether the user may resize it, and
/// the parameters its editor reads and changes.
pub struct Standalone {
    title: String,
    min_size: Option<Vec2>,
    resizable: bool,
    parameters: Option<Arc<Parameters>>,
}

impl Standalone {
    /// A window titled `title`, resizable to any size, whose editor has no parameters to read or change.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            min_size: None,
            resizable: true,
            parameters: None,
        }
    }

    /// Keeps the window at least `min_size` logical pixels.
    pub fn with_min_size(mut self, min_size: Vec2) -> Self {
        self.min_size = Some(min_size);
        self
    }

    /// Whether the user may resize the window by its edges; `Frame::resize` resizes it either way.
    pub fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Has the editor read and change `parameters`, as an instance's (`Instance::parameters`): its widgets bound to a
    /// parameter then work as in a host, their edits setting the parameters alone.
    pub fn with_parameters(mut self, parameters: Arc<Parameters>) -> Self {
        self.parameters = Some(parameters);
        self
    }
}

/// No host: an edit sets the parameter alone, and a resize is the window's own.
struct NoHost;

impl HostEdits for NoHost {
    fn begin(&self, _index: usize) {}

    fn perform(&self, _index: usize, _normalized: f64) {}

    fn end(&self, _index: usize) {}

    /// The window resizes as `Frame::resize` asks; there is no host to ask.
    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
}

/// Opens the editor of `content` in a window of its own as `standalone` says, and runs it until it closes.
pub(crate) fn run<S: 'static>(
    content: Rc<RefCell<Content<S>>>,
    standalone: Standalone,
) -> Result<(), PluginError> {
    let size = content.borrow().size;
    let mut settings = WindowSettings::new()
        .with_title(standalone.title)
        .with_size(window::logical(size))
        .with_resizable(standalone.resizable);
    if let Some(min_size) = standalone.min_size {
        settings = settings.with_min_size(window::logical(min_size));
    }
    let parameters = standalone
        .parameters
        .unwrap_or_else(|| Arc::new(Parameters::new(&[])));
    let context = EditorContext::new(parameters, Rc::new(NoHost), ResetRequest::default());
    let opened = window::create(
        settings,
        Host::default(),
        content,
        context,
        Kind::Standalone,
        Besides::default(),
    )?;
    opened.run_until_closed().map_err(window::failed)
}
