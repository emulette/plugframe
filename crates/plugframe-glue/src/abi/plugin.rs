//! The instance as the glue holds it: making and freeing it, processing, latency and tail, and the state.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_char, c_void};
use std::mem::offset_of;
use std::ptr;
use std::rc::Rc;
use std::slice;
#[cfg(target_os = "macos")]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{Mutex, PoisonError};

use plugframe::wrapper::{
    self, AuxPointers, HostBuffers, Kind, MAX_CHANNELS, MainTimer, NOTICE_PERIOD, OnStack, Outcome,
    Restored, Shape, from_midi,
};
use plugframe::{
    AuxBus, AuxDirection, Buses, Editor, Event, FeetFrames, FrameRate, Host, Layout, Message, Note,
    Notice, Project, Role, Scale, StateKind, Tail, TimeSignature, Timecode, Track, Transport,
    logging, panics,
};

use super::changes::PendingChanges;
use super::layout::{self, PF_LAYOUT_NONE};
use super::parameters::write_cut;
use crate::glued::{Glue, Glued};
use crate::note_ids::note_of;

/// The version of these functions and their types, which the C++ glue names when it links: a glue of another version
/// does not link with this library.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) extern "C" fn plugframe_glue_abi_21() {}

/// The kind of plugin a bundle is built as, from its manifest's `kind`, which `plugframe_new` takes: an effect.
pub const PF_KIND_EFFECT: u32 = 0;
/// An effect that takes notes and MIDI.
pub const PF_KIND_MIDI_CONTROLLED_EFFECT: u32 = 1;
/// An instrument.
pub const PF_KIND_INSTRUMENT: u32 = 2;
/// A MIDI effect.
pub const PF_KIND_MIDI_EFFECT: u32 = 3;
/// An instrument that takes no notes and MIDI, as an AU that is a generator is built for.
pub(crate) const PF_KIND_GENERATOR: u32 = 4;

/// The number of `kind` across the C ABI.
pub(crate) fn kind_number(kind: Kind) -> u32 {
    match kind {
        Kind::Effect => PF_KIND_EFFECT,
        Kind::MidiControlledEffect => PF_KIND_MIDI_CONTROLLED_EFFECT,
        Kind::Instrument => PF_KIND_INSTRUMENT,
        Kind::MidiEffect => PF_KIND_MIDI_EFFECT,
    }
}

/// A bit of what `plugframe_shape` gives: the plugin has a main audio input.
pub const PF_SHAPE_INPUT: u32 = 1;
/// It has an audio output.
pub const PF_SHAPE_OUTPUT: u32 = 2;
/// It takes notes and MIDI.
pub const PF_SHAPE_MIDI_INPUT: u32 = 4;
/// It sends notes and MIDI.
pub const PF_SHAPE_MIDI_OUTPUT: u32 = 8;
/// It reads MPE.
pub const PF_SHAPE_MPE: u32 = 16;

/// `shape`, of a plugin that reads MPE or not (`mpe`), as `PF_SHAPE_*` bits.
pub(crate) fn shape_bits(shape: Shape, mpe: bool) -> u32 {
    [
        (shape.input, PF_SHAPE_INPUT),
        (shape.output, PF_SHAPE_OUTPUT),
        (shape.midi_input, PF_SHAPE_MIDI_INPUT),
        (shape.midi_output, PF_SHAPE_MIDI_OUTPUT),
        (mpe, PF_SHAPE_MPE),
    ]
    .into_iter()
    .filter(|&(has, _)| has)
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// One instance, as the glue holds it, with the glue's edit callbacks for its editor.
pub struct PfPlugin {
    glued: Box<dyn Glued>,
    /// The glue's edit callbacks, which the context outside the editor shares: once the instance is freed they are
    /// gone, and an edit through a context the plugin kept reaches nothing.
    pub(crate) edits: Rc<Cell<Option<PfEdits>>>,
    /// The plugin's editor, made as the host first asks for it and kept while the instance lives, so that each window
    /// opens as the last was left; on the host's main thread alone.
    editor: RefCell<Option<Box<dyn Editor>>>,
    /// How many gestures of the plugin's edits the AU glue told its host of that have not ended, the editor's and
    /// those outside it; on the host's main thread alone.
    #[cfg(target_os = "macos")]
    pub(crate) gestures: Rc<Cell<u32>>,
    /// Whether the AU glue's unit lives, which the contexts outside the editor hold weakly: one the plugin kept reaches
    /// no unit that is gone, nor any once the instance is.
    #[cfg(target_os = "macos")]
    pub(crate) unit_lives: Arc<AtomicBool>,
    /// The frames of the clip an AudioSuite render is yet to give the processor ahead of its first window: as many as
    /// its latency, less how far ahead of the clip the render starts. On the render's thread alone.
    pub(crate) unprimed: AtomicU32,
    /// How far ahead of the clip the AudioSuite render under way starts. On the render's thread alone.
    pub(crate) ahead: AtomicU32,
    /// Whether the AudioSuite render under way is yet to scan its clip. On the render's thread alone.
    pub(crate) unscanned: AtomicBool,
    /// The track the host told of off its main thread, which the plugin is yet to be told of there.
    track: Deferred<Track>,
    /// What the host told of itself, one call after another, which the plugin is told whole.
    known_host: Mutex<Host>,
    /// The host told of off its main thread, as the track.
    host: Deferred<Host>,
    /// The project told of off the host's main thread, as the track.
    project: Deferred<Project>,
    /// The last change of each parameter that has yet to reach the audio, for a host that gives changes ahead of it.
    pub(super) pending_changes: PendingChanges,
}

/// What a host said off its main thread, the last of it, until the plugin is told it on that thread.
struct Deferred<T>(Mutex<Option<T>>);

impl<T> Deferred<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Puts `said` in place of what was said before; what was, where the plugin is yet to be told of it.
    fn replace(&self, said: Option<T>) -> Option<T> {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *held, said)
    }

    /// `said`, to tell the plugin now, on the host's main thread, in place of what was said before; none off it, where
    /// `said` is kept.
    fn now(&self, said: T, on_main_thread: bool) -> Option<T> {
        if on_main_thread {
            self.replace(None);
            Some(said)
        } else {
            self.replace(Some(said));
            None
        }
    }
}

impl PfPlugin {
    /// Notes what the host tells of itself, as `note` writes it, and tells the plugin all the host told, as
    /// `Deferred::now` has it.
    fn tell_host(&self, note: impl FnOnce(&mut Host), on_main_thread: bool) {
        let host = {
            let mut known = self
                .known_host
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            note(&mut known);
            known.clone()
        };
        if let Some(host) = self.host.now(host, on_main_thread) {
            self.glued().set_host(&host);
        }
    }

    pub(crate) fn glued(&self) -> &dyn Glued {
        self.glued.as_ref()
    }

    /// Runs `use_editor` on the plugin's editor, made the first time; `None` for a plugin without one. Not called while
    /// the editor opens, as within a resize it requests then.
    pub(crate) fn with_editor<R>(
        &self,
        use_editor: impl FnOnce(&mut Box<dyn Editor>) -> R,
    ) -> Option<R> {
        let mut editor = self.editor.borrow_mut();
        if editor.is_none() {
            *editor = self.glued.editor();
        }
        editor.as_mut().map(use_editor)
    }
}

/// How the editor's edits reach the glue's host, which the glue gives with `plugframe_set_edits`: each is called with
/// `context` and the parameter's index, the host bypass's being the plugin's parameter count, `perform` with its
/// normalized value too, on the host's main thread.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfEdits {
    /// What each function is called with.
    pub context: *mut c_void,
    /// Starts a change, as a drag does.
    pub begin: extern "C" fn(context: *mut c_void, index: u32),
    /// Sets the parameter, between `begin` and `end`.
    pub perform: extern "C" fn(context: *mut c_void, index: u32, normalized: f64),
    /// Ends the change `begin` started.
    pub end: extern "C" fn(context: *mut c_void, index: u32),
    /// Asks the host to run the analysis over the clips selected; null where the host cannot.
    pub request_analysis: Option<extern "C" fn(context: *mut c_void)>,
    /// Asks the host to start playing if `start`, or else to stop, and gives whether it took the request; null where
    /// the host takes none.
    pub request_transport: Option<extern "C" fn(context: *mut c_void, start: bool) -> bool>,
    /// Asks the host to render the clips selected; null where the host cannot.
    pub request_render: Option<extern "C" fn(context: *mut c_void)>,
}

/// Bytes handed to the glue, which it gives back to `plugframe_bytes_free`.
#[repr(C)]
pub struct PfBytes {
    /// The first byte.
    pub data: *mut u8,
    /// How many bytes there are.
    pub len: usize,
}

/// What the host says of a block's transport.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfTransport {
    /// The host plays.
    pub playing: bool,
    /// The host records.
    pub recording: bool,
    /// The host is set to loop playback.
    pub looping: bool,
    /// The host gives `position`.
    pub has_position: bool,
    /// The frames the host's timecode numbers in a second; 0 when it gives no timecode.
    pub timecode_frames: u32,
    /// The timeline position of the block's first frame, in samples, when `has_position`.
    pub position: i64,
    /// Beats per minute; 0 when the host gives none.
    pub tempo: f64,
    /// The timecode of timeline position 0, in frames from 00:00:00:00 (108,000 for 01:00:00:00 at 30 frames).
    pub timecode_start: i64,
    /// The timecode's frames run 1000/1001 as fast, as 29.97's do.
    pub timecode_pulled_down: bool,
    /// The timecode drops frame numbers.
    pub timecode_drop: bool,
    /// The host gives `beats`.
    pub has_beats: bool,
    /// The host gives `bar_start`.
    pub has_bar_start: bool,
    /// The host gives `loop_start` and `loop_end`.
    pub has_loop_range: bool,
    /// The host scrubs or shuttles; it then plays, and gives no position.
    pub scrubbing: bool,
    /// The host's click: 0 when the host does not say, 1 off, 2 on.
    pub metronome: u8,
    /// The host's transport is ready to record: 0 when the host does not say, 1 not, 2 ready.
    pub record_enabled: u8,
    /// The time signature; 0 when the host gives none.
    pub time_signature_numerator: u32,
    /// The note value of a beat, as the 8 of 6/8; 0 when the host gives none.
    pub time_signature_denominator: u32,
    /// The musical position of the block's first frame, in quarter notes.
    pub beats: f64,
    /// Where the bar the block starts in began, in quarter notes.
    pub bar_start: f64,
    /// The loop's start, in quarter notes, when `has_loop_range`.
    pub loop_start: f64,
    /// The loop's end, in quarter notes, when `has_loop_range`.
    pub loop_end: f64,
    /// The start of the timeline's selection, in samples, when `has_selection`.
    pub selection_start: i64,
    /// The end of the timeline's selection, in samples, when `has_selection`.
    pub selection_end: i64,
    /// The film count at timeline position 0, in frames.
    pub feet_frames_start: i64,
    /// The frames the host's film count numbers in a second; 0 when it gives none.
    pub feet_frames: u32,
    /// The bar the block starts in, 1 for the timeline's first, when `has_bar_number`.
    pub bar_number: i32,
    /// The host gives `selection_start` and `selection_end`.
    pub has_selection: bool,
    /// The host gives `bar_number`.
    pub has_bar_number: bool,
    /// The film count's frames run 1000/1001 as fast, as 23.976's do.
    pub feet_frames_pulled_down: bool,
    /// The key signature at the block's first frame, in the bits AAX gives one in; 0 when the host gives none.
    pub key_signature: u32,
}

/// The scale of the key signature `signature` as AAX gives one: its root in the lowest 4 bits, C 0, and the notes from
/// the root up in the highest 12, the root's the highest. `None` for a root past 11, and for no notes.
fn scale(signature: u32) -> Option<Scale> {
    let root = (signature & 0xF) as u8;
    let notes = ((signature >> 20) as u16).reverse_bits() >> 4;
    (root < 12 && notes != 0).then(|| Scale::new(root, notes))
}

/// What a byte of `PfTransport` that is 0 when the host does not say, 1 for no and 2 for yes says.
fn said(value: u8) -> Option<bool> {
    match value {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// The sub-frames a frame of `Timecode::start` counts.
const SUBFRAMES: i64 = 80;

// The C header asserts the same layouts, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfBytes>() == 16 && offset_of!(PfBytes, len) == 8);
const _: () = assert!(size_of::<PfMidiSender>() == 16 && offset_of!(PfMidiSender, send) == 8);
const _: () = assert!(size_of::<PfPacketSender>() == 16 && offset_of!(PfPacketSender, send) == 8);
const _: () = assert!(
    size_of::<PfEdits>() == 56
        && offset_of!(PfEdits, begin) == 8
        && offset_of!(PfEdits, perform) == 16
        && offset_of!(PfEdits, end) == 24
        && offset_of!(PfEdits, request_analysis) == 32
        && offset_of!(PfEdits, request_transport) == 40
        && offset_of!(PfEdits, request_render) == 48
);
const _: () = assert!(
    size_of::<PfTransport>() == 120
        && offset_of!(PfTransport, recording) == 1
        && offset_of!(PfTransport, looping) == 2
        && offset_of!(PfTransport, has_position) == 3
        && offset_of!(PfTransport, timecode_frames) == 4
        && offset_of!(PfTransport, position) == 8
        && offset_of!(PfTransport, tempo) == 16
        && offset_of!(PfTransport, timecode_start) == 24
        && offset_of!(PfTransport, timecode_pulled_down) == 32
        && offset_of!(PfTransport, timecode_drop) == 33
        && offset_of!(PfTransport, has_beats) == 34
        && offset_of!(PfTransport, has_bar_start) == 35
        && offset_of!(PfTransport, has_loop_range) == 36
        && offset_of!(PfTransport, scrubbing) == 37
        && offset_of!(PfTransport, metronome) == 38
        && offset_of!(PfTransport, record_enabled) == 39
        && offset_of!(PfTransport, time_signature_numerator) == 40
        && offset_of!(PfTransport, time_signature_denominator) == 44
        && offset_of!(PfTransport, beats) == 48
        && offset_of!(PfTransport, bar_start) == 56
        && offset_of!(PfTransport, loop_start) == 64
        && offset_of!(PfTransport, loop_end) == 72
        && offset_of!(PfTransport, selection_start) == 80
        && offset_of!(PfTransport, selection_end) == 88
        && offset_of!(PfTransport, feet_frames_start) == 96
        && offset_of!(PfTransport, feet_frames) == 104
        && offset_of!(PfTransport, bar_number) == 108
        && offset_of!(PfTransport, has_selection) == 112
        && offset_of!(PfTransport, has_bar_number) == 113
        && offset_of!(PfTransport, feet_frames_pulled_down) == 114
        && offset_of!(PfTransport, key_signature) == 116
);

/// A new instance of `P` for the glue, which frees it with `plugframe_free`; logging starts, as `format`. Null, the
/// host failing to make the instance rather than stopping, when the plugin's `new` or `initial_values` panics, and,
/// logged, when the bundle was built as another kind of plugin, `kind` (`PF_KIND_*`, and 4 for an instrument that takes
/// no notes and MIDI, as an AU that is a generator is built for), than `P`'s buses and MIDI make it.
///
/// # Safety
///
/// `format` is a nul-terminated string.
pub unsafe fn new<P: plugframe::Plugin>(format: *const c_char, kind: u32) -> *mut PfPlugin {
    // SAFETY: the caller passes a nul-terminated string.
    let format = unsafe { CStr::from_ptr(format) };
    logging::init::<P>(&format.to_string_lossy());
    let shape = Shape::of::<P>();
    let shaped = shape.kind();
    if kind == PF_KIND_GENERATOR {
        if shaped != Kind::Instrument || shape.midi_input {
            log::error!(
                "the AU was built as a generator, which gets no notes and MIDI, so the host is not given an instance: the plugin is a {}{}; take `kind` out of the manifest's [package.metadata.plugframe.au]",
                shaped.name(),
                if shape.midi_input {
                    " that takes them"
                } else {
                    ""
                }
            );
            return ptr::null_mut();
        }
    } else if kind_number(shaped) != kind {
        let built = [
            Kind::Effect,
            Kind::MidiControlledEffect,
            Kind::Instrument,
            Kind::MidiEffect,
        ]
        .into_iter()
        .find(|&each| kind_number(each) == kind)
        .map_or("unknown", Kind::name);
        log::error!(
            "the bundle was built as another kind of plugin than the plugin's buses and MIDI make it, so the host is not given an instance: the plugin is a {}, the bundle a {built}; set the manifest's `kind` to the plugin's",
            shaped.name()
        );
        return ptr::null_mut();
    }
    panics::caught(ptr::null_mut(), || {
        let glued = Glue::<P>::new();
        Box::into_raw(Box::new(PfPlugin {
            pending_changes: PendingChanges::new(glued.parameters()),
            glued: Box::new(glued),
            edits: Rc::default(),
            editor: RefCell::new(None),
            #[cfg(target_os = "macos")]
            gestures: Rc::default(),
            #[cfg(target_os = "macos")]
            unit_lives: Arc::new(AtomicBool::new(true)),
            unprimed: AtomicU32::new(0),
            ahead: AtomicU32::new(0),
            unscanned: AtomicBool::new(false),
            track: Deferred::new(),
            known_host: Mutex::default(),
            host: Deferred::new(),
            project: Deferred::new(),
        }))
    })
}

/// Frees an instance; null, from a `plugframe_new` that failed, frees nothing.
///
/// # Safety
///
/// `plugin` comes from `plugframe_new`, and nothing uses it after this call. An instance whose editor opened is freed
/// on the main thread, where the editor and what it shares with the instance live.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_free(plugin: *mut PfPlugin) {
    if plugin.is_null() {
        return;
    }
    panics::caught((), || {
        // SAFETY: the caller hands back the box `plugframe_new` made, once.
        let plugin = unsafe { Box::from_raw(plugin) };
        plugin.edits.set(None);
        drop(plugin);
    });
}

/// The instance of `plugin`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
pub(super) unsafe fn glued<'a>(plugin: *const PfPlugin) -> &'a dyn Glued {
    // SAFETY: the caller passes a live instance.
    unsafe { (*plugin).glued() }
}

/// Makes the processor again for the processing set up, as at a new AudioSuite pass or once the host took a new
/// latency, in place of the one there; whether it could. One that cannot be made leaves the one there. Not called
/// during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_restart(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.restart()
    })
}

