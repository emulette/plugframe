//! What the processor last saw of its host, for the editor to show beside what the host says it does: its transport,
//! its musical time, its timecode and film count, whether it bypasses the plugin, the key's channels, how many blocks
//! started over, and the set-up, layouts and latency the processor was made with. The processor writes it each block,
//! field by field, without allocating; the editor reads what is there. Beside it, what the instance was told on the
//! main thread: the track, the host, the project, the kind of the last state taken back and how often the processor had
//! that thread call it. Whether an editor was open at the last block goes into the state alone.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU32, AtomicU64, Ordering};

use plugframe::{
    Block, Chord, FeetFrames, Host, Layout, ProcessMode, Project, ProjectElement, Scale, Setup,
    StateKind, TimeSignature, Timecode, Track, TrackKind, Transport,
};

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

/// An `i64` that may be absent, held as it is: `NO_POSITION` for none.
struct MaybeI64(AtomicI64);

impl MaybeI64 {
    fn none() -> Self {
        Self(AtomicI64::new(NO_POSITION))
    }

    fn store(&self, value: Option<i64>) {
        self.0
            .store(value.unwrap_or(NO_POSITION), Ordering::Relaxed);
    }

    fn load(&self) -> Option<i64> {
        Some(self.0.load(Ordering::Relaxed)).filter(|&value| value != NO_POSITION)
    }
}

pub struct Seen {
    playing: AtomicBool,
    recording: AtomicBool,
    scrubbing: AtomicBool,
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
    seconds: MaybeF64,
    loop_seconds_start: MaybeF64,
    loop_seconds_end: MaybeF64,
    bar_number: MaybeI64,
    steady_position: MaybeI64,
    system_time: MaybeI64,
    selection_start: MaybeI64,
    selection_end: MaybeI64,
    /// 1 for on, 0 for off.
    metronome: MaybeI64,
    /// 1 for ready, 0 for not.
    record_enabled: MaybeI64,
    /// The film count's frames a second and its start, the first none where the host has no count.
    film_frames: MaybeI64,
    film_pulled_down: AtomicBool,
    film_start: MaybeI64,
    /// The key signature's scale: its notes in the lowest 16 bits, then its root.
    scale: MaybeI64,
    /// The chord: its notes in the lowest 16 bits, then its bass and its root, 8 bits each.
    chord: MaybeI64,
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
    /// Whether the processor was made for an offline edit (`Setup::offline_edit`).
    offline_edit: AtomicBool,
    /// How many blocks started over (`Block::starts_over`), counted over the instance's processors.
    starts_over: AtomicU32,
    /// How many calls on the main thread the processor asked for came (`Plugin::on_main_thread`).
    main_thread_calls: AtomicU32,
    /// Whether an editor was open at the last block (`Block::editor_open`).
    editor_open: AtomicBool,
    /// The kind of the last state taken back, as `kind_byte` gives it.
    restored: AtomicU8,
    /// The track the host last told; `None` before it told one.
    track: Mutex<Option<Track>>,
    /// The host the format last told; `None` before it told one.
    host: Mutex<Option<Host>>,
    /// The project the host last told; `None` before it told one.
    project: Mutex<Option<Project>>,
}

/// `location` as a line, each element's kind and name after the one it is in: "Project Song / Track Vocals / Device".
pub fn location_text(location: &[ProjectElement]) -> String {
    let elements: Vec<_> = location
        .iter()
        .map(|element| match &element.name {
            Some(name) => format!("{:?} {name}", element.kind),
            None => format!("{:?}", element.kind),
        })
        .collect();
    elements.join(" / ")
}

