//! An instance's editor between the windows a host opens it in.

use std::cell::{Cell, RefCell};

use crate::editor::{Editor, EditorContext, ParentWindow, ResizeLimits};
use crate::open_editors::OpenedEditor;
use crate::plugin::PluginError;

/// The editor an instance keeps while it lives, which each window the host gives opens as the last was left. On the
/// host's main thread alone.
pub struct KeptEditor {
    editor: RefCell<Box<dyn Editor>>,
    /// The editor's limits as it began to open, which the host is given while the editor is borrowed to open.
    opening: Cell<Option<ResizeLimits>>,
}

impl KeptEditor {
    pub fn new(editor: Box<dyn Editor>) -> Self {
        Self {
            editor: RefCell::new(editor),
            opening: Cell::new(None),
        }
    }

    /// The size it opens at, in logical pixels (`Editor::size`).
    ///
    /// # Panics
    ///
    /// While it opens.
    pub fn size(&self) -> (f64, f64) {
        self.editor.borrow().size()
    }

    /// Its limits for the host's resizing (`Editor::resize_limits`); while it opens, those it had as it began to.
    pub fn resize_limits(&self) -> Option<ResizeLimits> {
        match self.editor.try_borrow() {
            Ok(editor) => editor.resize_limits(),
            // The editor is borrowed only as it opens, where a host may ask about resizing within a resize the editor
            // requests, as Bitwig does as the view first takes the screen's scale.
            Err(_) => self.opening.get(),
        }
    }

    /// Opens it in `parent` at `scale` (`Editor::open`).
    ///
    /// # Errors
    ///
    /// The editor's, where it does not open.
    ///
    /// # Panics
    ///
    /// While it opens.
    pub fn open(
        &self,
        parent: ParentWindow,
        scale: Option<f64>,
        context: EditorContext,
    ) -> Result<OpenedEditor, PluginError> {
        let mut editor = self.editor.borrow_mut();
        self.opening.set(editor.resize_limits());
        OpenedEditor::open(&mut **editor, parent, scale, context)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::rc::Rc;
    use std::sync::Arc;

    use super::*;
    use crate::editor::{HostEdits, OpenEditor};
    use crate::parameters::Parameters;

    const LIMITS: ResizeLimits = ResizeLimits::new((300.0, 200.0), (1200.0, 800.0)).unwrap();

    /// An editor with limits that draws nothing and asks the host for its size as it opens, as a view on macOS does as
    /// it takes the screen's scale.
    struct Asking;

    impl Editor for Asking {
        fn size(&self) -> (f64, f64) {
            (300.0, 200.0)
        }

        fn resize_limits(&self) -> Option<ResizeLimits> {
            Some(LIMITS)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            let (width, height) = self.size();
            context.request_resize(width, height);
            Err("the test's editor opens no window".into())
        }
    }

    /// A host that asks whether it may resize the editor within each resize request, keeping the answer.
    struct AskingHost {
        editor: Rc<KeptEditor>,
        answer: Cell<Option<ResizeLimits>>,
    }

    impl HostEdits for AskingHost {
        fn begin(&self, _index: usize) {}

        fn perform(&self, _index: usize, _normalized: f64) {}

        fn end(&self, _index: usize) {}

        fn resize(&self, _width: f64, _height: f64) -> bool {
            self.answer.set(self.editor.resize_limits());
            true
        }
    }

    #[test]
    fn a_host_asking_about_resizing_as_the_editor_opens_is_given_its_limits() {
        let editor = Rc::new(KeptEditor::new(Box::new(Asking)));
        let host = Rc::new(AskingHost {
            editor: Rc::clone(&editor),
            answer: Cell::new(None),
        });
        let context = EditorContext::new(
            Arc::new(Parameters::new(&[])),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        // SAFETY: the test's editor does not use its parent.
        let parent = unsafe { ParentWindow::new(NonNull::<c_void>::dangling()) };
        assert!(editor.open(parent, None, context).is_err());
        assert_eq!(host.answer.get(), Some(LIMITS));
    }
}