/// On the host's main thread, while processing is set up: where the parameters give another latency than the host was
/// told, makes the processor with it in place of the one there, the latency then the one told; whether it changed. One
/// that cannot be made leaves the processor and the latency as they are. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_restart_for_latency(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.restart_for_latency()
    })
}

/// Gives the callbacks the editor's edits reach the host by.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `edits` may be called until the instance is freed.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_edits(plugin: *const PfPlugin, edits: PfEdits) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { &*plugin }.edits.set(Some(edits));
    });
}

/// Sets the host bypass, on any thread, without allocating: AAX sets it on the audio thread, with the buffer it applies
/// to.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_bypass(plugin: *const PfPlugin, bypassed: bool) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let parameters = unsafe { glued(plugin) }.parameters();
        parameters.set_plain(parameters.bypass_index(), f64::from(u8::from(bypassed)));
    });
}

/// Turns the host bypass off and has it stay off, whatever sets it from then, a state or the editor among them: for an
/// insert whose host bypasses none of its layouts. Called once, before processing is set up.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_refuse_bypass(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.refuse_bypass();
    });
}

/// The pair of the main input's and output's layouts numbered `input` and `output`, `PF_LAYOUT_NONE` for none; `None`
/// for a number of no layout, and for an input without an output.
pub(crate) fn buses_of(input: u32, output: u32) -> Option<Buses> {
    let side = |number| match number {
        PF_LAYOUT_NONE => Some(None),
        number => layout::layout(number).map(Some),
    };
    Some(match (side(input)?, side(output)?) {
        (None, None) => Buses::NONE,
        (Some(input), Some(output)) => Buses::new(input, output),
        (None, Some(output)) => Buses::instrument(output),
        (Some(_), None) => return None,
    })
}

/// Sets up processing for the main input and output in the layouts numbered `input` and `output`, `PF_LAYOUT_NONE`
/// for none, as an instrument has no input and a MIDI effect no audio, and the key in the one numbered `key`,
/// `PF_LAYOUT_NONE` keeping the key's layout, in blocks of up to `max_frames`; whether the plugin takes the layouts and
/// can run so. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_prepare(
    plugin: *const PfPlugin,
    sample_rate: f64,
    input: u32,
    output: u32,
    key: u32,
    max_frames: u32,
) -> bool {
    panics::caught(false, || {
        let Some(buses) = buses_of(input, output) else {
            return false;
        };
        let Some(key) = key_of(key) else {
            return false;
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.prepare(sample_rate, buses, key, max_frames as usize)
    })
}

/// The key's layout numbered `key`, none for `PF_LAYOUT_NONE`, which keeps the key's; `None` for a number of no layout.
fn key_of(key: u32) -> Option<Option<Layout>> {
    match key {
        PF_LAYOUT_NONE => Some(None),
        key => layout::layout(key).map(Some),
    }
}

/// Sets up processing for `channels` channels, 2 to `PF_MAX_CHANNELS`, each with a processor of its own made for mono
/// in and out, and the key as `plugframe_prepare` does; whether the plugin allows it
/// (`plugframe_processor_per_channel`) and can run so. Until processing is set up again or ends, `plugframe_process`
/// takes as many inputs and outputs, in one order, and gives each processor its channel, with the whole of the key, of
/// the auxiliary inputs, of the parameter changes and of the events; the key's and the auxiliary inputs' buffers are
/// then no output's, as the first channel's is written before the next reads them. The latency and the tail are the
/// instance's, and the meters the most of the channels'. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_prepare_per_channel(
    plugin: *const PfPlugin,
    sample_rate: f64,
    channels: u32,
    key: u32,
    max_frames: u32,
) -> bool {
    panics::caught(false, || {
        let Some(key) = key_of(key) else {
            return false;
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.prepare_per_channel(
            sample_rate,
            channels as usize,
            key,
            max_frames as usize,
        )
    })
}

/// Ends processing until it is set up again. Not called during `plugframe_process`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_stop(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.stop();
    });
}

/// Clears what the processor holds of the audio (delay lines, tails), keeping its set-up, as when the host's next
/// block does not follow on from the last. On any thread; it allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_reset(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.reset();
    });
}

/// Processes offline from now, or in real time again, as `offline` says.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_offline(plugin: *const PfPlugin, offline: bool) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_offline(offline);
    });
}

/// On the host's main thread, for an insert's instance, which the host switches to offline processing and back
/// without setting it up again: processes offline from now, or in real time again, as `offline` says, and sets the
/// processing up again in that mode with the same buses and blocks, so that the latency is the mode's; whether it did,
/// after which the glue tells the host the latency. It does not for an AudioSuite instance, where the mode is already
/// `offline`'s, or before processing is set up, which then takes the mode.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_switch_offline(
    plugin: *const PfPlugin,
    offline: bool,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.switch_offline(offline)
    })
}

/// Tells the plugin the track the host has the instance on: its name and the instance's own as UTF-8 up to their nuls,
/// each null for none the host gives, and the group of instances the host runs as one there, 0 for none it tells of: at
/// once on the host's main thread, as `on_main_thread` says this is, and otherwise at the next
/// `plugframe_tell_deferred`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `name` and `instance_name` each null or a nul-terminated
/// string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_track(
    plugin: *const PfPlugin,
    name: *const c_char,
    instance_name: *const c_char,
    instance_group: u64,
    on_main_thread: bool,
) {
    panics::caught((), || {
        let mut track = Track::default();
        // SAFETY: the caller passes null or a nul-terminated name.
        track.name = unsafe { text_or_none(name) };
        // SAFETY: as the name.
        track.instance_name = unsafe { text_or_none(instance_name) };
        track.instance_group = (instance_group != 0).then_some(instance_group);
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        if let Some(track) = plugin.track.now(track, on_main_thread) {
            plugin.glued().set_track(&track);
        }
    });
}

/// The text of `text`, UTF-8 up to its nul, or none for null.
///
/// # Safety
///
/// `text` is null or a nul-terminated string.
unsafe fn text_or_none(text: *const c_char) -> Option<String> {
    (!text.is_null()).then(|| {
        // SAFETY: the caller passes null, checked above, or a nul-terminated string.
        unsafe { CStr::from_ptr(text) }
            .to_string_lossy()
            .into_owned()
    })
}

/// Tells the plugin the host it runs in, its name and version as UTF-8 up to their nuls, each null where the host does
/// not tell it, beside the language told, when `plugframe_set_track` tells the track's.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `name` and `version` each null or a nul-terminated string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_host(
    plugin: *const PfPlugin,
    name: *const c_char,
    version: *const c_char,
    on_main_thread: bool,
) {
    panics::caught((), || {
        // SAFETY: the caller passes null or nul-terminated strings.
        let (name, version) = unsafe { (text_or_none(name), text_or_none(version)) };
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        plugin.tell_host(
            |host| {
                host.name = name;
                host.version = version;
            },
            on_main_thread,
        );
    });
}

/// Tells the plugin the language the host shows itself in, as UTF-8 up to its nul, as Pro Tools writes it: null or
/// empty where the host does not tell it, beside the name and the version told, when `plugframe_set_track` tells
/// the track's.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `language` null or a nul-terminated string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_host_language(
    plugin: *const PfPlugin,
    language: *const c_char,
    on_main_thread: bool,
) {
    panics::caught((), || {
        // SAFETY: the caller passes null or a nul-terminated string.
        let language = unsafe { text_or_none(language) }.filter(|language| !language.is_empty());
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        plugin.tell_host(
            |host| host.language = language.map(language_tag),
            on_main_thread,
        );
    });
}

/// The BCP 47 tag of a language as Pro Tools writes it. Its names of Chinese alone are no tags of what it shows: its
/// `zh-CN` is Traditional Chinese, where the tag is the Chinese of China, which is Simplified.
fn language_tag(language: String) -> String {
    match language.as_str() {
        "zh-CHS" => "zh-Hans".to_owned(),
        "zh-CN" => "zh-Hant".to_owned(),
        _ => language,
    }
}

/// Tells the plugin the file of the project the instance is in, as UTF-8 up to its nul, as the host writes it: null or
/// empty for a project without one, when `plugframe_set_track` tells the track's name.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `path` null or a nul-terminated string.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_project_path(
    plugin: *const PfPlugin,
    path: *const c_char,
    on_main_thread: bool,
) {
    panics::caught((), || {
        let mut project = Project::default();
        // SAFETY: the caller passes null or a nul-terminated string.
        project.path = unsafe { text_or_none(path) }.filter(|path| !path.is_empty());
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        if let Some(project) = plugin.project.now(project, on_main_thread) {
            plugin.glued().set_project(&project);
        }
    });
}

/// On the host's main thread, at each tick of the glue's timer: tells the plugin the track, the host and the project
/// said last off that thread, where it is yet to be told of them.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_tell_deferred(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        if let Some(track) = plugin.track.replace(None) {
            plugin.glued().set_track(&track);
        }
        if let Some(host) = plugin.host.replace(None) {
            plugin.glued().set_host(&host);
        }
        if let Some(project) = plugin.project.replace(None) {
            plugin.glued().set_project(&project);
        }
    });
}

/// What `plugframe_set_role` takes.
pub(super) const PF_ROLE_AUDIOSUITE: u32 = 1;

/// Tells the plugin what the instance is to its host, before processing is set up or the editor opens: `role` is
/// `PF_ROLE_AUDIOSUITE`. An AudioSuite instance processes offline from then, its blocks neither
/// playing nor at a position, whatever the transport the glue gives: each clip starts over as its pass does.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_role(plugin: *const PfPlugin, role: u32) {
    panics::caught((), || {
        let role = match role {
            PF_ROLE_AUDIOSUITE => Role::AudioSuite,
            _ => return,
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_role(role);
    });
}

/// Processes a block of `frames` frames, the outputs in place, with the key's `key_channels` channels, if any, the
/// first `aux_input_count` auxiliary inputs and the first `aux_output_count` auxiliary outputs, each the channels of
/// its layout, or null for one the host does not give or take. Where the main input set up has the output's layout,
/// each input channel is copied to its output first, unless they are the same, and an output without an input is
/// silence; where it has another, or there is none, as for an instrument, the plugin reads the inputs apart from the
/// outputs, which start silent. A block longer than the most frames processing was set up for is processed in spans of
/// up to that many, the key's, the auxiliary inputs' and an input apart's frames of each read before the span's outputs
/// are written, so that they may be the same buffers. A block of no frames is processed only for the events
/// `plugframe_push_midi` gave it; a MIDI effect's has no channels, and null pointers. Without the outputs of a plugin
/// that has outputs, or an input of the output's layout, the block is not processed: the parameter changes it held take
/// effect at once, the events it held reach the plugin in a block of no frames, at its start, and the auxiliary outputs
/// are silence. While processing is not active, outputs apart from the input and the auxiliary outputs are silence;
/// while it is being set up or reset, every output is. Whether the host is to go on as ever: not where the processor
/// could not process the block (`Block::fail`), which the outputs then hold as it left them. Allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `inputs` is null or holds `input_channels` pointers, and
/// `outputs` is null or holds `output_channels` pointers, each to `frames` samples, the outputs writable and not
/// overlapping another output, nor an input other than their own, unless the input is apart from the outputs, when it
/// overlaps an output only as the same buffer; `key` is null or holds `key_channels` pointers, each to `frames`
/// samples, overlapping an output only as the same buffer. `aux_inputs` is null or holds `aux_input_count` pointers,
/// and `aux_outputs` `aux_output_count`, each null or to as many pointers as the bus's layout has channels, each to
/// `frames` samples: the auxiliary outputs' writable and overlapping no other output, the auxiliary inputs' overlapping
/// an output only as the same buffer.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_process(
    plugin: *const PfPlugin,
    inputs: *const *const f32,
    input_channels: u32,
    outputs: *const *mut f32,
    output_channels: u32,
    frames: u32,
    key: *const *const f32,
    key_channels: u32,
    aux_inputs: *const *const *const f32,
    aux_input_count: u32,
    aux_outputs: *const *const *mut f32,
    aux_output_count: u32,
    transport: PfTransport,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let input_channels = if inputs.is_null() {
            0
        } else {
            (input_channels as usize).min(MAX_CHANNELS)
        };
        let output_channels = (output_channels as usize).min(MAX_CHANNELS);
        let frames = frames as usize;
        let transport = Transport::new()
            .with_playing(transport.playing)
            .with_recording(transport.recording)
            .with_scrubbing(transport.scrubbing)
            .with_looping(transport.looping)
            .with_position(transport.has_position.then_some(transport.position))
            .with_tempo((transport.tempo > 0.0).then_some(transport.tempo))
            .with_beats(transport.has_beats.then_some(transport.beats))
            .with_bar_start(transport.has_bar_start.then_some(transport.bar_start))
            .with_time_signature(
                (transport.time_signature_numerator > 0
                    && transport.time_signature_denominator > 0)
                    .then_some(TimeSignature::new(
                        transport.time_signature_numerator,
                        transport.time_signature_denominator,
                    )),
            )
            .with_loop_range(
                transport
                    .has_loop_range
                    .then_some((transport.loop_start, transport.loop_end)),
            )
            .with_timecode((transport.timecode_frames > 0).then(|| {
                Timecode::new(
                    FrameRate::new(transport.timecode_frames)
                        .with_pulled_down(transport.timecode_pulled_down)
                        .with_drop_frame(transport.timecode_drop),
                    transport.timecode_start.saturating_mul(SUBFRAMES),
                )
            }))
            .with_bar_number(
                transport
                    .has_bar_number
                    .then(|| transport.bar_number.saturating_sub(1)),
            )
            .with_selection(
                transport
                    .has_selection
                    .then_some((transport.selection_start, transport.selection_end)),
            )
            .with_metronome(said(transport.metronome))
            .with_record_enabled(said(transport.record_enabled))
            .with_feet_frames((transport.feet_frames > 0).then(|| {
                FeetFrames::new(
                    FrameRate::new(transport.feet_frames)
                        .with_pulled_down(transport.feet_frames_pulled_down),
                    transport.feet_frames_start,
                )
            }))
            .with_scale(scale(transport.key_signature));
        let apart = glued.input_apart();
        let events = glued.take_events_held();
        let outputs_missing = outputs.is_null() && (output_channels > 0 || glued.has_output());
        let input_missing = !apart && output_channels > 0 && input_channels == 0;
        // Each auxiliary bus's channels, by its index, none for one not given.
        let mut aux_inputs_given = AuxPointers::new();
        let mut aux_outputs_given = AuxPointers::new();
        // SAFETY: the caller passes `aux_input_count` pointers or null, each null or to its bus's channels.
        unsafe {
            aux_channels(
                glued.aux_buses(true),
                aux_inputs,
                aux_input_count,
                &mut aux_inputs_given,
            );
        }
        // SAFETY: as above, the auxiliary outputs'.
        unsafe {
            aux_channels(
                glued.aux_buses(false),
                aux_outputs,
                aux_output_count,
                &mut aux_outputs_given,
            );
        }
        if frames == 0 || outputs_missing || input_missing {
            for channels in aux_outputs_given.buses().iter() {
                for &channel in channels.iter().filter(|_| frames > 0) {
                    // SAFETY: the caller passes `frames` writable samples in each auxiliary output channel.
                    unsafe { slice::from_raw_parts_mut(channel, frames) }.fill(0.0);
                }
            }
            if events {
                // Events left for a later block would reach it at offsets of this one.
                return glued.process(0, &mut [], transport) != Outcome::Failed;
            }
            glued.apply_changes();
            return true;
        }
        let key_channels = if key.is_null() {
            0
        } else {
            (key_channels as usize).min(MAX_CHANNELS)
        };
        let mut inputs_given = OnStack::<_, MAX_CHANNELS>::new();
        let mut key_given = OnStack::<_, MAX_CHANNELS>::new();
        let mut outputs_given = OnStack::<_, MAX_CHANNELS>::new();
        for channel in 0..input_channels {
            // SAFETY: the caller passes `input_channels` pointers.
            inputs_given.push(unsafe { *inputs.add(channel) });
        }
        for channel in 0..key_channels {
            // SAFETY: the caller passes `key_channels` pointers.
            key_given.push(unsafe { *key.add(channel) });
        }
        for channel in 0..output_channels {
            // SAFETY: the caller passes `output_channels` pointers.
            outputs_given.push(unsafe { *outputs.add(channel) });
        }
        let buffers = HostBuffers {
            inputs: &inputs_given,
            outputs: &outputs_given,
            key: &key_given,
            aux_inputs: &aux_inputs_given.buses(),
            aux_outputs: &aux_outputs_given.buses(),
            apart,
        };
        // SAFETY: the caller passes `frames` samples in each channel, the outputs' writable, an output overlapping no
        // other and no input but its own, as the same buffer, and the key's and an input apart's an output only as the
        // same buffer.
        unsafe { glued.process_host(frames, buffers, transport) != Outcome::Failed }
    })
}

