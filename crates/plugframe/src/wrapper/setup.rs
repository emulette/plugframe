//! What the host told an instance about processing, between its calls.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::errors;
use crate::plugin::{ProcessMode, Setup};

/// The channels of the main input and output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bus {
    /// 1 or 2.
    pub channels: usize,
}

/// The processing a host set up, before it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Processing {
    /// The sample rate, in hertz.
    pub sample_rate: f64,
    /// The most frames a block has.
    pub max_frames: usize,
    /// Whether the host processes in real time.
    pub mode: ProcessMode,
}

/// The buses, and the processing once the host set it up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prepared {
    /// The main buses.
    pub bus: Bus,
    /// The processing the host set up; `None` until it does.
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

/// What the host set an instance's processing up with, and the latency it was last told: the instance's, which its
/// editor's context reads.
#[derive(Debug, Default)]
pub(crate) struct Configured {
    prepared: Mutex<Prepared>,
    /// The latency the host was last told, in samples.
    latency: AtomicU32,
}

impl Configured {
    pub(crate) fn prepared(&self) -> Prepared {
        *self.prepared.lock().expect(errors::PREPARED_LOCK)
    }

    pub(crate) fn change(&self, change: impl FnOnce(&mut Prepared)) {
        change(&mut self.prepared.lock().expect(errors::PREPARED_LOCK));
    }

    pub(crate) fn latency(&self) -> u32 {
        self.latency.load(Ordering::Relaxed)
    }

    /// Notes `latency` as the one the host is told; the one it was told before.
    pub(crate) fn tell_latency(&self, latency: u32) -> u32 {
        self.latency.swap(latency, Ordering::Relaxed)
    }
}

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
