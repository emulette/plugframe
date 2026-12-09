//! The instrument probe's error messages.

pub(crate) const STATE_UNREAD: &str = "the state is not one the instrument probe saves: its mark, a finite level and whether it is marked";
pub(crate) const STATE_MARKED: &str =
    "the state was saved marked, and the instrument probe refuses to take it back";