/// Puts the channel pointers of each of `buses` in `channels`, by its index, read from `buses_given`, which holds those
/// of the first `count`, null or each to as many pointers as its bus's layout has channels: none for one not given.
///
/// # Safety
///
/// `buses_given` is null or holds `count` pointers, each null or to as many pointers as its bus's layout has channels.
unsafe fn aux_channels<T: Copy>(
    buses: &[AuxBus],
    buses_given: *const *const T,
    count: u32,
    channels: &mut AuxPointers<T>,
) {
    let count = if buses_given.is_null() { 0 } else { count };
    for (aux, bus) in buses.iter().enumerate() {
        let given = if aux < count as usize {
            // SAFETY: the caller passes `count` pointers, and `aux` is below it.
            unsafe { *buses_given.add(aux) }
        } else {
            ptr::null()
        };
        let layout = bus.layout().channels();
        let taken = if given.is_null() { 0 } else { layout };
        // SAFETY: the caller passes as many pointers as the bus's layout has channels.
        channels.push(
            layout,
            (0..taken).map(|channel| unsafe { *given.add(channel) }),
        );
    }
}

/// Gives the next block the MIDI message of `len` bytes at `data`, at `offset` frames from the block's first: a channel
/// message, or a whole system exclusive one, from 0xF0 to 0xF7; whether the plugin took it. A plugin that takes no
/// notes and MIDI, a system message other than system exclusive, and a block whose room for events is full take none.
/// On the audio thread, before `plugframe_process`; allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `data` is null or holds `len` readable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_push_midi(
    plugin: *const PfPlugin,
    offset: u32,
    data: *const u8,
    len: usize,
) -> bool {
    panics::caught(false, || {
        if data.is_null() || len == 0 {
            return false;
        }
        // SAFETY: the caller passes `len` readable bytes.
        let bytes = unsafe { slice::from_raw_parts(data, len) };
        let message = match bytes[0] {
            0xF0 => Message::SysEx(bytes),
            _ => match from_midi(bytes) {
                Some(message) => message,
                None => return false,
            },
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.push_event(Event::new(offset as usize, message))
    })
}

/// Starts a note in the next block, at `offset` frames from its first, on `channel`, its lowest 4 bits: its key `pitch`
/// rounded, in semitones as keys are, and its velocity `velocity`, MIDI's 0 to 127 and at least 1, so that it starts.
/// A pitch that is not its key's own follows the note as its tuning, which is left out where the block has no room for
/// it. The note's id, which `plugframe_stop_note` ends it by and which the plugin gets with it, neither 0 nor
/// `u32::MAX`; 0 where the note was not taken, as `plugframe_push_midi` takes none, or for a pitch or a velocity that is
/// not finite.
/// On the audio thread, before `plugframe_process`; allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_start_note(
    plugin: *const PfPlugin,
    offset: u32,
    channel: u32,
    pitch: f64,
    velocity: f64,
) -> u32 {
    panics::caught(0, || {
        if !pitch.is_finite() || !velocity.is_finite() {
            return 0;
        }
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let channel = (channel & 0x0F) as u8;
        let pitch = pitch.clamp(0.0, 127.0);
        let key = pitch.round() as u8;
        let velocity = (velocity.clamp(1.0, 127.0) / 127.0) as f32;
        let id = glued.note_ids().next(channel, key);
        let note = Note::new(channel, key, velocity).with_id(id);
        let push = |message| glued.push_event(Event::new(offset as usize, message));
        if !push(Message::NoteOn(note)) {
            return 0;
        }
        if pitch != f64::from(key) {
            push(Message::Expression(
                wrapper::tuned(channel, key, pitch).with_id(id),
            ));
        }
        id
    })
}

/// `plugframe_stop_note` ended nothing: `plugframe_start_note` gives no note the id.
pub(super) const PF_NOTE_UNKNOWN: u32 = 0;
/// `plugframe_stop_note` gave the next block the note's end.
pub(super) const PF_NOTE_STOPPED: u32 = 1;
/// `plugframe_stop_note` ended nothing: the note's end was not taken, as `plugframe_push_midi` takes none.
pub(super) const PF_NOTE_NOT_TAKEN: u32 = 2;

/// Ends the note `plugframe_start_note` gave `id`, in the next block at `offset` frames from its first: what became of
/// it, `PF_NOTE_*`. The plugin gets the end with the id, and the channel and key the note started with. On the audio
/// thread, before `plugframe_process`; allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_stop_note(
    plugin: *const PfPlugin,
    offset: u32,
    id: u32,
) -> u32 {
    panics::caught(PF_NOTE_NOT_TAKEN, || {
        let Some((channel, key)) = note_of(id) else {
            return PF_NOTE_UNKNOWN;
        };
        let note = Note::new(channel, key, 0.0).with_id(id);
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        if glued.push_event(Event::new(offset as usize, Message::NoteOff(note))) {
            PF_NOTE_STOPPED
        } else {
            PF_NOTE_NOT_TAKEN
        }
    })
}

/// How `plugframe_output_midi` hands the glue each event: `send` is called with `context`, the event's offset in frames
/// from the block's first, and its MIDI bytes, valid for the call alone.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfMidiSender {
    /// What `send` is called with.
    pub context: *mut c_void,
    /// Takes an event.
    pub send: extern "C" fn(context: *mut c_void, offset: u32, data: *const u8, len: usize),
}

/// After `plugframe_process`, on the audio thread: hands `sender` each event the block sent through the MIDI output at
/// `output` that MIDI can say, in the order of their offsets, a channel message's two or three bytes or a whole system
/// exclusive message's; an event MIDI cannot say, as a note's expression other than its pressure, is left out.
/// Allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_output_midi(
    plugin: *const PfPlugin,
    output: u32,
    sender: PfMidiSender,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.output_midi(output as usize, &mut |offset, bytes| {
            (sender.send)(
                sender.context,
                u32::try_from(offset).unwrap_or(u32::MAX),
                bytes.as_ptr(),
                bytes.len(),
            );
        });
    });
}

/// Gives the next block the messages of the `count` words of Universal MIDI Packets at `words`, whole packets one after
/// another, at `offset` frames from the block's first, as `plugframe_push_midi` gives it one: MIDI 1.0's and 2.0's
/// channel messages and system exclusive data, whose messages go on over packets and calls, all of group 0; the others
/// are left out. On the audio thread, before `plugframe_process`; allocates nothing.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `words` is null or holds `count` readable words.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_push_packets(
    plugin: *const PfPlugin,
    offset: u32,
    words: *const u32,
    count: usize,
) {
    panics::caught((), || {
        if words.is_null() {
            return;
        }
        // SAFETY: the caller passes `count` readable words.
        let mut words = unsafe { slice::from_raw_parts(words, count) };
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        while let Some(&first) = words.first() {
            // A packet the words end within is none.
            let Some((packet, rest)) = words.split_at_checked(wrapper::packet_words(first)) else {
                return;
            };
            let mut whole = [0; 4];
            whole[..packet.len()].copy_from_slice(packet);
            glued.push_packet(offset as usize, whole);
            words = rest;
        }
    });
}

/// How `plugframe_output_packets` hands the glue each packet: `send` is called with `context`, the event's offset in
/// frames from the block's first, and the packet's words, valid for the call alone.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfPacketSender {
    /// What `send` is called with.
    pub context: *mut c_void,
    /// Takes a packet.
    pub send: extern "C" fn(context: *mut c_void, offset: u32, words: *const u32, count: usize),
}

/// As `plugframe_output_midi`, in Universal MIDI Packets of group 0: of MIDI 2.0's messages if `midi_2_0`, and else of
/// MIDI 1.0's, a system exclusive message over as many as it takes. Each block's events of an output are taken once, as
/// MIDI 2.0's controllers follow on from those before.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_output_packets(
    plugin: *const PfPlugin,
    output: u32,
    midi_2_0: bool,
    sender: PfPacketSender,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.output_packets(output as usize, midi_2_0, &mut |offset, words| {
            (sender.send)(
                sender.context,
                u32::try_from(offset).unwrap_or(u32::MAX),
                words.as_ptr(),
                wrapper::packet_words(words[0]),
            );
        });
    });
}

/// The number of the layout of a clip of `channels` channels, as a host that tells only how many gives it: the first of
/// the plugin's layouts that are the same in and out (its `BUSES`, or else its `LAYOUTS`) with as many;
/// `PF_LAYOUT_NONE` where none has.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_layout_of(plugin: *const PfPlugin, channels: u32) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .layout_of(channels as usize)
            .map_or(PF_LAYOUT_NONE, layout::number)
    })
}

/// The number of the main output's layout, mono's for a plugin without audio: the plugin's default until
/// `plugframe_prepare` sets up another.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_layout(plugin: *const PfPlugin) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        // SAFETY: the caller passes a live instance.
        layout::number(unsafe { glued(plugin) }.layout())
    })
}

/// The number of the main input's layout, `PF_LAYOUT_NONE` for none: the plugin's default until `plugframe_prepare`
/// sets up another.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_input_layout(plugin: *const PfPlugin) -> u32 {
    panics::caught(PF_LAYOUT_NONE, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .buses()
            .input()
            .map_or(PF_LAYOUT_NONE, layout::number)
    })
}

/// On the audio thread, after `plugframe_process`: how far the processor lowered the gain over the block, at most, as
/// a host's meter takes it, from 0 for none toward 1, as 1 less the gain.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_gain_reduction_level(plugin: *const PfPlugin) -> f32 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.gain_reduction_level()
    })
}

/// On the audio thread, after `plugframe_process`: each of the plugin's meters over the block, in their order, as a
/// host's meter takes it, from 0 for none to 1 for full, a gain reduction as 1 less the gain, into `levels`, up to
/// `count`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `levels` is null or holds `count` writable values.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_meter_levels(
    plugin: *const PfPlugin,
    levels: *mut f32,
    count: u32,
) {
    panics::caught((), || {
        if levels.is_null() {
            return;
        }
        // SAFETY: the caller passes `count` writable values, which nothing else refers to during the call.
        let levels = unsafe { slice::from_raw_parts_mut(levels, count as usize) };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.meter_levels(levels);
    });
}

/// The latency the host was last told, in samples.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_latency(plugin: *const PfPlugin) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.latency()
    })
}

/// The tail in samples at the processing set up; -1 for an infinite one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_tail(plugin: *const PfPlugin) -> i64 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        tail_samples(unsafe { glued(plugin) }.tail())
    })
}

/// `tail` in samples, -1 for an infinite one.
fn tail_samples(tail: Tail) -> i64 {
    wrapper::tail_samples(tail).map_or(-1, i64::from)
}

/// The state to save: a preset's if `preset`, otherwise the project's.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_save(plugin: *const PfPlugin, preset: bool) -> PfBytes {
    let empty = PfBytes {
        data: ptr::null_mut(),
        len: 0,
    };
    panics::caught(empty, || {
        // SAFETY: the caller passes a live instance.
        let bytes = super::changes::save(unsafe { &*plugin }, kind(preset));
        let bytes = Box::into_raw(bytes.into_boxed_slice());
        PfBytes {
            data: bytes.cast(),
            len: bytes.len(),
        }
    })
}

/// Frees bytes `plugframe_save` gave.
///
/// # Safety
///
/// `bytes` comes from `plugframe_save`, and nothing uses it after this call.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_bytes_free(bytes: PfBytes) {
    panics::caught((), || {
        if bytes.data.is_null() {
            return;
        }
        // SAFETY: the caller hands back the boxed slice `plugframe_save` made, once.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(bytes.data, bytes.len)) });
    });
}

/// `plugframe_restore` changed nothing: the bytes are not a state plugframe saved, are of a newer version of the
/// plugin's state, or the plugin's `migrate` or `check_state` refused them.
pub(super) const PF_RESTORED_NOTHING: u32 = 0;
/// `plugframe_restore` took back the whole state.
pub(super) const PF_RESTORED_ALL: u32 = 1;
/// `plugframe_restore` took back the parameters alone, the plugin not taking back its own part.
pub(super) const PF_RESTORED_PARAMETERS: u32 = 2;

/// Takes back a saved state: what it changed, `PF_RESTORED_*`. Unless it is `PF_RESTORED_NOTHING`, the glue tells its
/// host the parameters' values, and the latency if `plugframe_update_latency` says it changed; unless it is
/// `PF_RESTORED_ALL`, the glue reports an error to its host.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `data` holds `len` readable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_restore(
    plugin: *const PfPlugin,
    data: *const u8,
    len: usize,
    preset: bool,
) -> u32 {
    panics::caught(PF_RESTORED_NOTHING, || {
        if data.is_null() {
            return PF_RESTORED_NOTHING;
        }
        // SAFETY: the caller passes `len` readable bytes.
        let bytes = unsafe { slice::from_raw_parts(data, len) };
        // SAFETY: the caller passes a live instance.
        restored_number(&unsafe { glued(plugin) }.restore(bytes, kind(preset)))
    })
}

