//! The editor's macOS side: AppKit for its view, menus, panels and pasteboard, and Metal to draw with.

pub(crate) mod accessibility;
mod accesskit;
pub(crate) mod clipboard;
pub(crate) mod dialogs;
pub(crate) mod drag_out;
mod errors;
pub(crate) mod menu;
pub(crate) mod renderer;
pub(crate) mod typing;
pub(crate) mod view;
