//! Native menus, which open over the host's windows, so a menu is not cut to the editor. The editor asks for a
//! menu with the items it offers; the window shows it with the system's menu under the control that asked, and gives
//! the editor the item chosen.

/// One item of a menu, which gives `T` when chosen.
#[non_exhaustive]
pub enum Item<T> {
    /// An item to choose.
    Choice {
        /// The text shown.
        label: String,
        /// Shown with a check mark.
        checked: bool,
        /// What choosing it gives.
        choice: T,
    },
    /// Shown greyed out, not to be chosen.
    Note(String),
    /// A line between groups of items.
    Separator,
}

impl<T> Item<T> {
    /// An item showing `label`, with a check mark if `checked`, which gives `choice` when chosen.
    pub fn choice(label: impl Into<String>, checked: bool, choice: T) -> Self {
        Item::Choice {
            label: label.into(),
            checked,
            choice,
        }
    }
}
