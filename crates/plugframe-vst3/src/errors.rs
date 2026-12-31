//! The VST3 adapter's errors.

use std::error::Error;
use std::fmt;

/// Why an instance of a hot reload shell keeps the library it has: the new library's cannot take its place.
#[derive(Debug)]
pub(crate) enum SwapError {
    NoInstance,
    NotInitialized,
    NotActivated,
    NoController,
    Interfaces,
    ParameterCount,
    Parameter,
    BusCount,
    Bus,
    State,
}

impl fmt::Display for SwapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoInstance => "the library made no instance",
            Self::NotInitialized => "the new instance did not initialize",
            Self::NotActivated => "the new instance did not activate as the old one is",
            Self::NoController => "the instance has no controller",
            Self::Interfaces => "the interfaces changed",
            Self::ParameterCount => "the number of parameters changed",
            Self::Parameter => "a parameter's id, steps, default, unit or flags changed",
            Self::BusCount => "the number of buses changed",
            Self::Bus => "a bus changed",
            Self::State => "the new instance did not take the old one's state",
        })
    }
}

impl Error for SwapError {}