/// What a project's state keeps of `Seen`, as `Seen::record` writes it and `SeenRecord::read` reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct SeenRecord {
    /// The process mode the processor was made for, as `mode_byte` gives it.
    pub mode: u8,
    /// Whether the transport played at the last block.
    pub playing: bool,
    /// The last block's position.
    pub position: Option<i64>,
    /// How many blocks started over.
    pub starts_over: u32,
    /// The track the host last told.
    pub track: Option<Track>,
    /// Whether the processor was made for an offline edit.
    pub offline_edit: bool,
    /// The host the format last told.
    pub host: Option<Host>,
    /// The channels of the last block's key; `None` for no key.
    pub key_channels: Option<u32>,
    /// The last block's steady position.
    pub steady_position: Option<i64>,
    /// The main layout the processor was made with; `None` before one was.
    pub layout: Option<Layout>,
    /// The key's layout the processor was made with; `None` before one was.
    pub key: Option<Layout>,
    /// How many calls on the main thread the processor asked for came.
    pub main_thread_calls: u32,
    /// The path of the project the host last told.
    pub project_path: Option<String>,
    /// Where in the project the host last told the instance is, as `location_text` writes it; empty for nowhere told.
    pub location: String,
    /// Whether an editor was open at the last block.
    pub editor_open: bool,
    /// The kind of the last state taken back; `None` before one was, and for a project's, which the record leaves out.
    pub restored: Option<StateKind>,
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

/// `kind` as a byte: 1 for a project, 2 for a preset, 4 for a duplicate, 3 for a kind the probe does not know; 0 stands
/// for none.
fn kind_byte(kind: StateKind) -> u8 {
    match kind {
        StateKind::Project => 1,
        StateKind::Preset => 2,
        StateKind::Duplicate => 4,
        _ => 3,
    }
}

/// The kind `kind_byte` gave `byte`; `None` for no kind, and for one the probe does not know.
fn kind_of(byte: u8) -> Option<StateKind> {
    match byte {
        1 => Some(StateKind::Project),
        2 => Some(StateKind::Preset),
        4 => Some(StateKind::Duplicate),
        _ => None,
    }
}

/// `kind` as a byte, 0 for the plain track.
fn track_kind_byte(kind: TrackKind) -> u8 {
    match kind {
        TrackKind::Return => 1,
        TrackKind::Bus => 2,
        TrackKind::Master => 3,
        _ => 0,
    }
}

/// The length a string's bytes are written after, little-endian, that stands for no string.
const NO_STRING: u16 = u16::MAX;

/// The most bytes of a string a record keeps: hosts' names are tens of characters, and a few strings of this many keep a
/// record well within the two bytes of its length.
const TEXT_BYTES_MAX: usize = 1024;

/// Writes `text` after its length; none as `NO_STRING`. Text longer than `TEXT_BYTES_MAX` is cut at a character.
fn write_text(bytes: &mut Vec<u8>, text: Option<&str>) {
    let Some(text) = text else {
        bytes.extend_from_slice(&NO_STRING.to_le_bytes());
        return;
    };
    let mut end = text.len().min(TEXT_BYTES_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    bytes.extend_from_slice(&(end as u16).to_le_bytes());
    bytes.extend_from_slice(&text.as_bytes()[..end]);
}

/// Reads what a record holds, field after field.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn text(&mut self) -> Option<Option<String>> {
        let length = u16::from_le_bytes(self.array()?);
        if length == NO_STRING {
            return Some(None);
        }
        let bytes = self.take(usize::from(length))?;
        Some(Some(std::str::from_utf8(bytes).ok()?.to_owned()))
    }
}

