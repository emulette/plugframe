//! Native menus, which open over the host's windows, so a menu is not cut to the editor. The editor asks for a
//! menu with the items it offers; the window shows it with the system's menu under the control that asked, and gives
//! the editor the item chosen.

/// One item of a menu, which gives `T` when chosen.
pub enum Item<T> {
    Choice {
        label: String,
        /// Shown with a check mark.
        checked: bool,
        choice: T,
    },
    /// Shown greyed out, not to be chosen.
    Note(String),
    Separator,
}

impl<T> Item<T> {
    pub fn choice(label: impl Into<String>, checked: bool, choice: T) -> Self {
        Item::Choice {
            label: label.into(),
            checked,
            choice,
        }
    }
}
