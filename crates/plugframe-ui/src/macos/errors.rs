//! The macOS editor's errors.

use std::fmt;

/// The editor could not get a Metal device, its queue, its shaders or its layer to draw with.
#[derive(Debug)]
pub(super) struct NoMetal;

impl fmt::Display for NoMetal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the editor could not set up Metal to draw with")
    }
}

impl std::error::Error for NoMetal {}

/// The system did not hold the pointer in its place.
#[derive(Debug)]
pub(super) struct PointerNotHeld(pub(super) objc2_core_graphics::CGError);

impl fmt::Display for PointerNotHeld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the pointer is not held for the editor's drag: Core Graphics error {}",
            self.0.0
        )
    }
}

impl std::error::Error for PointerNotHeld {}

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
            Self::Size => {
                f.write_str("the image is of no size, or larger than any texture of the GPU")
            }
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
