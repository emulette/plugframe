//! Native menus on Windows: a popup menu, which opens over the host's windows. The window shows it under the control
//! that asked and waits while Windows tracks it; the item chosen is the one Windows returns.

use egui::Pos2;
use raw_window_handle::HasWindowHandle;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED,
    MF_SEPARATOR, MF_STRING, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_TOPALIGN,
    TrackPopupMenuEx, USER_DEFAULT_SCREEN_DPI,
};
use windows::core::{HSTRING, PCWSTR};

use crate::menu::Item;

use super::view;

/// The menu, destroyed when this is dropped.
struct Menu(HMENU);

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: the menu was made by `CreatePopupMenu` and is destroyed once.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

/// Shows `items` over the editor's window, which `window` gives, with the menu's top left corner at `at` in logical
/// pixels from the window's top left, and returns the choice of the item chosen, if any. Returns once the menu has
/// closed.
pub(crate) fn pop_up<T>(window: &impl HasWindowHandle, at: Pos2, items: Vec<Item<T>>) -> Option<T> {
    let hwnd = view::hwnd(window)?;
    // SAFETY: makes a menu of its own, destroyed when `menu` drops.
    let menu = Menu(unsafe { CreatePopupMenu() }.ok()?);
    let mut choices = Vec::new();
    for item in items {
        let (flags, id, label) = match item {
            Item::Choice {
                label,
                checked,
                choice,
            } => {
                choices.push(choice);
                let checked = if checked {
                    MF_CHECKED
                } else {
                    MENU_ITEM_FLAGS(0)
                };
                // Item ids count from 1: 0 is what the menu returns when nothing is chosen.
                (MF_STRING | checked, choices.len(), Some(label))
            }
            Item::Note(label) => (MF_STRING | MF_GRAYED, 0, Some(label)),
            Item::Separator => (MF_SEPARATOR, 0, None),
        };
        // An ampersand marks the key of an item; one in a label, as in a preset's name, is doubled to show.
        let label = label.map(|label| HSTRING::from(label.replace('&', "&&")));
        let text = label
            .as_ref()
            .map_or(PCWSTR::null(), |label| PCWSTR(label.as_ptr()));
        // SAFETY: the menu is alive, and the label outlives the call, which copies it.
        unsafe { AppendMenuW(menu.0, flags, id, text) }.ok()?;
    }
    let chosen = view::in_dpi_of(hwnd, || {
        // SAFETY: `hwnd` is the editor's window, alive while `window` is, and the menu is alive.
        unsafe {
            let scale = f64::from(GetDpiForWindow(hwnd)) / f64::from(USER_DEFAULT_SCREEN_DPI);
            let mut point = POINT {
                x: (f64::from(at.x) * scale).round() as i32,
                y: (f64::from(at.y) * scale).round() as i32,
            };
            let _ = ClientToScreen(hwnd, &mut point);
            TrackPopupMenuEx(
                menu.0,
                (TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTALIGN | TPM_TOPALIGN).0,
                point.x,
                point.y,
                hwnd,
                None,
            )
        }
    });
    let index = usize::try_from(chosen.0).ok()?.checked_sub(1)?;
    choices.into_iter().nth(index)
}
