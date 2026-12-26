//! The editor's Windows side: Win32 for its window, menus, dialogs and clipboard, and Direct3D 11 to draw with.

pub(crate) mod accessibility;
pub(crate) mod clipboard;
pub(crate) mod dialogs;
pub(crate) mod drag_out;
mod errors;
pub(crate) mod menu;
pub(crate) mod renderer;
pub(crate) mod subclass;
mod touch;
pub(crate) mod typing;
pub(crate) mod view;
