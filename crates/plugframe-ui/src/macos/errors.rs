//! The macOS editor's error messages and the reasons its `expect`s give.

use std::fmt;

pub(crate) const MENU_ON_MAIN_THREAD: &str = "the editor opens menus on the main thread";
pub(crate) const PANEL_ON_MAIN_THREAD: &str = "the editor opens panels on the main thread";
pub(crate) const MENU_CLASS_NAME: &str = "the menu target's class name has no nul byte";
pub(crate) const MENU_CLASS_REGISTERED: &str =
    "a menu target class that could not be registered again was registered before";
pub(crate) const ACCESSIBILITY_CLASS: &str = "the runtime registers an accessibility class under a random name, with its state's instance variable";
pub(crate) const ACCESSIBILITY_STATE: &str =
    "an accessibility object is given its state as it is made";

const NO_METAL: &str = "the editor could not set up Metal to draw with";
pub(crate) const SHADERS_UNCOMPILED: &str = "Metal did not compile the editor's shaders";

/// The editor could not get a Metal device, its queue, its shaders or its layer to draw with.
#[derive(Debug)]
pub struct NoMetal;

impl fmt::Display for NoMetal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{NO_METAL}")
    }
}

impl std::error::Error for NoMetal {}

const TEXTURE_SIZE: &str = "the image is of no size, or larger than any texture of the GPU";

/// Why Metal has no texture for an image egui set.
#[derive(Debug)]
pub(crate) enum Unmade {
    /// The image has no texels, or is wider or taller than the device takes: no texture can ever be made of it.
    Size,
    /// Metal did not make the texture or its sampler, which it may yet.
    NoMetal,
}

impl fmt::Display for Unmade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Size => f.write_str(TEXTURE_SIZE),
            Self::NoMetal => NoMetal.fmt(f),
        }
    }
}

impl From<NoMetal> for Unmade {
    fn from(_: NoMetal) -> Self {
        Self::NoMetal
    }
}

impl From<Unmade> for NoMetal {
    fn from(_: Unmade) -> Self {
        Self
    }
}
