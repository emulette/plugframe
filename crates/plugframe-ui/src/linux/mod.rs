//! The editor's Linux side, which opens no window: it has nothing to draw with, so a window fails as it opens, and the
//! system's dialogs, menus and clipboard do nothing.

pub(crate) mod accessibility {
    //! The editor's accessibility, which no window of the editor's reaches on Linux.

    use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
    use raw_window_handle::HasWindowHandle;

    /// Never made.
    pub(crate) enum Adapter {}

    impl Adapter {
        pub(crate) fn new(
            _window: &impl HasWindowHandle,
            _activation: impl 'static + ActivationHandler,
            _actions: impl 'static + ActionHandler + Send,
        ) -> Option<Self> {
            None
        }

        pub(crate) fn update(&mut self, _update: TreeUpdate) {
            match *self {}
        }

        pub(crate) fn focus(&mut self, _focused: bool) {
            match *self {}
        }
    }
}

pub(crate) mod clipboard {
    //! The system's clipboard, which has nothing in it for the editor.

    pub(crate) fn text() -> Option<String> {
        None
    }

    pub(crate) fn set_text(_text: &str) {}
}

pub(crate) mod dialogs {
    //! The system's dialogs, which show nothing: they return as if the user cancelled them.

    use std::path::{Path, PathBuf};

    /// Returns no path: no dialog opens.
    pub fn save_path(
        _folder: Option<&Path>,
        _suggested: &str,
        _extension: &str,
        _message: &str,
        _prompt: &str,
    ) -> Option<PathBuf> {
        None
    }

    /// Returns no path: no dialog opens.
    pub fn open_path(_folder: Option<&Path>, _message: &str, _prompt: &str) -> Option<PathBuf> {
        None
    }

    /// Returns no paths: no dialog opens.
    pub fn open_paths(
        _folder: Option<&Path>,
        _message: &str,
        _prompt: &str,
        _folders: bool,
    ) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Moves nothing.
    ///
    /// # Errors
    ///
    /// Always: Linux moves nothing to a trash for the editor.
    pub fn trash(_path: &Path) -> Result<(), String> {
        Err("the editor moves nothing to the trash on Linux".to_owned())
    }

    /// Shows nothing.
    pub fn show_folder(_folder: &Path) {}

    /// Shows nothing.
    pub fn reveal(_path: &Path) {}

    /// Tells the user nothing: no message box opens. The log takes the message.
    pub fn alert(message: &str, _detail: &str) {
        log::warn!("{message}");
    }
}

mod errors {
    //! The Linux editor's errors.

    use std::fmt;

    /// The editor has nothing to draw with.
    #[derive(Debug)]
    pub(crate) struct NoRenderer;

    impl fmt::Display for NoRenderer {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("the editor has nothing to draw with on Linux")
        }
    }

    impl std::error::Error for NoRenderer {}
}

pub(crate) mod menu {
    //! The editor's pop-up menus, which show nothing.

    use baseview::WindowContext;
    use egui::Pos2;

    use crate::menu::Item;

    pub(crate) fn pop_up<T>(_window: &WindowContext, _at: Pos2, _items: Vec<Item<T>>) -> Option<T> {
        None
    }
}

pub(crate) mod renderer {
    //! What the editor draws with, of which Linux has none: a window fails as it opens.

    use baseview::{HandlerError, WindowContext, WindowSize};
    use egui::{Context, FullOutput};

    use super::errors::NoRenderer;

    /// Never made.
    pub(crate) enum Renderer {}

    impl Renderer {
        pub(crate) fn new(_window: &WindowContext) -> Result<Self, HandlerError> {
            Err(HandlerError::from_boxed(Box::new(NoRenderer)))
        }

        pub(crate) fn max_texture_side(&self) -> usize {
            match *self {}
        }

        pub(crate) fn render(
            &mut self,
            _size: WindowSize,
            _egui: &Context,
            _output: FullOutput,
            _shown_with_host: bool,
        ) -> Result<(), HandlerError> {
            match *self {}
        }
    }
}

pub(crate) mod typing {
    //! The input method, which the editor's window has none of.

    use std::cell::RefCell;
    use std::rc::Rc;

    use egui::RawInput;
    use egui::output::IMEOutput;
    use raw_window_handle::HasWindowHandle;

    pub(crate) fn take_text_input(
        _window: &impl HasWindowHandle,
        _input: Rc<RefCell<RawInput>>,
    ) -> Option<Rc<Composer>> {
        None
    }

    /// Never made.
    pub(crate) enum Composer {}

    impl Composer {
        pub(crate) fn follow(&self, _ime: Option<&IMEOutput>, _pixels_per_point: f32) {
            match *self {}
        }
    }
}

pub(crate) mod view {
    //! The editor's window among the system's, which it never opens.

    use std::ffi::{c_ulong, c_void};
    use std::ptr::NonNull;

    use baseview::WindowContext;
    use egui::{Pos2, Rect, Vec2};
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, WindowHandle, XlibWindowHandle,
    };

    /// The host's X11 window, its ID given as a pointer, as the window library takes a parent.
    pub(crate) struct ParentView(pub(crate) NonNull<c_void>);

    impl HasWindowHandle for ParentView {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let window =
                c_ulong::try_from(self.0.as_ptr().addr()).map_err(|_| HandleError::Unavailable)?;
            let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(window));
            // SAFETY: whoever gives the window keeps it alive while the editor's is attached to it.
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }

    pub(crate) fn window_shows(_window: &impl HasWindowHandle) -> bool {
        false
    }

    pub(crate) fn set_typing(_window: &impl HasWindowHandle, _typing: bool) {}

    pub(crate) fn fit_size(_window: &WindowContext) -> Option<Vec2> {
        None
    }

    pub(crate) fn pointer_on_screen(_window: &WindowContext) -> Option<Pos2> {
        None
    }

    pub(crate) fn resize_own_window(
        _window: &WindowContext,
        _size: Vec2,
    ) -> Result<(), baseview::Error> {
        Ok(())
    }

    pub(crate) fn to_front(_window: &impl HasWindowHandle) {}

    pub(crate) fn give_keys_back(_window: &impl HasWindowHandle, _over: &impl HasWindowHandle) {}

    pub(crate) fn float_over(_window: &impl HasWindowHandle, _over: &impl HasWindowHandle) -> bool {
        false
    }

    pub(crate) fn place_beside(_window: &impl HasWindowHandle, _over: &impl HasWindowHandle) {}

    pub(crate) fn place_popup(
        _window: &impl HasWindowHandle,
        _opener: &impl HasWindowHandle,
        _opener_scale: f64,
        _own_scale: f64,
        _anchor: Rect,
        _size: Vec2,
        _under_popup: bool,
    ) -> bool {
        false
    }

    pub(crate) fn origin_on_screen(_window: &impl HasWindowHandle) -> Option<Pos2> {
        None
    }

    pub(crate) fn keys_within(_windows: &[impl HasWindowHandle]) -> bool {
        false
    }

    pub(crate) fn mouse_pressed() -> bool {
        false
    }

    pub(crate) fn pointer_over(_windows: &[impl HasWindowHandle]) -> bool {
        false
    }

    pub(crate) fn pointer_in_view(_window: &WindowContext) -> Option<Pos2> {
        None
    }
}