/// As `plugframe_restore`, for the `len` bytes at `data` that may be no state at all: `PF_RESTORED_NOTHING`, without a
/// warning in the log, for bytes that are neither plugframe's state nor one the plugin adopts.
///
/// # Safety
///
/// As `plugframe_restore`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_restore_known(
    plugin: *const PfPlugin,
    data: *const u8,
    len: usize,
    preset: bool,
) -> u32 {
    panics::caught(PF_RESTORED_NOTHING, || {
        if data.is_null() {
            return PF_RESTORED_NOTHING;
        }
        // SAFETY: the caller passes `len` readable bytes.
        let bytes = unsafe { slice::from_raw_parts(data, len) };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }
            .restore_known(bytes, kind(preset))
            .as_ref()
            .map_or(PF_RESTORED_NOTHING, restored_number)
    })
}

/// What a state `restored` changed, as `PF_RESTORED_*`.
fn restored_number(restored: &Restored) -> u32 {
    match restored {
        Restored::Nothing(_) => PF_RESTORED_NOTHING,
        Restored::Parameters(Ok(())) => PF_RESTORED_ALL,
        Restored::Parameters(Err(_)) => PF_RESTORED_PARAMETERS,
    }
}

/// Whether taking back the `len` bytes at `data`, a project's state `plugframe_save` gave, as a preset would leave the
/// parameters and the plugin's settings as they are: AAX's Compare of a .tfx preset, which holds a project's state.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, and `data` points to `len` readable bytes or is null.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_matches_as_preset(
    plugin: *const PfPlugin,
    data: *const u8,
    len: usize,
) -> bool {
    panics::caught(false, || {
        if data.is_null() {
            return false;
        }
        // SAFETY: the caller passes `len` readable bytes.
        let bytes = unsafe { slice::from_raw_parts(data, len) };
        // SAFETY: the caller passes a live instance.
        super::changes::matches_as_preset(unsafe { &*plugin }, bytes)
    })
}

/// The latency in samples processing set up at `sample_rate` for the main input and output in the layouts numbered
/// `input` and `output`, as `plugframe_prepare` takes them, would have in real time, before it is, as an AAX plugin is
/// described; 0 for layouts the plugin does not take.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_latency_at(
    plugin: *const PfPlugin,
    sample_rate: f64,
    input: u32,
    output: u32,
) -> u32 {
    panics::caught(0, || {
        buses_of(input, output).map_or(0, |buses| {
            // SAFETY: the caller passes a live instance.
            unsafe { glued(plugin) }.latency_before_set_up(sample_rate, buses)
        })
    })
}

/// The tail in samples processing set up at `sample_rate` in `layout` would have, before it is, as an AudioSuite host
/// asks; -1 for an infinite one, 0 for no layout.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_tail_at(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
) -> i64 {
    panics::caught(0, || {
        let Some(layout) = layout::layout(layout) else {
            return 0;
        };
        // SAFETY: the caller passes a live instance.
        tail_samples(unsafe { glued(plugin) }.tail_before_set_up(sample_rate, layout))
    })
}

/// The head in samples processing set up at `sample_rate` in `layout` would have, before it is, as an AudioSuite host
/// asks: how far ahead of the selection its render may start (`Plugin::head`), at most the latency; 0 for no layout.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_head_at(
    plugin: *const PfPlugin,
    sample_rate: f64,
    layout: u32,
) -> u32 {
    panics::caught(0, || {
        layout::layout(layout).map_or(0, |layout| {
            // SAFETY: the caller passes a live instance.
            unsafe { glued(plugin) }.head_before_set_up(sample_rate, layout)
        })
    })
}

/// On the host's main thread: notes the tail now as the one the host is told of; whether it changed, which the glue
/// tells its host.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_update_tail(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.update_tail()
    })
}

/// On the host's main thread: the level of the noise the plugin makes by itself, as an amplitude, 0 for none and at most
/// 1, which the glue tells its host as the instance is made and at each `PF_NOTICE_NOISE_FLOOR`.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_noise_floor(plugin: *const PfPlugin) -> f64 {
    panics::caught(0.0, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.noise_floor()
    })
}

/// `plugframe_take_notices`' bit for the plugin's latency changed.
pub(super) const PF_NOTICE_LATENCY: u32 = 1;
/// `plugframe_take_notices`' bit for the plugin's tail changed.
pub(super) const PF_NOTICE_TAIL: u32 = 2;
/// `plugframe_take_notices`' bit for the plugin's state beside its parameters changed.
pub(super) const PF_NOTICE_STATE: u32 = 4;
/// `plugframe_take_notices`' bit for the names the plugin gives its parameters changed.
pub(super) const PF_NOTICE_PARAMETER_NAMES: u32 = 8;
/// `plugframe_take_notices`' bit for the texts the plugin gives its parameters' values changed.
pub(super) const PF_NOTICE_PARAMETER_TEXTS: u32 = 16;
/// `plugframe_take_notices`' bit for the names the plugin gives its auxiliary buses changed.
pub(super) const PF_NOTICE_AUX_NAMES: u32 = 64;
/// `plugframe_take_notices`' bit for the plugin's noise floor changed.
pub(super) const PF_NOTICE_NOISE_FLOOR: u32 = 128;

/// On the host's main thread: the notices the plugin gave since the last call, each once, as `PF_NOTICE_*` bits; none
/// are left. The glue tells its host of those its format has a call for, the latency through
/// `plugframe_update_latency`; AAX has none for the tail, which it reads at each AudioSuite render without handles,
/// and none for the auxiliary buses' names.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_take_notices(plugin: *const PfPlugin) -> u32 {
    panics::caught(0, || {
        // SAFETY: the caller passes a live instance.
        let notices = unsafe { glued(plugin) }.take_notices();
        notices.iter().fold(0, |bits, notice| {
            bits | match notice {
                Notice::Latency => PF_NOTICE_LATENCY,
                Notice::Tail => PF_NOTICE_TAIL,
                Notice::State => PF_NOTICE_STATE,
                Notice::ParameterNames => PF_NOTICE_PARAMETER_NAMES,
                Notice::ParameterTexts => PF_NOTICE_PARAMETER_TEXTS,
                Notice::AuxNames => PF_NOTICE_AUX_NAMES,
                Notice::NoiseFloor => PF_NOTICE_NOISE_FLOOR,
                _ => 0,
            }
        })
    })
}

/// Writes the name the plugin gives now, in place of its own, to its auxiliary input at `index` where `input`, or to
/// its auxiliary output, into `buffer`, `capacity` bytes, nul-terminated, cut between characters to what fits; whether
/// it gives one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `buffer` is null or holds `capacity` writable bytes.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_given_aux_name(
    plugin: *const PfPlugin,
    input: bool,
    index: u32,
    buffer: *mut c_char,
    capacity: usize,
) -> bool {
    panics::caught(false, || {
        let direction = if input {
            AuxDirection::Input
        } else {
            AuxDirection::Output
        };
        // SAFETY: the caller passes a live instance.
        match unsafe { glued(plugin) }.aux_name(direction, index as usize) {
            Some(Cow::Owned(given)) => {
                // SAFETY: the caller passes `capacity` writable bytes or null.
                unsafe { write_cut(&given, buffer, capacity) };
                !buffer.is_null() && capacity > 0
            }
            // The bus's own, which the host has.
            Some(Cow::Borrowed(_)) | None => false,
        }
    })
}

/// A timer on the host's main thread, from `plugframe_timer_start` to `plugframe_timer_stop`.
pub(super) struct PfTimer {
    _timer: MainTimer,
}

/// Calls `tick` with `context` every few tens of milliseconds on this thread, the host's main thread, as it runs its
/// run loop or dispatches its messages, until `plugframe_timer_stop` on this thread; a tick that comes within a tick is
/// skipped. Null where the system makes no timer, or `tick` is null.
///
/// # Safety
///
/// `tick` may be called with `context` on this thread until `plugframe_timer_stop` is called on it.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_timer_start(
    context: *mut c_void,
    tick: Option<extern "C" fn(*mut c_void)>,
) -> *mut PfTimer {
    panics::caught(ptr::null_mut(), || {
        let Some(tick) = tick else {
            return ptr::null_mut();
        };
        MainTimer::start(NOTICE_PERIOD, Box::new(move || tick(context)))
            .map_or(ptr::null_mut(), |timer| {
                Box::into_raw(Box::new(PfTimer { _timer: timer }))
            })
    })
}

/// Stops the timer: its tick is not called again. Null stops nothing.
///
/// # Safety
///
/// `timer` comes from `plugframe_timer_start` on this thread, and nothing uses it after this call.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_timer_stop(timer: *mut PfTimer) {
    panics::caught((), || {
        if !timer.is_null() {
            // SAFETY: the caller hands back the timer `plugframe_timer_start` made, once.
            drop(unsafe { Box::from_raw(timer) });
        }
    });
}

/// Notes the latency the parameters give now; whether it changed.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_update_latency(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.update_latency()
    })
}

