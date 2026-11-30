//! A plugin's editor drawn with egui: egui lays it out, the system's renderer draws it (Metal on macOS, Direct3D 11 on
//! Windows), and baseview gives it a view in the host's window and its input. The system's menus open over the host's
//! windows, and its dialogs ask for files.
//!
//! A plugin returns `plugframe_ui::editor(size, state, update)` from `Plugin::editor`. egui is not wrapped:
//! `plugframe_ui::egui` is the egui the editor runs, and a new egui release that breaks its API is a new minor version of
//! plugframe-ui.

mod editor;
mod errors;
mod frame;
mod menu;
#[cfg(target_os = "macos")]
#[path = "macos/mod.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows/mod.rs"]
mod platform;
pub mod widgets;
mod window;

pub use editor::{EguiEditor, editor};
pub use egui;
pub use frame::Frame;
pub use menu::Item;
/// The system's dialogs: to ask where to save or which files to open, to tell the user something failed, and to show
/// a file or folder. Each waits for the user: open them from `Frame::after`.
pub mod dialogs {
    pub use crate::platform::dialogs::{
        alert, open_path, open_paths, reveal, save_path, show_folder, trash,
    };
}
