//! What the processor last saw of its host, for the editor to show beside what the host says it does: its transport,
//! its musical time, its timecode, whether it bypasses the plugin, the key's channels, and the set-up, layouts and
//! latency the processor was made with. The processor
//! writes it each block, field by field, without allocating; the editor reads what is there.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};

use plugframe::{Block, Layout, ProcessMode, TimeSignature, Timecode, Transport};

use crate::LAYOUTS;

/// No position, as an `AtomicI64` holds it.
const NO_POSITION: i64 = i64::MIN;

/// An `f64` that may be absent, held as its bits: NaN for none.
struct MaybeF64(AtomicU64);

impl MaybeF64 {
    fn none() -> Self {
        Self(AtomicU64::new(f64::NAN.to_bits()))
    }

    fn store(&self, value: Option<f64>) {
        self.0
            .store(value.unwrap_or(f64::NAN).to_bits(), Ordering::Relaxed);
    }

    fn load(&self) -> Option<f64> {
        let value = f64::from_bits(self.0.load(Ordering::Relaxed));
        (!value.is_nan()).then_some(value)
    }
}

pub struct Seen {
    playing: AtomicBool,
    recording: AtomicBool,
    looping: AtomicBool,
    bypassed: AtomicBool,
    position: AtomicI64,
    tempo: MaybeF64,
    beats: MaybeF64,
    bar_start: MaybeF64,
    /// The time signature's numerator; 0 for none.
    numerator: AtomicU32,
    denominator: AtomicU32,
    loop_start: MaybeF64,
    loop_end: MaybeF64,
    /// The timecode's frames a second; 0 for none.
    timecode_frames: AtomicU32,
    timecode_pulled_down: AtomicBool,
    timecode_drop: AtomicBool,
    /// In 1/80 frames.
    timecode_start: AtomicI64,
    /// The key's channels; 0 for no key.
    key_channels: AtomicU32,
    /// As bits; 0 before a processor was made.
    sample_rate: AtomicU64,
    latency: AtomicU32,
    /// The main and the key layout, each one past its index in `LAYOUTS`; 0 for none.
    layout: AtomicU8,
    key: AtomicU8,
    /// The process mode the processor was made for, as `mode_byte` gives it.
    mode: AtomicU8,
}

/// `mode` as a byte: 1 for real time, 2 for prefetch, 3 for offline; 0 before a processor was made, and for a mode the
/// probe does not know.
pub fn mode_byte(mode: ProcessMode) -> u8 {
    match mode {
        ProcessMode::Realtime => 1,
        ProcessMode::Prefetch => 2,
        ProcessMode::Offline => 3,
        _ => 0,
    }
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            playing: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            looping: AtomicBool::new(false),
            bypassed: AtomicBool::new(false),
            position: AtomicI64::new(NO_POSITION),
            tempo: MaybeF64::none(),
            beats: MaybeF64::none(),
            bar_start: MaybeF64::none(),
            numerator: AtomicU32::new(0),
            denominator: AtomicU32::new(0),
            loop_start: MaybeF64::none(),
            loop_end: MaybeF64::none(),
            timecode_frames: AtomicU32::new(0),
            timecode_pulled_down: AtomicBool::new(false),
            timecode_drop: AtomicBool::new(false),
            timecode_start: AtomicI64::new(0),
            key_channels: AtomicU32::new(0),
            sample_rate: AtomicU64::new(0),
            latency: AtomicU32::new(0),
            layout: AtomicU8::new(0),
            key: AtomicU8::new(0),
            mode: AtomicU8::new(0),
        }
    }
}

impl Seen {
    /// Notes the sample rate, latency, layouts and process mode a processor was made with.
    pub fn made(
        &self,
        sample_rate: f64,
        latency: u32,
        layout: Layout,
        key: Option<Layout>,
        mode: ProcessMode,
    ) {
        self.mode.store(mode_byte(mode), Ordering::Relaxed);
        self.sample_rate
            .store(sample_rate.to_bits(), Ordering::Relaxed);
        self.latency.store(latency, Ordering::Relaxed);
        self.layout.store(stored(Some(layout)), Ordering::Relaxed);
        self.key.store(stored(key), Ordering::Relaxed);
    }

