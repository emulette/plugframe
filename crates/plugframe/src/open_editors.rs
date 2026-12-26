//! How many editors of an instance are open, which its processor learns as a yes or no (`Block::editor_open`): an AU's
//! hosts open several views at once.

use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::editor::{Editor, EditorContext, OpenEditor, ParentWindow};
use crate::plugin::PluginError;

/// The count of an instance's open editors, which the instance, its editors' contexts and its processors share.
#[derive(Debug, Clone, Default)]
pub struct OpenEditors(Arc<AtomicU32>);

impl OpenEditors {
    /// Whether one is open. On the audio thread, which orders nothing else by it.
    pub(crate) fn any(&self) -> bool {
        self.0.load(Ordering::Relaxed) > 0
    }

    /// Counts one more, until what this returns is dropped.
    pub(crate) fn count(&self) -> CountedEditor {
        self.0.fetch_add(1, Ordering::Relaxed);
        CountedEditor(self.clone())
    }
}

/// An editor among those its instance counts as open.
pub(crate) struct CountedEditor(OpenEditors);

impl Drop for CountedEditor {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// An editor open in the host's view, which its instance counts as open from before it opened until it has closed. It
/// closes as this is dropped.
pub struct OpenedEditor {
    // Dropped before the count, in the order of the fields.
    open: Box<dyn OpenEditor>,
    _counted: CountedEditor,
}

impl OpenedEditor {
    /// Opens `editor` in `parent` at `scale` (`Editor::open`), counted for the instance `context` is of.
    ///
    /// # Errors
    ///
    /// The editor's, where it does not open.
    pub fn open(
        editor: &mut dyn Editor,
        parent: ParentWindow,
        scale: Option<f64>,
        context: EditorContext,
    ) -> Result<Self, PluginError> {
        let counted = context.count_open();
        Ok(Self {
            open: editor.open(parent, scale, context)?,
            _counted: counted,
        })
    }
}

impl Deref for OpenedEditor {
    type Target = dyn OpenEditor;

    fn deref(&self) -> &Self::Target {
        &*self.open
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::rc::Rc;

    use super::*;
    use crate::editor::NoHost;
    use crate::parameters::Parameters;

    /// Notes whether an editor counted as open, as it opens and as it closes; it opens unless `refuses`.
    struct Noting {
        editors: OpenEditors,
        noted: Rc<RefCell<Vec<(&'static str, bool)>>>,
        refuses: bool,
    }

    struct Shown {
        editors: OpenEditors,
        noted: Rc<RefCell<Vec<(&'static str, bool)>>>,
    }

    impl Editor for Noting {
        fn size(&self) -> (f64, f64) {
            (100.0, 100.0)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            _context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            self.noted.borrow_mut().push(("opens", self.editors.any()));
            if self.refuses {
                return Err("the test's editor opens no window".into());
            }
            Ok(Box::new(Shown {
                editors: self.editors.clone(),
                noted: Rc::clone(&self.noted),
            }))
        }
    }

    impl OpenEditor for Shown {
        fn set_size(&self, _width: f64, _height: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn set_scale(&self, _scale: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn show(&self) -> Result<(), PluginError> {
            Ok(())
        }

        fn hide(&self) -> Result<(), PluginError> {
            Ok(())
        }
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            self.noted.borrow_mut().push(("closes", self.editors.any()));
        }
    }

    #[test]
    fn an_editor_counts_from_before_it_opens_until_it_closed_and_not_where_it_did_not_open() {
        let editors = OpenEditors::default();
        let noted = Rc::default();
        let open = |refuses| {
            let mut editor = Noting {
                editors: editors.clone(),
                noted: Rc::clone(&noted),
                refuses,
            };
            let context = EditorContext::new(Arc::new(Parameters::new(&[])), Rc::new(NoHost))
                .with_open_editors(editors.clone());
            // SAFETY: the test's editor does not use its parent.
            let parent = unsafe { ParentWindow::new(NonNull::<c_void>::dangling()) };
            OpenedEditor::open(&mut editor, parent, None, context)
        };
        assert!(open(true).is_err());
        assert!(!editors.any());
        // Two at once, as an AU's hosts open.
        let first = open(false).expect("the test's editor opens");
        let second = open(false).expect("the test's editor opens");
        drop(first);
        assert!(editors.any(), "the second is open");
        drop(second);
        assert!(!editors.any());
        assert_eq!(
            *noted.borrow(),
            [
                ("opens", true),
                ("opens", true),
                ("opens", true),
                ("closes", true),
                ("closes", true)
            ]
        );
    }
}
