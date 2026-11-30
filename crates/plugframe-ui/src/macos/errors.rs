//! The macOS editor's error messages and the reasons its `expect`s give.

use std::fmt;

pub(crate) const MENU_ON_MAIN_THREAD: &str = "the editor opens menus on the main thread";
pub(crate) const PANEL_ON_MAIN_THREAD: &str = "the editor opens panels on the main thread";
pub(crate) const MENU_CLASS_NAME: &str = "the menu target's class name has no nul byte";
pub(crate) const MENU_CLASS_REGISTERED: &str =
    "a menu target class that could not be registered again was registered before";

const NO_METAL: &str = "the editor could not set up Metal to draw with";

/// The editor could not get a Metal device, its queue, its shaders or its layer to draw with.
#[derive(Debug)]
pub struct NoMetal;

impl fmt::Display for NoMetal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{NO_METAL}")
    }
}

impl std::error::Error for NoMetal {}