impl SeenRecord {
    /// The record `bytes` hold, as `Seen::record` wrote them; `None` for bytes it did not write.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut reader = Reader(bytes);
        let mode = reader.byte()?;
        let playing = reader.byte()? != 0;
        let position = i64::from_le_bytes(reader.array()?);
        let starts_over = u32::from_le_bytes(reader.array()?);
        let track = match reader.byte()? {
            0 => None,
            _ => {
                let mut track = Track::default();
                track.name = reader.text()?;
                track.color = match reader.byte()? {
                    0 => None,
                    _ => Some(reader.array()?),
                };
                track.kind = match reader.byte()? {
                    1 => TrackKind::Return,
                    2 => TrackKind::Bus,
                    3 => TrackKind::Master,
                    _ => TrackKind::Plain,
                };
                track.instance_name = reader.text()?;
                Some(track)
            }
        };
        let offline_edit = reader.byte()? != 0;
        let host = match reader.byte()? {
            0 => None,
            _ => {
                let mut host = Host::default();
                host.name = reader.text()?;
                host.version = reader.text()?;
                host.language = reader.text()?;
                host.middle_c_octave = match reader.byte()? {
                    0 => None,
                    _ => Some(i8::from_le_bytes(reader.array()?)),
                };
                Some(host)
            }
        };
        let key_channels = u32::from_le_bytes(reader.array()?);
        let steady_position = i64::from_le_bytes(reader.array()?);
        let (layout, key) = (reader.byte()?, reader.byte()?);
        let main_thread_calls = u32::from_le_bytes(reader.array()?);
        let project_path = reader.text()?;
        let location = reader.text()?.unwrap_or_default();
        let editor_open = reader.byte()? != 0;
        let restored = reader.byte().and_then(kind_of);
        Some(Self {
            mode,
            playing,
            position: (position != NO_POSITION).then_some(position),
            starts_over,
            track,
            offline_edit,
            host,
            key_channels: (key_channels > 0).then_some(key_channels),
            steady_position: (steady_position != NO_POSITION).then_some(steady_position),
            layout: loaded(layout),
            key: loaded(key),
            main_thread_calls,
            project_path,
            location,
            editor_open,
            restored,
        })
    }
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            playing: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            scrubbing: AtomicBool::new(false),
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
            seconds: MaybeF64::none(),
            loop_seconds_start: MaybeF64::none(),
            loop_seconds_end: MaybeF64::none(),
            bar_number: MaybeI64::none(),
            steady_position: MaybeI64::none(),
            system_time: MaybeI64::none(),
            selection_start: MaybeI64::none(),
            selection_end: MaybeI64::none(),
            metronome: MaybeI64::none(),
            record_enabled: MaybeI64::none(),
            film_frames: MaybeI64::none(),
            film_pulled_down: AtomicBool::new(false),
            film_start: MaybeI64::none(),
            scale: MaybeI64::none(),
            chord: MaybeI64::none(),
            key_channels: AtomicU32::new(0),
            sample_rate: AtomicU64::new(0),
            latency: AtomicU32::new(0),
            layout: AtomicU8::new(0),
            key: AtomicU8::new(0),
            mode: AtomicU8::new(0),
            offline_edit: AtomicBool::new(false),
            starts_over: AtomicU32::new(0),
            main_thread_calls: AtomicU32::new(0),
            editor_open: AtomicBool::new(false),
            restored: AtomicU8::new(0),
            track: Mutex::new(None),
            host: Mutex::new(None),
            project: Mutex::new(None),
        }
    }
}

impl Seen {
    /// Notes the latency a processor was made with and its set-up's sample rate, layouts, process mode and whether it is
    /// for an offline edit.
    pub fn made(&self, setup: &Setup, latency: u32) {
        let Setup {
            sample_rate,
            layout,
            key,
            mode,
            offline_edit,
            ..
        } = *setup;
        self.mode.store(mode_byte(mode), Ordering::Relaxed);
        self.offline_edit.store(offline_edit, Ordering::Relaxed);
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
        self.scrubbing
            .store(transport.scrubbing(), Ordering::Relaxed);
        self.looping.store(transport.looping(), Ordering::Relaxed);
        self.bypassed.store(block.bypassed(), Ordering::Relaxed);
        self.editor_open
            .store(block.editor_open(), Ordering::Relaxed);
        if block.starts_over() {
            self.starts_over.fetch_add(1, Ordering::Relaxed);
        }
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
        self.seconds.store(transport.seconds());
        self.loop_seconds_start
            .store(transport.loop_seconds().map(|(start, _)| start));
        self.loop_seconds_end
            .store(transport.loop_seconds().map(|(_, end)| end));
        self.bar_number.store(transport.bar_number().map(i64::from));
        self.steady_position.store(transport.steady_position());
        self.system_time.store(transport.system_time());
        self.selection_start
            .store(transport.selection().map(|(start, _)| start));
        self.selection_end
            .store(transport.selection().map(|(_, end)| end));
        self.metronome.store(transport.metronome().map(i64::from));
        self.record_enabled
            .store(transport.record_enabled().map(i64::from));
        let film = transport.feet_frames();
        self.film_frames
            .store(film.map(|film| i64::from(film.rate().frames_per_second())));
        self.film_pulled_down.store(
            film.is_some_and(|film| film.rate().pulled_down()),
            Ordering::Relaxed,
        );
        self.film_start.store(film.map(|film| film.start()));
        self.scale.store(
            transport
                .scale()
                .map(|scale| i64::from(scale.notes()) | i64::from(scale.root()) << 16),
        );
        self.chord.store(transport.chord().map(|chord| {
            i64::from(chord.notes()) | i64::from(chord.bass()) << 16 | i64::from(chord.root()) << 24
        }));
    }