    /// Notes what `block` says of the host. Allocates nothing.
    pub fn see(&self, block: &Block<'_, '_>) {
        let transport = block.transport();
        self.playing.store(transport.playing(), Ordering::Relaxed);
        self.recording
            .store(transport.recording(), Ordering::Relaxed);
        self.looping.store(transport.looping(), Ordering::Relaxed);
        self.bypassed.store(block.bypassed(), Ordering::Relaxed);
        self.key_channels.store(
            block.key().map_or(0, |key| key.len() as u32),
            Ordering::Relaxed,
        );
        self.position.store(
            transport.position().unwrap_or(NO_POSITION),
            Ordering::Relaxed,
        );
        self.tempo.store(transport.tempo());
        self.beats.store(transport.beats());
        self.bar_start.store(transport.bar_start());
        let signature = transport.time_signature();
        self.numerator.store(
            signature.map_or(0, |signature| signature.numerator()),
            Ordering::Relaxed,
        );
        self.denominator.store(
            signature.map_or(0, |signature| signature.denominator()),
            Ordering::Relaxed,
        );
        self.loop_start
            .store(transport.loop_range().map(|(start, _)| start));
        self.loop_end
            .store(transport.loop_range().map(|(_, end)| end));
        let timecode = transport.timecode();
        self.timecode_frames.store(
            timecode.map_or(0, |timecode| timecode.rate().frames_per_second()),
            Ordering::Relaxed,
        );
        if let Some(timecode) = timecode {
            self.timecode_pulled_down
                .store(timecode.rate().pulled_down(), Ordering::Relaxed);
            self.timecode_drop
                .store(timecode.rate().drop_frame(), Ordering::Relaxed);
            self.timecode_start
                .store(timecode.start(), Ordering::Relaxed);
        }
    }

    /// The transport as last seen.
    pub fn transport(&self) -> Transport {
        let position = self.position.load(Ordering::Relaxed);
        let numerator = self.numerator.load(Ordering::Relaxed);
        let frames = self.timecode_frames.load(Ordering::Relaxed);
        Transport::new()
            .with_playing(self.playing.load(Ordering::Relaxed))
            .with_recording(self.recording.load(Ordering::Relaxed))
            .with_looping(self.looping.load(Ordering::Relaxed))
            .with_position((position != NO_POSITION).then_some(position))
            .with_tempo(self.tempo.load())
            .with_beats(self.beats.load())
            .with_bar_start(self.bar_start.load())
            .with_time_signature(
                (numerator > 0).then(|| {
                    TimeSignature::new(numerator, self.denominator.load(Ordering::Relaxed))
                }),
            )
            .with_loop_range(self.loop_start.load().zip(self.loop_end.load()))
            .with_timecode((frames > 0).then(|| {
                Timecode::new(
                    plugframe::FrameRate::new(frames)
                        .with_pulled_down(self.timecode_pulled_down.load(Ordering::Relaxed))
                        .with_drop_frame(self.timecode_drop.load(Ordering::Relaxed)),
                    self.timecode_start.load(Ordering::Relaxed),
                )
            }))
    }

    /// Whether the last block was bypassed.
    pub fn bypassed(&self) -> bool {
        self.bypassed.load(Ordering::Relaxed)
    }

    /// The channels of the last block's key; `None` for no key.
    pub fn key_channels(&self) -> Option<u32> {
        Some(self.key_channels.load(Ordering::Relaxed)).filter(|channels| *channels > 0)
    }

    /// The main layout the processor was made with; `None` before one was.
    pub fn layout(&self) -> Option<Layout> {
        loaded(&self.layout)
    }

    /// The key's layout the processor was made with; `None` for a plugin without a key, or before one was made.
    pub fn key(&self) -> Option<Layout> {
        loaded(&self.key)
    }

    /// What a project's state keeps of it: the process mode's byte, whether the transport played (1) or not (0), and the
    /// last block's position, little-endian, `i64::MIN` for none.
    pub fn saved(&self) -> [u8; 10] {
        let mut bytes = [0; 10];
        bytes[0] = self.mode.load(Ordering::Relaxed);
        bytes[1] = u8::from(self.playing.load(Ordering::Relaxed));
        bytes[2..].copy_from_slice(&self.position.load(Ordering::Relaxed).to_le_bytes());
        bytes
    }

    /// The sample rate and latency the processor was made with; `None` before one was.
    pub fn made_with(&self) -> Option<(f64, u32)> {
        let sample_rate = f64::from_bits(self.sample_rate.load(Ordering::Relaxed));
        (sample_rate > 0.0).then(|| (sample_rate, self.latency.load(Ordering::Relaxed)))
    }
}

/// `layout` as `Seen` holds it: one past its index in `LAYOUTS`, 0 for none.
fn stored(layout: Option<Layout>) -> u8 {
    layout
        .and_then(|layout| LAYOUTS.iter().position(|&each| each == layout))
        .map_or(0, |index| index as u8 + 1)
}

/// The layout `stored` gave `value`.
fn loaded(value: &AtomicU8) -> Option<Layout> {
    let value = value.load(Ordering::Relaxed);
    (value > 0).then(|| LAYOUTS[usize::from(value) - 1])
}
