//! What the host told an instance about processing, between its calls.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, TryLockError};

use crate::layout::{self, Buses, Layout};
use crate::plugin::{ProcessMode, Role, Setup, Tail};

/// The layouts of the main input and output, and of the key input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bus {
    /// The main output's, `buses`' output: one of the plugin's `LAYOUTS` for a plugin that lists no `BUSES`; mono for a
    /// plugin without audio.
    pub layout: Layout,
    /// The main input's and output's, one of the plugin's pairs (`wrapper::buses`).
    pub buses: Buses,
    /// The key input's, for a plugin with one: mono, stereo or a layout of one of its pairs (`wrapper::buses`).
    pub key: Option<Layout>,
}

impl Bus {
    /// The main buses `buses` and the key input `key`.
    pub fn new(buses: Buses, key: Option<Layout>) -> Self {
        Self {
            layout: buses.output().unwrap_or(Layout::Mono),
            buses,
            key,
        }
    }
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
    /// Whether the host processes with the instance offline as an edit (`Setup::offline_edit`).
    pub offline_edit: bool,
    /// Whether the host renders for the user to listen (`Setup::preview`).
    pub preview: bool,
}

/// The most channels a bus has: seventh-order ambisonics'.
pub const MAX_CHANNELS: usize = layout::MAX_CHANNELS;

/// The most auxiliary inputs a plugin has, and the most auxiliary outputs.
pub const MAX_AUX: usize = layout::MAX_AUX;

/// What the host set an instance's processing up with, the latency it was last told, the instance's, which its
/// editor's context reads, and the tails last found.
#[derive(Debug)]
pub(crate) struct Configured {
    prepared: Mutex<Prepared>,
    /// The latency the host was last told, in samples.
    latency: AtomicU32,
    /// The tail last found, as `encode_tail` gives it, for a thread that must not wait for `prepared`.
    tail: AtomicU64,
    /// The tail the host was last told of, as `encode_tail` gives it.
    told_tail: AtomicU64,
}

impl Configured {
    /// The buses `bus`, processing not set up.
    pub(crate) fn new(bus: Bus) -> Self {
        Self {
            prepared: Mutex::new(Prepared {
                bus,
                role: Role::Insert,
                processing: None,
                offline_edit: false,
                preview: false,
            }),
            latency: AtomicU32::new(0),
            tail: AtomicU64::new(encode_tail(Tail::None)),
            told_tail: AtomicU64::new(encode_tail(Tail::None)),
        }
    }

    pub(crate) fn prepared(&self) -> Prepared {
        *self
            .prepared
            .lock()
            .expect("no thread panicked while holding the processing set-up")
    }

    /// What `prepared` gives, without waiting: `None` while another thread changes it, and once a thread panicked
    /// changing it, as on an audio thread, which must not panic.
    pub(crate) fn try_prepared(&self) -> Option<Prepared> {
        match self.prepared.try_lock() {
            Ok(prepared) => Some(*prepared),
            Err(TryLockError::Poisoned(_) | TryLockError::WouldBlock) => None,
        }
    }

    /// The tail last found.
    pub(crate) fn last_tail(&self) -> Tail {
        decode_tail(self.tail.load(Ordering::Relaxed))
    }

    /// Notes `tail` as the one last found.
    pub(crate) fn found_tail(&self, tail: Tail) {
        self.tail.store(encode_tail(tail), Ordering::Relaxed);
    }

    /// Notes `tail` as the one the host is told of; the one it was told of before.
    pub(crate) fn tell_tail(&self, tail: Tail) -> Tail {
        decode_tail(self.told_tail.swap(encode_tail(tail), Ordering::Relaxed))
    }

    pub(crate) fn change(&self, change: impl FnOnce(&mut Prepared)) {
        change(
            &mut self
                .prepared
                .lock()
                .expect("no thread panicked while holding the processing set-up"),
        );
    }

    pub(crate) fn latency(&self) -> u32 {
        self.latency.load(Ordering::Relaxed)
    }

    /// Notes `latency` as the one the host is told; the one it was told before.
    pub(crate) fn tell_latency(&self, latency: u32) -> u32 {
        self.latency.swap(latency, Ordering::Relaxed)
    }
}

/// `tail` as one number: 0 for none, a count of samples one more than it, and `u64::MAX` for an infinite one.
fn encode_tail(tail: Tail) -> u64 {
    match tail {
        Tail::None => 0,
        Tail::Samples(samples) => u64::from(samples) + 1,
        Tail::Infinite => u64::MAX,
    }
}

/// The tail `encode_tail` gave `encoded` for.
fn decode_tail(encoded: u64) -> Tail {
    match encoded {
        0 => Tail::None,
        u64::MAX => Tail::Infinite,
        samples => Tail::Samples(u32::try_from(samples - 1).unwrap_or(u32::MAX)),
    }
}

impl Prepared {
    /// The plugin's set-up, once processing was set up.
    pub fn setup(&self) -> Option<Setup> {
        self.processing.map(|processing| Setup {
            sample_rate: processing.sample_rate,
            max_frames: processing.max_frames,
            layout: self.bus.layout,
            input: self.bus.buses.input(),
            key: self.bus.key,
            mode: processing.mode,
            role: self.role,
            offline_edit: self.offline_edit,
            preview: self.preview,
        })
    }
}
