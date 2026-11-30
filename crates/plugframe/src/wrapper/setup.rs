//! What the host told an instance about processing, between its calls.

use crate::plugin::{ProcessMode, Setup};

/// The channels of the main input and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bus {
    pub channels: usize,
}

/// The processing a host set up, before it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Processing {
    pub sample_rate: f64,
    pub max_frames: usize,
    pub mode: ProcessMode,
}

/// The buses, and the processing once the host set it up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prepared {
    pub bus: Bus,
    pub processing: Option<Processing>,
}

impl Default for Prepared {
    /// Stereo, processing not set up.
    fn default() -> Self {
        Self {
            bus: Bus {
                channels: MAX_CHANNELS,
            },
            processing: None,
        }
    }
}

/// The most channels a bus has: stereo.
pub const MAX_CHANNELS: usize = 2;

impl Prepared {
    /// The plugin's set-up, once processing was set up.
    pub fn setup(&self) -> Option<Setup> {
        self.processing.map(|processing| Setup {
            sample_rate: processing.sample_rate,
            max_frames: processing.max_frames,
            channels: self.bus.channels,
            mode: processing.mode,
        })
    }
}
