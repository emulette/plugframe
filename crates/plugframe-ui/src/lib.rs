//! A plugin's editor drawn with egui: egui lays it out, the system's renderer draws it (Metal on macOS, Direct3D 11 on
//! Windows, OpenGL on Linux), and baseview gives it a view in the host's window, or a window of its own, and its input.
//! The editor can open windows beside it, and popups outside it that it draws with egui, as its own menus; the system's
//! menus, which on Linux the editor draws, open over the host's windows, its dialogs ask for files, and egui's links
//! open in the user's browser. Files go into an app's window as the user drops them on it (egui's `dropped_files`), and
//! out of any of the editor's windows into the host or a folder with `Frame::drag_files`. Screen readers see the
//! editor's widgets as egui describes them, and work them, once one asks for them (VoiceOver on macOS, Narrator on
//! Windows, Orca on Linux).
//!
//! The `widgets` are bound to the plugin's parameters: a slider, a check box, a menu of choices and an XY pad, moved as
//! `widgets` says, finely too and by the wheel. A level meter and a piano's keyboard are with them, and `Frame::drag`
//! and `Frame::wheel` move a control an editor draws itself the same way.
//!
//! The host learns which parameter a control in its view sets, for its own menu of it, its own clicks on it and what it
//! does with the one under the pointer: of the `widgets` on its own, and of a widget an editor draws itself with
//! `Frame::control`, or `Frame::control_of_several` for one that sets several.
//!
//! On Linux the windows are X11's, which a Wayland desktop shows through XWayland. The dialogs and the trash are those
//! of `xdg-desktop-portal`, and input methods those of IBus or Fcitx.
//!
//! A plugin returns `plugframe_ui::editor(size, state, update)` from `Plugin::editor`; an app opens the same editor in a
//! window of its own with `EguiEditor::run`. egui is not wrapped:
//! `plugframe_ui::egui` is the egui the editor runs, and a new egui release that breaks its API is a new minor version of
//! plugframe-ui.

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

mod accessibility;
#[cfg(not(target_os = "macos"))]
mod composition;
mod controls;
mod drag_out;
mod drawing;
mod edges;
mod editor;
mod errors;
mod frame;
mod host_keys;
mod hot_reload;
mod input;
mod links;
mod menu;
#[cfg(not(target_os = "linux"))]
mod meshes;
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
mod pointer;
mod popups;
mod resizing;
mod scaling;
mod standalone;
#[cfg(not(target_os = "linux"))]
mod textures;
#[cfg(any(windows, test))]
mod touch;
mod waker;
pub mod widgets;
mod window;
#[cfg(any(target_os = "linux", test))]
mod xdnd;
/// The windows themselves: baseview's, or on Linux, where baseview runs a window on a thread of its own, the editor's
/// over them, whose handlers run on the main thread as the others' do.
#[cfg(not(target_os = "linux"))]
mod windowing {
    pub(crate) use baseview::host::Host;
    pub(crate) use baseview::{TimerHandle, Window, WindowContext, WindowHandler, WindowWaker};
}
#[cfg(target_os = "linux")]
use platform::window as windowing;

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
/// open them from `Frame::after`. The others return when done. On Linux the host's main thread, and so its windows,
/// wait with them.
pub mod dialogs {
    pub use crate::errors::TrashError;
    pub use crate::platform::dialogs::{
        alert, open_path, open_paths, reveal, save_path, show_folder, trash,
    };
}
