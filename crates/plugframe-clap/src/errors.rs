//! The CLAP adapter's errors, which clack logs through the host.

use std::error::Error;
use std::fmt;

/// The host gives the audio as 64-bit samples. Of no size, as clack boxes the errors of the audio thread too: a box of
/// nothing allocates nothing.
#[derive(Debug)]
pub(crate) struct SamplesNotF32;

impl fmt::Display for SamplesNotF32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the host processes 64-bit samples, which the plugin does not take")
    }
}

impl Error for SamplesNotF32 {}

/// The processor said that it could not process a block (`Block::fail`). Of no size, as `SamplesNotF32`.
#[derive(Debug)]
pub(crate) struct BlockFailed;

impl fmt::Display for BlockFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the plugin could not process a block")
    }
}

impl Error for BlockFailed {}

/// The host activates the plugin for processing it cannot do.
#[derive(Debug)]
pub(crate) struct ProcessingRefused;

impl fmt::Display for ProcessingRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "the host activates the plugin at a sample rate below 1 Hz or not finite, or for blocks of no frames",
        )
    }
}

impl Error for ProcessingRefused {}

/// The host's stream holds more than any state plugframe saved.
#[derive(Debug)]
pub(crate) struct StateTooLong;

impl fmt::Display for StateTooLong {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(
            "the host's stream holds more than 8 GiB less 2 bytes, which no state plugframe saved holds",
        )
    }
}

impl Error for StateTooLong {}

/// Why the editor did not do what the host asks.
#[derive(Debug)]
pub(crate) enum GuiError {
    /// The host asks for a floating window, or gives one of another API than the system's.
    OtherWindow,
    NoEditor,
    Scale,
}

impl fmt::Display for GuiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OtherWindow => {
                "the editor opens embedded in a Cocoa view on macOS, a Win32 window on Windows, an X11 window on Linux"
            }
            Self::NoEditor => "the plugin has no editor",
            Self::Scale => "the editor takes a scale only on Windows and Linux, a positive one",
        })
    }
}

impl Error for GuiError {}

/// Why the factory presets were not listed, or one was not loaded.
#[derive(Debug)]
pub(crate) enum PresetError {
    LocationRefused,
    PresetRefused,
    /// A text CLAP takes as a C string holds a nul.
    TextNul,
    Unknown,
    StateRefused,
}

impl fmt::Display for PresetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LocationRefused => "the host refused the factory presets' location",
            Self::PresetRefused => "the host refused a factory preset",
            Self::TextNul => "a factory preset's id or name, or the plugin's id, holds a nul",
            Self::Unknown => "no factory preset has that location and load key",
            Self::StateRefused => {
                "the plugin refused the factory preset's state: the preset was not loaded"
            }
        })
    }
}

impl Error for PresetError {}

/// Why an instance of a hot reload shell keeps the library it has: the new library's cannot take its place.
#[derive(Debug)]
pub(crate) enum SwapError {
    NoInstance,
    NotInitialized,
    NotActivated,
    Extensions,
    ParameterCount,
    Parameter,
    AudioPortCount,
    AudioPort,
    AudioPortsConfig,
    NotePortCount,
    NotePort,
    State,
}

impl fmt::Display for SwapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoInstance => "the library made no instance",
            Self::NotInitialized => "the new instance did not initialize",
            Self::NotActivated => "the new instance did not activate as the old one is",
            Self::Extensions => "the extensions changed",
            Self::ParameterCount => "the number of parameters changed",
            Self::Parameter => "a parameter's id, range, default or flags changed",
            Self::AudioPortCount => "the number of audio ports changed",
            Self::AudioPort => "an audio port changed",
            Self::AudioPortsConfig => "the audio ports' configurations changed",
            Self::NotePortCount => "the number of note ports changed",
            Self::NotePort => "a note port changed",
            Self::State => "the new instance did not take the old one's state",
        })
    }
}

impl Error for SwapError {}