fn kind(preset: bool) -> StateKind {
    if preset {
        StateKind::Preset
    } else {
        StateKind::Project
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup};

    use super::*;
    use crate::abi::parameters::{plugframe_parameter_value, plugframe_set_parameter_at};

    /// The test plugin's latency, longer than the blocks Pro Tools processes AudioSuite clips in.
    pub(crate) const LATENCY: usize = 2_048;
    const BLOCK: usize = 1_024;

    /// Mono's number across the C ABI.
    fn mono() -> u32 {
        layout::number(plugframe::Layout::Mono)
    }

    /// A processor that leaves each block as it came.
    pub(crate) struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    /// Delays its input by the latency, starting over from silence where a block does not follow on.
    pub(crate) struct Delaying;

    impl Processor for Delaying {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for channel in 0..block.channels().len() {
                let delayed = block.delayed_input(channel).to_vec();
                block.channels()[channel].copy_from_slice(&delayed);
            }
        }

        fn reset(&mut self) {}
    }

    pub(crate) struct Delayed;

    impl Plugin for Delayed {
        const NAME: &'static str = "Delayed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Delaying;

        fn new() -> Self {
            Delayed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn latency(&self, _setup: &Setup, _parameters: &Parameters) -> u32 {
            LATENCY as u32
        }
    }

    /// Panics as it is made.
    struct Panicking;

    impl Plugin for Panicking {
        const NAME: &'static str = "Panicking";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Delaying;

        fn new() -> Self {
            panic!("the test plugin panics as it is made")
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }
    }

    #[test]
    fn a_plugin_that_panics_as_it_is_made_gives_no_instance() {
        // SAFETY: the format is a nul-terminated string; freeing null frees nothing.
        unsafe {
            let plugin = new::<Panicking>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugin.is_null());
            plugframe_free(plugin);
        }
    }

    /// A transport that plays, from a position that does not move, as Pro Tools says an AudioSuite clip does.
    fn transport() -> PfTransport {
        PfTransport {
            playing: true,
            recording: false,
            looping: false,
            has_position: true,
            timecode_frames: 0,
            position: 0,
            tempo: 120.0,
            timecode_start: 0,
            timecode_pulled_down: false,
            timecode_drop: false,
            has_beats: false,
            has_bar_start: false,
            has_loop_range: false,
            scrubbing: false,
            metronome: 0,
            record_enabled: 0,
            time_signature_numerator: 4,
            time_signature_denominator: 4,
            beats: 0.0,
            bar_start: 0.0,
            loop_start: 0.0,
            loop_end: 0.0,
            selection_start: 0,
            selection_end: 0,
            feet_frames_start: 0,
            feet_frames: 0,
            bar_number: 0,
            has_selection: false,
            has_bar_number: false,
            feet_frames_pulled_down: false,
            key_signature: 0,
        }
    }

    #[test]
    fn an_audiosuite_clip_is_processed_on_from_block_to_block() {
        let transport = transport();
        let input = [0.5f32; BLOCK];
        let mut output = [0.0f32; BLOCK];
        let mut heard = Vec::new();
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds a block.
        unsafe {
            let plugin = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_role(plugin, PF_ROLE_AUDIOSUITE);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                4_096
            ));
            for _ in 0..4 {
                plugframe_process(
                    plugin,
                    [input.as_ptr()].as_ptr(),
                    1,
                    [output.as_mut_ptr()].as_ptr(),
                    1,
                    BLOCK as u32,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport,
                );
                heard.extend_from_slice(&output);
            }
            plugframe_free(plugin);
        }
        // The clip comes out delayed by the latency, and from there whole.
        assert!(heard[..LATENCY].iter().all(|&sample| sample == 0.0));
        assert!(heard[LATENCY..].iter().all(|&sample| sample == 0.5));
    }

    thread_local! {
        /// The transport of the last block a `Transported` processed on the thread.
        static HEARD: Cell<Option<Transport>> = const { Cell::new(None) };
    }

    /// Notes the block's transport.
    struct Transported;

    impl Processor for Transported {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            HEARD.set(Some(*block.transport()));
        }

        fn reset(&mut self) {}
    }

    struct Transporting;

    impl Plugin for Transporting {
        const NAME: &'static str = "Transporting";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Transported;

        fn new() -> Self {
            Transporting
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Transported, PluginError> {
            Ok(Transported)
        }
    }

    /// The transport the processor gets for each of `given`, an instance of `role` (none for an insert) given each in
    /// turn.
    fn heard(role: Option<u32>, given: &[PfTransport]) -> Vec<Transport> {
        let input = [0.0f32; BLOCK];
        let mut output = [0.0f32; BLOCK];
        let mut heard = Vec::new();
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds a block.
        unsafe {
            let plugin = new::<Transporting>(c"test".as_ptr(), PF_KIND_EFFECT);
            if let Some(role) = role {
                plugframe_set_role(plugin, role);
            }
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                4_096
            ));
            for &transport in given {
                plugframe_process(
                    plugin,
                    [input.as_ptr()].as_ptr(),
                    1,
                    [output.as_mut_ptr()].as_ptr(),
                    1,
                    BLOCK as u32,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport,
                );
                heard.extend(HEARD.take());
            }
            plugframe_free(plugin);
        }
        heard
    }

    #[test]
    fn a_block_scrubs_as_the_glue_says_except_in_audiosuite() {
        let scrubbed = |role, scrubs: &[bool]| -> Vec<bool> {
            let given: Vec<_> = scrubs
                .iter()
                .map(|&scrubbing| PfTransport {
                    has_position: false,
                    scrubbing,
                    ..transport()
                })
                .collect();
            heard(role, &given)
                .iter()
                .map(Transport::scrubbing)
                .collect()
        };
        assert_eq!(scrubbed(None, &[true, false]), [true, false]);
        assert_eq!(scrubbed(Some(PF_ROLE_AUDIOSUITE), &[true]), [false]);
    }

    #[test]
    fn a_block_has_of_the_transport_what_the_glue_says() {
        let plain = Transport::new()
            .with_playing(true)
            .with_position(Some(0))
            .with_seconds(Some(0.0))
            .with_tempo(Some(120.0))
            .with_time_signature(Some(TimeSignature::new(4, 4)));
        let bar = PfTransport {
            has_bar_number: true,
            bar_number: 1,
            key_signature: 0xAB50_0000,
            ..transport()
        };
        for (given, expected) in [
            (transport(), plain),
            (
                bar,
                plain
                    .with_bar_number(Some(0))
                    .with_scale(Some(Scale::new(0, 0xAD5))),
            ),
            (
                PfTransport {
                    has_bar_number: true,
                    bar_number: i32::MIN,
                    ..transport()
                },
                plain.with_bar_number(Some(i32::MIN)),
            ),
            (
                PfTransport {
                    has_selection: true,
                    selection_start: 100,
                    selection_end: 200,
                    ..transport()
                },
                plain.with_selection(Some((100, 200))),
            ),
            (
                PfTransport {
                    metronome: 1,
                    record_enabled: 2,
                    ..transport()
                },
                plain
                    .with_metronome(Some(false))
                    .with_record_enabled(Some(true)),
            ),
            (
                PfTransport {
                    feet_frames: 24,
                    feet_frames_pulled_down: true,
                    feet_frames_start: 160,
                    ..transport()
                },
                plain.with_feet_frames(Some(FeetFrames::new(
                    FrameRate::new(24).with_pulled_down(true),
                    160,
                ))),
            ),
            (
                PfTransport {
                    timecode_frames: 30,
                    timecode_start: 108_000,
                    ..transport()
                },
                plain.with_timecode(Some(Timecode::new(FrameRate::new(30), 8_640_000))),
            ),
            (
                PfTransport {
                    timecode_frames: 30,
                    timecode_start: i64::MAX,
                    ..transport()
                },
                plain.with_timecode(Some(Timecode::new(FrameRate::new(30), i64::MAX))),
            ),
        ] {
            assert_eq!(heard(None, &[given]), [expected]);
        }
        // An AudioSuite clip is at no place of the timeline.
        let clip = heard(Some(PF_ROLE_AUDIOSUITE), &[bar])[0];
        assert_eq!(
            (clip.seconds(), clip.bar_number(), clip.scale()),
            (None, None, None)
        );
    }

    #[test]
    fn an_aax_key_signature_is_the_scale_from_its_root_up() {
        for (signature, expected) in [
            // D sharp major, E Phrygian and every note from C.
            (0b1010_1101_0101 << 20 | 3, Some(Scale::new(3, 0xAB5))),
            (0b1101_0101_1010 << 20 | 4, Some(Scale::new(4, 0x5AB))),
            (0b1111_1111_1111 << 20, Some(Scale::new(0, 0xFFF))),
            // The bits kept for later uses are none of it.
            (0x800F_FFFB, Some(Scale::new(11, 1))),
            (0xFFF0_000C, None),
            (0x000F_FFF3, None),
            (0, None),
        ] {
            assert_eq!(scale(signature), expected, "{signature:#010x}");
        }
    }

    /// Writes its key, the first channel's, to every output: the key a host gave in the output's own buffer as well.
    struct Listening;

    impl Processor for Listening {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let key = block.key().map(|key| key[0].to_vec());
            for channel in block.channels() {
                match &key {
                    Some(key) => channel.copy_from_slice(key),
                    None => channel.fill(-1.0),
                }
            }
        }

        fn reset(&mut self) {}
    }

    struct Keyed;

    impl Plugin for Keyed {
        const NAME: &'static str = "Keyed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const SIDECHAIN: bool = true;
        type Processor = Listening;

        fn new() -> Self {
            Keyed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Listening, PluginError> {
            Ok(Listening)
        }
    }

    #[test]
    fn the_key_is_held_before_the_outputs_are_written_over_it() {
        let input = [0.5f32; BLOCK];
        let mut output = [0.25f32; BLOCK];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds a block.
        unsafe {
            let plugin = new::<Keyed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                mono(),
                BLOCK as u32
            ));
            // The host gives the key in the output's buffer, which the input is copied to first.
            let out = output.as_mut_ptr();
            let process = |key: *const *const f32, key_channels: u32| {
                plugframe_process(
                    plugin,
                    [input.as_ptr()].as_ptr(),
                    1,
                    [out].as_ptr(),
                    1,
                    BLOCK as u32,
                    key,
                    key_channels,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport(),
                )
            };
            process([out.cast_const()].as_ptr(), 1);
            assert!(output.iter().all(|&sample| sample == 0.25));
            // No key: none for the block.
            process(ptr::null(), 0);
            assert!(output.iter().all(|&sample| sample == -1.0));
            plugframe_free(plugin);
        }
    }

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        plugframe::Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];

    /// A gain that takes back no state of its own.
    struct Refusing;

    impl Plugin for Refusing {
        const NAME: &'static str = "Refusing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Delaying;

        fn new() -> Self {
            Refusing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn restore(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            Err("the test plugin takes back no state of its own".into())
        }
    }

    /// The tracks `Tracked` was told, in order.
    static TRACKS: std::sync::Mutex<Vec<Track>> = std::sync::Mutex::new(Vec::new());

    thread_local! {
        /// The hosts each `Tracked` of the test's thread was told, in order.
        static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
        /// The projects it was told.
        static PROJECTS: RefCell<Vec<Project>> = const { RefCell::new(Vec::new()) };
    }

    /// Notes each track, and each host and project, it is told.
    struct Tracked;

    impl Plugin for Tracked {
        const NAME: &'static str = "Tracked";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Tracked
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn set_track(&self, track: &Track) {
            if let Ok(mut tracks) = TRACKS.lock() {
                tracks.push(track.clone());
            }
        }

        fn set_host(&self, host: &Host) {
            HOSTS.with_borrow_mut(|hosts| hosts.push(host.clone()));
        }

        fn set_project(&self, project: &Project) {
            PROJECTS.with_borrow_mut(|projects| projects.push(project.clone()));
        }
    }

    #[test]
    fn a_track_reaches_the_plugin_on_the_main_thread_and_null_and_0_tell_none() {
        let told = || {
            TRACKS
                .lock()
                .expect("the test plugin panics as it is made")
                .len()
        };
        // SAFETY: the format and the name are nul-terminated strings; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Tracked>(c"test".as_ptr(), PF_KIND_EFFECT);
            let none = ptr::null();
            plugframe_set_track(plugin, c"Vocals".as_ptr(), none, 0, true);
            plugframe_set_track(plugin, none, c"Verb".as_ptr(), u64::MAX, true);
            // Off the main thread, the last waits for the main thread to tell it, and none that is older follows one
            // told at once.
            plugframe_set_track(plugin, c"Drums".as_ptr(), none, 0, false);
            plugframe_set_track(plugin, c"Bass".as_ptr(), none, 7, false);
            assert_eq!(told(), 2);
            plugframe_tell_deferred(plugin);
            assert_eq!(told(), 3);
            plugframe_set_track(plugin, c"Keys".as_ptr(), none, 0, false);
            plugframe_set_track(plugin, c"Organ".as_ptr(), c"Rotor".as_ptr(), 0, true);
            plugframe_tell_deferred(plugin);
            plugframe_free(plugin);
        }
        assert_eq!(
            TRACKS
                .lock()
                .expect("the test plugin panics as it is made")
                .iter()
                .map(|track| (
                    track.name.as_deref(),
                    track.instance_name.as_deref(),
                    track.instance_group
                ))
                .collect::<Vec<_>>(),
            [
                (Some("Vocals"), None, None),
                (None, Some("Verb"), Some(u64::MAX)),
                (Some("Bass"), None, Some(7)),
                (Some("Organ"), Some("Rotor"), None)
            ]
        );
    }

    #[test]
    fn a_host_s_name_and_version_reach_the_plugin_and_null_tells_none() {
        // SAFETY: the format, the name and the version are nul-terminated strings; the instance is freed below and used
        // only before.
        unsafe {
            let plugin = new::<Tracked>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_host(
                plugin,
                c"com.apple.logic.pro".as_ptr(),
                c"13.0.1".as_ptr(),
                true,
            );
            plugframe_set_host(
                plugin,
                c"Pro Tools Ultimate 26.4.0.175".as_ptr(),
                ptr::null(),
                false,
            );
            plugframe_tell_deferred(plugin);
            plugframe_set_host(plugin, ptr::null(), ptr::null(), true);
            plugframe_free(plugin);
        }
        let hosts: Vec<_> = HOSTS
            .take()
            .into_iter()
            .map(|host| (host.name, host.version))
            .collect();
        assert_eq!(
            hosts,
            [
                (
                    Some("com.apple.logic.pro".to_owned()),
                    Some("13.0.1".to_owned())
                ),
                (Some("Pro Tools Ultimate 26.4.0.175".to_owned()), None),
                (None, None),
            ]
        );
    }

    #[test]
    fn a_host_s_language_reaches_the_plugin_as_a_tag_beside_its_name_whichever_comes_first() {
        // SAFETY: the format, the name and the languages are nul-terminated strings; the instance is freed below and
        // used only before.
        unsafe {
            let plugin = new::<Tracked>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_host_language(plugin, c"ko-KR".as_ptr(), true);
            plugframe_set_host(plugin, c"Pro Tools".as_ptr(), ptr::null(), true);
            // Off the main thread, what waits is all the host told.
            plugframe_set_host_language(plugin, c"zh-CHS".as_ptr(), false);
            plugframe_tell_deferred(plugin);
            plugframe_set_host_language(plugin, c"".as_ptr(), true);
            plugframe_free(plugin);
        }
        let hosts: Vec<_> = HOSTS
            .take()
            .into_iter()
            .map(|host| (host.name, host.language))
            .collect();
        let told = |name: Option<&str>, language: Option<&str>| {
            (name.map(str::to_owned), language.map(str::to_owned))
        };
        assert_eq!(
            hosts,
            [
                told(None, Some("ko-KR")),
                told(Some("Pro Tools"), Some("ko-KR")),
                told(Some("Pro Tools"), Some("zh-Hans")),
                told(Some("Pro Tools"), None),
            ]
        );
    }

    #[test]
    fn pro_tools_names_of_chinese_become_the_tags_of_their_scripts_and_the_others_stay() {
        for (language, tag) in [
            ("zh-CHS", "zh-Hans"),
            ("zh-CN", "zh-Hant"),
            ("en-US", "en-US"),
            ("ko-KR", "ko-KR"),
        ] {
            assert_eq!(language_tag(language.to_owned()), tag);
        }
    }

    #[test]
    fn a_project_s_path_reaches_the_plugin_on_the_main_thread_and_an_empty_one_tells_none() {
        // SAFETY: the format and the paths are nul-terminated strings; the instance is freed below and used only
        // before.
        unsafe {
            let plugin = new::<Tracked>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_project_path(plugin, c"/Songs/One.ptx".as_ptr(), true);
            plugframe_set_project_path(plugin, c"/Songs/Two.ptx".as_ptr(), false);
            assert_eq!(PROJECTS.with_borrow(Vec::len), 1);
            plugframe_tell_deferred(plugin);
            plugframe_set_project_path(plugin, c"".as_ptr(), true);
            plugframe_free(plugin);
        }
        let paths: Vec<_> = PROJECTS
            .take()
            .into_iter()
            .map(|project| project.path)
            .collect();
        assert_eq!(
            paths,
            [
                Some("/Songs/One.ptx".to_owned()),
                Some("/Songs/Two.ptx".to_owned()),
                None
            ]
        );
    }

    /// Meters its output's peak, and a gate's reduction of 6 dB, half the gain, and leaves a change of the gain and a
    /// correlation at rest.
    struct Metered;

    impl Plugin for Metered {
        const NAME: &'static str = "Metered";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const METERS: &'static [plugframe::Meter] = &[
            plugframe::Meter::new("Output", plugframe::MeterKind::Output),
            plugframe::Meter::new("Gate", plugframe::MeterKind::GateReduction),
            plugframe::Meter::new("Change", plugframe::MeterKind::GainChange),
            plugframe::Meter::new("Phase", plugframe::MeterKind::Phase).without_decay(),
        ];
        type Processor = Peak;

        fn new() -> Self {
            Metered
        }

        fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Peak, PluginError> {
            Ok(Peak(0.0))
        }
    }

    /// Leaves each block as it came, meters its peak, and gives a gain reduction that is no number.
    struct Peak(f32);

    impl Processor for Peak {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0 = block
                .channels()
                .iter()
                .flat_map(|channel| channel.iter())
                .fold(0.0, |peak, sample| peak.max(sample.abs()));
        }

        fn reset(&mut self) {}

        fn meters(&self, values: &mut [f32]) {
            values[..2].copy_from_slice(&[self.0, 6.0206]);
        }

        fn gain_reduction(&self) -> f32 {
            f32::NAN
        }
    }

    #[test]
    fn each_meter_is_described_and_read_after_a_block_as_a_host_takes_it() {
        let mut name = [0 as std::ffi::c_char; 8];
        assert_eq!(crate::meter_count::<Metered>(), 4);
        // AAX's types, orientations and ballistics: an output's from the bottom; a gate's from the top; one from the
        // centre; and a phase's dot without decay.
        for (index, (kind, orientation, ballistics)) in [(1, 0, 0), (3, 1, 0), (5, 2, 0), (5, 3, 1)]
            .into_iter()
            .enumerate()
        {
            let mut shown = crate::PfMeter {
                kind: 9,
                orientation: 9,
                ballistics: 9,
            };
            // SAFETY: `shown` is writable, and `name` holds 8 writable bytes.
            assert!(unsafe {
                crate::meter::<Metered>(index as u32, &mut shown, name.as_mut_ptr(), name.len())
            });
            assert_eq!(
                (shown.kind, shown.orientation, shown.ballistics),
                (kind, orientation, ballistics),
                "meter {index}"
            );
        }
        // SAFETY: `name` holds 8 writable bytes.
        unsafe {
            assert!(crate::meter::<Metered>(
                1,
                ptr::null_mut(),
                name.as_mut_ptr(),
                name.len()
            ));
            assert!(!crate::meter::<Metered>(
                4,
                ptr::null_mut(),
                name.as_mut_ptr(),
                name.len()
            ));
        }
        // SAFETY: what `meter` wrote is nul-terminated.
        assert_eq!(unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }, c"Gate");
        let input = [0.5f32, -0.75, 0.25, 0.0];
        let mut output = [0.0f32; 4];
        // The last value is past the plugin's meters, and left as it is.
        let mut levels = [9.0f32; 5];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds the block's 4 frames, and `levels` 5 values.
        unsafe {
            let plugin = new::<Metered>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_meter_levels(plugin, levels.as_mut_ptr(), 4);
            assert_eq!(
                levels,
                [0.0, 0.0, 0.5, 1.0, 9.0],
                "at rest while not set up"
            );
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                4
            ));
            plugframe_process(
                plugin,
                [input.as_ptr()].as_ptr(),
                1,
                [output.as_mut_ptr()].as_ptr(),
                1,
                4,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
            plugframe_meter_levels(plugin, levels.as_mut_ptr(), 5);
            assert_eq!(
                plugframe_gain_reduction_level(plugin),
                0.0,
                "a reduction that is no number is none"
            );
            plugframe_free(plugin);
        }
        assert_eq!(levels[0], 0.75);
        assert_eq!(levels[2..], [0.5, 1.0, 9.0]);
    }

    #[test]
    fn a_state_the_plugin_refuses_says_the_parameters_took_its_values() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; the state's
        // bytes are freed after the last restore of them.
        unsafe {
            let plugin = new::<Refusing>(c"test".as_ptr(), PF_KIND_EFFECT);
            glued(plugin).parameters().set_plain(0usize, 3.0);
            let saved = plugframe_save(plugin, false);
            glued(plugin).parameters().set_plain(0usize, 0.0);
            assert_eq!(
                plugframe_restore(plugin, saved.data, saved.len, false),
                PF_RESTORED_PARAMETERS
            );
            plugframe_bytes_free(saved);
            let other = b"not a state";
            assert_eq!(
                plugframe_restore(plugin, other.as_ptr(), other.len(), false),
                PF_RESTORED_NOTHING
            );
            plugframe_free(plugin);
        }
    }
    /// Takes stereo and 5.1, with a key.
    struct Surround;

    impl Plugin for Surround {
        const NAME: &'static str = "Surround";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const SIDECHAIN: bool = true;
        const LAYOUTS: &'static [plugframe::Layout] =
            &[plugframe::Layout::Stereo, plugframe::Layout::Surround51];
        type Processor = Listening;

        fn new() -> Self {
            Surround
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Listening, PluginError> {
            Ok(Listening)
        }
    }

    #[test]
    fn processing_is_set_up_in_the_plugin_s_layouts_and_a_key_in_one_or_mono_or_stereo() {
        use plugframe::Layout::{Mono, Stereo, Surround51, Surround71};
        let number = layout::number;
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Surround>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert_eq!(plugframe_layout(plugin), number(Stereo));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround51),
                number(Surround51),
                number(Surround51),
                512
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Stereo),
                number(Stereo),
                number(Mono),
                512
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround51),
                number(Surround51),
                PF_LAYOUT_NONE,
                512
            ));
            assert_eq!(plugframe_layout(plugin), number(Surround51));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                number(Surround71),
                number(Surround71),
                PF_LAYOUT_NONE,
                512
            ));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                number(Stereo),
                number(Stereo),
                number(Surround71),
                512
            ));
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                512
            ));
            plugframe_free(plugin);
        }
    }

    thread_local! {
        /// The notifier the last `Ringing` made on the test's thread was given.
        static RINGING: RefCell<Option<plugframe::HostNotifier>> = const { RefCell::new(None) };
    }

    /// A tail of a second at whatever sample rate, with two auxiliary outputs, the second named by the plugin; it keeps
    /// its notifier in `RINGING`.
    struct Ringing;

    impl Plugin for Ringing {
        const NAME: &'static str = "Ringing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const AUX_OUTPUTS: &'static [AuxBus] = &[
            AuxBus::new("Dry", plugframe::Layout::Mono),
            AuxBus::new("Tail", plugframe::Layout::Mono),
        ];
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Delaying;

        fn new() -> Self {
            Ringing
        }

        fn aux_name(&self, _: AuxDirection, index: usize, _: &Parameters) -> Option<String> {
            (index == 1).then(|| "Fahne ä".to_owned())
        }

        fn set_host_notifier(&self, notifier: plugframe::HostNotifier) {
            RINGING.replace(Some(notifier));
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn noise_floor(&self, _parameters: &Parameters) -> f32 {
            -80.0
        }

        /// A second offline, and half one in real time.
        fn tail(&self, setup: &Setup, _parameters: &Parameters) -> plugframe::Tail {
            let second = setup.sample_rate as u32;
            plugframe::Tail::Samples(if setup.mode == plugframe::ProcessMode::Offline {
                second
            } else {
                second / 2
            })
        }
    }

    #[test]
    fn the_host_s_bypass_is_the_bypass_parameter() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            let bypass = glued(plugin).parameters().bypass_index() as u32;
            for bypassed in [true, false] {
                plugframe_set_bypass(plugin, bypassed);
                assert_eq!(
                    plugframe_parameter_value(plugin, bypass),
                    f64::from(u8::from(bypassed))
                );
            }
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_refused_bypass_stays_off_through_a_restore_and_is_saved_off() {
        // SAFETY: the format is a nul-terminated string; each instance is freed below and used only before, and each
        // state's bytes after their last use.
        unsafe {
            let bypassed = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_bypass(bypassed, true);
            let state = plugframe_save(bypassed, false);
            plugframe_free(bypassed);

            let refusing = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_refuse_bypass(refusing);
            assert_eq!(
                plugframe_restore(refusing, state.data, state.len, false),
                PF_RESTORED_ALL
            );
            assert!(!glued(refusing).parameters().bypassed());
            plugframe_set_bypass(refusing, true);
            assert!(!glued(refusing).parameters().bypassed());
            let saved = plugframe_save(refusing, false);
            plugframe_free(refusing);

            let taking = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_bypass(taking, true);
            plugframe_restore(taking, saved.data, saved.len, false);
            assert!(!glued(taking).parameters().bypassed(), "the state says off");
            plugframe_free(taking);
            plugframe_bytes_free(state);
            plugframe_bytes_free(saved);
        }
    }

    /// A plugin that looks 10 ms ahead, and from mono to stereo 1 ms, but not offline.
    struct Declaring;

    impl Plugin for Declaring {
        const NAME: &'static str = "Declaring";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[Parameter::new(
            "look",
            "Look",
            plugframe::Range::Steps { min: 0, max: 20 },
            10.0,
        )
        .with_automation(plugframe::Automation::ChangesLatency)];
        const BUSES: &'static [Buses] = Widening::BUSES;
        type Processor = Delaying;

        fn new() -> Self {
            Declaring
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn latency(&self, setup: &Setup, parameters: &Parameters) -> u32 {
            let ms = match setup.input {
                _ if setup.mode == plugframe::ProcessMode::Offline => 0.0,
                Some(plugframe::Layout::Mono) => 1.0,
                _ => parameters.plain(0_usize),
            };
            (ms * setup.sample_rate / 1_000.0) as u32
        }
    }

    #[test]
    fn the_latency_before_processing_is_set_up_is_the_defaults_in_the_layouts_asked_for() {
        let stereo = layout::number(plugframe::Layout::Stereo);
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Declaring>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert_eq!(plugframe_latency_at(plugin, 48_000.0, stereo, stereo), 480);
            assert_eq!(plugframe_latency_at(plugin, 96_000.0, stereo, stereo), 960);
            assert_eq!(plugframe_latency_at(plugin, 48_000.0, mono(), stereo), 48);
            for (input, output) in [
                (mono(), mono()),
                (PF_LAYOUT_NONE, stereo),
                (stereo, PF_LAYOUT_NONE),
            ] {
                assert_eq!(
                    plugframe_latency_at(plugin, 48_000.0, input, output),
                    0,
                    "layouts the plugin does not take"
                );
            }
            assert_eq!(plugframe_latency(plugin), 0, "the host was told none yet");
            plugframe_free(plugin);
        }
    }

    /// A plugin whose Look parameter sets its latency, 10 samples a step, beside a Gain that does not.
    struct Looking;

    const LOOKING_PARAMETERS: [Parameter; 2] = [
        Parameter::new(
            "look",
            "Look",
            plugframe::Range::Steps { min: 0, max: 3 },
            0.0,
        )
        .with_automation(plugframe::Automation::ChangesLatency),
        Parameter::new(
            "gain",
            "Gain",
            plugframe::Range::Linear { min: 0.0, max: 1.0 },
            1.0,
        ),
    ];

    impl Plugin for Looking {
        const NAME: &'static str = "Looking";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKING_PARAMETERS;
        type Processor = Delaying;

        fn new() -> Self {
            Looking
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.plain(0_usize) as u32 * 10
        }
    }

    #[test]
    fn a_latency_parameter_set_at_a_frame_changes_the_latency_only_as_the_glue_checks_it() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Looking>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert_eq!(plugframe_latency(plugin), 0);
            assert!(!plugframe_set_parameter_at(plugin, 1, 0.5, 3), "the gain");
            assert!(plugframe_set_parameter_at(plugin, 0, 2.0, 3), "the look");
            // The value is the parameter's at once; the latency, on the main thread as the glue checks it.
            assert_eq!(plugframe_parameter_value(plugin, 0), 2.0);
            assert_eq!(plugframe_latency(plugin), 0);
            assert!(plugframe_update_latency(plugin));
            assert_eq!(plugframe_latency(plugin), 20);
            assert!(!plugframe_update_latency(plugin));
            plugframe_free(plugin);
        }
    }

    /// Halves each block.
    struct Halving;

    impl Processor for Halving {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for channel in block.channels() {
                channel.iter_mut().for_each(|sample| *sample *= 0.5);
            }
        }

        fn reset(&mut self) {}
    }

    /// `Looking`'s parameters, with a halving processor that cannot be made at the last step's latency.
    struct Fragile;

    impl Plugin for Fragile {
        const NAME: &'static str = "Fragile";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKING_PARAMETERS;
        type Processor = Halving;

        fn new() -> Self {
            Fragile
        }

        fn processor(
            &self,
            _setup: &Setup,
            parameters: &Parameters,
        ) -> Result<Halving, PluginError> {
            if parameters.plain(0_usize) == 3.0 {
                return Err("the test plugin makes no processor at that latency".into());
            }
            Ok(Halving)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.plain(0_usize) as u32 * 10
        }
    }

    #[test]
    fn a_processor_that_cannot_be_made_for_a_new_latency_leaves_the_one_there_and_its_latency() {
        let input = [1.0f32; 8];
        let mut output = [0.0f32; 8];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds the block's 8 frames.
        unsafe {
            let plugin = new::<Fragile>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                8
            ));
            let mut play = || {
                plugframe_process(
                    plugin,
                    [input.as_ptr()].as_ptr(),
                    1,
                    [output.as_mut_ptr()].as_ptr(),
                    1,
                    8,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport(),
                );
                output[7]
            };
            assert_eq!(play(), 0.5);
            assert!(
                !plugframe_restart_for_latency(plugin),
                "the latency is the same"
            );
            assert!(plugframe_set_parameter_at(plugin, 0, 2.0, 0));
            assert!(plugframe_restart_for_latency(plugin));
            assert_eq!(plugframe_latency(plugin), 20);
            assert!(plugframe_set_parameter_at(plugin, 0, 3.0, 0));
            assert!(!plugframe_restart_for_latency(plugin));
            assert_eq!(
                plugframe_latency(plugin),
                20,
                "the latency the host was told"
            );
            assert_eq!(play(), 0.5, "the processor there goes on");
            assert!(!plugframe_restart(plugin));
            assert_eq!(play(), 0.5);
            plugframe_free(plugin);
        }
    }

    /// A plugin with a latency offline alone, as a leveler that looks further ahead where it need not keep up.
    struct Offline;

    /// `Offline`'s latency, offline.
    const OFFLINE_LATENCY: u32 = 480;

    impl Plugin for Offline {
        const NAME: &'static str = "Offline";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Delaying;

        fn new() -> Self {
            Offline
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Delaying, PluginError> {
            Ok(Delaying)
        }

        fn latency(&self, setup: &Setup, _parameters: &Parameters) -> u32 {
            match setup.mode {
                plugframe::ProcessMode::Offline => OFFLINE_LATENCY,
                _ => 0,
            }
        }
    }

    #[test]
    fn an_insert_switched_offline_is_set_up_again_in_that_mode() {
        // SAFETY: the format is a nul-terminated string; each instance is freed below and used only before.
        unsafe {
            let plugin = new::<Offline>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert_eq!(plugframe_latency(plugin), 0);
            assert!(plugframe_switch_offline(plugin, true));
            assert_eq!(plugframe_latency(plugin), OFFLINE_LATENCY);
            assert!(!plugframe_switch_offline(plugin, true), "already offline");
            assert!(plugframe_switch_offline(plugin, false));
            assert_eq!(plugframe_latency(plugin), 0);
            plugframe_free(plugin);

            // Before processing is set up, the set-up takes the mode.
            let plugin = new::<Offline>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!plugframe_switch_offline(plugin, true));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert_eq!(plugframe_latency(plugin), OFFLINE_LATENCY);
            plugframe_free(plugin);

            // An AudioSuite instance renders offline whatever the host says.
            let plugin = new::<Offline>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_role(plugin, PF_ROLE_AUDIOSUITE);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert!(!plugframe_switch_offline(plugin, false));
            assert_eq!(plugframe_latency(plugin), OFFLINE_LATENCY);
            plugframe_free(plugin);
        }
    }

    #[test]
    fn the_glue_reads_the_name_the_plugin_gives_an_auxiliary_bus_cut_to_its_room() {
        // SAFETY: the format is a nul-terminated string, and the buffer writable bytes that end in a nul; the instance
        // is freed below and used only before.
        unsafe {
            let plugin = new::<Ringing>(c"test".as_ptr(), PF_KIND_EFFECT);
            let mut buffer = [0; 16];
            let mut given = |input, index, capacity| {
                plugframe_given_aux_name(plugin, input, index, buffer.as_mut_ptr(), capacity)
                    .then(|| CStr::from_ptr(buffer.as_ptr()).to_owned())
            };
            assert_eq!(given(false, 0, 16), None, "the bus's own stays");
            assert_eq!(given(false, 1, 16).as_deref(), Some(c"Fahne ä"));
            assert_eq!(given(false, 1, 8).as_deref(), Some(c"Fahne "));
            assert_eq!(given(false, 1, 0), None);
            assert_eq!(given(false, 2, 16), None);
            assert_eq!(given(true, 1, 16), None);
            assert!(!plugframe_given_aux_name(
                plugin,
                false,
                1,
                ptr::null_mut(),
                16
            ));
            plugframe_free(plugin);
        }
    }

    #[test]
    fn the_glue_takes_the_notices_and_the_tail_before_processing_is_set_up() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Ringing>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert_eq!(plugframe_tail_at(plugin, 44_100.0, mono()), 44_100);
            assert_eq!(plugframe_tail_at(plugin, 44_100.0, PF_LAYOUT_NONE), 0);
            let surround = layout::number(plugframe::Layout::Surround51);
            assert_eq!(
                plugframe_tail_at(plugin, 44_100.0, surround),
                0,
                "a layout the plugin does not take"
            );
            assert_eq!(plugframe_tail(plugin), 0, "processing is not set up");
            assert!(!plugframe_update_tail(plugin));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert!(plugframe_update_tail(plugin));
            assert!(!plugframe_update_tail(plugin));
            assert_eq!(plugframe_tail(plugin), 24_000, "set up in real time");
            assert_eq!(
                plugframe_tail_at(plugin, 44_100.0, mono()),
                44_100,
                "an AudioSuite host renders offline"
            );

            assert_eq!(plugframe_take_notices(plugin), 0);
            let notifier = RINGING
                .take()
                .expect("the instance gave the plugin its notifier");
            for notice in [Notice::State, Notice::Latency, Notice::State] {
                notifier.notify(notice);
            }
            assert_eq!(
                plugframe_take_notices(plugin),
                PF_NOTICE_LATENCY | PF_NOTICE_STATE
            );
            assert_eq!(plugframe_take_notices(plugin), 0);
            notifier.notify(Notice::Tail);
            assert_eq!(plugframe_take_notices(plugin), PF_NOTICE_TAIL);
            notifier.notify(Notice::ParameterNames);
            assert_eq!(plugframe_take_notices(plugin), PF_NOTICE_PARAMETER_NAMES);
            notifier.notify(Notice::ParameterTexts);
            assert_eq!(plugframe_take_notices(plugin), PF_NOTICE_PARAMETER_TEXTS);
            notifier.notify(Notice::AuxNames);
            assert_eq!(plugframe_take_notices(plugin), PF_NOTICE_AUX_NAMES);
            notifier.notify(Notice::NoiseFloor);
            assert_eq!(plugframe_take_notices(plugin), PF_NOTICE_NOISE_FLOOR);
            assert!((plugframe_noise_floor(plugin) - 0.0001).abs() < 1e-9);
            plugframe_free(plugin);
            let silent = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert_eq!(plugframe_noise_floor(silent), 0.0);
            plugframe_free(silent);
        }
    }

    /// Sends back each event it takes, at its offset.
    struct Echo;

    impl Processor for Echo {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for event in block.events() {
                block.send(event);
            }
        }

        fn reset(&mut self) {}
    }

    /// A MIDI effect: no audio, notes and MIDI in and out.
    struct Echoing;

    impl Plugin for Echoing {
        const NAME: &'static str = "Echoing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::NONE];
        const MIDI_INPUT: bool = true;
        const MIDI_OUTPUT: bool = true;
        type Processor = Echo;

        fn new() -> Self {
            Echoing
        }

        fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Echo, PluginError> {
            Ok(Echo)
        }
    }

    /// Sends each of the host's events through both of its MIDI outputs, those through the second a channel further up.
    struct Split;

    impl Processor for Split {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for event in block.events() {
                block.send(event);
                if let Message::ControlChange {
                    channel,
                    controller,
                    value,
                } = event.message
                {
                    let message = Message::ControlChange {
                        channel: channel + 1,
                        controller,
                        value,
                    };
                    block.send(Event::new(event.offset, message).with_output(1));
                }
            }
        }

        fn reset(&mut self) {}
    }

    /// A MIDI effect of two MIDI outputs.
    struct Splitting;

    impl Plugin for Splitting {
        const NAME: &'static str = "Splitting";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::NONE];
        const MIDI_INPUT: bool = true;
        const MIDI_OUTPUT: bool = true;
        const MIDI_OUTPUTS: &'static [&'static str] = &["Kick", "Snare"];
        type Processor = Split;

        fn new() -> Self {
            Splitting
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Split, PluginError> {
            Ok(Split)
        }
    }

    /// Plays 1 in every channel from each note's start.
    struct Sounding;

    impl Processor for Sounding {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let starts: Vec<usize> = block
                .events()
                .into_iter()
                .filter(|event| matches!(event.message, Message::NoteOn(_)))
                .map(|event| event.offset)
                .collect();
            for channel in block.channels() {
                for &start in &starts {
                    channel[start..].fill(1.0);
                }
            }
        }

        fn reset(&mut self) {}
    }

    /// An instrument with a stereo output.
    struct Played;

    impl Plugin for Played {
        const NAME: &'static str = "Played";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::instrument(plugframe::Layout::Stereo)];
        const MIDI_INPUT: bool = true;
        const MPE: bool = true;
        type Processor = Sounding;

        fn new() -> Self {
            Played
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Sounding, PluginError> {
            Ok(Sounding)
        }
    }

    /// Writes its input's one channel to each of its output's.
    struct Spreading;

    impl Processor for Spreading {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let input = block.input()[0];
            for channel in block.channels() {
                channel.copy_from_slice(input);
            }
        }

        fn reset(&mut self) {}
    }

    /// Mono in, stereo out, and stereo in and out.
    struct Widening;

    impl Plugin for Widening {
        const NAME: &'static str = "Widening";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[
            Buses::new(plugframe::Layout::Mono, plugframe::Layout::Stereo),
            Buses::effect(plugframe::Layout::Stereo),
        ];
        type Processor = Spreading;

        fn new() -> Self {
            Widening
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Spreading, PluginError> {
            Ok(Spreading)
        }
    }

    /// An instrument that takes no notes and MIDI, as a tone source.
    struct Toned;

    impl Plugin for Toned {
        const NAME: &'static str = "Toned";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::instrument(plugframe::Layout::Stereo)];
        type Processor = Passing;

        fn new() -> Self {
            Toned
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    #[test]
    fn a_bundle_built_as_another_kind_than_the_plugin_gives_no_instance() {
        // SAFETY: the format is a nul-terminated string; each instance is freed, null freeing nothing.
        unsafe {
            for (plugin, made) in [
                (new::<Delayed>(c"test".as_ptr(), PF_KIND_INSTRUMENT), false),
                (
                    new::<Delayed>(c"test".as_ptr(), PF_KIND_MIDI_CONTROLLED_EFFECT),
                    false,
                ),
                (new::<Played>(c"test".as_ptr(), PF_KIND_EFFECT), false),
                (new::<Played>(c"test".as_ptr(), 7), false),
                (new::<Played>(c"test".as_ptr(), PF_KIND_INSTRUMENT), true),
                (new::<Echoing>(c"test".as_ptr(), PF_KIND_MIDI_EFFECT), true),
                (new::<Toned>(c"test".as_ptr(), PF_KIND_INSTRUMENT), true),
                (new::<Toned>(c"test".as_ptr(), PF_KIND_GENERATOR), true),
                (new::<Played>(c"test".as_ptr(), PF_KIND_GENERATOR), false),
                (new::<Delayed>(c"test".as_ptr(), PF_KIND_GENERATOR), false),
            ] {
                assert_eq!(!plugin.is_null(), made);
                plugframe_free(plugin);
            }
        }
    }

    #[test]
    fn the_shape_and_pairs_of_layouts_are_the_plugin_s() {
        use plugframe::Layout::{Mono, Stereo};
        let number = layout::number;
        assert_eq!(crate::shape::<Delayed>(), PF_SHAPE_INPUT | PF_SHAPE_OUTPUT);
        assert_eq!(
            crate::shape::<Played>(),
            PF_SHAPE_OUTPUT | PF_SHAPE_MIDI_INPUT | PF_SHAPE_MPE
        );
        assert_eq!(
            crate::shape::<Echoing>(),
            PF_SHAPE_MIDI_INPUT | PF_SHAPE_MIDI_OUTPUT
        );
        let pairs = |buses: unsafe fn(*mut u32, *mut u32, u32) -> u32| {
            let mut inputs = [0; 4];
            let mut outputs = [0; 4];
            // SAFETY: each holds 4 writable numbers.
            let count = unsafe { buses(inputs.as_mut_ptr(), outputs.as_mut_ptr(), 4) } as usize;
            inputs
                .into_iter()
                .zip(outputs)
                .take(count)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            pairs(crate::buses::<Widening>),
            [
                (number(Mono), number(Stereo)),
                (number(Stereo), number(Stereo))
            ]
        );
        assert_eq!(
            pairs(crate::buses::<Played>),
            [(PF_LAYOUT_NONE, number(Stereo))]
        );
        assert_eq!(
            pairs(crate::buses::<Echoing>),
            [(PF_LAYOUT_NONE, PF_LAYOUT_NONE)]
        );
        let layouts = |layouts: unsafe fn(*mut u32, u32) -> u32| {
            let mut numbers = [0; 4];
            // SAFETY: it holds 4 writable numbers.
            let count = unsafe { layouts(numbers.as_mut_ptr(), 4) } as usize;
            numbers[..count].to_vec()
        };
        assert_eq!(layouts(crate::layouts::<Widening>), [number(Stereo)]);
        assert_eq!(layouts(crate::layouts::<Played>), [number(Stereo)]);
        assert_eq!(layouts(crate::layouts::<Echoing>), []);
        assert_eq!(
            layouts(crate::layouts::<Delayed>),
            [number(Mono), number(Stereo)]
        );
    }

    #[test]
    fn an_instrument_plays_its_notes_at_their_offsets_into_silence() {
        let number = layout::number;
        let mut left = [7.0f32; 16];
        let mut right = [7.0f32; 16];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // output holds 16 samples, and each message its bytes.
        unsafe {
            let plugin = new::<Played>(c"test".as_ptr(), PF_KIND_INSTRUMENT);
            let stereo = number(plugframe::Layout::Stereo);
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                stereo,
                stereo,
                PF_LAYOUT_NONE,
                16
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                stereo,
                PF_LAYOUT_NONE,
                16
            ));
            assert_eq!(plugframe_layout(plugin), stereo);
            assert_eq!(plugframe_input_layout(plugin), PF_LAYOUT_NONE);
            let note = [0x90, 60, 100];
            assert!(plugframe_push_midi(plugin, 10, note.as_ptr(), note.len()));
            plugframe_process(
                plugin,
                ptr::null(),
                0,
                [left.as_mut_ptr(), right.as_mut_ptr()].as_ptr(),
                2,
                16,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
            plugframe_free(plugin);
        }
        for channel in [left, right] {
            assert!(channel[..10].iter().all(|&sample| sample == 0.0));
            assert!(channel[10..].iter().all(|&sample| sample == 1.0));
        }
    }

    #[test]
    fn an_instrument_s_outputs_are_silence_and_its_events_not_kept_for_later_where_no_block_is_processed()
     {
        let stereo = layout::number(plugframe::Layout::Stereo);
        let note = [0x90, 60, 100];
        let mut left = [7.0f32; 16];
        let mut right = [7.0f32; 16];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // output holds 16 samples, and the message its bytes.
        unsafe {
            let plugin = new::<Played>(c"test".as_ptr(), PF_KIND_INSTRUMENT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                stereo,
                PF_LAYOUT_NONE,
                16
            ));
            let process = |outputs: *const *mut f32| {
                plugframe_process(
                    plugin,
                    ptr::null(),
                    0,
                    outputs,
                    2,
                    16,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport(),
                );
            };
            // A block without its outputs hands its note to the plugin at once, not at its offset in the next.
            assert!(plugframe_push_midi(plugin, 10, note.as_ptr(), note.len()));
            process(ptr::null());
            process([left.as_mut_ptr(), right.as_mut_ptr()].as_ptr());
            assert!(left.iter().chain(&right).all(|&sample| sample == 0.0));
            // Without the processing, the outputs are silence rather than what the host left in them.
            left.fill(7.0);
            right.fill(7.0);
            plugframe_stop(plugin);
            process([left.as_mut_ptr(), right.as_mut_ptr()].as_ptr());
            assert!(left.iter().chain(&right).all(|&sample| sample == 0.0));
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_mono_input_is_read_apart_from_a_stereo_output() {
        let number = layout::number;
        let input = [0.5f32; 16];
        let mut left = [7.0f32; 16];
        let mut right = [7.0f32; 16];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // buffer holds 16 samples.
        unsafe {
            let plugin = new::<Widening>(c"test".as_ptr(), PF_KIND_EFFECT);
            let (mono, stereo) = (
                number(plugframe::Layout::Mono),
                number(plugframe::Layout::Stereo),
            );
            assert!(!plugframe_prepare(
                plugin,
                48_000.0,
                stereo,
                mono,
                PF_LAYOUT_NONE,
                16
            ));
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono,
                stereo,
                PF_LAYOUT_NONE,
                16
            ));
            assert_eq!(
                (plugframe_input_layout(plugin), plugframe_layout(plugin)),
                (mono, stereo)
            );
            plugframe_process(
                plugin,
                [input.as_ptr()].as_ptr(),
                1,
                [left.as_mut_ptr(), right.as_mut_ptr()].as_ptr(),
                2,
                16,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
            plugframe_free(plugin);
        }
        assert!(left.iter().chain(&right).all(|&sample| sample == 0.5));
    }

    /// Keeps each event `plugframe_output_midi` hands it.
    extern "C" fn keep(context: *mut c_void, offset: u32, data: *const u8, len: usize) {
        // SAFETY: the test passes its list as the context, and the glue `len` bytes.
        let (kept, bytes) = unsafe {
            (
                &mut *context.cast::<Vec<(u32, Vec<u8>)>>(),
                slice::from_raw_parts(data, len),
            )
        };
        kept.push((offset, bytes.to_vec()));
    }

    /// The events `plugin` sent in its last block through its first MIDI output.
    ///
    /// # Safety
    ///
    /// `plugin` is a live instance from `plugframe_new`.
    unsafe fn sent(plugin: *const PfPlugin) -> Vec<(u32, Vec<u8>)> {
        // SAFETY: the caller passes a live instance.
        unsafe { sent_through(plugin, 0) }
    }

    /// The events `plugin` sent in its last block through the MIDI output at `output`.
    ///
    /// # Safety
    ///
    /// `plugin` is a live instance from `plugframe_new`.
    unsafe fn sent_through(plugin: *const PfPlugin, output: u32) -> Vec<(u32, Vec<u8>)> {
        let mut kept: Vec<(u32, Vec<u8>)> = Vec::new();
        let sender = PfMidiSender {
            context: (&raw mut kept).cast(),
            send: keep,
        };
        // SAFETY: the caller passes a live instance.
        unsafe { plugframe_output_midi(plugin, output, sender) };
        kept
    }

    #[test]
    fn a_midi_effect_s_events_go_out_as_midi_system_exclusive_whole() {
        let note = [0x91, 60, 100];
        let program = [0xC2, 5];
        let sysex = [0xF0, 0x7D, 0x01, 0x02, 0x03, 0x04, 0x05, 0xF7];
        let clock = [0xF8];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // message holds its bytes.
        unsafe {
            let plugin = new::<Echoing>(c"test".as_ptr(), PF_KIND_MIDI_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                64
            ));
            assert!(plugframe_push_midi(plugin, 3, note.as_ptr(), note.len()));
            assert!(plugframe_push_midi(
                plugin,
                4,
                program.as_ptr(),
                program.len()
            ));
            assert!(plugframe_push_midi(plugin, 5, sysex.as_ptr(), sysex.len()));
            assert!(!plugframe_push_midi(plugin, 6, clock.as_ptr(), clock.len()));
            assert!(!plugframe_push_midi(plugin, 6, ptr::null(), 0));
            let process = |frames| {
                plugframe_process(
                    plugin,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    frames,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport(),
                )
            };
            process(16);
            assert_eq!(
                sent(plugin),
                [
                    (3, note.to_vec()),
                    (4, program.to_vec()),
                    (5, sysex.to_vec())
                ]
            );
            // A block of no frames is processed for its events alone.
            assert!(plugframe_push_midi(plugin, 0, note.as_ptr(), note.len()));
            process(0);
            assert_eq!(sent(plugin), [(0, note.to_vec())]);
            process(0);
            assert_eq!(sent(plugin), [], "no block processed, none sent");
            process(16);
            assert_eq!(sent(plugin), []);
            plugframe_free(plugin);
        }
    }

    #[test]
    fn a_note_started_ends_by_its_id_on_its_own_channel() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Echoing>(c"test".as_ptr(), PF_KIND_MIDI_EFFECT);
            assert_eq!(
                plugframe_start_note(plugin, 0, 0, 60.0, 100.0),
                0,
                "processing is not set up"
            );
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                64
            ));
            let first = plugframe_start_note(plugin, 3, 2, 59.6, 100.0);
            let second = plugframe_start_note(plugin, 4, 0x12, 60.4, 0.0);
            assert!(first != 0 && second != 0 && first != second);
            for (pitch, velocity) in [(f64::NAN, 100.0), (60.0, f64::INFINITY)] {
                assert_eq!(plugframe_start_note(plugin, 4, 2, pitch, velocity), 0);
            }
            assert_eq!(plugframe_stop_note(plugin, 5, first), PF_NOTE_STOPPED);
            assert_eq!(plugframe_stop_note(plugin, 5, 60), PF_NOTE_UNKNOWN);
            plugframe_process(
                plugin,
                ptr::null(),
                0,
                ptr::null(),
                0,
                16,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
            assert_eq!(
                sent(plugin),
                [
                    (3, vec![0x92, 60, 100]),
                    (4, vec![0x92, 60, 1]),
                    (5, vec![0x82, 60, 0])
                ]
            );
            // A block whose room for events is full takes no start and no end.
            let clamped = [-3.0, 200.0].map(|pitch| plugframe_start_note(plugin, 0, 0, pitch, 1.0));
            assert_eq!(
                clamped.map(note_of),
                [Some((0, 0)), Some((0, 127))],
                "a pitch out of MIDI's keys is the nearest"
            );
            while plugframe_start_note(plugin, 0, 0, 60.0, 100.0) != 0 {}
            assert_eq!(plugframe_stop_note(plugin, 0, second), PF_NOTE_NOT_TAKEN);
            plugframe_free(plugin);
        }
    }

    /// Keeps each packet `plugframe_output_packets` hands it.
    extern "C" fn keep_packet(context: *mut c_void, offset: u32, words: *const u32, count: usize) {
        // SAFETY: the test passes its list as the context, and the glue `count` words.
        let (kept, words) = unsafe {
            (
                &mut *context.cast::<Vec<(u32, Vec<u32>)>>(),
                slice::from_raw_parts(words, count),
            )
        };
        kept.push((offset, words.to_vec()));
    }

    #[test]
    fn packets_come_one_after_another_and_go_out_in_the_host_s_protocol() {
        let volume = [0x40B0_0700, u32::MAX];
        let sysex = [0x3016_0102, 0x0304_0506, 0x3031_0700, 0];
        for (midi_2_0, sent_volume) in [(true, &volume[..]), (false, &[0x20B0_077F][..])] {
            let mut kept: Vec<(u32, Vec<u32>)> = Vec::new();
            // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
            // list of words holds as many, and the list of packets outlives the call that adds to it.
            unsafe {
                let plugin = new::<Echoing>(c"test".as_ptr(), PF_KIND_MIDI_EFFECT);
                assert!(plugframe_prepare(
                    plugin,
                    48_000.0,
                    PF_LAYOUT_NONE,
                    PF_LAYOUT_NONE,
                    PF_LAYOUT_NONE,
                    64
                ));
                // A clock, which is nothing to the plugin, the controller, and the first half of the message.
                let first = [&[0x10F8_0000][..], &volume, &sysex[..2]].concat();
                plugframe_push_packets(plugin, 3, first.as_ptr(), first.len());
                // Its second half, and a packet cut short.
                let second = [&sysex[2..], &volume[..1]].concat();
                plugframe_push_packets(plugin, 5, second.as_ptr(), second.len());
                plugframe_push_packets(plugin, 5, ptr::null(), 0);
                plugframe_process(
                    plugin,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    16,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport(),
                );
                let sender = PfPacketSender {
                    context: (&raw mut kept).cast(),
                    send: keep_packet,
                };
                plugframe_output_packets(plugin, 0, midi_2_0, sender);
                plugframe_free(plugin);
            }
            assert_eq!(
                kept,
                [
                    (3, sent_volume.to_vec()),
                    (5, sysex[..2].to_vec()),
                    (5, sysex[2..].to_vec())
                ]
            );
        }
    }

    #[test]
    fn each_midi_output_gives_its_own_events_and_joins_its_own_controllers() {
        assert_eq!(crate::midi_outputs::<Delayed>(), 0);
        assert_eq!(crate::midi_outputs::<Echoing>(), 1);
        assert_eq!(crate::midi_outputs::<Splitting>(), 2);
        let name = |index| {
            let mut buffer = [0; 16];
            // SAFETY: the buffer is writable for the capacity given.
            let named = unsafe {
                crate::midi_output_name::<Splitting>(index, buffer.as_mut_ptr(), buffer.len())
            };
            // SAFETY: the buffer ends in a nul, as nothing is written past the text's.
            named.then(|| unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_owned())
        };
        assert_eq!(
            [name(0), name(1), name(2)],
            [Some(c"Kick".to_owned()), Some(c"Snare".to_owned()), None]
        );
        // SAFETY: a null buffer of no bytes is allowed.
        assert!(!unsafe { crate::midi_output_name::<Echoing>(0, ptr::null_mut(), 0) });
        // A registered controller chosen and set.
        let messages = [[0xB0, 101, 0], [0xB0, 100, 1], [0xB0, 6, 64]];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before; each
        // message holds its bytes, and each list of packets outlives the call that adds to it.
        unsafe {
            let plugin = new::<Splitting>(c"test".as_ptr(), PF_KIND_MIDI_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                PF_LAYOUT_NONE,
                64
            ));
            for (offset, message) in (0..).zip(messages) {
                assert!(plugframe_push_midi(
                    plugin,
                    offset,
                    message.as_ptr(),
                    message.len()
                ));
            }
            plugframe_process(
                plugin,
                ptr::null(),
                0,
                ptr::null(),
                0,
                16,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
            for (output, status) in [(0, 0xB0), (1, 0xB1)] {
                let expected: Vec<(u32, Vec<u8>)> = (0..)
                    .zip(messages)
                    .map(|(offset, [_, controller, value])| {
                        (offset, vec![status, controller, value])
                    })
                    .collect();
                assert_eq!(sent_through(plugin, output), expected);
                let mut kept: Vec<(u32, Vec<u32>)> = Vec::new();
                let sender = PfPacketSender {
                    context: (&raw mut kept).cast(),
                    send: keep_packet,
                };
                plugframe_output_packets(plugin, output, true, sender);
                let words: Vec<u32> = kept.iter().map(|(_, words)| words[0]).collect();
                assert_eq!(words, [0x4020_0001 | output << 16]);
            }
            assert_eq!(sent_through(plugin, 2), [], "an output the plugin has not");
            plugframe_free(plugin);
        }
    }

    #[test]
    fn an_effect_takes_no_midi() {
        let note = [0x90, 60, 100];
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Delayed>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(plugframe_prepare(
                plugin,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                64
            ));
            assert!(!plugframe_push_midi(plugin, 0, note.as_ptr(), note.len()));
            plugframe_free(plugin);
        }
    }

    /// Mono in and out with a key, taking MIDI, for an AU to run once for each channel: its output is the running sum
    /// of its input, delayed by the latency, times the gain, with the key added and the velocity of the last note. It
    /// has `Looking`'s parameters and `Fragile`'s latency and failure, fails at an input past 100, and meters its peak.
    struct Summing;

    /// `Summing`'s look and gain.
    const SUM_LOOK: u32 = 0;
    const SUM_GAIN: u32 = 1;

    #[derive(Default)]
    struct Sum {
        sum: f32,
        velocity: f32,
        peak: f32,
    }

    impl Processor for Sum {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let gain = block.plain(SUM_GAIN as usize) as f32;
            let input = block.delayed_input(0).to_vec();
            let key = block.key().map(|key| key[0].to_vec());
            let events = block.events();
            if input.iter().any(|&sample| sample > 100.0) {
                block.fail();
            }
            self.peak = 0.0;
            for frame in 0..block.frames() {
                for event in events.iter().filter(|event| event.offset == frame) {
                    self.take(event.message);
                }
                self.sum += input[frame];
                let key = key.as_ref().map_or(0.0, |key| key[frame]);
                let output = self.sum * gain + key + self.velocity;
                self.peak = self.peak.max(output.abs());
                block.channels()[0][frame] = output;
            }
            if block.frames() == 0 {
                for event in events.iter() {
                    self.take(event.message);
                }
            }
        }

        fn reset(&mut self) {
            *self = Self::default();
        }

        fn meters(&self, values: &mut [f32]) {
            values[0] = self.peak;
        }

        fn gain_reduction(&self) -> f32 {
            self.peak
        }
    }

    impl Sum {
        fn take(&mut self, message: Message<'_>) {
            if let Message::NoteOn(note) = message {
                self.velocity = note.velocity;
            }
        }
    }

    impl Plugin for Summing {
        const NAME: &'static str = "Summing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKING_PARAMETERS;
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        const PROCESSOR_PER_CHANNEL: bool = true;
        const SIDECHAIN: bool = true;
        const MIDI_INPUT: bool = true;
        const METERS: &'static [plugframe::Meter] = &[plugframe::Meter::new(
            "Output",
            plugframe::MeterKind::Output,
        )];
        type Processor = Sum;

        fn new() -> Self {
            Summing
        }

        fn processor(&self, setup: &Setup, parameters: &Parameters) -> Result<Sum, PluginError> {
            assert_eq!(
                (setup.input, setup.layout),
                (Some(Layout::Mono), Layout::Mono)
            );
            if parameters.plain(SUM_LOOK as usize) == 3.0 {
                return Err("the test plugin makes no processor at that latency".into());
            }
            Ok(Sum::default())
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.plain(SUM_LOOK as usize) as u32
        }
    }

    /// The frames of the blocks `Summed` plays.
    const SUMMED: usize = 8;

    /// An instance of `Summing` with a processor for each of two channels, at a rate its bypass switches at in a
    /// sample.
    struct Summed(*mut PfPlugin);

    impl Summed {
        fn new() -> Self {
            // SAFETY: the format is a nul-terminated string; the instance is freed as this drops.
            unsafe {
                let plugin = new::<Summing>(c"test".as_ptr(), PF_KIND_MIDI_CONTROLLED_EFFECT);
                assert!(plugframe_prepare_per_channel(
                    plugin,
                    100.0,
                    2,
                    PF_LAYOUT_NONE,
                    SUMMED as u32
                ));
                Self(plugin)
            }
        }

        /// Plays a block of the transport stopped, each channel's input throughout its value of `inputs` and the key's
        /// `key`, in the outputs' buffers; whether every channel was processed, and the outputs.
        fn play(&self, inputs: [f32; 2], key: Option<f32>) -> (bool, [[f32; SUMMED]; 2]) {
            let mut channels = inputs.map(|input| [input; SUMMED]);
            let [left, right] = &mut channels;
            let pointers = [left.as_mut_ptr(), right.as_mut_ptr()];
            let held = [key.unwrap_or_default(); SUMMED];
            let transport = PfTransport {
                playing: false,
                ..transport()
            };
            // SAFETY: the instance lives; each buffer holds the block's frames, and each input is its output's buffer.
            let processed = unsafe {
                plugframe_process(
                    self.0,
                    pointers.map(<*mut f32>::cast_const).as_ptr(),
                    2,
                    pointers.as_ptr(),
                    2,
                    SUMMED as u32,
                    [held.as_ptr()].as_ptr(),
                    u32::from(key.is_some()),
                    ptr::null(),
                    0,
                    ptr::null(),
                    0,
                    transport,
                )
            };
            (processed, channels)
        }

        fn set(&self, parameter: u32, value: f64, frame: u32) {
            // SAFETY: the instance lives.
            unsafe { plugframe_set_parameter_at(self.0, parameter, value, frame) };
        }

        fn note(&self, offset: u32, velocity: u8) {
            let note = [0x90, 60, velocity];
            // SAFETY: the instance lives, and `note` holds its bytes.
            assert!(unsafe { plugframe_push_midi(self.0, offset, note.as_ptr(), note.len()) });
        }
    }

    impl Drop for Summed {
        fn drop(&mut self) {
            // SAFETY: the instance came from `new`, and nothing uses it after.
            unsafe { plugframe_free(self.0) };
        }
    }

    /// The sum of a constant `input` over the frames up to and with `frame`.
    fn summed(input: f32, frame: usize) -> f32 {
        input * (frame + 1) as f32
    }

    #[test]
    fn each_channel_s_processor_has_its_own_memory_and_takes_a_change_at_its_frame() {
        let instance = Summed::new();
        let inputs = [1.0, 10.0];
        let (_, first) = instance.play(inputs, None);
        // One change within the block, and one past its end, which is the next block's from its start.
        instance.set(SUM_GAIN, 0.5, 3);
        instance.set(SUM_GAIN, 0.25, SUMMED as u32);
        let (_, second) = instance.play(inputs, None);
        let (_, third) = instance.play(inputs, None);
        for (channel, input) in inputs.into_iter().enumerate() {
            for frame in 0..SUMMED {
                assert_eq!(first[channel][frame], summed(input, frame));
                let gain = if frame < 3 { 1.0 } else { 0.5 };
                assert_eq!(
                    second[channel][frame],
                    summed(input, SUMMED + frame) * gain,
                    "channel {channel}, frame {frame}"
                );
                assert_eq!(
                    third[channel][frame],
                    summed(input, 2 * SUMMED + frame) * 0.25
                );
            }
        }
        // SAFETY: the instance lives.
        unsafe { plugframe_reset(instance.0) };
        let (_, after) = instance.play(inputs, None);
        assert_eq!(after.map(|channel| channel[0]), [0.25, 2.5]);
    }

    #[test]
    fn a_new_latency_makes_each_channel_s_processor_again_or_none() {
        let instance = Summed::new();
        instance.play([1.0, 10.0], None);
        instance.set(SUM_LOOK, 2.0, 0);
        // SAFETY: the instance lives.
        assert!(unsafe { plugframe_restart_for_latency(instance.0) });
        let (_, late) = instance.play([1.0, 10.0], None);
        for (channel, input) in [1.0, 10.0].into_iter().enumerate() {
            assert_eq!(late[channel][..2], [0.0; 2], "channel {channel}");
            assert_eq!(late[channel][2], input, "channel {channel}");
        }
        instance.set(SUM_LOOK, 3.0, 0);
        // SAFETY: the instance lives.
        unsafe {
            assert!(!plugframe_restart_for_latency(instance.0));
            assert_eq!(plugframe_latency(instance.0), 2);
        }
        let (_, on) = instance.play([1.0, 10.0], None);
        assert_eq!(
            on.map(|channel| channel[0]),
            [7.0, 70.0],
            "the ones there go on"
        );
    }

    #[test]
    fn the_bypass_the_notes_and_the_key_reach_each_channel_s_processor() {
        let instance = Summed::new();
        instance.note(3, 127);
        let (_, output) = instance.play([1.0, 10.0], Some(0.5));
        for (channel, input) in [1.0, 10.0].into_iter().enumerate() {
            for (frame, &sample) in output[channel].iter().enumerate() {
                let velocity = if frame < 3 { 0.0 } else { 1.0 };
                assert_eq!(sample, summed(input, frame) + 0.5 + velocity);
            }
        }
        // A note in a block of no frames, as a host that renders nothing leaves it.
        instance.note(0, 0x40);
        // SAFETY: the instance lives; a block of no frames reads no buffer.
        unsafe {
            plugframe_process(
                instance.0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
        }
        let (_, output) = instance.play([0.0; 2], None);
        let sums = [1.0, 10.0].map(|input| summed(input, SUMMED - 1));
        assert_eq!(output, sums.map(|sum| [sum + 64.0 / 127.0; SUMMED]));
        // SAFETY: the instance lives.
        unsafe { plugframe_set_bypass(instance.0, true) };
        let (_, output) = instance.play([1.0, 10.0], None);
        assert_eq!(output, [[1.0; SUMMED], [10.0; SUMMED]]);
    }

    #[test]
    fn a_channel_that_fails_fails_the_block_and_the_meters_are_the_most_of_the_channels() {
        let instance = Summed::new();
        let mut levels = [0.0f32; 1];
        assert!(instance.play([0.01, 0.05], None).0);
        // SAFETY: the instance lives, and `levels` holds a value.
        let reduction = unsafe {
            plugframe_meter_levels(instance.0, levels.as_mut_ptr(), 1);
            plugframe_gain_reduction_level(instance.0)
        };
        assert!((levels[0] - 0.4).abs() < 1e-6, "{}", levels[0]);
        let most = wrapper::meter_level(plugframe::MeterKind::CompressorReduction, 0.4);
        assert!((reduction - most).abs() < 1e-6, "{reduction}");
        let (processed, output) = instance.play([1.0, 101.0], None);
        assert!(!processed);
        assert!(output[0][0] > 1.0, "the other channel is processed");
        assert!(!instance.play([101.0, 1.0], None).0);
        assert!(instance.play([1.0, 1.0], None).0);
    }

    #[test]
    fn processing_is_set_up_per_channel_only_for_a_plugin_that_allows_it() {
        let prepare = |plugin, channels, key| {
            // SAFETY: each caller below passes a live instance.
            unsafe { plugframe_prepare_per_channel(plugin, 48_000.0, channels, key, SUMMED as u32) }
        };
        assert!(crate::processor_per_channel::<Summing>());
        assert!(!crate::processor_per_channel::<Looking>());
        // SAFETY: the format is a nul-terminated string; the instance is freed here and used only before.
        unsafe {
            let plugin = new::<Looking>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert!(!prepare(plugin, 2, PF_LAYOUT_NONE));
            plugframe_free(plugin);
        }
        let instance = Summed::new();
        let most = MAX_CHANNELS as u32;
        for (channels, key, takes) in [
            (1, PF_LAYOUT_NONE, false),
            (most, PF_LAYOUT_NONE, true),
            (most + 1, PF_LAYOUT_NONE, false),
            (2, 1_000, false),
            (2, layout::number(Layout::Stereo), true),
        ] {
            assert_eq!(
                prepare(instance.0, channels, key),
                takes,
                "{channels} channels"
            );
        }
        // Set up in its own layout again, it has the one processor.
        let mut samples = [1.0f32; SUMMED];
        // SAFETY: the instance lives; the buffer holds the block's frames.
        unsafe {
            assert!(plugframe_prepare(
                instance.0,
                48_000.0,
                mono(),
                mono(),
                PF_LAYOUT_NONE,
                SUMMED as u32
            ));
            assert_eq!(plugframe_layout(instance.0), mono());
            plugframe_process(
                instance.0,
                [samples.as_ptr()].as_ptr(),
                1,
                [samples.as_mut_ptr()].as_ptr(),
                1,
                SUMMED as u32,
                ptr::null(),
                0,
                ptr::null(),
                0,
                ptr::null(),
                0,
                transport(),
            );
        }
        assert_eq!(samples[SUMMED - 1], SUMMED as f32);
    }
}