    /// The transport as last seen.
    pub fn transport(&self) -> Transport {
        let position = self.position.load(Ordering::Relaxed);
        let numerator = self.numerator.load(Ordering::Relaxed);
        let frames = self.timecode_frames.load(Ordering::Relaxed);
        Transport::new()
            .with_playing(self.playing.load(Ordering::Relaxed))
            .with_recording(self.recording.load(Ordering::Relaxed))
            .with_scrubbing(self.scrubbing.load(Ordering::Relaxed))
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
            .with_seconds(self.seconds.load())
            .with_loop_seconds(
                self.loop_seconds_start
                    .load()
                    .zip(self.loop_seconds_end.load()),
            )
            .with_bar_number(self.bar_number.load().map(|number| number as i32))
            .with_steady_position(self.steady_position.load())
            .with_system_time(self.system_time.load())
            .with_selection(self.selection_start.load().zip(self.selection_end.load()))
            .with_metronome(self.metronome.load().map(|on| on != 0))
            .with_record_enabled(self.record_enabled.load().map(|ready| ready != 0))
            .with_feet_frames(self.film_frames.load().zip(self.film_start.load()).map(
                |(frames, start)| {
                    let rate = plugframe::FrameRate::new(frames as u32)
                        .with_pulled_down(self.film_pulled_down.load(Ordering::Relaxed));
                    FeetFrames::new(rate, start)
                },
            ))
            .with_scale(
                self.scale
                    .load()
                    .map(|scale| Scale::new((scale >> 16) as u8, scale as u16)),
            )
            .with_chord(
                self.chord.load().map(|chord| {
                    Chord::new((chord >> 24) as u8, (chord >> 16) as u8, chord as u16)
                }),
            )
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
        loaded(self.layout.load(Ordering::Relaxed))
    }

    /// The key's layout the processor was made with; `None` for a plugin without a key, or before one was made.
    pub fn key(&self) -> Option<Layout> {
        loaded(self.key.load(Ordering::Relaxed))
    }

    /// Notes, on the main thread, the track the host told.
    pub fn told_track(&self, track: &Track) {
        if let Ok(mut told) = self.track.lock() {
            *told = Some(track.clone());
        }
    }

    /// Notes, on the main thread, the host the format told.
    pub fn told_host(&self, host: &Host) {
        if let Ok(mut told) = self.host.lock() {
            *told = Some(host.clone());
        }
    }

    /// The host the format last told.
    pub fn host(&self) -> Option<Host> {
        self.host.lock().ok().and_then(|host| host.clone())
    }

    /// Notes, on the main thread, the project the host told.
    pub fn told_project(&self, project: &Project) {
        if let Ok(mut told) = self.project.lock() {
            *told = Some(project.clone());
        }
    }

    /// The project the host last told.
    pub fn project(&self) -> Option<Project> {
        self.project.lock().ok().and_then(|project| project.clone())
    }

    /// Notes a call on the main thread the processor asked for.
    pub fn called_on_main_thread(&self) {
        self.main_thread_calls.fetch_add(1, Ordering::Relaxed);
    }

    /// How many calls on the main thread the processor asked for came.
    pub fn main_thread_calls(&self) -> u32 {
        self.main_thread_calls.load(Ordering::Relaxed)
    }

    /// Notes, on the main thread, the kind of a state taken back.
    pub fn restored(&self, kind: StateKind) {
        self.restored.store(kind_byte(kind), Ordering::Relaxed);
    }

    /// How many blocks started over.
    pub fn starts_over(&self) -> u32 {
        self.starts_over.load(Ordering::Relaxed)
    }

