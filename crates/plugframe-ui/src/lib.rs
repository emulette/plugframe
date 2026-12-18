//! A plugin's editor drawn with egui: egui lays it out, the system's renderer draws it (Metal on macOS, Direct3D 11 on
//! Windows), and baseview gives it a view in the host's window, or a window of its own, and its input. The editor can
//! open windows beside it, and popups outside it that it draws with egui, as its own menus; the system's menus open
//! over the host's windows, and its dialogs ask for files. Screen readers see the editor's widgets as egui describes
//! them, and work them, once one asks for them (VoiceOver on macOS, Narrator on Windows).
//!
//! A plugin returns `plugframe_ui::editor(size, state, update)` from `Plugin::editor`; an app opens the same editor in a
//! window of its own with `EguiEditor::run`. egui is not wrapped:
//! `plugframe_ui::egui` is the egui the editor runs, and a new egui release that breaks its API is a new minor version of
//! plugframe-ui.

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

mod accessibility;
mod controls;
mod drawing;
mod edges;
mod editor;
mod errors;
mod frame;
mod hot_reload;
mod input;
mod menu;
#[cfg(not(target_os = "linux"))]
mod meshes;
#[cfg(not(target_os = "linux"))]
mod placing;
#[cfg(target_os = "macos")]
#[path = "macos/mod.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows/mod.rs"]
mod platform;
#[cfg(target_os = "linux")]
#[path = "linux/mod.rs"]
mod platform;
mod popups;
mod resizing;
mod scaling;
mod standalone;
#[cfg(not(target_os = "linux"))]
mod textures;
mod waker;
pub mod widgets;
mod window;

pub use editor::{EguiEditor, editor};
pub use egui;
pub use frame::{AskedMenu, AskedPopup, AskedWindow, Frame, PopupsClosed};
pub use input::RawKey;
pub use menu::Item;
pub use standalone::Standalone;
pub use waker::Waker;
/// The system's dialogs: to ask where to save or which files to open, to tell the user something failed, to show a
/// file or folder, and to move a file to the Trash or the Recycle Bin. `save_path`, `open_path`, `open_paths`, `alert`
/// and `trash`, which on Windows asks before deleting for good a file the Recycle Bin cannot take, wait for the user:
/// open them from `Frame::after`. The others return when done.
pub mod dialogs {
    pub use crate::platform::dialogs::{
        alert, open_path, open_paths, reveal, save_path, show_folder, trash,
    };
}
