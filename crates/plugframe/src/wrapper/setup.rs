//! What the host told an instance about processing, between its calls.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::errors;
use crate::layout::{self, Layout};
use crate::plugin::{ProcessMode, Role, Setup};

/// The layouts of the main input and output, and of the key input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bus {
    /// The main input's and output's, one of the plugin's `LAYOUTS`.
    pub layout: Layout,
    /// The key input's, for a plugin with one: mono, stereo or one of its `LAYOUTS`.
    pub key: Option<Layout>,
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

/// The buses, what the instance is to its host, and the processing once the host set it up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prepared {
    /// The buses' layouts.
    pub bus: Bus,
    /// What the instance is to its host: an insert until the host says otherwise.
    pub role: Role,
    /// The processing the host set up; `None` until it does.
    pub processing: Option<Processing>,
}

/// The most channels a bus has: 9.1.6's.
pub const MAX_CHANNELS: usize = layout::MAX_CHANNELS;

/// What the host set an instance's processing up with, and the latency it was last told: the instance's, which its
/// editor's context reads.
#[derive(Debug)]
pub(crate) struct Configured {
    prepared: Mutex<Prepared>,
    /// The latency the host was last told, in samples.
    latency: AtomicU32,
}

impl Configured {
    /// The buses `bus`, processing not set up.
    pub(crate) fn new(bus: Bus) -> Self {
        Self {
            prepared: Mutex::new(Prepared {
                bus,
                role: Role::Insert,
                processing: None,
            }),
            latency: AtomicU32::new(0),
        }
    }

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
            layout: self.bus.layout,
            key: self.bus.key,
            mode: processing.mode,
            role: self.role,
        })
    }
}