    /// The kind of the last state taken back; `None` before one was.
    pub fn last_restored(&self) -> Option<StateKind> {
        kind_of(self.restored.load(Ordering::Relaxed))
    }

    /// The track the host last told.
    pub fn track(&self) -> Option<Track> {
        self.track.lock().ok().and_then(|track| track.clone())
    }

    /// What a project's state keeps of it, on the main thread: the process mode's byte, whether the transport played
    /// (1) or not (0), the last block's position (`i64::MIN` for none), how many blocks started over, then 0 for no
    /// track, or 1 and the track's name (its length, all lengths two bytes, `u16::MAX` for none, at most
    /// `TEXT_BYTES_MAX` bytes kept), 0 for no colour or 1 and its four bytes, its kind, as `track_kind_byte` gives it,
    /// and the instance's name, then whether the processor was made for an offline edit (1) or not (0), then 0 for no
    /// host, or 1 and the host's name, version and language, as the track's name, and 0 for no octave of middle C or 1
    /// and the octave, a signed byte, then the key's channels (0 for none), four bytes, then the last block's steady
    /// position (`i64::MIN` for none), then the main and the key layout the processor was made with, a byte each, as
    /// `stored` gives them, then how many calls on the main thread came, four bytes, then the project's path and the
    /// instance's location in it (`location_text`), as the track's name, then whether an editor was open at the last
    /// block (1) or not (0), then, once a state other than a project's was taken back, its kind, as `kind_byte` gives
    /// it: a project's is left out, so that a project taken back saves the bytes it was. Numbers are little-endian.
    pub fn record(&self) -> Vec<u8> {
        let mut bytes = vec![
            self.mode.load(Ordering::Relaxed),
            u8::from(self.playing.load(Ordering::Relaxed)),
        ];
        bytes.extend_from_slice(&self.position.load(Ordering::Relaxed).to_le_bytes());
        bytes.extend_from_slice(&self.starts_over().to_le_bytes());
        match self.track() {
            None => bytes.push(0),
            Some(track) => {
                bytes.push(1);
                write_text(&mut bytes, track.name.as_deref());
                match track.color {
                    None => bytes.push(0),
                    Some(color) => {
                        bytes.push(1);
                        bytes.extend_from_slice(&color);
                    }
                }
                bytes.push(track_kind_byte(track.kind));
                write_text(&mut bytes, track.instance_name.as_deref());
            }
        }
        bytes.push(u8::from(self.offline_edit.load(Ordering::Relaxed)));
        match self.host() {
            None => bytes.push(0),
            Some(host) => {
                bytes.push(1);
                write_text(&mut bytes, host.name.as_deref());
                write_text(&mut bytes, host.version.as_deref());
                write_text(&mut bytes, host.language.as_deref());
                match host.middle_c_octave {
                    None => bytes.push(0),
                    Some(octave) => bytes.extend([1, octave.to_le_bytes()[0]]),
                }
            }
        }
        bytes.extend_from_slice(&self.key_channels().unwrap_or(0).to_le_bytes());
        let steady_position = self.steady_position.load().unwrap_or(NO_POSITION);
        bytes.extend_from_slice(&steady_position.to_le_bytes());
        bytes.extend([&self.layout, &self.key].map(|layout| layout.load(Ordering::Relaxed)));
        bytes.extend_from_slice(&self.main_thread_calls().to_le_bytes());
        let project = self.project().unwrap_or_default();
        write_text(&mut bytes, project.path.as_deref());
        write_text(&mut bytes, Some(&location_text(&project.location)));
        bytes.push(u8::from(self.editor_open.load(Ordering::Relaxed)));
        if let Some(kind) = self
            .last_restored()
            .filter(|&kind| kind != StateKind::Project)
        {
            bytes.push(kind_byte(kind));
        }
        bytes
    }

    /// Whether the processor was made for an offline edit.
    pub fn offline_edit(&self) -> bool {
        self.offline_edit.load(Ordering::Relaxed)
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

/// The layout `stored` gave `value`; `None` for a value it gives none.
fn loaded(value: u8) -> Option<Layout> {
    LAYOUTS.get(usize::from(value).checked_sub(1)?).copied()
}
