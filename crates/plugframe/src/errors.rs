//! The errors the crate gives of itself; those of its public API stand beside what returns them.

use std::error::Error;
use std::fmt;

use crate::PluginError;

/// A format adapter activated the plugin before it set up its processing.
#[derive(Debug)]
pub(crate) struct NotSetUp;

impl fmt::Display for NotSetUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("processing was not set up before it was activated")
    }
}

impl Error for NotSetUp {}

/// A path asked for in the plugin's folder, or the folder's name, that leads out of where it is joined.
#[derive(Debug)]
pub(crate) struct LeadsOut(pub(crate) String);

impl fmt::Display for LeadsOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a path in the plugin's folder is relative, with no root, drive or .. in it: {:?}",
            self.0
        )
    }
}

impl Error for LeadsOut {}

/// A name asked for a worker's thread that holds a nul, which a thread's name cannot.
#[derive(Debug)]
pub(crate) struct NulInThreadName;

impl fmt::Display for NulInThreadName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a worker's thread name has no nul")
    }
}

impl Error for NulInThreadName {}

/// Why a saved state changed nothing of the plugin.
#[derive(Debug)]
pub(crate) enum StateNotRestored {
    /// The bytes are no state plugframe or the plugin takes, or one of a newer version of either.
    Unread(PluginError),
    /// The plugin's `migrate` did not take the state to its version.
    NotMigrated(PluginError),
    /// The plugin's `check_state` refused the state.
    Refused(PluginError),
}

impl StateNotRestored {
    /// The error the state was not restored for, as the format adapter reports it.
    pub(crate) fn into_cause(self) -> PluginError {
        match self {
            Self::Unread(error) | Self::NotMigrated(error) | Self::Refused(error) => error,
        }
    }
}

impl fmt::Display for StateNotRestored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unread(error) => write!(f, "the state was not restored: {error}"),
            Self::NotMigrated(error) => write!(
                f,
                "the plugin could not take its state from an older version, which was not restored: {error}"
            ),
            Self::Refused(error) => write!(
                f,
                "the plugin refused the state, which was not restored: {error}"
            ),
        }
    }
}

impl Error for StateNotRestored {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Unread(error) | Self::NotMigrated(error) | Self::Refused(error) => {
                Some(error.as_ref())
            }
        }
    }
}
