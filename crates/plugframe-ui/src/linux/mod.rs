//! The editor's Linux side: X11 windows, which a Wayland desktop shows through XWayland, drawn with OpenGL, and the
//! desktop's services over D-Bus.

pub(crate) mod accessibility;
pub(crate) mod clipboard;
pub(crate) mod dialogs;
pub(crate) mod drag_out;
mod errors;
mod keys;
pub(crate) mod menu;
mod message;
mod painter;
pub(crate) mod renderer;
pub(crate) mod typing;
pub(crate) mod view;
pub(crate) mod window;
mod x11;
